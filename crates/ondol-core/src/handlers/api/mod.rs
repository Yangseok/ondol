//! 외부 연동 API (D-057) — OAuth2 기반 JSON API. 세션 웹 인증과 분리된 토큰 인증.
//! Phase 1: client_credentials 토큰 발급 + 읽기 엔드포인트 + 인증/스코프/레이트리밋/감사 미들웨어.

// 이 모듈의 함수는 Err 에 완성된 JSON 오류 응답을 담는다([`ApiResult`]·`require_scope` 의 관례).
// clippy 1.101 부터 이 린트가 async 함수도 보므로 함수마다 적지 않고 모듈 전체에 둔다.
#![allow(clippy::result_large_err)]

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::net::SocketAddr;

use crate::AppState;


// ───────────────────── crypto / helpers ─────────────────────

/// 토큰·시크릿의 sha256 16진 문자열(접근 토큰은 매 요청 조회하므로 빠른 해시 사용).
pub fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

// ───────────────────── 헤드리스 부트스트랩 (D-066 P3) ─────────────────────

/// 고엔트로피 랜덤 토큰(uuid 2개 = 약 244비트).
pub(super) fn rand_token(prefix: &str) -> String {
    format!(
        "{prefix}_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

// ───────────────────── 1회 표시 시크릿 (Post/Redirect/Get, D-307) ─────────────────────

/// 방금 만든 시크릿을 **다음 GET 한 번**에만 보여 주는 세션 슬롯.
///
/// 예전에는 생성 POST 의 응답에서 시크릿 화면을 바로 그려, 새로고침하면 브라우저가 POST 를 다시 보내
/// 앱이 하나 더 생겼다(운영에서 실제로 중복 2개). 이제 POST 는 결과를 여기 두고 303 으로 목록 GET 에
/// 보낸다. GET 이 꺼내면서 지우므로 새로고침하면 시크릿은 다시 나오지 않는다.
const ONCE_SECRET_KEY: &str = "api_once_secret";

#[derive(serde::Serialize, serde::Deserialize)]
struct OnceSecret {
    /// 만든 회원 — 다른 회원 세션으로 새지 않게(세션은 사용자별이지만 로그인 전환에도 안전하게)
    owner: i64,
    /// 어느 화면의 결과인가 — "app" 또는 "webhook:{app_id}"
    scope: String,
    /// 화면에 함께 보일 식별자(client_id 등). 웹훅은 빈 값.
    id: String,
    secret: String,
}

pub(super) async fn put_once_secret(
    session: &tower_sessions::Session,
    owner: i64,
    scope: &str,
    id: &str,
    secret: &str,
) -> crate::error::Result<()> {
    let v = OnceSecret { owner, scope: scope.into(), id: id.into(), secret: secret.into() };
    session.insert(ONCE_SECRET_KEY, v).await?;
    Ok(())
}

/// 꺼내면서 지운다 — 화면이 맞지 않아도 지운다(시크릿을 세션에 오래 두지 않는다).
pub(super) async fn take_once_secret(
    session: &tower_sessions::Session,
    owner: i64,
    scope: &str,
) -> crate::error::Result<Option<(String, String)>> {
    let v: Option<OnceSecret> = session.remove(ONCE_SECRET_KEY).await?;
    Ok(v.filter(|v| v.owner == owner && v.scope == scope).map(|v| (v.id, v.secret)))
}

/// 시크릿이 담긴 화면은 저장·재사용하지 않게 한다(뒤로 가기 캐시·프록시).
pub(super) fn no_store(mut res: Response) -> Response {
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

pub(super) fn err_json(status: StatusCode, code: &str, msg: &str) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": msg } }))).into_response()
}

/// 추출기가 낸 평문 거부 응답을 JSON 봉투로 감싼다 (D-165).
///
/// axum 의 기본 rejection(잘못된 쿼리·경로·본문·Content-Type)은 `text/plain` 으로 나간다.
/// 핸들러가 내는 오류는 전부 `err_json` 을 지나는데 **추출기 단계에서 거부되면 그 봉투를
/// 우회**해, 같은 엔드포인트가 상황에 따라 다른 형태로 실패했다 — 클라이언트가 오류를
/// 한 가지 방법으로 다룰 수 없다.
///
/// 이미 JSON 인 응답과 성공은 그대로 통과시킨다.
async fn api_error_envelope(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    use axum::http::header;
    let res = next.run(request).await;
    let status = res.status();
    if !(status.is_client_error() || status.is_server_error()) {
        return res;
    }
    let is_json = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.contains("application/json"));
    if is_json {
        return res;
    }
    let (parts, body) = res.into_parts();
    let bytes = axum::body::to_bytes(body, 8 * 1024).await.unwrap_or_default();
    let msg = String::from_utf8_lossy(&bytes).trim().to_string();
    // 상태코드에서 기계 판독 코드를 유도한다 — 추출기는 코드를 주지 않는다.
    let code = match parts.status {
        StatusCode::BAD_REQUEST => "bad_request",
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "unsupported_media_type",
        StatusCode::UNPROCESSABLE_ENTITY => "unprocessable_entity",
        StatusCode::METHOD_NOT_ALLOWED => "method_not_allowed",
        s if s.is_server_error() => "server_error",
        _ => "error",
    };
    let msg = if msg.is_empty() { code.to_string() } else { msg };
    err_json(parts.status, code, &msg)
}

/// API 핸들러 반환 타입 — Err에도 완성된 JSON 오류 응답(err_json)을 담아 `?`로 조기 반환한다.
/// `error_page` 미들웨어가 `/api/*`를 통과시키므로 오류 형식({"error":{..}})은 이 계층이 책임진다.
#[allow(clippy::result_large_err)]
pub(super) type ApiResult = std::result::Result<Response, Response>;

/// DB 오류를 로그로 남기고 일관된 500 JSON으로 변환한다 (D-100).
/// 조회 실패를 빈 목록(200)이나 404로 위장하면 클라이언트가 장애와 "데이터 없음"을
/// 구분할 수 없으므로, 실패는 실패대로 드러낸다 (D-086과 같은 원칙).
pub(super) fn db_500(e: impl std::fmt::Display) -> Response {
    tracing::error!("[api] DB 오류: {e}");
    err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Internal server error.")
}

/// 미들웨어가 요청 확장에 넣는 인증 주체.
#[derive(Clone)]
pub struct ApiAuth {
    pub client_db_id: i64,
    pub user_id: Option<i64>,
    pub scopes: Vec<String>,
    /// 이 토큰이 등록된 기기(D-172) — 앱 로그인이 아니면(웹 세션, 서드파티 앱) `None`.
    /// 기기 목록 화면이 "현재 기기"를 가리는 데 쓴다.
    pub device_id: Option<String>,
}

impl ApiAuth {
    pub fn has(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }
}

// Err에 완성된 JSON 오류 응답을 담는 것이 이 API 계층의 관례(err_json) — Box로 줄이면
// 모든 호출부가 역참조로 오염돼 실익이 없다.
#[allow(clippy::result_large_err)]
pub(super) fn require_scope(auth: &ApiAuth, scope: &str) -> std::result::Result<(), Response> {
    if auth.has(scope) {
        Ok(())
    } else {
        Err(err_json(
            StatusCode::FORBIDDEN,
            "forbidden_scope",
            &format!("Missing scope: {scope}."),
        ))
    }
}

// ───────────────────── 인증 미들웨어 ─────────────────────

/// `/api/v1/*` 보호: Bearer 토큰 검증 → 스코프 주입 → 레이트리밋 → 감사로그 + X-Request-Id.
pub async fn require_api(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let request_id = uuid::Uuid::new_v4().simple().to_string();
    let method = request.method().to_string();
    let path = request.uri().path().to_string();
    let ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| crate::security::client_ip(&state.config, c.0.ip(), request.headers()).to_string())
        .unwrap_or_default();

    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string());

    let Some(token) = token.filter(|t| !t.is_empty()) else {
        return finish(&state, None, None, &method, &path, &ip, &request_id,
            err_json(StatusCode::UNAUTHORIZED, "invalid_token", "Access token required (Authorization: Bearer).")).await;
    };

    // 기기 폐기(D-172, "원격 로그아웃")는 즉시 유효해야 그 이름값을 한다 — 그래서 여기서
    // 막는다. `t.device_id`가 없는 토큰(웹 세션·서드파티 앱)은 애초에 판정 대상이 아니다.
    // 이미 지워진 기기 행(유령 기기 정리)을 가리키는 토큰은 여기까지 살아남지 못한다
    // — refresh 토큰이 30일 안에 만료되므로 180일 정리 주기와 겹칠 수 없다.
    #[allow(clippy::type_complexity)]
    let row: Option<(i64, Option<i64>, String, i32, bool, Option<String>)> = sqlx::query_as(
        r#"SELECT c.id, t.user_id, t.scopes, c.rate_limit_per_min, c.is_active, t.device_id
           FROM api_tokens t JOIN api_clients c ON c.id = t.client_id
           LEFT JOIN user_devices d ON d.user_id = t.user_id AND d.device_id = t.device_id
           WHERE t.token_hash = $1 AND NOT t.revoked AND t.expires_at > now()
             AND (t.device_id IS NULL OR d.revoked_at IS NULL)"#,
    )
    .bind(sha256_hex(&token))
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();

    let Some((cdb, uid, scopes, rate, active, device_id)) = row else {
        return finish(&state, None, None, &method, &path, &ip, &request_id,
            err_json(StatusCode::UNAUTHORIZED, "invalid_token", "Invalid or expired token.")).await;
    };
    if !active {
        return finish(&state, Some(cdb), uid, &method, &path, &ip, &request_id,
            err_json(StatusCode::FORBIDDEN, "client_disabled", "This app is suspended.")).await;
    }

    // 레이트리밋(키별) — WAF 카운터를 "api:{id}" 네임스페이스로 재사용 (D-040)
    let count = state.waf_rate.hit(&format!("api:{cdb}")) as i32;
    let remaining = (rate - count).max(0);
    if rate > 0 && count > rate {
        let mut resp = err_json(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Rate limit exceeded.");
        resp.headers_mut().insert("Retry-After", HeaderValue::from_static("60"));
        return finish(&state, Some(cdb), uid, &method, &path, &ip, &request_id, resp).await;
    }

    request.extensions_mut().insert(ApiAuth {
        client_db_id: cdb,
        user_id: uid,
        scopes: scopes.split_whitespace().map(String::from).collect(),
        device_id,
    });
    let _ = sqlx::query("UPDATE api_clients SET last_used_at = now() WHERE id = $1")
        .bind(cdb)
        .execute(&state.pool)
        .await;

    let mut resp = next.run(request).await;
    insert_header(&mut resp, "X-RateLimit-Limit", &rate.to_string());
    insert_header(&mut resp, "X-RateLimit-Remaining", &remaining.to_string());
    finish(&state, Some(cdb), uid, &method, &path, &ip, &request_id, resp).await
}

pub(super) fn insert_header(resp: &mut Response, name: &'static str, value: &str) {
    if let Ok(v) = HeaderValue::from_str(value) {
        resp.headers_mut().insert(name, v);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn finish(
    state: &AppState,
    client_db: Option<i64>,
    user: Option<i64>,
    method: &str,
    path: &str,
    ip: &str,
    request_id: &str,
    mut resp: Response,
) -> Response {
    let status = resp.status().as_u16() as i32;
    let _ = sqlx::query(
        "INSERT INTO api_request_log(client_id,user_id,method,path,status,request_id,ip) VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(client_db)
    .bind(user)
    .bind(method)
    .bind(path)
    .bind(status)
    .bind(request_id)
    .bind(ip)
    .execute(&state.pool)
    .await;
    insert_header(&mut resp, "X-Request-Id", request_id);
    resp
}

// ───────────────────── 토큰 엔드포인트 ─────────────────────

/// 작성 주체 — 사용자 토큰이면 그 회원, 앱 토큰이면 클라이언트의 서비스 회원.
pub(super) async fn actor_user_id(state: &AppState, auth: &ApiAuth) -> Option<i64> {
    if let Some(uid) = auth.user_id {
        return Some(uid);
    }
    let row: Option<(Option<i64>,)> =
        sqlx::query_as("SELECT service_user_id FROM api_clients WHERE id = $1")
            .bind(auth.client_db_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    row.and_then(|r| r.0)
}

pub(super) fn idem_key(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 선점된 키가 이 시간을 넘도록 완료되지 않으면 죽은 요청으로 보고 다시 선점을 허용한다 (D-148).
///
/// 처리 도중 프로세스가 죽으면 `in_flight` 행이 남는데, 되찾을 길이 없으면 그 키는 영구히
/// 409 가 된다 — 클라이언트는 같은 키를 재사용할 수밖에 없으므로 주문이 영영 불가능해진다.
/// 창을 너무 짧게 잡으면 정상 처리 중인 요청을 중복 실행시키므로, 가장 느린 쓰기 경로
/// (외부 PG 왕복이 낀 주문)의 상한을 넉넉히 넘는 값으로 잡는다.
pub(super) const IDEM_STALE_SECS: f64 = 120.0;

/// 멱등키 선점 결과 (D-148).
pub(super) enum IdemClaim {
    /// 이 요청이 승자다 — 실행 후 반드시 [`idem_complete`] 또는 [`idem_release`] 로 마무리한다.
    Claimed,
    /// 같은 키가 이미 완료됐다 — 저장된 응답을 그대로 재생한다.
    Replay(i32, String),
    /// 같은 키가 처리 중이다 — 중복 실행 대신 409 로 되돌린다.
    InFlight,
}

/// 키를 **실행 전에** 선점한다 (D-148).
///
/// UNIQUE(client_id, endpoint, idem_key) 위의 INSERT 라 동시 재시도 중 하나만 삽입에 성공한다.
/// 방치된 선점(위 [`IDEM_STALE_SECS`])은 `created_at` 을 갱신하며 넘겨받는다.
pub(super) async fn idem_claim(
    state: &AppState,
    client_db: i64,
    endpoint: &str,
    key: &str,
) -> std::result::Result<IdemClaim, Response> {
    let claimed: Option<(i64,)> = sqlx::query_as(
        "INSERT INTO api_idempotency_keys(idem_key, client_id, endpoint, status, response_json, state)
         VALUES($1,$2,$3,0,'','in_flight')
         ON CONFLICT (client_id, endpoint, idem_key) DO UPDATE SET created_at = now()
           WHERE api_idempotency_keys.state = 'in_flight'
             AND api_idempotency_keys.created_at < now() - make_interval(secs => $4)
         RETURNING id",
    )
    .bind(key)
    .bind(client_db)
    .bind(endpoint)
    .bind(IDEM_STALE_SECS)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    if claimed.is_some() {
        return Ok(IdemClaim::Claimed);
    }
    // 삽입도 인수도 못 했다 = 살아 있는 선점이거나 완료된 응답이다.
    let row: Option<(String, i32, String)> = sqlx::query_as(
        "SELECT state, status, response_json FROM api_idempotency_keys
         WHERE client_id=$1 AND endpoint=$2 AND idem_key=$3",
    )
    .bind(client_db)
    .bind(endpoint)
    .bind(key)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    match row {
        Some((s, status, body)) if s == "done" => Ok(IdemClaim::Replay(status, body)),
        Some(_) => Ok(IdemClaim::InFlight),
        // 선점 직후 다른 요청이 실패로 해제한 드문 경우 — 재시도할 수 있게 처리 중으로 답한다.
        None => Ok(IdemClaim::InFlight),
    }
}

/// 선점을 성공 응답으로 확정한다 — 이후 같은 키는 이 응답을 재생한다 (D-148).
pub(super) async fn idem_complete(
    state: &AppState,
    client_db: i64,
    endpoint: &str,
    key: &str,
    status: i32,
    body: &str,
) {
    // best-effort: 실패해도 이미 만들어진 자원을 되돌릴 수는 없으므로 응답은 그대로 준다.
    // 다만 조용히 삼키면 재생이 안 되는 이유를 못 찾으므로 로그는 남긴다 (D-102).
    if let Err(e) = sqlx::query(
        "UPDATE api_idempotency_keys SET state='done', status=$4, response_json=$5
         WHERE client_id=$1 AND endpoint=$2 AND idem_key=$3",
    )
    .bind(client_db)
    .bind(endpoint)
    .bind(key)
    .bind(status)
    .bind(body)
    .execute(&state.pool)
    .await
    {
        tracing::error!("[api] 멱등키 확정 실패({endpoint}): {e}");
    }
}

/// 실패한 요청의 선점을 푼다 — 오류는 캐시하지 않으므로 같은 키로 다시 시도할 수 있다 (D-148).
pub(super) async fn idem_release(state: &AppState, client_db: i64, endpoint: &str, key: &str) {
    if let Err(e) = sqlx::query(
        "DELETE FROM api_idempotency_keys
         WHERE client_id=$1 AND endpoint=$2 AND idem_key=$3 AND state='in_flight'",
    )
    .bind(client_db)
    .bind(endpoint)
    .bind(key)
    .execute(&state.pool)
    .await
    {
        tracing::error!("[api] 멱등키 해제 실패({endpoint}): {e}");
    }
}

/// 쓰기 핸들러를 멱등키로 감싼다 (D-148).
///
/// 본문은 `(상태코드, JSON 문자열)` 을 돌려주고, 저장·재생·응답 조립은 여기서 한다 —
/// 핸들러마다 "조회 → 실행 → 기록"을 손으로 나열하다 보면 한 군데씩 빠지기 때문이다.
/// 키가 없으면(헤더 미전송) 그냥 실행한다 — 멱등은 클라이언트가 요청할 때만 제공하는 보장이다.
pub(super) async fn with_idempotency<F, Fut>(
    state: &AppState,
    client_db: i64,
    endpoint: &str,
    key: Option<String>,
    run: F,
) -> ApiResult
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = std::result::Result<(StatusCode, String), Response>>,
{
    let Some(key) = key else {
        let (st, body) = run().await?;
        return Ok(json_response(st, body));
    };
    match idem_claim(state, client_db, endpoint, &key).await? {
        IdemClaim::Replay(st, body) => {
            return Ok(json_response(
                StatusCode::from_u16(st as u16).unwrap_or(StatusCode::OK),
                body,
            ));
        }
        IdemClaim::InFlight => {
            return Err(err_json(
                StatusCode::CONFLICT,
                "idempotency_in_flight",
                "A request with this Idempotency-Key is still being processed. Retry later.",
            ));
        }
        IdemClaim::Claimed => {}
    }
    match run().await {
        Ok((st, body)) => {
            idem_complete(state, client_db, endpoint, &key, st.as_u16() as i32, &body).await;
            Ok(json_response(st, body))
        }
        Err(resp) => {
            idem_release(state, client_db, endpoint, &key).await;
            Err(resp)
        }
    }
}

pub(super) fn json_response(status: StatusCode, body: String) -> Response {
    axum::response::Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}


mod app_auth;
mod devices;
mod public;
mod oauth;
mod developer;
mod webhooks;
pub use app_auth::*;
pub use devices::*;
pub use public::*;
pub use oauth::*;
pub use developer::*;
pub use webhooks::*;


// ───────────────────── 라우트 (라우트 분산 — build_app/core_router가 merge) ─────────────────────

/// 웹 화면 라우트(세션·CSRF 계층 안) — 개발자 셀프서비스 콘솔 + 관리자 오버사이트 +
/// OAuth2 사용자 위임 동의 화면 (D-057). `core_router()`가 merge한다.
pub fn web_routes() -> axum::Router<AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/developer/apps", get(developer_apps).post(developer_create))
        .route("/developer/apps/{id}/delete", post(developer_delete))
        .route("/developer/apps/{id}/rotate", post(developer_rotate))
        .route("/developer/apps/{id}/webhooks", get(webhooks_page).post(webhook_create))
        .route("/developer/webhooks/{id}/delete", post(webhook_delete))
        .route("/developer/docs", get(developer_docs))
        .route("/admin/api", get(admin_api))
        .route("/admin/api/{id}/approve", post(admin_api_approve))
        .route("/admin/api/{id}/toggle", post(admin_api_toggle))
        // 앱별 redirect_uri · 로그인 허용 그룹 (D-304)
        .route("/admin/api/{id}/settings", get(admin_api_settings).post(admin_api_settings_save))
        // 채팅(message:*) 스코프 앱은 관리자만 만든다 (D-207) — 관리 대상 목록·정지는
        // 위 /admin/api(오버사이트)가 이미 다루고, 삭제·시크릿 회전·웹훅은 소유자 기준이라
        // 관리자가 만든 앱도 /developer/apps/{id}/* 를 그대로 쓴다(owner_user_id 가 그 관리자다).
        .route("/admin/api/apps", get(admin_api_apps).post(admin_api_apps_create))
        .route("/oauth/authorize", get(authorize_get).post(authorize_post))
}

/// 외부 연동 API /api/v1/* (D-057) — require_api(Bearer 토큰) 미들웨어 안쪽.
/// route_layer: 미들웨어를 **매칭된 라우트에만** 적용 — 매칭 안 된 경로(fallback)는
/// 통과시켜, /ss 같은 없는 페이지가 API 토큰 검사를 거치지 않고 404로 가게 한다.
pub fn v1_routes(state: AppState) -> axum::Router<AppState> {
    use axum::routing::{get, post as post_to};
    let r = axum::Router::new()
        .route("/api/v1/boards", get(boards))
        .route("/api/v1/boards/{slug}/posts", get(board_posts).post(create_post))
        .route("/api/v1/posts/{id}", get(self::post))
        .route("/api/v1/posts/{id}/comments", post_to(create_comment))
        .route("/api/v1/search", get(search));

    // 선택 도메인의 공개 API (D-163) — 기능이 꺼지면 엔드포인트가 **존재하지 않는다**.
    // 스코프만 막는 것과 다르다: 스키마도 핸들러도 없으므로 오탐·오응답의 여지가 없다.
    #[cfg(feature = "wiki")]
    let r = r
        .route("/api/v1/wiki/pages", get(wiki_pages))
        .route("/api/v1/wiki/pages/{title}", get(wiki_page));
    #[cfg(feature = "shop")]
    let r = r
        .route("/api/v1/shop/products", get(products))
        .route("/api/v1/shop/products/{id}", get(product))
        .route("/api/v1/shop/orders", post_to(create_order))
        .route("/api/v1/shop/orders/{id}", get(order_view));
    #[cfg(feature = "reserve")]
    let r = r
        .route("/api/v1/reserve/events", get(reserve_events))
        .route("/api/v1/reserve/events/{id}/seats", get(reserve_seats))
        .route("/api/v1/reserve/events/{id}/days", get(reserve_days));
    #[cfg(feature = "studio")]
    let r = r
        .route("/api/v1/books", get(books_shelf))
        .route("/api/v1/books/{id}", get(book_detail))
        .route("/api/v1/books/{id}/nodes/{node}", get(book_node));
    // DELETE 는 채팅에서만 쓴다 — 기능이 꺼진 빌드에서 미사용 경고가 나지 않도록 함께 가둔다.
    #[cfg(feature = "chat")]
    use axum::routing::delete;
    // 채팅 (D-169) — 모바일 앱의 백엔드. WS 도 같은 Bearer 미들웨어 뒤에 둔다
    // (업그레이드 전에 토큰·스코프가 검증되므로 소켓에 별도 인증 경로가 생기지 않는다).
    #[cfg(feature = "chat")]
    let r = r
        .route("/api/v1/chat/policy", get(chat_policy))
        .route("/api/v1/chat/conversations", get(conversations).post(create_conversation))
        .route("/api/v1/chat/conversations/{id}", get(conversation_detail).patch(rename_conversation))
        .route("/api/v1/chat/conversations/{id}/settings", axum::routing::patch(update_settings))
        .route("/api/v1/chat/search", get(search_messages))
        // 경로 문자열은 `.route(` 와 **같은 줄**에 둔다 — 계약 테스트(api.rs)가 이 소스를
        // 줄 단위로 훑어 라우트 목록을 뽑고, 그 목록을 openapi·HTML 문서와 대조한다 (D-138).
        .route("/api/v1/chat/conversations/{id}/messages", get(messages).post(send_message))
        .route("/api/v1/chat/conversations/{id}/read", post_to(mark_read))
        // 메시지 소프트 삭제 (§11-4 2-2) — 대화가 아니라 **메시지** 기준 경로다.
        .route("/api/v1/chat/messages/{id}", delete(delete_message))
        .route("/api/v1/chat/conversations/{id}/attachments", post_to(upload_attachment))
        .route("/api/v1/chat/conversations/{id}/participants", post_to(invite_participants))
        .route("/api/v1/chat/conversations/{id}/participants/{user_id}", delete(remove_participant))
        .route("/api/v1/chat/unread_count", get(unread_count))
        .route("/api/v1/chat/push_token", post_to(register_push_token))
        .route("/api/v1/chat/ws", get(chat_ws))
        .route("/api/v1/users/search", get(search_users))
        // 친구 (§11-2) — 목록·요청·응답·해제. 요청은 상대에게 알림이 가므로 쓰기 스코프다.
        .route("/api/v1/chat/friends", get(friends).post(friend_request))
        .route("/api/v1/chat/friends/pending_count", get(friends_pending_count))
        .route("/api/v1/chat/friends/{user_id}", delete(friend_remove))
        .route("/api/v1/chat/friends/{user_id}/accept", post_to(friend_accept))
        .route("/api/v1/chat/friends/{user_id}/reject", post_to(friend_reject))
        // 신고·차단 (§11-3) — 신고는 스냅샷을 굳히고, 차단은 친구 관계도 해제한다.
        .route("/api/v1/chat/reports", post_to(create_report))
        .route("/api/v1/chat/blocks", get(blocks).post(create_block))
        .route("/api/v1/chat/blocks/{user_id}", delete(delete_block))
        // 초대 링크·공개 채널 (§11-5) — 사람을 모으는 두 경로.
        .route("/api/v1/chat/conversations/{id}/invites", get(invites).post(create_invite))
        // 폐기는 **대화 안에서만** — 코드만으로 지우면 남의 링크를 코드 추측으로 없앨 수 있다.
        .route("/api/v1/chat/conversations/{id}/invites/{code}", delete(revoke_invite))
        // 미리보기는 이 묶음에서 유일하게 사용자 토큰 없이도 부를 수 있다(앱 토큰이면 충분).
        .route("/api/v1/chat/invites/{code}", get(invite_preview))
        .route("/api/v1/chat/invites/{code}/accept", post_to(accept_invite))
        .route("/api/v1/chat/channels", get(channels))
        .route("/api/v1/chat/conversations/{id}/join", post_to(join_channel));

    // 계정 삭제 (§11-4 2-12) — Bearer 안쪽이다. 본인 토큰 없이 남의 계정을 지울 수는 없다.
    // 채팅 feature 와 무관한 코어 기능이므로 `#[cfg]` 밖에 둔다(D-163).
    let r = r
        .route("/api/v1/auth/withdrawal-options", get(app_withdrawal_options))
        .route("/api/v1/auth/account", axum::routing::delete(app_delete_account))
        // 내 기기 목록·이름 변경·원격 로그아웃 (D-172) — 채팅과 무관한 코어 기능이라
        // #[cfg] 밖에 둔다(D-163과 같은 이유).
        .route("/api/v1/auth/devices", get(list_devices))
        .route("/api/v1/auth/devices/{device_id}", axum::routing::patch(rename_device).delete(revoke_device));

    // OIDC userinfo (D-304) — 경로는 /api/oauth 지만 Bearer 사용자 토큰으로 부르므로 토큰 검증·
    // 레이트리밋·감사로그를 /api/v1 과 같은 미들웨어에 맡긴다(검증 경로를 둘로 만들지 않는다).
    // OIDC Core §5.3.1: GET·POST 둘 다 받아야 한다.
    let r = r.route("/api/oauth/userinfo", get(oauth_userinfo).post(oauth_userinfo));

    r.route_layer(axum::middleware::from_fn_with_state(state, require_api))
        // 추출기 거부까지 JSON 봉투로 (D-165) — route_layer 바깥이라 인증 실패도 포함된다.
        .layer(axum::middleware::from_fn(api_error_envelope))
        // 브라우저(Expo web)에서 직접 부른다 — 인증이 세션 쿠키가 아니라 Bearer 헤더라
        // `credentials`를 안 실으므로 permissive여도 `public_routes`(§D-066)와 같은
        // 위험이 없다(D-211). 가장 바깥 레이어여야 preflight OPTIONS가 require_api 를
        // 거치지 않고 CorsLayer 가 직접 답한다 — 안 그러면 토큰 없는 OPTIONS 가 401 로 막힌다.
        .layer(tower_http::cors::CorsLayer::permissive())
}

/// OAuth2 토큰 발급/철회/검사 + OpenAPI 명세 — client_id/secret로 인증하므로
/// 토큰 미들웨어 밖. CSRF는 경로로 면제됨.
pub fn oauth_endpoints() -> axum::Router<AppState> {
    use axum::routing::{get, post as post_to};
    axum::Router::new()
        // 앱 로그인 (§11-1) — Bearer 미들웨어 **밖**이다. 토큰을 얻으려는 요청이므로
        // 토큰을 요구할 수 없다. 인증은 client_id + 자격증명이 한다.
        .route("/api/v1/auth/login", post_to(app_login))
        .route("/api/v1/auth/restore", post_to(app_restore))
        .route("/api/v1/auth/social/apple", post_to(app_login_apple))
        .route("/api/v1/auth/captcha/{id}", get(app_captcha_image))
        .route("/api/oauth/token", post_to(oauth_token))
        .route("/api/oauth/revoke", post_to(oauth_revoke))
        .route("/api/oauth/introspect", post_to(oauth_introspect))
        .route("/api/openapi.json", get(openapi))
        // 로그인·refresh 는 토큰이 생기기 **전**이라 v1_routes 의 CorsLayer 가 안 닿는다 —
        // 브라우저(Expo web)의 로그인 자체가 이 레이어 없이는 preflight 에서 막힌다(D-211).
        .layer(tower_http::cors::CorsLayer::permissive())
}

/// 헤드리스 공개 API (D-066 P3) — 토큰 없이 읽기, CORS 허용(브라우저 SPA/SSR가 직접 호출).
/// 사이트 메타/네비/디자인 토큰/렌더 모드를 한 번에 주는 부트스트랩 엔드포인트.
pub fn public_routes() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/site", axum::routing::get(site))
        .layer(tower_http::cors::CorsLayer::permissive())
}
