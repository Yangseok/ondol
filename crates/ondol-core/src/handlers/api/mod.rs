//! 외부 연동 API (D-057) — OAuth2 기반 JSON API. 세션 웹 인증과 분리된 토큰 인증.
//! Phase 1: client_credentials 토큰 발급 + 읽기 엔드포인트 + 인증/스코프/레이트리밋/감사 미들웨어.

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

pub(super) fn err_json(status: StatusCode, code: &str, msg: &str) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": msg } }))).into_response()
}

/// 미들웨어가 요청 확장에 넣는 인증 주체.
#[derive(Clone)]
pub struct ApiAuth {
    pub client_db_id: i64,
    pub user_id: Option<i64>,
    pub scopes: Vec<String>,
}

impl ApiAuth {
    pub fn has(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }
}

pub(super) fn require_scope(auth: &ApiAuth, scope: &str) -> std::result::Result<(), Response> {
    if auth.has(scope) {
        Ok(())
    } else {
        Err(err_json(
            StatusCode::FORBIDDEN,
            "forbidden_scope",
            &format!("{scope} 권한이 없습니다."),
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
            err_json(StatusCode::UNAUTHORIZED, "invalid_token", "액세스 토큰이 필요합니다 (Authorization: Bearer).")).await;
    };

    let row: Option<(i64, Option<i64>, String, i32, bool)> = sqlx::query_as(
        r#"SELECT c.id, t.user_id, t.scopes, c.rate_limit_per_min, c.is_active
           FROM api_tokens t JOIN api_clients c ON c.id = t.client_id
           WHERE t.token_hash = $1 AND NOT t.revoked AND t.expires_at > now()"#,
    )
    .bind(sha256_hex(&token))
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();

    let Some((cdb, uid, scopes, rate, active)) = row else {
        return finish(&state, None, None, &method, &path, &ip, &request_id,
            err_json(StatusCode::UNAUTHORIZED, "invalid_token", "유효하지 않거나 만료된 토큰입니다.")).await;
    };
    if !active {
        return finish(&state, Some(cdb), uid, &method, &path, &ip, &request_id,
            err_json(StatusCode::FORBIDDEN, "client_disabled", "정지된 앱입니다.")).await;
    }

    // 레이트리밋(키별) — WAF 카운터를 "api:{id}" 네임스페이스로 재사용 (D-040)
    let count = state.waf_rate.hit(&format!("api:{cdb}")) as i32;
    let remaining = (rate - count).max(0);
    if rate > 0 && count > rate {
        let mut resp = err_json(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "요청 한도를 초과했습니다.");
        resp.headers_mut().insert("Retry-After", HeaderValue::from_static("60"));
        return finish(&state, Some(cdb), uid, &method, &path, &ip, &request_id, resp).await;
    }

    request.extensions_mut().insert(ApiAuth {
        client_db_id: cdb,
        user_id: uid,
        scopes: scopes.split_whitespace().map(String::from).collect(),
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

pub(super) async fn idem_lookup(state: &AppState, client_db: i64, endpoint: &str, key: &str) -> Option<(i32, String)> {
    sqlx::query_as(
        "SELECT status, response_json FROM api_idempotency_keys WHERE client_id=$1 AND endpoint=$2 AND idem_key=$3",
    )
    .bind(client_db)
    .bind(endpoint)
    .bind(key)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten()
}

pub(super) async fn idem_store(state: &AppState, client_db: i64, endpoint: &str, key: &str, status: i32, body: &str) {
    let _ = sqlx::query(
        "INSERT INTO api_idempotency_keys(idem_key, client_id, endpoint, status, response_json)
         VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
    )
    .bind(key)
    .bind(client_db)
    .bind(endpoint)
    .bind(status)
    .bind(body)
    .execute(&state.pool)
    .await;
}

pub(super) fn json_response(status: StatusCode, body: String) -> Response {
    axum::response::Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}


mod public;
mod oauth;
mod developer;
mod webhooks;
pub use public::*;
pub use oauth::*;
pub use developer::*;
pub use webhooks::*;

