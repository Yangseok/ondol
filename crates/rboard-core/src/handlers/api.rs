//! 외부 연동 API (D-057) — OAuth2 기반 JSON API. 세션 웹 인증과 분리된 토큰 인증.
//! Phase 1: client_credentials 토큰 발급 + 읽기 엔드포인트 + 인증/스코프/레이트리밋/감사 미들웨어.

use axum::extract::{ConnectInfo, Extension, Path, Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Json};
use chrono::{DateTime, Utc};
use sea_orm::{EntityTrait, QueryOrder};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use tower_sessions::Session;

use crate::auth::{current_user, has_cap, CurrentUser};
use crate::domain::access::Capability;
use crate::error::Result;
use crate::AppState;

use super::{page_context, render};

// ───────────────────── crypto / helpers ─────────────────────

/// 토큰·시크릿의 sha256 16진 문자열(접근 토큰은 매 요청 조회하므로 빠른 해시 사용).
pub fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

// ───────────────────── 헤드리스 부트스트랩 (D-066 P3) ─────────────────────

/// 활성 테마 `theme.toml`의 `[tokens]` 섹션을 파싱한다(디자인 토큰 → 헤드리스 프론트에 전달).
fn theme_tokens(state: &AppState, theme: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    let path = std::path::Path::new(&state.config.themes_dir)
        .join(theme)
        .join("theme.toml");
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    let mut in_tokens = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_tokens = line == "[tokens]";
            continue;
        }
        if in_tokens {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim().trim_matches('"');
                let v = v.trim().trim_matches('"');
                if !k.is_empty() {
                    out.insert(k.to_string(), serde_json::Value::String(v.to_string()));
                }
            }
        }
    }
    out
}

/// GET /api/site (공개, 토큰 불필요) — 헤드리스 프론트(Next/Vue)가 사이트 크롬을 그리는 데 필요한
/// 사이트 메타 + 네비게이션(메뉴 트리) + 디자인 토큰 + 렌더 모드를 한 번에 제공한다 (D-066 P3).
pub async fn site(State(state): State<AppState>) -> Result<Response> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM site_settings")
        .fetch_all(&state.pool)
        .await?;
    let map: std::collections::HashMap<String, String> = rows.into_iter().collect();
    let get = |k: &str, d: &str| map.get(k).cloned().unwrap_or_else(|| d.to_string());

    let menu_list = crate::entities::menus::Entity::find()
        .order_by_asc(crate::entities::menus::Column::SortOrder)
        .order_by_asc(crate::entities::menus::Column::Id)
        .all(&state.db)
        .await?;
    let menus = super::build_menu_tree(&menu_list);
    // 활성 테마 패키지가 없으면 default로 정규화(유령 테마/빈 토큰 방지).
    let theme = {
        let t = get("theme", "default");
        if t != "default"
            && !std::path::Path::new(&state.config.themes_dir).join(&t).is_dir()
        {
            "default".to_string()
        } else {
            t
        }
    };
    let tokens = theme_tokens(&state, &theme);

    Ok(Json(json!({
        "site": {
            "name": get("site_name", "rBoard"),
            "description": get("site_description", ""),
            "footer": get("footer_text", ""),
            "url": state.config.site_url,
        },
        "render_mode": get("render_mode", "classic"),
        "theme": theme,
        "tokens": tokens,
        "menus": menus,
    }))
    .into_response())
}

/// 고엔트로피 랜덤 토큰(uuid 2개 = 약 244비트).
fn rand_token(prefix: &str) -> String {
    format!(
        "{prefix}_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn err_json(status: StatusCode, code: &str, msg: &str) -> Response {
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

fn require_scope(auth: &ApiAuth, scope: &str) -> std::result::Result<(), Response> {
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

fn insert_header(resp: &mut Response, name: &'static str, value: &str) {
    if let Ok(v) = HeaderValue::from_str(value) {
        resp.headers_mut().insert(name, v);
    }
}

#[allow(clippy::too_many_arguments)]
async fn finish(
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

fn pkce_s256(verifier: &str) -> String {
    let mut h = Sha256::new();
    h.update(verifier.as_bytes());
    b64url(&h.finalize())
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
pub async fn oauth_token(State(state): State<AppState>, Form(form): Form<TokenForm>) -> Response {
    match form.grant_type.as_str() {
        "client_credentials" => token_client_credentials(&state, &form).await,
        "authorization_code" => token_auth_code(&state, &form).await,
        "refresh_token" => token_refresh(&state, &form).await,
        _ => err_json(StatusCode::BAD_REQUEST, "unsupported_grant_type", "지원하지 않는 grant_type."),
    }
}

/// 앱 토큰(client_credentials): 읽기 스코프만. 쓰기·주문은 인증 모드에 따라 app일 때만 추후 허용(Phase 2b).
async fn token_client_credentials(state: &AppState, form: &TokenForm) -> Response {
    let (Some(cid), Some(secret)) = (form.client_id.as_deref(), form.client_secret.as_deref()) else {
        return err_json(StatusCode::BAD_REQUEST, "invalid_request", "client_id와 client_secret이 필요합니다.");
    };
    let row: Option<(i64, String, Option<String>, String, String, bool)> = sqlx::query_as(
        "SELECT id, secret_hash, secret_hash_prev, scopes, write_mode, is_active FROM api_clients WHERE client_id = $1",
    )
    .bind(cid)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((cdb, secret_hash, secret_prev, granted, write_mode, active)) = row else {
        return err_json(StatusCode::UNAUTHORIZED, "invalid_client", "클라이언트 인증에 실패했습니다.");
    };
    if !active {
        return err_json(StatusCode::FORBIDDEN, "client_disabled", "정지된 앱입니다.");
    }
    if !secret_ok(secret, &secret_hash, secret_prev.as_deref()).await {
        return err_json(StatusCode::UNAUTHORIZED, "invalid_client", "클라이언트 인증에 실패했습니다.");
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
    if sqlx::query("INSERT INTO api_tokens(token_hash, client_id, user_id, scopes, expires_at) VALUES($1,$2,NULL,$3,$4)")
        .bind(sha256_hex(&token))
        .bind(cdb)
        .bind(&scope_str)
        .bind(expires)
        .execute(&state.pool)
        .await
        .is_err()
    {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "토큰 발급 실패.");
    }
    Json(json!({ "access_token": token, "token_type": "Bearer", "expires_in": 3600, "scope": scope_str })).into_response()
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
async fn token_auth_code(state: &AppState, form: &TokenForm) -> Response {
    let (Some(code), Some(cid), Some(redirect)) =
        (form.code.as_deref(), form.client_id.as_deref(), form.redirect_uri.as_deref())
    else {
        return err_json(StatusCode::BAD_REQUEST, "invalid_request", "code, client_id, redirect_uri가 필요합니다.");
    };
    let acode: Option<(i64, i64, i64, String, String, String)> = sqlx::query_as(
        "SELECT id, client_id, user_id, scopes, redirect_uri, code_challenge
         FROM api_auth_codes WHERE code_hash = $1 AND NOT used AND expires_at > now()",
    )
    .bind(sha256_hex(code))
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((acid, client_db, user_id, scopes, stored_redirect, challenge)) = acode else {
        return err_json(StatusCode::BAD_REQUEST, "invalid_grant", "유효하지 않거나 만료된 코드입니다.");
    };
    let client: Option<(String, String, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT client_id, client_type, secret_hash, secret_hash_prev, is_active FROM api_clients WHERE id = $1",
    )
    .bind(client_db)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((cid_text, ctype, secret_hash, secret_prev, active)) = client else {
        return err_json(StatusCode::UNAUTHORIZED, "invalid_client", "클라이언트를 찾을 수 없습니다.");
    };
    if !active {
        return err_json(StatusCode::FORBIDDEN, "client_disabled", "정지된 앱입니다.");
    }
    if cid_text != cid || stored_redirect != redirect {
        return err_json(StatusCode::BAD_REQUEST, "invalid_grant", "클라이언트/redirect_uri 불일치.");
    }
    // 인증: PKCE(공개 클라이언트 또는 challenge 존재) 우선, 아니면 client_secret
    if ctype == "public" || !challenge.is_empty() {
        let Some(verifier) = form.code_verifier.as_deref() else {
            return err_json(StatusCode::BAD_REQUEST, "invalid_request", "code_verifier가 필요합니다(PKCE).");
        };
        if pkce_s256(verifier) != challenge {
            return err_json(StatusCode::BAD_REQUEST, "invalid_grant", "PKCE 검증에 실패했습니다.");
        }
    } else {
        let Some(secret) = form.client_secret.as_deref() else {
            return err_json(StatusCode::BAD_REQUEST, "invalid_request", "client_secret이 필요합니다.");
        };
        if !secret_ok(secret, &secret_hash, secret_prev.as_deref()).await {
            return err_json(StatusCode::UNAUTHORIZED, "invalid_client", "클라이언트 인증에 실패했습니다.");
        }
    }
    let _ = sqlx::query("UPDATE api_auth_codes SET used = true WHERE id = $1")
        .bind(acid)
        .execute(&state.pool)
        .await;

    let access = rand_token("rbt");
    let refresh = rand_token("rbr");
    let now = Utc::now();
    if sqlx::query(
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
    .is_err()
    {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "토큰 발급 실패.");
    }
    Json(json!({
        "access_token": access, "token_type": "Bearer", "expires_in": 3600,
        "refresh_token": refresh, "scope": scopes,
    }))
    .into_response()
}

/// refresh_token → 새 access 토큰(refresh 유지).
async fn token_refresh(state: &AppState, form: &TokenForm) -> Response {
    let (Some(rt), Some(cid)) = (form.refresh_token.as_deref(), form.client_id.as_deref()) else {
        return err_json(StatusCode::BAD_REQUEST, "invalid_request", "refresh_token, client_id가 필요합니다.");
    };
    let row: Option<(i64, Option<i64>, String, String)> = sqlx::query_as(
        "SELECT t.client_id, t.user_id, t.scopes, c.client_id
         FROM api_tokens t JOIN api_clients c ON c.id = t.client_id
         WHERE t.refresh_hash = $1 AND NOT t.revoked AND t.refresh_expires_at > now()",
    )
    .bind(sha256_hex(rt))
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((client_db, user_id, scopes, cid_text)) = row else {
        return err_json(StatusCode::BAD_REQUEST, "invalid_grant", "유효하지 않은 refresh_token입니다.");
    };
    if cid_text != cid {
        return err_json(StatusCode::BAD_REQUEST, "invalid_grant", "클라이언트 불일치.");
    }
    let access = rand_token("rbt");
    if sqlx::query("INSERT INTO api_tokens(token_hash, client_id, user_id, scopes, expires_at) VALUES($1,$2,$3,$4,$5)")
        .bind(sha256_hex(&access))
        .bind(client_db)
        .bind(user_id)
        .bind(&scopes)
        .bind(Utc::now() + chrono::Duration::hours(1))
        .execute(&state.pool)
        .await
        .is_err()
    {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "토큰 발급 실패.");
    }
    Json(json!({ "access_token": access, "token_type": "Bearer", "expires_in": 3600, "scope": scopes })).into_response()
}

#[derive(Deserialize)]
pub struct TokenOnlyForm {
    pub token: String,
}

/// POST /api/oauth/revoke (RFC 7009) — 항상 200.
pub async fn oauth_revoke(State(state): State<AppState>, Form(form): Form<TokenOnlyForm>) -> Response {
    let _ = sqlx::query("UPDATE api_tokens SET revoked = true WHERE token_hash = $1 OR refresh_hash = $1")
        .bind(sha256_hex(&form.token))
        .execute(&state.pool)
        .await;
    StatusCode::OK.into_response()
}

/// POST /api/oauth/introspect (RFC 7662).
pub async fn oauth_introspect(State(state): State<AppState>, Form(form): Form<TokenOnlyForm>) -> Response {
    let row: Option<(String, Option<i64>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT scopes, user_id, expires_at FROM api_tokens WHERE token_hash = $1 AND NOT revoked AND expires_at > now()",
    )
    .bind(sha256_hex(&form.token))
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    match row {
        Some((scopes, uid, exp)) => {
            Json(json!({ "active": true, "scope": scopes, "user_id": uid, "exp": exp.timestamp() })).into_response()
        }
        None => Json(json!({ "active": false })).into_response(),
    }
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
}

/// 클라이언트 + redirect_uri 검증. 통과 시 (client_db_id, name, 부여 스코프).
async fn load_authz_client(
    state: &AppState,
    client_id: &str,
    redirect_uri: &str,
) -> std::result::Result<(i64, String, String), Response> {
    let row: Option<(i64, String, String, String, bool)> = sqlx::query_as(
        "SELECT id, name, scopes, redirect_uris, is_active FROM api_clients WHERE client_id = $1",
    )
    .bind(client_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((id, name, scopes, redirects, active)) = row else {
        return Err((StatusCode::BAD_REQUEST, "알 수 없는 클라이언트입니다.").into_response());
    };
    if !active {
        return Err((StatusCode::FORBIDDEN, "정지된 앱입니다.").into_response());
    }
    if !redirects.split_whitespace().any(|r| r == redirect_uri) {
        return Err((StatusCode::BAD_REQUEST, "허용되지 않은 redirect_uri입니다.").into_response());
    }
    Ok((id, name, scopes))
}

/// GET /oauth/authorize — 로그인 + 동의 화면.
pub async fn authorize_get(
    State(state): State<AppState>,
    session: Session,
    Query(q): Query<AuthorizeQuery>,
    axum::extract::RawQuery(raw): axum::extract::RawQuery,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if user.is_none() {
        // 로그인 후 이 동의 화면으로 복귀
        let _ = session
            .insert("oauth_return", format!("/oauth/authorize?{}", raw.unwrap_or_default()))
            .await;
        return Ok(Redirect::to("/login").into_response());
    }
    let (_cdb, name, granted) = match load_authz_client(&state, &q.client_id, &q.redirect_uri).await {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let granted: Vec<&str> = granted.split_whitespace().collect();
    let scopes: Vec<&str> = q.scope.split_whitespace().filter(|s| granted.contains(s)).collect();
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("app_name", &name);
    ctx.insert("scopes", &scopes);
    ctx.insert("client_id", &q.client_id);
    ctx.insert("redirect_uri", &q.redirect_uri);
    ctx.insert("scope", &scopes.join(" "));
    ctx.insert("state", &q.state);
    ctx.insert("code_challenge", &q.code_challenge);
    Ok(render(&state, "oauth/consent.html", &ctx)?.into_response())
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
    let (cdb, _name, granted) = match load_authz_client(&state, &form.client_id, &form.redirect_uri).await {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let sep = if form.redirect_uri.contains('?') { '&' } else { '?' };
    if form.decision != "approve" {
        let url = format!("{}{}error=access_denied&state={}", form.redirect_uri, sep, urlencode(&form.state));
        return Ok(Redirect::to(&url).into_response());
    }
    let granted: Vec<&str> = granted.split_whitespace().collect();
    let scopes: Vec<&str> = form.scope.split_whitespace().filter(|s| granted.contains(s)).collect();
    let code = rand_token("rbcode");
    sqlx::query(
        "INSERT INTO api_auth_codes(code_hash, client_id, user_id, scopes, redirect_uri, code_challenge, expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(sha256_hex(&code))
    .bind(cdb)
    .bind(u.id)
    .bind(scopes.join(" "))
    .bind(&form.redirect_uri)
    .bind(&form.code_challenge)
    .bind(Utc::now() + chrono::Duration::minutes(10))
    .execute(&state.pool)
    .await?;
    let url = format!("{}{}code={}&state={}", form.redirect_uri, sep, code, urlencode(&form.state));
    Ok(Redirect::to(&url).into_response())
}

// ───────────────────── 읽기 엔드포인트 (Phase 1) ─────────────────────

#[derive(Deserialize)]
pub struct PageQuery {
    pub page: Option<i64>,
    pub per_page: Option<i64>,
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub category: Option<i64>,
}

/// 앱 토큰은 비로그인 주체 → 공개(목록 레벨 1) 콘텐츠만.
const PUBLIC_LEVEL: i64 = 1;

fn paging(q: &PageQuery) -> (i64, i64, i64) {
    let page = q.page.unwrap_or(1).max(1);
    let per = q.per_page.unwrap_or(20).clamp(1, 100);
    (page, per, (page - 1) * per)
}

pub async fn boards(State(state): State<AppState>, Extension(auth): Extension<ApiAuth>) -> Response {
    if let Err(r) = require_scope(&auth, "board:read") {
        return r;
    }
    #[derive(Serialize, sqlx::FromRow)]
    struct Board { id: i64, slug: String, name: String, description: String }
    let rows = sqlx::query_as::<_, Board>(
        "SELECT id, slug, name, description FROM boards WHERE list_level <= $1 ORDER BY id",
    )
    .bind(PUBLIC_LEVEL)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    Json(json!({ "data": rows })).into_response()
}

pub async fn board_posts(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(slug): Path<String>,
    Query(q): Query<PageQuery>,
) -> Response {
    if let Err(r) = require_scope(&auth, "board:read") {
        return r;
    }
    let (page, per, offset) = paging(&q);
    let like = format!("%{}%", q.q);
    #[derive(Serialize, sqlx::FromRow)]
    struct Row {
        id: i64,
        title: String,
        author: String,
        created_at: DateTime<Utc>,
        comment_count: i64,
    }
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM posts p JOIN boards b ON b.id=p.board_id
         WHERE b.slug=$1 AND b.list_level<=$2 AND NOT p.is_secret AND NOT p.is_draft
           AND ($3='' OR p.title ILIKE $4)",
    )
    .bind(&slug)
    .bind(PUBLIC_LEVEL)
    .bind(&q.q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await
    .unwrap_or((0,));
    let rows = sqlx::query_as::<_, Row>(
        "SELECT p.id, p.title, COALESCE(u.nickname, p.guest_name || ' (손님)') AS author, p.created_at,
                (SELECT COUNT(*) FROM comments c WHERE c.post_id=p.id) AS comment_count
         FROM posts p JOIN boards b ON b.id=p.board_id LEFT JOIN users u ON u.id=p.user_id
         WHERE b.slug=$1 AND b.list_level<=$2 AND NOT p.is_secret AND NOT p.is_draft
           AND ($3='' OR p.title ILIKE $4)
         ORDER BY p.id DESC LIMIT $5 OFFSET $6",
    )
    .bind(&slug)
    .bind(PUBLIC_LEVEL)
    .bind(&q.q)
    .bind(&like)
    .bind(per)
    .bind(offset)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    Json(json!({ "data": rows, "page": { "page": page, "per_page": per, "total": total } })).into_response()
}

pub async fn post(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> Response {
    if let Err(r) = require_scope(&auth, "board:read") {
        return r;
    }
    #[derive(Serialize, sqlx::FromRow)]
    struct Post {
        id: i64,
        board_slug: String,
        title: String,
        content: String,
        author: String,
        hit: i64,
        created_at: DateTime<Utc>,
    }
    let p = sqlx::query_as::<_, Post>(
        "SELECT p.id, b.slug AS board_slug, p.title, p.content,
                COALESCE(u.nickname, p.guest_name || ' (손님)') AS author, p.hit, p.created_at
         FROM posts p JOIN boards b ON b.id=p.board_id LEFT JOIN users u ON u.id=p.user_id
         WHERE p.id=$1 AND b.list_level<=$2 AND NOT p.is_secret AND NOT p.is_draft",
    )
    .bind(id)
    .bind(PUBLIC_LEVEL)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some(p) = p else {
        return err_json(StatusCode::NOT_FOUND, "not_found", "글을 찾을 수 없습니다.");
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct Comment { id: i64, author: String, content: String, created_at: DateTime<Utc> }
    let comments = sqlx::query_as::<_, Comment>(
        "SELECT c.id, COALESCE(u.nickname, '손님') AS author, c.content, c.created_at
         FROM comments c LEFT JOIN users u ON u.id=c.user_id WHERE c.post_id=$1 ORDER BY c.id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    Json(json!({ "data": p, "comments": comments })).into_response()
}

pub async fn wiki_pages(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<PageQuery>,
) -> Response {
    if let Err(r) = require_scope(&auth, "wiki:read") {
        return r;
    }
    let (page, per, offset) = paging(&q);
    let like = format!("%{}%", q.q);
    #[derive(Serialize, sqlx::FromRow)]
    struct W { title: String, updated_at: DateTime<Utc> }
    let rows = sqlx::query_as::<_, W>(
        "SELECT title, updated_at FROM wiki_pages
         WHERE ($1='' OR title ILIKE $2 OR content ILIKE $2)
         ORDER BY updated_at DESC LIMIT $3 OFFSET $4",
    )
    .bind(&q.q)
    .bind(&like)
    .bind(per)
    .bind(offset)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    Json(json!({ "data": rows, "page": { "page": page, "per_page": per } })).into_response()
}

pub async fn wiki_page(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(title): Path<String>,
) -> Response {
    if let Err(r) = require_scope(&auth, "wiki:read") {
        return r;
    }
    #[derive(Serialize, sqlx::FromRow)]
    struct W { title: String, content: String, updated_at: DateTime<Utc> }
    let row = sqlx::query_as::<_, W>("SELECT title, content, updated_at FROM wiki_pages WHERE title=$1")
        .bind(&title)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    match row {
        Some(w) => Json(json!({ "data": w })).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "not_found", "문서를 찾을 수 없습니다."),
    }
}

pub async fn products(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<PageQuery>,
) -> Response {
    if let Err(r) = require_scope(&auth, "shop:read") {
        return r;
    }
    let (page, per, offset) = paging(&q);
    let like = format!("%{}%", q.q);
    #[derive(Serialize, sqlx::FromRow)]
    struct P { id: i64, name: String, price: i64, stock: i64, summary: String, image: String, category_id: Option<i64> }
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM shop_products WHERE is_active
           AND ($1=0 OR category_id=$1) AND ($2='' OR name ILIKE $3)",
    )
    .bind(q.category.unwrap_or(0))
    .bind(&q.q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await
    .unwrap_or((0,));
    let rows = sqlx::query_as::<_, P>(
        "SELECT id, name, price, stock, summary, image, category_id FROM shop_products
         WHERE is_active AND ($1=0 OR category_id=$1) AND ($2='' OR name ILIKE $3)
         ORDER BY id DESC LIMIT $4 OFFSET $5",
    )
    .bind(q.category.unwrap_or(0))
    .bind(&q.q)
    .bind(&like)
    .bind(per)
    .bind(offset)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    Json(json!({ "data": rows, "page": { "page": page, "per_page": per, "total": total } })).into_response()
}

pub async fn product(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> Response {
    if let Err(r) = require_scope(&auth, "shop:read") {
        return r;
    }
    #[derive(Serialize, sqlx::FromRow)]
    struct P { id: i64, name: String, price: i64, stock: i64, summary: String, content: String, image: String }
    let row = sqlx::query_as::<_, P>(
        "SELECT id, name, price, stock, summary, content, image FROM shop_products WHERE id=$1 AND is_active",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    match row {
        Some(p) => Json(json!({ "data": p })).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "not_found", "상품을 찾을 수 없습니다."),
    }
}

pub async fn search(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<PageQuery>,
) -> Response {
    if let Err(r) = require_scope(&auth, "search:read") {
        return r;
    }
    if q.q.trim().is_empty() {
        return Json(json!({ "data": { "posts": [], "wiki": [] } })).into_response();
    }
    let like = format!("%{}%", q.q.trim());
    #[derive(Serialize, sqlx::FromRow)]
    struct Hit { id: i64, title: String, board_slug: String }
    let posts = sqlx::query_as::<_, Hit>(
        "SELECT p.id, p.title, b.slug AS board_slug FROM posts p JOIN boards b ON b.id=p.board_id
         WHERE b.list_level<=$1 AND NOT p.is_secret AND NOT p.is_draft
           AND (p.title ILIKE $2 OR p.content ILIKE $2)
         ORDER BY p.id DESC LIMIT 30",
    )
    .bind(PUBLIC_LEVEL)
    .bind(&like)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    #[derive(Serialize, sqlx::FromRow)]
    struct WHit { title: String }
    let wiki = sqlx::query_as::<_, WHit>(
        "SELECT title FROM wiki_pages WHERE title ILIKE $1 OR content ILIKE $1 ORDER BY updated_at DESC LIMIT 30",
    )
    .bind(&like)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    Json(json!({ "data": { "posts": posts, "wiki": wiki } })).into_response()
}

// ───────────────────── 개발자 셀프서비스 + 관리자 오버사이트 (HTML, Phase 1b) ─────────────────────

const READ_SCOPES: [&str; 4] = ["board:read", "wiki:read", "shop:read", "search:read"];
const WRITE_SCOPES: [&str; 2] = ["board:write", "shop:order"];
const MAX_APPS_PER_USER: i64 = 10;

#[derive(Serialize, sqlx::FromRow)]
struct AppRow {
    id: i64,
    client_id: String,
    name: String,
    description: String,
    scopes: String,
    pending_scopes: String,
    write_mode: String,
    is_active: bool,
    created_at: DateTime<Utc>,
    #[sqlx(default)]
    owner_name: Option<String>,
    #[sqlx(default)]
    calls: i64,
    #[sqlx(default)]
    errors: i64,
}

/// 개발자 앱 목록 페이지 렌더 (생성/회전 결과·에러 표시 공용).
async fn developer_render(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
    error: Option<&str>,
    new: Option<(&str, &str)>,
) -> Result<Response> {
    let uid = user.as_ref().map(|u| u.id).unwrap_or(0);
    let apps = sqlx::query_as::<_, AppRow>(
        "SELECT id, client_id, name, description, scopes, pending_scopes, write_mode, is_active, created_at,
                (SELECT COUNT(*) FROM api_request_log l WHERE l.client_id = api_clients.id) AS calls,
                (SELECT COUNT(*) FROM api_request_log l WHERE l.client_id = api_clients.id AND l.status >= 400) AS errors
         FROM api_clients WHERE owner_user_id = $1 ORDER BY id DESC",
    )
    .bind(uid)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let mut ctx = page_context(state, session, user).await?;
    ctx.insert("apps", &apps);
    ctx.insert("read_scopes", &READ_SCOPES);
    ctx.insert("write_scopes", &WRITE_SCOPES);
    if let Some(e) = error {
        ctx.insert("error", e);
    }
    if let Some((cid, secret)) = new {
        ctx.insert("new_client_id", cid);
        ctx.insert("new_secret", secret);
    }
    Ok(render(state, "developer/apps.html", &ctx)?.into_response())
}

/// GET /developer/apps — 내 앱 목록 + 생성 폼
pub async fn developer_apps(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if user.is_none() {
        return Ok(Redirect::to("/login").into_response());
    }
    developer_render(&state, &session, &user, None, None).await
}

#[derive(Deserialize)]
pub struct CreateAppForm {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub scopes: Vec<String>,
}

/// POST /developer/apps — 앱 생성. 읽기 스코프 즉시, 쓰기 스코프는 pending(관리자 승인).
pub async fn developer_create(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<CreateAppForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user.clone() else {
        return Ok(Redirect::to("/login").into_response());
    };
    let name = form.name.trim();
    if name.is_empty() {
        return developer_render(&state, &session, &user, Some("앱 이름을 입력해 주세요."), None).await;
    }
    let (cnt,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM api_clients WHERE owner_user_id = $1")
        .bind(u.id)
        .fetch_one(&state.pool)
        .await?;
    if cnt >= MAX_APPS_PER_USER {
        return developer_render(&state, &session, &user, Some("앱 개수 한도를 초과했습니다."), None).await;
    }
    let granted: Vec<&str> = form.scopes.iter().map(String::as_str).filter(|s| READ_SCOPES.contains(s)).collect();
    let pending: Vec<&str> = form.scopes.iter().map(String::as_str).filter(|s| WRITE_SCOPES.contains(s)).collect();
    let client_id = rand_token("rbc");
    let secret = rand_token("rbs");
    let Ok(hash) = crate::pwhash::hash(&secret).await else {
        return developer_render(&state, &session, &user, Some("앱 생성 중 오류가 발생했습니다."), None).await;
    };
    sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, owner_user_id, name, description, scopes, pending_scopes)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(&client_id)
    .bind(&hash)
    .bind(u.id)
    .bind(name)
    .bind(form.description.trim())
    .bind(granted.join(" "))
    .bind(pending.join(" "))
    .execute(&state.pool)
    .await?;
    developer_render(&state, &session, &user, None, Some((client_id.as_str(), secret.as_str()))).await
}

/// POST /developer/apps/{id}/delete
pub async fn developer_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user else {
        return Ok(Redirect::to("/login"));
    };
    sqlx::query("DELETE FROM api_clients WHERE id = $1 AND owner_user_id = $2")
        .bind(id)
        .bind(u.id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/developer/apps"))
}

/// POST /developer/apps/{id}/rotate — 시크릿 재발급(이전 시크릿은 prev로 보존, 무중단)
pub async fn developer_rotate(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user.clone() else {
        return Ok(Redirect::to("/login").into_response());
    };
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT client_id, secret_hash FROM api_clients WHERE id = $1 AND owner_user_id = $2",
    )
    .bind(id)
    .bind(u.id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((client_id, cur_hash)) = row else {
        return Ok(Redirect::to("/developer/apps").into_response());
    };
    let secret = rand_token("rbs");
    let Ok(hash) = crate::pwhash::hash(&secret).await else {
        return developer_render(&state, &session, &user, Some("재발급 중 오류가 발생했습니다."), None).await;
    };
    sqlx::query("UPDATE api_clients SET secret_hash = $1, secret_hash_prev = $2 WHERE id = $3")
        .bind(&hash)
        .bind(&cur_hash)
        .bind(id)
        .execute(&state.pool)
        .await?;
    developer_render(&state, &session, &user, None, Some((client_id.as_str(), secret.as_str()))).await
}

fn is_api_admin(user: &Option<CurrentUser>) -> bool {
    user.as_ref().map(|u| u.is_admin).unwrap_or(false) || has_cap(user, Capability::Api)
}

/// GET /admin/api — 전체 앱 오버사이트
pub async fn admin_api(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if !is_api_admin(&user) {
        return Ok(Redirect::to("/").into_response());
    }
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM api_clients a WHERE ($1 = '' OR a.name ILIKE $2 OR a.client_id ILIKE $2)",
    )
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    let apps = sqlx::query_as::<_, AppRow>(
        "SELECT a.id, a.client_id, a.name, a.description, a.scopes, a.pending_scopes, a.write_mode,
                a.is_active, a.created_at, u.nickname AS owner_name
         FROM api_clients a LEFT JOIN users u ON u.id = a.owner_user_id
         WHERE ($1 = '' OR a.name ILIKE $2 OR a.client_id ILIKE $2)
         ORDER BY a.id DESC LIMIT $3 OFFSET $4",
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("apps", &apps);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/api.html", &ctx)?.into_response())
}

/// POST /admin/api/{id}/approve — 대기 중인 쓰기 스코프 승인(merge)
pub async fn admin_api_approve(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !is_api_admin(&user) {
        return Ok(Redirect::to("/"));
    }
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT scopes, pending_scopes FROM api_clients WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((scopes, pending)) = row {
        let mut all: Vec<String> = scopes.split_whitespace().map(String::from).collect();
        for s in pending.split_whitespace() {
            if !all.iter().any(|x| x == s) {
                all.push(s.to_string());
            }
        }
        sqlx::query("UPDATE api_clients SET scopes = $1, pending_scopes = '' WHERE id = $2")
            .bind(all.join(" "))
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/api"))
}

/// POST /admin/api/{id}/toggle — 활성/정지 전환
pub async fn admin_api_toggle(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !is_api_admin(&user) {
        return Ok(Redirect::to("/"));
    }
    sqlx::query("UPDATE api_clients SET is_active = NOT is_active WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/api"))
}

// ───────────────────── 쓰기 엔드포인트 (Phase 2b) ─────────────────────

/// 작성 주체 — 사용자 토큰이면 그 회원, 앱 토큰이면 클라이언트의 서비스 회원.
async fn actor_user_id(state: &AppState, auth: &ApiAuth) -> Option<i64> {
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

fn idem_key(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn idem_lookup(state: &AppState, client_db: i64, endpoint: &str, key: &str) -> Option<(i32, String)> {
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

async fn idem_store(state: &AppState, client_db: i64, endpoint: &str, key: &str, status: i32, body: &str) {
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

fn json_response(status: StatusCode, body: String) -> Response {
    axum::response::Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[derive(Deserialize)]
pub struct CreatePost {
    pub title: String,
    pub content: String,
}

/// POST /api/v1/boards/{slug}/posts (board:write)
pub async fn create_post(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    headers: axum::http::HeaderMap,
    Path(slug): Path<String>,
    Json(body): Json<CreatePost>,
) -> Response {
    if let Err(r) = require_scope(&auth, "board:write") {
        return r;
    }
    let endpoint = format!("POST /api/v1/boards/{slug}/posts");
    let key = idem_key(&headers);
    if let Some(k) = &key {
        if let Some((st, b)) = idem_lookup(&state, auth.client_db_id, &endpoint, k).await {
            return json_response(StatusCode::from_u16(st as u16).unwrap_or(StatusCode::OK), b);
        }
    }
    let Some(actor) = actor_user_id(&state, &auth).await else {
        return err_json(StatusCode::FORBIDDEN, "no_actor", "작성자를 확인할 수 없습니다(앱 모드는 서비스 회원 설정 필요).");
    };
    let board: Option<(i64, i64)> = sqlx::query_as("SELECT id, write_level FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    let Some((board_id, write_level)) = board else {
        return err_json(StatusCode::NOT_FOUND, "not_found", "게시판을 찾을 수 없습니다.");
    };
    let (actor_level,): (i64,) = sqlx::query_as("SELECT level FROM users WHERE id = $1")
        .bind(actor)
        .fetch_one(&state.pool)
        .await
        .unwrap_or((1,));
    if actor_level < write_level {
        return err_json(StatusCode::FORBIDDEN, "forbidden", "이 게시판에 쓸 권한이 없습니다.");
    }
    let title = body.title.trim();
    if title.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "invalid_request", "제목이 필요합니다.");
    }
    let content = super::post::sanitize_html(&body.content);
    let pid: Option<(i64,)> = sqlx::query_as(
        "INSERT INTO posts(board_id, user_id, title, content) VALUES($1,$2,$3,$4) RETURNING id",
    )
    .bind(board_id)
    .bind(actor)
    .bind(title)
    .bind(&content)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((pid,)) = pid else {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "작성에 실패했습니다.");
    };
    emit_event(&state, "post.created", json!({ "id": pid, "board": slug, "title": title })).await;
    let payload = json!({ "data": { "id": pid } }).to_string();
    if let Some(k) = &key {
        idem_store(&state, auth.client_db_id, &endpoint, k, 201, &payload).await;
    }
    json_response(StatusCode::CREATED, payload)
}

#[derive(Deserialize)]
pub struct CreateComment {
    pub content: String,
}

/// POST /api/v1/posts/{id}/comments (board:write)
pub async fn create_comment(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    headers: axum::http::HeaderMap,
    Path(post_id): Path<i64>,
    Json(body): Json<CreateComment>,
) -> Response {
    if let Err(r) = require_scope(&auth, "board:write") {
        return r;
    }
    let endpoint = format!("POST /api/v1/posts/{post_id}/comments");
    let key = idem_key(&headers);
    if let Some(k) = &key {
        if let Some((st, b)) = idem_lookup(&state, auth.client_db_id, &endpoint, k).await {
            return json_response(StatusCode::from_u16(st as u16).unwrap_or(StatusCode::OK), b);
        }
    }
    let Some(actor) = actor_user_id(&state, &auth).await else {
        return err_json(StatusCode::FORBIDDEN, "no_actor", "작성자를 확인할 수 없습니다.");
    };
    let content = body.content.trim();
    if content.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "invalid_request", "내용이 필요합니다.");
    }
    let exists: Option<(i64,)> = sqlx::query_as("SELECT id FROM posts WHERE id = $1 AND NOT is_draft")
        .bind(post_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    if exists.is_none() {
        return err_json(StatusCode::NOT_FOUND, "not_found", "글을 찾을 수 없습니다.");
    }
    let cid: Option<(i64,)> = sqlx::query_as(
        "INSERT INTO comments(post_id, user_id, content) VALUES($1,$2,$3) RETURNING id",
    )
    .bind(post_id)
    .bind(actor)
    .bind(content)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((cid,)) = cid else {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "작성에 실패했습니다.");
    };
    emit_event(&state, "comment.created", json!({ "id": cid, "post_id": post_id })).await;
    let payload = json!({ "data": { "id": cid } }).to_string();
    if let Some(k) = &key {
        idem_store(&state, auth.client_db_id, &endpoint, k, 201, &payload).await;
    }
    json_response(StatusCode::CREATED, payload)
}

// ───────────────────── 상점 주문 (Phase 2c, shop:order) ─────────────────────

#[derive(Deserialize)]
pub struct OrderItem {
    pub product_id: i64,
    pub qty: i64,
}

#[derive(Deserialize)]
pub struct CreateOrder {
    pub items: Vec<OrderItem>,
    pub orderer_name: String,
    pub phone: String,
    pub address: String,
    #[serde(default)]
    pub memo: String,
    #[serde(default)]
    pub depositor_name: String,
}

async fn ship_fee_for(state: &AppState, subtotal: i64) -> i64 {
    let fee: i64 = super::setting_value(state, "shop_ship_fee", "0")
        .await
        .unwrap_or_else(|_| "0".into())
        .parse()
        .unwrap_or(0);
    let threshold: i64 = super::setting_value(state, "shop_free_ship_threshold", "0")
        .await
        .unwrap_or_else(|_| "0".into())
        .parse()
        .unwrap_or(0);
    if subtotal <= 0 {
        0
    } else if threshold > 0 && subtotal >= threshold {
        0
    } else {
        fee
    }
}

/// POST /api/v1/shop/orders (shop:order) — 옵션 없는 상품 주문. 재고 차감은 트랜잭션으로 원자적.
pub async fn create_order(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    headers: axum::http::HeaderMap,
    Json(body): Json<CreateOrder>,
) -> Response {
    if let Err(r) = require_scope(&auth, "shop:order") {
        return r;
    }
    let endpoint = "POST /api/v1/shop/orders";
    let key = idem_key(&headers);
    if let Some(k) = &key {
        if let Some((st, b)) = idem_lookup(&state, auth.client_db_id, endpoint, k).await {
            return json_response(StatusCode::from_u16(st as u16).unwrap_or(StatusCode::OK), b);
        }
    }
    let Some(actor) = actor_user_id(&state, &auth).await else {
        return err_json(StatusCode::FORBIDDEN, "no_actor", "주문자를 확인할 수 없습니다(앱 모드는 서비스 회원 필요).");
    };
    if body.items.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "invalid_request", "주문 품목이 필요합니다.");
    }
    if body.orderer_name.trim().is_empty() || body.phone.trim().is_empty() || body.address.trim().is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "invalid_request", "받는사람/연락처/주소가 필요합니다.");
    }

    let mut tx = match state.pool.begin().await {
        Ok(t) => t,
        Err(_) => return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "주문 처리 실패."),
    };
    let mut subtotal: i64 = 0;
    let mut lines: Vec<(i64, String, i64, i64)> = Vec::new();
    for it in &body.items {
        if it.qty <= 0 {
            let _ = tx.rollback().await;
            return err_json(StatusCode::BAD_REQUEST, "invalid_request", "수량은 1 이상이어야 합니다.");
        }
        let prod: Option<(String, i64, bool)> =
            sqlx::query_as("SELECT name, price, is_active FROM shop_products WHERE id = $1 FOR UPDATE")
                .bind(it.product_id)
                .fetch_optional(&mut *tx)
                .await
                .ok()
                .flatten();
        let Some((name, price, active)) = prod else {
            let _ = tx.rollback().await;
            return err_json(StatusCode::NOT_FOUND, "not_found", "상품을 찾을 수 없습니다.");
        };
        if !active {
            let _ = tx.rollback().await;
            return err_json(StatusCode::BAD_REQUEST, "unavailable", "판매 중이 아닌 상품입니다.");
        }
        let (has_opt,): (bool,) =
            sqlx::query_as("SELECT EXISTS(SELECT 1 FROM shop_product_options WHERE product_id = $1)")
                .bind(it.product_id)
                .fetch_one(&mut *tx)
                .await
                .unwrap_or((false,));
        if has_opt {
            let _ = tx.rollback().await;
            return err_json(StatusCode::BAD_REQUEST, "options_unsupported", "옵션 상품은 아직 API 주문을 지원하지 않습니다.");
        }
        let affected = sqlx::query("UPDATE shop_products SET stock = stock - $1 WHERE id = $2 AND stock >= $1")
            .bind(it.qty)
            .bind(it.product_id)
            .execute(&mut *tx)
            .await
            .map(|r| r.rows_affected())
            .unwrap_or(0);
        if affected == 0 {
            let _ = tx.rollback().await;
            return err_json(StatusCode::CONFLICT, "out_of_stock", "재고가 부족합니다.");
        }
        subtotal += price * it.qty;
        lines.push((it.product_id, name, price, it.qty));
    }

    let ship_fee = ship_fee_for(&state, subtotal).await;
    let total = subtotal + ship_fee;
    let order_no = format!(
        "{}-{}",
        Utc::now().format("%Y%m%d"),
        &uuid::Uuid::new_v4().simple().to_string()[..6].to_uppercase()
    );
    let depositor = if body.depositor_name.trim().is_empty() {
        body.orderer_name.trim().to_string()
    } else {
        body.depositor_name.trim().to_string()
    };
    let oid: Option<(i64,)> = sqlx::query_as(
        "INSERT INTO shop_orders(order_no, user_id, orderer_name, phone, address, memo, total, ship_fee, depositor_name)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id",
    )
    .bind(&order_no)
    .bind(actor)
    .bind(body.orderer_name.trim())
    .bind(body.phone.trim())
    .bind(body.address.trim())
    .bind(body.memo.trim())
    .bind(total)
    .bind(ship_fee)
    .bind(&depositor)
    .fetch_optional(&mut *tx)
    .await
    .ok()
    .flatten();
    let Some((order_id,)) = oid else {
        let _ = tx.rollback().await;
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "주문 생성 실패.");
    };
    for (pid, name, price, qty) in &lines {
        if sqlx::query(
            "INSERT INTO shop_order_items(order_id, product_id, option_id, product_name, option_name, price, qty)
             VALUES($1,$2,NULL,$3,'',$4,$5)",
        )
        .bind(order_id)
        .bind(pid)
        .bind(name)
        .bind(price)
        .bind(qty)
        .execute(&mut *tx)
        .await
        .is_err()
        {
            let _ = tx.rollback().await;
            return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "주문 품목 저장 실패.");
        }
    }
    if tx.commit().await.is_err() {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "주문 확정 실패.");
    }
    emit_event(&state, "order.created", json!({ "order_id": order_id, "order_no": order_no, "total": total })).await;

    let payload = json!({ "data": { "order_id": order_id, "order_no": order_no, "total": total } }).to_string();
    if let Some(k) = &key {
        idem_store(&state, auth.client_db_id, endpoint, k, 201, &payload).await;
    }
    json_response(StatusCode::CREATED, payload)
}

/// GET /api/v1/shop/orders/{id} (shop:order) — 본인(주문 귀속 회원) 주문만.
pub async fn order_view(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> Response {
    if let Err(r) = require_scope(&auth, "shop:order") {
        return r;
    }
    let Some(actor) = actor_user_id(&state, &auth).await else {
        return err_json(StatusCode::FORBIDDEN, "no_actor", "주문 조회 주체를 확인할 수 없습니다.");
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct Order {
        id: i64,
        order_no: String,
        total: i64,
        ship_fee: i64,
        status: String,
        created_at: DateTime<Utc>,
    }
    let order = sqlx::query_as::<_, Order>(
        "SELECT id, order_no, total, ship_fee, status, created_at FROM shop_orders WHERE id=$1 AND user_id=$2",
    )
    .bind(id)
    .bind(actor)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some(order) = order else {
        return err_json(StatusCode::NOT_FOUND, "not_found", "주문을 찾을 수 없습니다.");
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct Item {
        product_id: Option<i64>,
        product_name: String,
        option_name: String,
        price: i64,
        qty: i64,
    }
    let items = sqlx::query_as::<_, Item>(
        "SELECT product_id, product_name, option_name, price, qty FROM shop_order_items WHERE order_id=$1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    Json(json!({ "data": order, "items": items })).into_response()
}

// ───────────────────── 개발자 경험: OpenAPI + 문서 (Phase 3b) ─────────────────────

/// GET /api/openapi.json — 기계 가독 OpenAPI 3 스펙 (공개). Redoc가 이걸 렌더한다.
pub async fn openapi(State(state): State<AppState>) -> Response {
    let site = &state.config.site_url;
    let scopes = json!({
        "board:read": "게시판/글/댓글 조회",
        "wiki:read": "위키 문서/검색",
        "shop:read": "상품/카테고리 조회",
        "search:read": "통합검색",
        "board:write": "글·댓글 작성(승인 필요)",
        "shop:order": "주문 생성/조회(승인 필요)"
    });

    // 파라미터/응답/본문 헬퍼 — 반복 줄이기
    let p = |name: &str, loc: &str, typ: &str, req: bool, d: &str| {
        json!({ "name": name, "in": loc, "required": req, "description": d, "schema": { "type": typ } })
    };
    let idem = p("Idempotency-Key", "header", "string", false, "재시도 중복 방지 키(임의 문자열). 같은 키 재요청은 첫 응답을 그대로 반환");
    let page = p("page", "query", "integer", false, "페이지 (기본 1)");
    let per_page = p("per_page", "query", "integer", false, "페이지당 개수 (기본 20, 최대 100)");
    let r_get = json!({
        "200": { "description": "성공" }, "401": { "description": "토큰 무효/누락" },
        "403": { "description": "스코프 부족" }, "404": { "description": "대상 없음" },
        "429": { "description": "레이트리밋 초과" }
    });
    let r_post = json!({
        "201": { "description": "생성됨" }, "400": { "description": "잘못된 요청" },
        "401": { "description": "토큰 무효/누락" }, "403": { "description": "스코프 부족" },
        "404": { "description": "대상 없음" }, "409": { "description": "멱등 충돌/재고 부족" },
        "429": { "description": "레이트리밋 초과" }
    });
    let body = |required: serde_json::Value, props: serde_json::Value| {
        json!({ "required": true, "content": { "application/json": {
            "schema": { "type": "object", "required": required, "properties": props } } } })
    };

    let description = format!(
        "# rBoard API\n\n\
외부 프로그램이 rBoard 콘텐츠를 가져다 쓰고(읽기), 허용된 경우 글쓰기·주문까지 하는 OAuth2 API입니다.\n\n\
## 인증과 스코프\n\n\
모든 `/api/v1/*` 호출에는 `Authorization: Bearer <토큰>` 헤더가 필요합니다.\n\n\
**스코프(scope)** 는 토큰이 할 수 있는 일의 범위(권한)입니다. 앱을 만들 때 필요한 스코프를 요청하고, \
발급된 토큰은 그 스코프만큼만 동작합니다. 엔드포인트마다 **필요 스코프**가 표시되며, 없으면 `403 forbidden_scope`가 납니다.\n\n\
- `board:read` 게시판/글/댓글 조회\n- `wiki:read` 위키 문서/검색\n- `shop:read` 상품/카테고리 조회\n\
- `search:read` 통합검색\n- `board:write` 글·댓글 작성 (관리자 승인 필요)\n- `shop:order` 주문 생성/조회 (관리자 승인 필요)\n\n\
## 토큰 발급 (앱 토큰 · 읽기)\n\n\
```\ncurl -X POST {site}/api/oauth/token \\\n  -d grant_type=client_credentials \\\n  \
-d client_id=발급ID -d client_secret=발급SECRET \\\n  -d \"scope=board:read shop:read\"\n```\n\n\
응답의 `access_token`을 Bearer 헤더로 보냅니다. 쓰기·주문(사용자 명의)은 `{site}/oauth/authorize`로 \
로그인·동의(authorization code + PKCE) 후 코드를 토큰으로 교환합니다.\n\n\
## 오류 / 레이트리밋\n\n\
에러는 `{{ \"error\": {{ \"code\", \"message\" }} }}` 형식이며 모든 응답에 `X-Request-Id`가 붙습니다. \
키별 분당 한도가 있고 초과 시 `429`와 `X-RateLimit-*`·`Retry-After`를 반환합니다."
    );

    let spec = json!({
        "openapi": "3.0.3",
        "info": { "title": "rBoard API", "version": "1.0.0", "description": description },
        "servers": [{ "url": format!("{site}/api/v1") }],
        "tags": [
            { "name": "읽기", "description": "공개 콘텐츠 조회" },
            { "name": "쓰기·주문", "description": "JSON 본문 · Idempotency-Key 권장" },
            { "name": "인증", "description": "OAuth2 토큰 발급/관리" }
        ],
        "components": {
            "securitySchemes": {
                "oauth2": { "type": "oauth2", "flows": {
                    "clientCredentials": { "tokenUrl": format!("{site}/api/oauth/token"), "scopes": scopes.clone() },
                    "authorizationCode": {
                        "authorizationUrl": format!("{site}/oauth/authorize"),
                        "tokenUrl": format!("{site}/api/oauth/token"), "scopes": scopes }
                }}
            }
        },
        "security": [{ "oauth2": [] }],
        "paths": {
            "/boards": { "get": {
                "tags": ["읽기"], "summary": "게시판 목록", "description": "공개(목록 레벨 1) 게시판 목록.",
                "security": [{ "oauth2": ["board:read"] }], "responses": r_get
            }},
            "/boards/{slug}/posts": {
                "get": {
                    "tags": ["읽기"], "summary": "게시판 글 목록",
                    "security": [{ "oauth2": ["board:read"] }],
                    "parameters": [ p("slug","path","string",true,"게시판 슬러그"), page.clone(), per_page.clone(), p("q","query","string",false,"제목 검색어") ],
                    "responses": r_get
                },
                "post": {
                    "tags": ["쓰기·주문"], "summary": "글 작성", "description": "작성자는 토큰 주체(사용자/서비스 회원).",
                    "security": [{ "oauth2": ["board:write"] }],
                    "parameters": [ p("slug","path","string",true,"게시판 슬러그"), idem.clone() ],
                    "requestBody": body(json!(["title","content"]), json!({ "title": {"type":"string"}, "content": {"type":"string","description":"HTML(서버 정화)"} })),
                    "responses": r_post
                }
            },
            "/posts/{id}": { "get": {
                "tags": ["읽기"], "summary": "글 상세 (+댓글)",
                "security": [{ "oauth2": ["board:read"] }],
                "parameters": [ p("id","path","integer",true,"글 번호") ], "responses": r_get
            }},
            "/posts/{id}/comments": { "post": {
                "tags": ["쓰기·주문"], "summary": "댓글 작성",
                "security": [{ "oauth2": ["board:write"] }],
                "parameters": [ p("id","path","integer",true,"글 번호"), idem.clone() ],
                "requestBody": body(json!(["content"]), json!({ "content": {"type":"string"} })),
                "responses": r_post
            }},
            "/wiki/pages": { "get": {
                "tags": ["읽기"], "summary": "위키 문서 목록/검색",
                "security": [{ "oauth2": ["wiki:read"] }],
                "parameters": [ p("q","query","string",false,"제목·본문 검색어"), page.clone(), per_page.clone() ], "responses": r_get
            }},
            "/wiki/pages/{title}": { "get": {
                "tags": ["읽기"], "summary": "위키 문서",
                "security": [{ "oauth2": ["wiki:read"] }],
                "parameters": [ p("title","path","string",true,"문서 제목") ], "responses": r_get
            }},
            "/shop/products": { "get": {
                "tags": ["읽기"], "summary": "상품 목록",
                "security": [{ "oauth2": ["shop:read"] }],
                "parameters": [ p("q","query","string",false,"상품명 검색"), p("category","query","integer",false,"카테고리 ID"), page.clone(), per_page.clone() ], "responses": r_get
            }},
            "/shop/products/{id}": { "get": {
                "tags": ["읽기"], "summary": "상품 상세",
                "security": [{ "oauth2": ["shop:read"] }],
                "parameters": [ p("id","path","integer",true,"상품 ID") ], "responses": r_get
            }},
            "/shop/orders": { "post": {
                "tags": ["쓰기·주문"], "summary": "주문 생성", "description": "옵션 없는 상품. 재고는 트랜잭션으로 차감.",
                "security": [{ "oauth2": ["shop:order"] }],
                "parameters": [ idem.clone() ],
                "requestBody": body(
                    json!(["items","orderer_name","phone","address"]),
                    json!({
                        "items": { "type":"array", "description":"주문 품목", "items": { "type":"object", "required":["product_id","qty"], "properties": { "product_id": {"type":"integer"}, "qty": {"type":"integer","description":"1 이상"} } } },
                        "orderer_name": {"type":"string","description":"받는 사람"},
                        "phone": {"type":"string"}, "address": {"type":"string"},
                        "memo": {"type":"string","description":"배송 요청사항(선택)"},
                        "depositor_name": {"type":"string","description":"입금자명(비우면 받는사람)"}
                    })
                ),
                "responses": r_post
            }},
            "/shop/orders/{id}": { "get": {
                "tags": ["읽기"], "summary": "주문 조회 (본인)",
                "security": [{ "oauth2": ["shop:order"] }],
                "parameters": [ p("id","path","integer",true,"주문 ID") ], "responses": r_get
            }},
            "/search": { "get": {
                "tags": ["읽기"], "summary": "통합검색", "description": "응답은 { posts, wiki }.",
                "security": [{ "oauth2": ["search:read"] }],
                "parameters": [ p("q","query","string",true,"검색어") ], "responses": r_get
            }}
        }
    });
    Json(spec).into_response()
}

/// GET /developer/docs — 사람용 빠른 시작 문서.
pub async fn developer_docs(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let ctx = page_context(&state, &session, &user).await?;
    Ok(render(&state, "developer/docs.html", &ctx)?.into_response())
}

// ───────────────────── 웹훅 (Phase 3a) ─────────────────────

const WEBHOOK_EVENTS: [&str; 3] = ["post.created", "comment.created", "order.created"];

/// HMAC-SHA256 (수신측 서명 검증용) — 외부 crate 없이 직접 구현.
fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let mut h = Sha256::new();
        h.update(key);
        k[..32].copy_from_slice(&h.finalize());
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut hi = Sha256::new();
    hi.update(ipad);
    hi.update(msg);
    let inner = hi.finalize();
    let mut ho = Sha256::new();
    ho.update(opad);
    ho.update(inner);
    ho.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

// ── 웹훅 SSRF 방어 (보안) ──
// 웹훅 URL은 개발자가 자유롭게 등록하므로, 사내망/루프백/링크로컬(클라우드 메타데이터
// 169.254.169.254 등)으로의 요청을 막는다. 등록 시 1차 검증 + 전송 시 재검증(DNS 리바인딩 대비).

/// URL에서 (host, port) 추출. http/https만 허용.
fn webhook_host_port(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = authority.rsplit('@').next().unwrap_or(authority); // userinfo 제거
    if let Some(stripped) = hostport.strip_prefix('[') {
        // IPv6 리터럴 [::1]:port
        let (host, after) = stripped.split_once(']')?;
        let port = after.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default_port);
        return Some((host.to_string(), port));
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h.to_string(), p.parse().unwrap_or(default_port))
        }
        _ => (hostport.to_string(), default_port),
    };
    if host.is_empty() {
        return None;
    }
    Some((host, port))
}

/// 공인(라우팅 가능한) IP인가 — 사설/루프백/링크로컬/예약 대역을 전부 막는다.
fn is_global_ip(ip: &std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()        // 169.254/16 (메타데이터 포함)
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || o[0] == 0                  // 0.0.0.0/8
                || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10 CGNAT
                || o[0] >= 240)              // 240/4 예약(255 포함)
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() {
                return false;
            }
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_global_ip(&IpAddr::V4(v4));
            }
            let s = v6.segments();
            if (s[0] & 0xfe00) == 0xfc00 {
                return false; // unique-local fc00::/7
            }
            if (s[0] & 0xffc0) == 0xfe80 {
                return false; // link-local fe80::/10
            }
            true
        }
    }
}

/// 웹훅 대상 URL이 안전(공인 호스트)인지 — 호스트의 모든 해석 IP가 공인이어야 통과.
pub async fn webhook_url_is_safe(url: &str) -> bool {
    let Some((host, port)) = webhook_host_port(url) else {
        return false;
    };
    let addrs: Vec<std::net::IpAddr> = if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        vec![ip]
    } else {
        match tokio::net::lookup_host((host.as_str(), port)).await {
            Ok(it) => it.map(|sa| sa.ip()).collect(),
            Err(_) => return false,
        }
    };
    !addrs.is_empty() && addrs.iter().all(is_global_ip)
}

/// 이벤트 발생 → 구독 중인 활성 웹훅마다 전송 대기(delivery) 적재. 실패해도 본 요청은 막지 않는다.
pub async fn emit_event(state: &AppState, event_type: &str, payload: serde_json::Value) {
    let hooks: Vec<(i64, String)> = sqlx::query_as("SELECT id, events FROM api_webhooks WHERE is_active")
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    if hooks.is_empty() {
        return;
    }
    let body = json!({ "event": event_type, "data": payload }).to_string();
    for (id, events) in hooks {
        if events.split_whitespace().any(|e| e == event_type) {
            let event_id = uuid::Uuid::new_v4().simple().to_string();
            let _ = sqlx::query(
                "INSERT INTO api_webhook_deliveries(webhook_id, event_type, event_id, payload) VALUES($1,$2,$3,$4)",
            )
            .bind(id)
            .bind(event_type)
            .bind(&event_id)
            .bind(&body)
            .execute(&state.pool)
            .await;
        }
    }
}

/// 대기 중인 웹훅 전송을 처리(백그라운드 워커가 주기 호출). HMAC 서명 + 지수 백오프 재시도.
pub async fn deliver_pending_webhooks(state: &AppState, client: &reqwest::Client) {
    let rows: Vec<(i64, String, String, String, i32, String, String)> = sqlx::query_as(
        r#"SELECT d.id, d.event_type, d.event_id, d.payload, d.attempts, w.url, w.secret
           FROM api_webhook_deliveries d JOIN api_webhooks w ON w.id = d.webhook_id
           WHERE d.status = 'pending' AND d.next_attempt_at <= now() AND w.is_active
           ORDER BY d.id LIMIT 20"#,
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    for (id, etype, eid, payload, attempts, url, secret) in rows {
        // 전송 직전 재검증 (등록 후 DNS 리바인딩/레코드 변경 대비) — 안전하지 않으면 폐기
        if !webhook_url_is_safe(&url).await {
            let _ = sqlx::query(
                "UPDATE api_webhook_deliveries SET status='failed', last_code=-1 WHERE id=$1",
            )
            .bind(id)
            .execute(&state.pool)
            .await;
            continue;
        }
        let sig = hmac_sha256_hex(secret.as_bytes(), payload.as_bytes());
        let resp = client
            .post(&url)
            .header("Content-Type", "application/json")
            .header("X-RBoard-Event", &etype)
            .header("X-RBoard-Delivery", &eid)
            .header("X-RBoard-Signature", format!("sha256={sig}"))
            .timeout(std::time::Duration::from_secs(10))
            .body(payload.clone())
            .send()
            .await;
        let code: Option<i32> = resp.as_ref().ok().map(|r| r.status().as_u16() as i32);
        let ok = code.map(|c| (200..300).contains(&c)).unwrap_or(false);
        if ok {
            let _ = sqlx::query(
                "UPDATE api_webhook_deliveries SET status='delivered', attempts=attempts+1, last_code=$2 WHERE id=$1",
            )
            .bind(id)
            .bind(code)
            .execute(&state.pool)
            .await;
        } else {
            let next = attempts + 1;
            if next >= 6 {
                let _ = sqlx::query(
                    "UPDATE api_webhook_deliveries SET status='failed', attempts=$2, last_code=$3 WHERE id=$1",
                )
                .bind(id)
                .bind(next)
                .bind(code)
                .execute(&state.pool)
                .await;
            } else {
                let backoff = 60i32 * (1 << (next - 1)); // 60s,120s,240s,...
                let _ = sqlx::query(
                    "UPDATE api_webhook_deliveries
                     SET attempts=$2, last_code=$3, next_attempt_at = now() + make_interval(secs => $4)
                     WHERE id=$1",
                )
                .bind(id)
                .bind(next)
                .bind(code)
                .bind(backoff)
                .execute(&state.pool)
                .await;
            }
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct WebhookRow {
    id: i64,
    url: String,
    events: String,
    is_active: bool,
    created_at: DateTime<Utc>,
}

async fn webhooks_render(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
    app_id: i64,
    error: Option<&str>,
    new_secret: Option<&str>,
) -> Result<Response> {
    let uid = user.as_ref().map(|u| u.id).unwrap_or(0);
    let app: Option<(String,)> =
        sqlx::query_as("SELECT name FROM api_clients WHERE id = $1 AND owner_user_id = $2")
            .bind(app_id)
            .bind(uid)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let Some((app_name,)) = app else {
        return Ok(Redirect::to("/developer/apps").into_response());
    };
    let hooks = sqlx::query_as::<_, WebhookRow>(
        "SELECT id, url, events, is_active, created_at FROM api_webhooks WHERE client_id = $1 ORDER BY id DESC",
    )
    .bind(app_id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let mut ctx = page_context(state, session, user).await?;
    ctx.insert("app_id", &app_id);
    ctx.insert("app_name", &app_name);
    ctx.insert("hooks", &hooks);
    ctx.insert("events", &WEBHOOK_EVENTS);
    if let Some(e) = error {
        ctx.insert("error", e);
    }
    if let Some(s) = new_secret {
        ctx.insert("new_secret", s);
    }
    Ok(render(state, "developer/webhooks.html", &ctx)?.into_response())
}

/// GET /developer/apps/{id}/webhooks
pub async fn webhooks_page(State(state): State<AppState>, session: Session, Path(app_id): Path<i64>) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if user.is_none() {
        return Ok(Redirect::to("/login").into_response());
    }
    webhooks_render(&state, &session, &user, app_id, None, None).await
}

#[derive(Deserialize)]
pub struct WebhookForm {
    pub url: String,
    #[serde(default)]
    pub events: Vec<String>,
}

/// POST /developer/apps/{id}/webhooks — 웹훅 등록(시크릿 1회 노출)
pub async fn webhook_create(
    State(state): State<AppState>,
    session: Session,
    Path(app_id): Path<i64>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<WebhookForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user.clone() else {
        return Ok(Redirect::to("/login").into_response());
    };
    let owns: Option<(i64,)> = sqlx::query_as("SELECT id FROM api_clients WHERE id=$1 AND owner_user_id=$2")
        .bind(app_id)
        .bind(u.id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    if owns.is_none() {
        return Ok(Redirect::to("/developer/apps").into_response());
    }
    let url = form.url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return webhooks_render(&state, &session, &user, app_id, Some("http(s) URL을 입력하세요."), None).await;
    }
    // SSRF 방어: 사내망/루프백/메타데이터 주소로의 웹훅 등록 거부
    if !webhook_url_is_safe(url).await {
        return webhooks_render(&state, &session, &user, app_id,
            Some("공인 주소만 허용됩니다(사설/루프백/내부 IP 불가)."), None).await;
    }
    let events: Vec<&str> = form.events.iter().map(String::as_str).filter(|e| WEBHOOK_EVENTS.contains(e)).collect();
    if events.is_empty() {
        return webhooks_render(&state, &session, &user, app_id, Some("이벤트를 하나 이상 선택하세요."), None).await;
    }
    let secret = rand_token("whsec");
    let _ = sqlx::query("INSERT INTO api_webhooks(client_id, url, secret, events) VALUES($1,$2,$3,$4)")
        .bind(app_id)
        .bind(url)
        .bind(&secret)
        .bind(events.join(" "))
        .execute(&state.pool)
        .await;
    webhooks_render(&state, &session, &user, app_id, None, Some(&secret)).await
}

/// POST /developer/webhooks/{id}/delete
pub async fn webhook_delete(State(state): State<AppState>, session: Session, Path(id): Path<i64>) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = user else {
        return Ok(Redirect::to("/login"));
    };
    let app: Option<(i64,)> = sqlx::query_as(
        "SELECT w.client_id FROM api_webhooks w JOIN api_clients c ON c.id=w.client_id WHERE w.id=$1 AND c.owner_user_id=$2",
    )
    .bind(id)
    .bind(u.id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((client_id,)) = app else {
        return Ok(Redirect::to("/developer/apps"));
    };
    let _ = sqlx::query("DELETE FROM api_webhooks WHERE id=$1").bind(id).execute(&state.pool).await;
    Ok(Redirect::to(&format!("/developer/apps/{client_id}/webhooks")))
}

#[cfg(test)]
mod tests {
    use super::{hmac_sha256_hex, is_global_ip, pkce_s256, webhook_host_port};

    #[test]
    fn webhook_host_port_parses() {
        assert_eq!(webhook_host_port("https://a.com/x"), Some(("a.com".into(), 443)));
        assert_eq!(webhook_host_port("http://a.com:8080/x?y"), Some(("a.com".into(), 8080)));
        assert_eq!(webhook_host_port("http://u:p@a.com/x"), Some(("a.com".into(), 80)));
        assert_eq!(webhook_host_port("http://[::1]:9000/"), Some(("::1".into(), 9000)));
        assert_eq!(webhook_host_port("ftp://a.com"), None); // http(s)만
        assert_eq!(webhook_host_port("notaurl"), None);
    }

    #[test]
    fn ssrf_blocks_internal_addresses() {
        let blocked = [
            "127.0.0.1", "10.0.0.1", "172.16.5.5", "192.168.1.1",
            "169.254.169.254", // 클라우드 메타데이터
            "0.0.0.0", "100.64.0.1", "::1", "fe80::1", "fc00::1",
            "::ffff:127.0.0.1", // IPv4-mapped 루프백
        ];
        for ip in blocked {
            assert!(!is_global_ip(&ip.parse().unwrap()), "{ip} 는 내부망 — 차단되어야 함");
        }
        let allowed = ["8.8.8.8", "1.1.1.1", "203.0.113.9", "2606:4700:4700::1111"];
        for ip in allowed {
            // 203.0.113.x는 documentation 대역이라 차단됨 — 공인 예시만 통과 확인
            if ip == "203.0.113.9" {
                assert!(!is_global_ip(&ip.parse().unwrap()));
                continue;
            }
            assert!(is_global_ip(&ip.parse().unwrap()), "{ip} 는 공인 — 허용되어야 함");
        }
    }

    #[test]
    fn hmac_sha256_rfc4231_case2() {
        // RFC 4231 Test Case 2
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn pkce_s256_known() {
        // RFC 7636 부록 B 예시
        assert_eq!(
            pkce_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
