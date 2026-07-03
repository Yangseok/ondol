use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use sea_orm::{EntityTrait, QueryOrder};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::Result;
use crate::AppState;
use super::*;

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
    let menus = crate::handlers::build_menu_tree(&menu_list);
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
            "name": get("site_name", "Ondol"),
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
    let content = crate::handlers::post::sanitize_html(&body.content);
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
    let fee: i64 = crate::handlers::setting_value(state, "shop_ship_fee", "0")
        .await
        .unwrap_or_else(|_| "0".into())
        .parse()
        .unwrap_or(0);
    let threshold: i64 = crate::handlers::setting_value(state, "shop_free_ship_threshold", "0")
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
        "# Ondol API\n\n\
외부 프로그램이 Ondol 콘텐츠를 가져다 쓰고(읽기), 허용된 경우 글쓰기·주문까지 하는 OAuth2 API입니다.\n\n\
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
        "info": { "title": "Ondol API", "version": "1.0.0", "description": description },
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

