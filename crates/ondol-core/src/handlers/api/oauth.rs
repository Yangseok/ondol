use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::AppState;
use crate::handlers::{page_context, render};
use super::*;

fn urlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// base64url(no pad) — PKCE S256용.
fn b64url(bytes: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(A[((n >> 18) & 63) as usize] as char);
        out.push(A[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(A[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(A[(n & 63) as usize] as char);
        }
    }
    out
}

pub(super) fn pkce_s256(verifier: &str) -> String {
    let mut h = Sha256::new();
    h.update(verifier.as_bytes());
    b64url(&h.finalize())
}

/// redirect_uri 로 돌려보내는 표준 오류 응답 (RFC 6749 §4.1.2.1, OIDC Core 1.0 §3.1.2.6).
fn authz_error_url(redirect_uri: &str, error: &str, state: &str) -> String {
    let sep = if redirect_uri.contains('?') { '&' } else { '?' };
    format!("{redirect_uri}{sep}error={error}&state={}", urlencode(state))
}

fn access_denied_url(redirect_uri: &str, state: &str) -> String {
    authz_error_url(redirect_uri, "access_denied", state)
}

/// 앱의 로그인 허용 그룹 판정 (D-304) — 값을 읽어 도메인 규칙에 넘긴다.
/// 조회 실패는 전파한다 — 빈 목록으로 뭉개면 DB 장애가 "제한 없음"으로 바뀐다 (D-101).
pub(super) async fn login_allowed(state: &AppState, client_db: i64, user_id: i64) -> std::result::Result<bool, sqlx::Error> {
    let allowed: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM api_client_login_groups WHERE client_id = $1")
        .bind(client_db)
        .fetch_all(&state.pool)
        .await?;
    if allowed.is_empty() {
        return Ok(true);
    }
    let member: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM user_groups WHERE user_id = $1")
        .bind(user_id)
        .fetch_all(&state.pool)
        .await?;
    Ok(crate::domain::oauth::login_group_allowed(&allowed, &member))
}

#[derive(Deserialize)]
pub struct TokenForm {
    pub grant_type: String,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    #[serde(default)]
    pub scope: String,
    pub code: Option<String>,
    pub redirect_uri: Option<String>,
    pub code_verifier: Option<String>,
    pub refresh_token: Option<String>,
}

/// POST /api/oauth/token — grant_type 분기 (D-057).
/// 오류 규약: 무효 자격/코드는 RFC 6749의 invalid_client/invalid_grant로, **DB 장애는 500으로**
/// 구분해 응답한다 — 장애를 인증 실패로 위장하면 클라이언트가 재인증 루프에 빠진다 (D-100 후속).
pub async fn oauth_token(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Form(mut form): Form<TokenForm>,
) -> ApiResult {
    // client_secret_basic (RFC 6749 §2.3.1, D-304) — Basic 헤더의 자격을 본문 칸으로 옮긴다.
    // 그 뒤는 본문 방식(client_secret_post)과 같은 검증 경로라 인증 규칙이 둘로 갈라지지 않는다.
    // 한 요청에 두 방식을 함께 쓰면 거부한다(§2.3 MUST NOT) — 어느 쪽을 믿을지 모호해진다.
    let basic = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(crate::domain::oauth::parse_basic_client_auth);
    if let Some((id, secret)) = basic {
        if form.client_secret.is_some() || form.client_id.as_deref().is_some_and(|c| c != id) {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Use one client authentication method: Authorization header or request body.",
            ));
        }
        form.client_id = Some(id);
        form.client_secret = Some(secret);
    }
    match form.grant_type.as_str() {
        "client_credentials" => token_client_credentials(&state, &form).await,
        "authorization_code" => token_auth_code(&state, &form).await,
        "refresh_token" => token_refresh(&state, &form).await,
        _ => Err(err_json(StatusCode::BAD_REQUEST, "unsupported_grant_type", "Unsupported grant_type.")),
    }
}

/// 앱 토큰(client_credentials): 읽기 스코프만. 쓰기·주문은 인증 모드에 따라 app일 때만 추후 허용(Phase 2b).
async fn token_client_credentials(state: &AppState, form: &TokenForm) -> ApiResult {
    let (Some(cid), Some(secret)) = (form.client_id.as_deref(), form.client_secret.as_deref()) else {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "client_id and client_secret are required."));
    };
    let row: Option<(i64, String, Option<String>, String, String, bool)> = sqlx::query_as(
        "SELECT id, secret_hash, secret_hash_prev, scopes, write_mode, is_active FROM api_clients WHERE client_id = $1",
    )
    .bind(cid)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some((cdb, secret_hash, secret_prev, granted, write_mode, active)) = row else {
        return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "Client authentication failed."));
    };
    if !active {
        return Err(err_json(StatusCode::FORBIDDEN, "client_disabled", "This app is suspended."));
    }
    if !secret_ok(secret, &secret_hash, secret_prev.as_deref()).await {
        return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "Client authentication failed."));
    }
    // app 모드면 쓰기·주문 스코프도 앱 토큰으로 가능, 아니면 읽기 스코프만.
    let granted: Vec<&str> = granted.split_whitespace().collect();
    let requested: Vec<&str> = if form.scope.trim().is_empty() {
        granted.clone()
    } else {
        form.scope.split_whitespace().collect()
    };
    let scopes: Vec<&str> = requested
        .into_iter()
        .filter(|s| granted.contains(s) && (s.ends_with(":read") || write_mode == "app"))
        .collect();
    let scope_str = scopes.join(" ");

    let token = rand_token("rbt");
    let expires = Utc::now() + chrono::Duration::hours(1);
    sqlx::query("INSERT INTO api_tokens(token_hash, client_id, user_id, scopes, expires_at) VALUES($1,$2,NULL,$3,$4)")
        .bind(sha256_hex(&token))
        .bind(cdb)
        .bind(&scope_str)
        .bind(expires)
        .execute(&state.pool)
        .await
        .map_err(db_500)?;
    Ok(Json(json!({ "access_token": token, "token_type": "Bearer", "expires_in": 3600, "scope": scope_str })).into_response())
}

async fn secret_ok(secret: &str, hash: &str, prev: Option<&str>) -> bool {
    if crate::pwhash::verify(secret, hash).await {
        return true;
    }
    match prev {
        Some(h) => crate::pwhash::verify(secret, h).await,
        None => false,
    }
}

/// 사용자 위임(authorization_code): 동의 화면에서 발급된 코드 → 사용자 토큰 + refresh.
async fn token_auth_code(state: &AppState, form: &TokenForm) -> ApiResult {
    let (Some(code), Some(cid), Some(redirect)) =
        (form.code.as_deref(), form.client_id.as_deref(), form.redirect_uri.as_deref())
    else {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "code, client_id, and redirect_uri are required."));
    };
    let acode: Option<(i64, i64, i64, String, String, String)> = sqlx::query_as(
        "SELECT id, client_id, user_id, scopes, redirect_uri, code_challenge
         FROM api_auth_codes WHERE code_hash = $1 AND NOT used AND expires_at > now()",
    )
    .bind(sha256_hex(code))
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some((acid, client_db, user_id, scopes, stored_redirect, challenge)) = acode else {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "Invalid or expired code."));
    };
    let client: Option<(String, String, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT client_id, client_type, secret_hash, secret_hash_prev, is_active FROM api_clients WHERE id = $1",
    )
    .bind(client_db)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some((cid_text, ctype, secret_hash, secret_prev, active)) = client else {
        return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "Client not found."));
    };
    if !active {
        return Err(err_json(StatusCode::FORBIDDEN, "client_disabled", "This app is suspended."));
    }
    if cid_text != cid || stored_redirect != redirect {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "Client/redirect_uri mismatch."));
    }
    // PKCE: 공개 클라이언트이거나 challenge 가 있으면 검증한다.
    if ctype == "public" || !challenge.is_empty() {
        let Some(verifier) = form.code_verifier.as_deref() else {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "code_verifier is required (PKCE)."));
        };
        if pkce_s256(verifier) != challenge {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "PKCE verification failed."));
        }
    }
    // 기밀 클라이언트는 PKCE 를 썼어도 **시크릿을 함께** 확인한다 (D-304, RFC 6749 §4.1.3).
    // 예전에는 "PKCE 면 시크릿 생략"이라, redirect_uri 만 손에 넣으면 code_challenge 를 붙여
    // 시크릿 없이 기밀 앱(직원 전용 위키 등)의 토큰을 받을 수 있었다.
    if ctype != "public" {
        let Some(secret) = form.client_secret.as_deref() else {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "client_secret is required."));
        };
        if !secret_ok(secret, &secret_hash, secret_prev.as_deref()).await {
            return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "Client authentication failed."));
        }
    }
    // 로그인 허용 그룹 (D-304) — 동의 뒤 코드 교환 전에 그룹에서 빠졌을 수 있다.
    if !login_allowed(state, client_db, user_id).await.map_err(db_500)? {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "This user is not allowed to sign in to this app."));
    }
    // 코드 소진(used=true)은 토큰 발급의 전제 — 실패를 무시하면 같은 코드로 재발급(재사용)이
    // 가능해지므로, 마킹에 실패하면 발급도 중단한다 (D-100 후속, 보안).
    sqlx::query("UPDATE api_auth_codes SET used = true WHERE id = $1")
        .bind(acid)
        .execute(&state.pool)
        .await
        .map_err(db_500)?;

    let access = rand_token("rbt");
    let refresh = rand_token("rbr");
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO api_tokens(token_hash, refresh_hash, client_id, user_id, scopes, expires_at, refresh_expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(sha256_hex(&access))
    .bind(sha256_hex(&refresh))
    .bind(client_db)
    .bind(user_id)
    .bind(&scopes)
    .bind(now + chrono::Duration::hours(1))
    .bind(now + chrono::Duration::days(30))
    .execute(&state.pool)
    .await
    .map_err(db_500)?;
    Ok(Json(json!({
        "access_token": access, "token_type": "Bearer", "expires_in": 3600,
        "refresh_token": refresh, "scope": scopes,
    }))
    .into_response())
}

/// refresh_token → 새 access 토큰(refresh 유지).
/// refresh 조회 결과: (client_db_id, user_id, scopes, client_id, secret_hash, secret_hash_prev, device_id)
type RefreshRow = (i64, Option<i64>, String, String, String, Option<String>, Option<String>);

async fn token_refresh(state: &AppState, form: &TokenForm) -> ApiResult {
    let (Some(rt), Some(cid)) = (form.refresh_token.as_deref(), form.client_id.as_deref()) else {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "refresh_token and client_id are required."));
    };
    let row: Option<RefreshRow> = sqlx::query_as(
        "SELECT t.client_id, t.user_id, t.scopes, c.client_id, c.secret_hash, c.secret_hash_prev, t.device_id
         FROM api_tokens t JOIN api_clients c ON c.id = t.client_id
         WHERE t.refresh_hash = $1 AND NOT t.revoked AND t.refresh_expires_at > now()",
    )
    .bind(sha256_hex(rt))
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some((client_db, user_id, scopes, cid_text, secret_hash, secret_prev, device_id)) = row else {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "Invalid refresh_token."));
    };
    if cid_text != cid {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "Client mismatch."));
    }
    // 기밀 클라이언트는 **시크릿을 확인**한다 (D-147, RFC 6749 §6).
    // 예전에는 client_id 일치만 봐서, refresh 토큰만 새면 누구든 access 토큰을 계속 찍어낼 수 있었다.
    // 공개 클라이언트(PKCE, secret_hash 없음)는 시크릿을 보관하지 못하므로 면제한다.
    if !secret_hash.is_empty() {
        let Some(secret) = form.client_secret.as_deref() else {
            return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "client_secret is required."));
        };
        if !secret_ok(secret, &secret_hash, secret_prev.as_deref()).await {
            return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "Client authentication failed."));
        }
    }

    // 로그인 허용 그룹 (D-304) — 그룹에서 빠진 회원은 refresh 로도 토큰을 더 받지 못한다.
    // 이게 없으면 직원 그룹에서 뺀 뒤에도 refresh 토큰 만료(30일)까지 외부 앱 세션이 이어진다.
    // 옛 refresh 토큰은 살려 둔다 — 다시 그룹에 넣으면 이어서 쓸 수 있고, 지금은 어차피 쓸 수 없다.
    if let Some(uid) = user_id {
        if !login_allowed(state, client_db, uid).await.map_err(db_500)? {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "This user is not allowed to sign in to this app."));
        }
    }

    // **refresh 토큰 회전** (D-147) — 쓴 토큰은 즉시 무효화하고 새 것을 발급한다.
    // 회전이 없으면 한 번 새어나간 refresh 토큰이 만료까지 계속 유효하다.
    // 한 트랜잭션으로 묶어, 옛 토큰만 죽고 새 토큰이 없는 상태를 만들지 않는다.
    let access = rand_token("rbt");
    let refresh = rand_token("rbr");
    let mut tx = state.pool.begin().await.map_err(db_500)?;
    let revoked = sqlx::query(
        "UPDATE api_tokens SET revoked = true WHERE refresh_hash = $1 AND NOT revoked",
    )
    .bind(sha256_hex(rt))
    .execute(&mut *tx)
    .await
    .map_err(db_500)?
    .rows_affected();
    if revoked == 0 {
        // 동시 사용(재생 공격 또는 경합) — 한쪽만 성공시킨다
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "Invalid refresh_token."));
    }
    // device_id 는 **옛 토큰에서 그대로 이어받는다** (D-172) — 새로 등록하지 않는다(refresh
    // 요청엔 기기 필드가 없다). 이걸 안 하면 회전된 토큰이 device_id 없는 채로 발급되어,
    // 그 기기를 원격 로그아웃해도 다음 refresh 로 다시 살아나는 구멍이 생긴다.
    sqlx::query(
        "INSERT INTO api_tokens(token_hash, client_id, user_id, scopes, expires_at, refresh_hash, refresh_expires_at, device_id)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(sha256_hex(&access))
    .bind(client_db)
    .bind(user_id)
    .bind(&scopes)
    .bind(Utc::now() + chrono::Duration::hours(1))
    .bind(sha256_hex(&refresh))
    .bind(Utc::now() + chrono::Duration::days(30))
    .bind(&device_id)
    .execute(&mut *tx)
    .await
    .map_err(db_500)?;
    tx.commit().await.map_err(db_500)?;

    // 기기의 last_seen_at 을 스로틀 적용해 갱신 — 실패해도 발급 자체는 이미 끝났다(부가 기능).
    if let (Some(uid), Some(did)) = (user_id, device_id.as_deref()) {
        if let Err(e) = crate::handlers::api::devices::touch_device_on_refresh(state, uid, did).await {
            tracing::warn!("[oauth] 기기 last_seen_at 갱신 실패: {e}");
        }
    }

    Ok(Json(json!({
        "access_token": access, "token_type": "Bearer", "expires_in": 3600,
        "refresh_token": refresh, "scope": scopes
    }))
    .into_response())
}

#[derive(Deserialize)]
pub struct TokenOnlyForm {
    pub token: String,
    /// RFC 7009/7662 는 **클라이언트 인증을 요구**한다 (D-147).
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
}

/// revoke·introspect 의 클라이언트 인증 (D-147).
///
/// 예전에는 두 엔드포인트가 **토큰만** 받았다. 그래서 누구든 토큰 문자열만 알면
/// 남의 토큰을 철회하거나(서비스 거부) 유효성·스코프·소유자를 캐낼 수 있었다(정보 노출).
/// 인증에 성공하면 **그 클라이언트의 토큰만** 대상으로 삼도록 client_db_id 를 돌려준다 —
/// 인증만 하고 대상을 좁히지 않으면 A 앱이 B 앱 토큰을 철회할 수 있다.
async fn authenticate_client(
    state: &AppState,
    form: &TokenOnlyForm,
) -> std::result::Result<i64, Response> {
    let (Some(cid), Some(secret)) = (form.client_id.as_deref(), form.client_secret.as_deref())
    else {
        return Err(err_json(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "client_id and client_secret are required.",
        ));
    };
    let row: Option<(i64, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT id, secret_hash, secret_hash_prev, is_active FROM api_clients WHERE client_id = $1",
    )
    .bind(cid)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some((cdb, hash, prev, active)) = row else {
        return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "Client authentication failed."));
    };
    if !active || !secret_ok(secret, &hash, prev.as_deref()).await {
        return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "Client authentication failed."));
    }
    Ok(cdb)
}

/// POST /api/oauth/revoke (RFC 7009) — **모르는 토큰이어도** 200 (토큰 존재 여부 노출 방지).
/// 단 DB 오류까지 200으로 위장하면 클라이언트가 "철회 완료"로 오판하므로 500으로 구분한다.
pub async fn oauth_revoke(State(state): State<AppState>, Form(form): Form<TokenOnlyForm>) -> ApiResult {
    let cdb = authenticate_client(&state, &form).await?;
    // **자기 클라이언트의 토큰만** 철회한다 (D-147) — 남의 토큰 철회는 서비스 거부다.
    sqlx::query(
        "UPDATE api_tokens SET revoked = true
         WHERE client_id = $2 AND (token_hash = $1 OR refresh_hash = $1)",
    )
    .bind(sha256_hex(&form.token))
    .bind(cdb)
    .execute(&state.pool)
    .await
    .map_err(db_500)?;
    Ok(StatusCode::OK.into_response())
}

/// POST /api/oauth/introspect (RFC 7662) — 모르는/만료 토큰은 active:false (정상 응답).
/// DB 오류를 active:false로 위장하면 리소스 서버가 유효 토큰을 철회된 것으로 오판하므로 500.
pub async fn oauth_introspect(State(state): State<AppState>, Form(form): Form<TokenOnlyForm>) -> ApiResult {
    let cdb = authenticate_client(&state, &form).await?;
    // 자기 클라이언트의 토큰만 조회 — 남의 토큰 유효성·스코프·소유자를 캐낼 수 없게 한다 (D-147).
    let row: Option<(String, Option<i64>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT scopes, user_id, expires_at FROM api_tokens
         WHERE token_hash = $1 AND client_id = $2 AND NOT revoked AND expires_at > now()",
    )
    .bind(sha256_hex(&form.token))
    .bind(cdb)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    match row {
        Some((scopes, uid, exp)) => {
            Ok(Json(json!({ "active": true, "scope": scopes, "user_id": uid, "exp": exp.timestamp() })).into_response())
        }
        None => Ok(Json(json!({ "active": false })).into_response()),
    }
}

// ───────────────────── userinfo (OIDC Core 1.0 §5.3, D-304) ─────────────────────

/// GET·POST /api/oauth/userinfo — Bearer 사용자 토큰의 주인 정보.
///
/// 토큰 검증(만료·철회·앱 정지·기기 폐기·레이트리밋·감사로그)은 `/api/v1` 과 같은
/// `require_api` 미들웨어가 한다 — 여기는 그 뒤의 신원 판정만 한다.
/// 회원 상태·로그인 허용 그룹을 **호출 시점에** 다시 본다: 토큰을 받은 뒤 정지되거나
/// 그룹에서 빠진 회원의 신원을 외부 앱에 내주지 않는다.
pub async fn oauth_userinfo(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<ApiAuth>,
) -> ApiResult {
    use crate::domain::member::MemberAuthState;
    use crate::domain::oauth::{userinfo_access, userinfo_claims, UserinfoSubject};

    let Some(uid) = auth.user_id else {
        // client_credentials 토큰에는 "나"가 없다.
        return Err(err_json(StatusCode::FORBIDDEN, "user_token_required", "This endpoint requires a user-delegated token."));
    };
    let scopes: Vec<&str> = auth.scopes.iter().map(String::as_str).collect();
    if !scopes.contains(&"openid") {
        return Err(err_json(StatusCode::FORBIDDEN, "insufficient_scope", "The access token was not issued with the openid scope."));
    }
    #[allow(clippy::type_complexity)]
    let row: Option<(String, String, String, bool, bool, bool, bool)> = sqlx::query_as(
        "SELECT username, nickname, email, email_verified, is_blocked, is_dormant, deleted_at IS NOT NULL
         FROM users WHERE id = $1",
    )
    .bind(uid)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some((username, nickname, email, email_verified, is_blocked, is_dormant, is_withdrawing)) = row else {
        return Err(userinfo_401("The token owner no longer exists."));
    };
    let st = MemberAuthState { is_blocked, email_verified, is_dormant, is_withdrawing };
    if userinfo_access(&st).is_err() {
        return Err(userinfo_401("The account is not available for sign-in."));
    }
    if !login_allowed(&state, auth.client_db_id, uid).await.map_err(db_500)? {
        return Err(userinfo_401("This user is not allowed to sign in to this app."));
    }
    let subject = UserinfoSubject { user_id: uid, username: &username, nickname: &nickname, email: &email, email_verified };
    // openid 는 위에서 확인했다 — None 이면 규칙이 바뀐 것이다.
    let Some(claims) = userinfo_claims(&scopes, &subject) else {
        return Err(err_json(StatusCode::FORBIDDEN, "insufficient_scope", "The access token was not issued with the openid scope."));
    };
    // 개인정보 응답 — 중간 캐시에 남지 않게 (RFC 6749 §5.1 과 같은 취지).
    let mut res = Json(claims).into_response();
    insert_header(&mut res, "Cache-Control", "no-store");
    Ok(res)
}

/// userinfo 의 401 — RFC 6750 §3 대로 `WWW-Authenticate` 를 붙인다.
fn userinfo_401(msg: &str) -> Response {
    let mut res = err_json(StatusCode::UNAUTHORIZED, "invalid_token", msg);
    insert_header(&mut res, "WWW-Authenticate", "Bearer error=\"invalid_token\"");
    res
}

// ───────────────────── 동의 화면 (사용자 위임, 웹) ─────────────────────

#[derive(Deserialize)]
pub struct AuthorizeQuery {
    #[serde(default)]
    pub response_type: String,
    pub client_id: String,
    pub redirect_uri: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub code_challenge: String,
    #[serde(default)]
    pub code_challenge_method: String,
    /// OIDC `prompt` (Core 1.0 §3.1.2.1) — `consent` 면 동의 생략 앱이어도 화면을 보이고,
    /// `none` 이면 화면 없이 결과(코드 또는 표준 오류)만 돌려준다 (D-305).
    #[serde(default)]
    pub prompt: String,
}

/// 검증을 통과한 인가 요청의 클라이언트.
struct AuthzClient {
    id: i64,
    name: String,
    /// 앱 허용 스코프
    scopes: String,
    /// 관리자가 켠 "동의 생략" (D-305)
    skip_consent: bool,
    /// 기밀 클라이언트(시크릿 보유)
    confidential: bool,
}

/// 클라이언트 + redirect_uri 검증.
async fn load_authz_client(
    state: &AppState,
    client_id: &str,
    redirect_uri: &str,
) -> std::result::Result<AuthzClient, Response> {
    #[allow(clippy::type_complexity)]
    let row: Option<(i64, String, String, String, bool, bool, bool)> = sqlx::query_as(
        "SELECT id, name, scopes, redirect_uris, is_active, skip_consent,
                client_type = 'confidential' AND secret_hash <> ''
         FROM api_clients WHERE client_id = $1",
    )
    .bind(client_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|e| {
        // 웹(동의 화면) 경로 — DB 장애를 "Unknown client"로 위장하지 않는다 (D-100 후속)
        tracing::error!("[oauth] DB 오류: {e}");
        (StatusCode::INTERNAL_SERVER_ERROR, "Server error.").into_response()
    })?;
    let Some((id, name, scopes, redirects, active, skip_consent, confidential)) = row else {
        return Err((StatusCode::BAD_REQUEST, "Unknown client.").into_response());
    };
    if !active {
        return Err((StatusCode::FORBIDDEN, "This app is suspended.").into_response());
    }
    if !redirects.split_whitespace().any(|r| r == redirect_uri) {
        return Err((StatusCode::BAD_REQUEST, "redirect_uri not allowed.").into_response());
    }
    Ok(AuthzClient { id, name, scopes, skip_consent, confidential })
}

/// 인가 코드를 발급하고 redirect_uri?code=..&state=.. 로 보낸다 — 동의(POST)와 동의 생략(GET, D-305)이 같이 쓴다.
async fn issue_code(
    state: &AppState,
    client_db: i64,
    user_id: i64,
    scopes: &[String],
    redirect_uri: &str,
    code_challenge: &str,
    st: &str,
) -> Result<Response> {
    let code = rand_token("rbcode");
    sqlx::query(
        "INSERT INTO api_auth_codes(code_hash, client_id, user_id, scopes, redirect_uri, code_challenge, expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(sha256_hex(&code))
    .bind(client_db)
    .bind(user_id)
    .bind(scopes.join(" "))
    .bind(redirect_uri)
    .bind(code_challenge)
    .bind(Utc::now() + chrono::Duration::minutes(10))
    .execute(&state.pool)
    .await?;
    let sep = if redirect_uri.contains('?') { '&' } else { '?' };
    let url = format!("{redirect_uri}{sep}code={code}&state={}", urlencode(st));
    Ok(Redirect::to(&url).into_response())
}

/// GET /oauth/authorize — 로그인 + 동의 화면. 관리자가 "동의 생략"을 켠 앱은 화면 없이 바로 code (D-305).
pub async fn authorize_get(
    State(state): State<AppState>,
    session: Session,
    Query(q): Query<AuthorizeQuery>,
    axum::extract::RawQuery(raw): axum::extract::RawQuery,
) -> Result<Response> {
    use crate::domain::oauth::{authorize_step, AuthorizeFacts, AuthorizeStep};

    let user = current_user(&state.db, &session).await?;
    let Some(u) = user.as_ref() else {
        // prompt=none 은 로그인 화면도 띄우지 않는다 — 클라이언트를 확인한 뒤 login_required (OIDC Core §3.1.2.6)
        if q.prompt.split_whitespace().any(|p| p == "none") {
            return Ok(match load_authz_client(&state, &q.client_id, &q.redirect_uri).await {
                Ok(_) => Redirect::to(&authz_error_url(&q.redirect_uri, "login_required", &q.state)).into_response(),
                Err(r) => r,
            });
        }
        // 로그인 후 이 동의 화면으로 복귀
        let _ = session
            .insert("oauth_return", format!("/oauth/authorize?{}", raw.unwrap_or_default()))
            .await;
        return Ok(Redirect::to("/login").into_response());
    };
    let client = match load_authz_client(&state, &q.client_id, &q.redirect_uri).await {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let uid = u.id;
    let group_allowed = login_allowed(&state, client.id, uid).await?;
    // 회원 상태는 동의 생략 판정에만 쓴다 — 기존 동의 화면 동작은 바꾸지 않는다(userinfo 가 다시 거른다).
    let member_ok = if client.skip_consent {
        let row: Option<(bool, bool, bool, bool)> = sqlx::query_as(
            "SELECT is_blocked, email_verified, is_dormant, deleted_at IS NOT NULL FROM users WHERE id = $1",
        )
        .bind(uid)
        .fetch_optional(&state.pool)
        .await?;
        row.is_some_and(|(is_blocked, email_verified, is_dormant, is_withdrawing)| {
            let st = crate::domain::member::MemberAuthState { is_blocked, email_verified, is_dormant, is_withdrawing };
            crate::domain::oauth::userinfo_access(&st).is_ok()
        })
    } else {
        false
    };
    let scopes = crate::domain::oauth::delegated_scopes(&q.scope, &client.scopes);
    let step = authorize_step(&AuthorizeFacts {
        group_allowed,
        member_ok,
        skip_consent: client.skip_consent,
        confidential: client.confidential,
        response_type: &q.response_type,
        prompt: &q.prompt,
        scopes: &scopes,
    });
    match step {
        AuthorizeStep::Deny => {
            // 로그인 허용 그룹 밖 (D-304) — 동의 화면 대신 안내를 보이고, 앱으로 돌아가는 길은
            // 표준 거부 응답(error=access_denied, RFC 6749 §4.1.2.1)으로 연다.
            let mut ctx = page_context(&state, &session, &user).await?;
            ctx.insert("app_name", &client.name);
            ctx.insert("back_url", &access_denied_url(&q.redirect_uri, &q.state));
            let mut res = render(&state, "oauth/denied.html", &ctx)?.into_response();
            *res.status_mut() = StatusCode::FORBIDDEN;
            Ok(res)
        }
        AuthorizeStep::ErrorRedirect(err) => Ok(Redirect::to(&authz_error_url(&q.redirect_uri, err, &q.state)).into_response()),
        AuthorizeStep::IssueCode => {
            issue_code(&state, client.id, uid, &scopes, &q.redirect_uri, &q.code_challenge, &q.state).await
        }
        AuthorizeStep::Consent => {
            let mut ctx = page_context(&state, &session, &user).await?;
            ctx.insert("app_name", &client.name);
            ctx.insert("scopes", &scopes);
            ctx.insert("client_id", &q.client_id);
            ctx.insert("redirect_uri", &q.redirect_uri);
            ctx.insert("scope", &scopes.join(" "));
            ctx.insert("state", &q.state);
            ctx.insert("code_challenge", &q.code_challenge);
            Ok(render(&state, "oauth/consent.html", &ctx)?.into_response())
        }
    }
}

#[derive(Deserialize)]
pub struct ConsentForm {
    pub decision: String,
    pub client_id: String,
    pub redirect_uri: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub code_challenge: String,
}

/// POST /oauth/authorize — 허용/거부 결정 → redirect_uri로 code/error 반환.
pub async fn authorize_post(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<ConsentForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user else {
        return Ok(Redirect::to("/login").into_response());
    };
    let client = match load_authz_client(&state, &form.client_id, &form.redirect_uri).await {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    // 거부했거나 로그인 허용 그룹 밖이면(D-304 — 화면을 건너뛴 직접 POST 도 여기서 막힌다) 코드 없이 돌려보낸다.
    if form.decision != "approve" || !login_allowed(&state, client.id, u.id).await? {
        return Ok(Redirect::to(&access_denied_url(&form.redirect_uri, &form.state)).into_response());
    }
    let scopes = crate::domain::oauth::delegated_scopes(&form.scope, &client.scopes);
    issue_code(&state, client.id, u.id, &scopes, &form.redirect_uri, &form.code_challenge, &form.state).await
}

// ───────────────────── 읽기 엔드포인트 (Phase 1) ─────────────────────

