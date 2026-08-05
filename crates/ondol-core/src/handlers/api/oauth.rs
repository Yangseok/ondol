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
pub async fn oauth_token(State(state): State<AppState>, Form(form): Form<TokenForm>) -> ApiResult {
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
    // 인증: PKCE(공개 클라이언트 또는 challenge 존재) 우선, 아니면 client_secret
    if ctype == "public" || !challenge.is_empty() {
        let Some(verifier) = form.code_verifier.as_deref() else {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "code_verifier is required (PKCE)."));
        };
        if pkce_s256(verifier) != challenge {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_grant", "PKCE verification failed."));
        }
    } else {
        let Some(secret) = form.client_secret.as_deref() else {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "client_secret is required."));
        };
        if !secret_ok(secret, &secret_hash, secret_prev.as_deref()).await {
            return Err(err_json(StatusCode::UNAUTHORIZED, "invalid_client", "Client authentication failed."));
        }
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
    .map_err(|e| {
        // 웹(동의 화면) 경로 — DB 장애를 "Unknown client"로 위장하지 않는다 (D-100 후속)
        tracing::error!("[oauth] DB 오류: {e}");
        (StatusCode::INTERNAL_SERVER_ERROR, "Server error.").into_response()
    })?;
    let Some((id, name, scopes, redirects, active)) = row else {
        return Err((StatusCode::BAD_REQUEST, "Unknown client.").into_response());
    };
    if !active {
        return Err((StatusCode::FORBIDDEN, "This app is suspended.").into_response());
    }
    if !redirects.split_whitespace().any(|r| r == redirect_uri) {
        return Err((StatusCode::BAD_REQUEST, "redirect_uri not allowed.").into_response());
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

