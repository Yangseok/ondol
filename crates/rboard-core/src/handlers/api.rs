//! 외부 연동 API (D-057) — OAuth2 기반 JSON API. 세션 웹 인증과 분리된 토큰 인증.
//! Phase 1: client_credentials 토큰 발급 + 읽기 엔드포인트 + 인증/스코프/레이트리밋/감사 미들웨어.

use axum::extract::{ConnectInfo, Extension, Path, Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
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

fn require_scope(auth: &ApiAuth, scope: &str) -> Result<(), Response> {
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

#[derive(Deserialize)]
pub struct TokenForm {
    pub grant_type: String,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    #[serde(default)]
    pub scope: String,
}

/// POST /api/oauth/token — Phase 1: client_credentials만.
pub async fn oauth_token(State(state): State<AppState>, Form(form): Form<TokenForm>) -> Response {
    if form.grant_type != "client_credentials" {
        return err_json(StatusCode::BAD_REQUEST, "unsupported_grant_type", "현재 client_credentials만 지원합니다.");
    }
    let (Some(cid), Some(secret)) = (form.client_id.as_deref(), form.client_secret.as_deref()) else {
        return err_json(StatusCode::BAD_REQUEST, "invalid_request", "client_id와 client_secret이 필요합니다.");
    };
    let row: Option<(i64, String, Option<String>, String, bool)> = sqlx::query_as(
        "SELECT id, secret_hash, secret_hash_prev, scopes, is_active FROM api_clients WHERE client_id = $1",
    )
    .bind(cid)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((cdb, secret_hash, secret_prev, granted, active)) = row else {
        return err_json(StatusCode::UNAUTHORIZED, "invalid_client", "클라이언트 인증에 실패했습니다.");
    };
    if !active {
        return err_json(StatusCode::FORBIDDEN, "client_disabled", "정지된 앱입니다.");
    }
    let ok = bcrypt::verify(secret, &secret_hash).unwrap_or(false)
        || secret_prev.as_deref().map(|h| bcrypt::verify(secret, h).unwrap_or(false)).unwrap_or(false);
    if !ok {
        return err_json(StatusCode::UNAUTHORIZED, "invalid_client", "클라이언트 인증에 실패했습니다.");
    }

    // 요청 스코프 ∩ 부여 스코프 (client_credentials는 읽기 스코프만 의미 있음 — 쓰기는 Phase 2)
    let granted: Vec<&str> = granted.split_whitespace().collect();
    let requested: Vec<&str> = if form.scope.trim().is_empty() {
        granted.clone()
    } else {
        form.scope.split_whitespace().collect()
    };
    let scopes: Vec<&str> = requested
        .into_iter()
        .filter(|s| granted.contains(s) && s.ends_with(":read"))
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
    Json(json!({
        "access_token": token,
        "token_type": "Bearer",
        "expires_in": 3600,
        "scope": scope_str,
    }))
    .into_response()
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
