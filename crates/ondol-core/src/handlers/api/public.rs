use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use sea_orm::{EntityTrait, QueryOrder};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::application::place_order::{PlaceFailure, PlaceOrderService};
use crate::domain::shop::{CartLine, Money, OrdererInfo, Quantity};
use crate::infrastructure::shop_repository::SqlxShopRepository;
use crate::AppState;
use super::*;

/// 활성 테마 `theme.toml`의 `[tokens]` 섹션을 파싱한다(디자인 토큰 → 헤드리스 프론트에 전달).
/// 공개 API 요청 경로라 비동기 fs 사용 (블로킹 I/O 회피, D-090 후속).
async fn theme_tokens(state: &AppState, theme: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    let path = std::path::Path::new(&state.config.themes_dir)
        .join(theme)
        .join("theme.toml");
    let Ok(text) = tokio::fs::read_to_string(path).await else {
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
pub async fn site(State(state): State<AppState>) -> ApiResult {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM site_settings")
        .fetch_all(&state.pool)
        .await
        .map_err(db_500)?;
    let map: std::collections::HashMap<String, String> = rows.into_iter().collect();
    let get = |k: &str, d: &str| map.get(k).cloned().unwrap_or_else(|| d.to_string());

    let menu_list = crate::entities::menus::Entity::find()
        .order_by_asc(crate::entities::menus::Column::SortOrder)
        .order_by_asc(crate::entities::menus::Column::Id)
        .all(&state.db)
        .await
        .map_err(db_500)?;
    let menus = crate::handlers::build_menu_tree(&menu_list);
    // 활성 테마 패키지가 없으면 default로 정규화(유령 테마/빈 토큰 방지).
    let theme = {
        let t = get("theme", "default");
        let pkg_dir = std::path::Path::new(&state.config.themes_dir).join(&t);
        let is_dir = tokio::fs::metadata(&pkg_dir).await.map(|m| m.is_dir()).unwrap_or(false);
        if t != "default" && !is_dir {
            "default".to_string()
        } else {
            t
        }
    };
    let tokens = theme_tokens(&state, &theme).await;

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

#[derive(Deserialize, Default)]
pub struct PageQuery {
    pub page: Option<i64>,
    pub per_page: Option<i64>,
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub category: Option<i64>,
    /// 게시글 카테고리 정확 일치 필터 (jobs/realestate 등 목록 칩, D-114)
    #[serde(default)]
    pub cat: String,
}

/// 앱 토큰은 비로그인 주체 → 공개(목록 레벨 1) 콘텐츠만.
const PUBLIC_LEVEL: i64 = 1;

/// 페이지 상한 (D-138) — `(page - 1) * per` 오버플로 방지.
/// `per_page`는 clamp 되어 있었는데 `page`는 무제한이라 `?page=i64::MAX`로 곱셈이 넘쳤다
/// (릴리스는 랩어라운드 → 음수 OFFSET 으로 DB 오류 500, 디버그는 패닉).
/// 실사용 상한을 넉넉히 두면서 곱셈이 절대 넘치지 않는 값.
const MAX_PAGE: i64 = 1_000_000;

fn paging(q: &PageQuery) -> (i64, i64, i64) {
    let page = q.page.unwrap_or(1).clamp(1, MAX_PAGE);
    let per = q.per_page.unwrap_or(20).clamp(1, 100);
    (page, per, (page - 1) * per)
}

#[cfg(test)]
mod paging_tests {
    use super::*;

    fn q(page: Option<i64>, per: Option<i64>) -> PageQuery {
        PageQuery { page, per_page: per, ..Default::default() }
    }

    #[test]
    fn defaults_to_first_page() {
        assert_eq!(paging(&q(None, None)), (1, 20, 0));
    }

    #[test]
    fn per_page_is_clamped() {
        assert_eq!(paging(&q(Some(1), Some(9999))).1, 100);
        assert_eq!(paging(&q(Some(1), Some(0))).1, 1);
    }

    #[test]
    fn page_is_clamped_and_offset_never_overflows() {
        // 예전에는 (page-1)*per 이 i64 를 넘겨 음수 OFFSET 이 됐다
        let (page, _, offset) = paging(&q(Some(i64::MAX), Some(100)));
        assert_eq!(page, MAX_PAGE);
        assert!(offset > 0, "오프셋이 음수가 되면 안 된다: {offset}");
        let (_, _, neg) = paging(&q(Some(-5), Some(20)));
        assert_eq!(neg, 0, "음수 페이지는 첫 페이지로");
    }
}

pub async fn boards(State(state): State<AppState>, Extension(auth): Extension<ApiAuth>) -> ApiResult {
    require_scope(&auth, "board:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct Board { id: i64, slug: String, name: String, description: String }
    let rows = sqlx::query_as::<_, Board>(
        "SELECT id, slug, name, description FROM boards WHERE list_level <= $1 ORDER BY id",
    )
    .bind(PUBLIC_LEVEL)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    Ok(Json(json!({ "data": rows })).into_response())
}

pub async fn board_posts(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(slug): Path<String>,
    Query(q): Query<PageQuery>,
) -> ApiResult {
    require_scope(&auth, "board:read")?;
    let (page, per, offset) = paging(&q);
    let like = format!("%{}%", q.q);
    #[derive(Serialize, sqlx::FromRow)]
    struct Row {
        id: i64,
        title: String,
        author: String,
        created_at: DateTime<Utc>,
        comment_count: i64,
        // 헤드리스 목록 확장 (D-112 후속): 프런트가 상세 N+1 없이 목록을 그리도록
        category: String,
        likes: i64,
        hit: i64,
        summary: String,
        cover_image: String,
    }
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM posts p JOIN boards b ON b.id=p.board_id
         WHERE b.slug=$1 AND b.list_level<=$2 AND NOT p.is_secret AND NOT p.is_draft
           AND ($3='' OR p.title ILIKE $4) AND ($5='' OR p.category=$5)",
    )
    .bind(&slug)
    .bind(PUBLIC_LEVEL)
    .bind(&q.q)
    .bind(&like)
    .bind(&q.cat)
    .fetch_one(&state.pool)
    .await
    .map_err(db_500)?;
    let rows = sqlx::query_as::<_, Row>(
        "SELECT p.id, p.title, COALESCE(u.nickname, p.guest_name || ' (guest)') AS author, p.created_at,
                (SELECT COUNT(*) FROM comments c WHERE c.post_id=p.id) AS comment_count,
                p.category, p.likes, p.hit, p.summary, p.cover_image
         FROM posts p JOIN boards b ON b.id=p.board_id LEFT JOIN users u ON u.id=p.user_id
         WHERE b.slug=$1 AND b.list_level<=$2 AND NOT p.is_secret AND NOT p.is_draft
           AND ($3='' OR p.title ILIKE $4) AND ($5='' OR p.category=$5)
         ORDER BY p.id DESC LIMIT $6 OFFSET $7",
    )
    .bind(&slug)
    .bind(PUBLIC_LEVEL)
    .bind(&q.q)
    .bind(&like)
    .bind(&q.cat)
    .bind(per)
    .bind(offset)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    Ok(Json(json!({ "data": rows, "page": { "page": page, "per_page": per, "total": total } })).into_response())
}

pub async fn post(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "board:read")?;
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
                COALESCE(u.nickname, p.guest_name || ' (guest)') AS author, p.hit, p.created_at
         FROM posts p JOIN boards b ON b.id=p.board_id LEFT JOIN users u ON u.id=p.user_id
         WHERE p.id=$1 AND b.list_level<=$2 AND NOT p.is_secret AND NOT p.is_draft",
    )
    .bind(id)
    .bind(PUBLIC_LEVEL)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some(p) = p else {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Post not found."));
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct Comment { id: i64, author: String, content: String, created_at: DateTime<Utc> }
    let comments = sqlx::query_as::<_, Comment>(
        // 비밀댓글은 내용을 내리지 않는다 (D-142) — 웹 화면은 작성자·관리자에게만 보여주는데
        // 공개 API 만 **마스킹 없이 반환**하고 있었다. 앱 토큰은 비로그인 주체(PUBLIC_LEVEL)이므로
        // 열람 자격이 성립할 수 없어, 존재만 알리고 내용은 비운다(글 목록의 비밀글 제외와 같은 정책).
        "SELECT c.id, COALESCE(u.nickname, 'Guest') AS author,
                CASE WHEN c.is_secret THEN '' ELSE c.content END AS content,
                c.created_at
         FROM comments c LEFT JOIN users u ON u.id=c.user_id WHERE c.post_id=$1 ORDER BY c.id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    Ok(Json(json!({ "data": p, "comments": comments })).into_response())
}

pub async fn wiki_pages(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<PageQuery>,
) -> ApiResult {
    require_scope(&auth, "wiki:read")?;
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
    .map_err(db_500)?;
    Ok(Json(json!({ "data": rows, "page": { "page": page, "per_page": per } })).into_response())
}

pub async fn wiki_page(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(title): Path<String>,
) -> ApiResult {
    require_scope(&auth, "wiki:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct W { title: String, content: String, updated_at: DateTime<Utc> }
    let row = sqlx::query_as::<_, W>("SELECT title, content, updated_at FROM wiki_pages WHERE title=$1")
        .bind(&title)
        .fetch_optional(&state.pool)
        .await
        .map_err(db_500)?;
    match row {
        Some(w) => Ok(Json(json!({ "data": w })).into_response()),
        None => Err(err_json(StatusCode::NOT_FOUND, "not_found", "Page not found.")),
    }
}

pub async fn products(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<PageQuery>,
) -> ApiResult {
    require_scope(&auth, "shop:read")?;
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
    .map_err(db_500)?;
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
    .map_err(db_500)?;
    Ok(Json(json!({ "data": rows, "page": { "page": page, "per_page": per, "total": total } })).into_response())
}

pub async fn product(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "shop:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct P { id: i64, name: String, price: i64, stock: i64, summary: String, content: String, image: String }
    let row = sqlx::query_as::<_, P>(
        "SELECT id, name, price, stock, summary, content, image FROM shop_products WHERE id=$1 AND is_active",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some(p) = row else {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Product not found."));
    };
    // 구매 후기 (D-033) — 헤드리스 상세용 별점 요약 + 목록 (웹 /shop/item/{id} 과 동일 쿼리, D-120/D-121)
    #[derive(Serialize, sqlx::FromRow)]
    struct Review { id: i64, author: String, rating: i64, content: String, created_at: DateTime<Utc> }
    let reviews = sqlx::query_as::<_, Review>(
        "SELECT r.id, u.nickname AS author, r.rating, r.content, r.created_at
         FROM shop_reviews r JOIN users u ON u.id = r.user_id
         WHERE r.product_id = $1 ORDER BY r.id DESC LIMIT 30",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    let rating: Option<f64> =
        sqlx::query_scalar("SELECT AVG(rating)::FLOAT8 FROM shop_reviews WHERE product_id = $1")
            .bind(id)
            .fetch_one(&state.pool)
            .await
            .map_err(db_500)?;
    Ok(Json(json!({
        "data": p,
        "rating": rating,
        "review_count": reviews.len(),
        "reviews": reviews,
    }))
    .into_response())
}

pub async fn search(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<PageQuery>,
) -> ApiResult {
    require_scope(&auth, "search:read")?;
    if q.q.trim().is_empty() {
        return Ok(Json(json!({ "data": { "posts": [], "wiki": [] } })).into_response());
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
    .map_err(db_500)?;
    #[derive(Serialize, sqlx::FromRow)]
    struct WHit { title: String }
    let wiki = sqlx::query_as::<_, WHit>(
        "SELECT title FROM wiki_pages WHERE title ILIKE $1 OR content ILIKE $1 ORDER BY updated_at DESC LIMIT 30",
    )
    .bind(&like)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    Ok(Json(json!({ "data": { "posts": posts, "wiki": wiki } })).into_response())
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
) -> ApiResult {
    require_scope(&auth, "board:write")?;
    let endpoint = format!("POST /api/v1/boards/{slug}/posts");
    let key = idem_key(&headers);
    with_idempotency(&state, auth.client_db_id, &endpoint, key, || async {
        let Some(actor) = actor_user_id(&state, &auth).await else {
            return Err(err_json(StatusCode::FORBIDDEN, "no_actor", "Cannot determine the author (app mode requires a service member)."));
        };
        let board: Option<(i64, i64)> = sqlx::query_as("SELECT id, write_level FROM boards WHERE slug = $1")
            .bind(&slug)
            .fetch_optional(&state.pool)
            .await
            .map_err(db_500)?;
        let Some((board_id, write_level)) = board else {
            return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Board not found."));
        };
        let (actor_level,): (i64,) = sqlx::query_as("SELECT level FROM users WHERE id = $1")
            .bind(actor)
            .fetch_one(&state.pool)
            .await
            .map_err(db_500)?;
        if actor_level < write_level {
            return Err(err_json(StatusCode::FORBIDDEN, "forbidden", "You don't have permission to post on this board."));
        }
        let title = body.title.trim();
        if title.is_empty() {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "A title is required."));
        }
        let content = crate::handlers::post::sanitize_html(&body.content);
        let (pid,): (i64,) = sqlx::query_as(
            "INSERT INTO posts(board_id, user_id, title, content) VALUES($1,$2,$3,$4) RETURNING id",
        )
        .bind(board_id)
        .bind(actor)
        .bind(title)
        .bind(&content)
        .fetch_one(&state.pool)
        .await
        .map_err(db_500)?;
        emit_event(&state, "post.created", json!({ "id": pid, "board": slug, "title": title })).await;
        Ok((StatusCode::CREATED, json!({ "data": { "id": pid } }).to_string()))
    })
    .await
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
) -> ApiResult {
    require_scope(&auth, "board:write")?;
    let endpoint = format!("POST /api/v1/posts/{post_id}/comments");
    let key = idem_key(&headers);
    with_idempotency(&state, auth.client_db_id, &endpoint, key, || async {
        let Some(actor) = actor_user_id(&state, &auth).await else {
            return Err(err_json(StatusCode::FORBIDDEN, "no_actor", "Cannot determine the author."));
        };
        let content = body.content.trim();
        if content.is_empty() {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Content is required."));
        }
        // 글 존재 + 게시판 권한 (D-138).
        //
        // 예전에는 `NOT is_draft`만 봐서 `create_post`보다 한 겹 약했다 — board:write 토큰으로
        // **읽을 수 없는 글에 댓글을 달 수 있었다**(읽기는 read_level 이 막고 쓰기는 무검사).
        // 읽기(read_level)와 댓글(comment_level)을 모두 요구하고, 비밀글은 작성자만 허용한다.
        let row: Option<(i64, i64, bool, Option<i64>)> = sqlx::query_as(
            "SELECT b.read_level, b.comment_level, p.is_secret, p.user_id
             FROM posts p JOIN boards b ON b.id = p.board_id
             WHERE p.id = $1 AND NOT p.is_draft",
        )
        .bind(post_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(db_500)?;
        let Some((read_level, comment_level, is_secret, author_id)) = row else {
            return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Post not found."));
        };
        let (actor_level,): (i64,) = sqlx::query_as("SELECT level FROM users WHERE id = $1")
            .bind(actor)
            .fetch_one(&state.pool)
            .await
            .map_err(db_500)?;
        if actor_level < read_level || actor_level < comment_level {
            return Err(err_json(
                StatusCode::FORBIDDEN,
                "forbidden",
                "You don't have permission to comment on this post.",
            ));
        }
        // 비밀글은 작성자만 — 읽을 수 없는 글에 쓰는 경로를 남기지 않는다
        if is_secret && author_id != Some(actor) {
            return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Post not found."));
        }
        let (cid,): (i64,) = sqlx::query_as(
            "INSERT INTO comments(post_id, user_id, content) VALUES($1,$2,$3) RETURNING id",
        )
        .bind(post_id)
        .bind(actor)
        .bind(content)
        .fetch_one(&state.pool)
        .await
        .map_err(db_500)?;
        emit_event(&state, "comment.created", json!({ "id": cid, "post_id": post_id })).await;
        Ok((StatusCode::CREATED, json!({ "data": { "id": cid } }).to_string()))
    })
    .await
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
/// POST /api/v1/shop/orders (shop:order) — 옵션 없는 상품 주문. 재고 차감은 트랜잭션으로 원자적.
pub async fn create_order(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    headers: axum::http::HeaderMap,
    Json(body): Json<CreateOrder>,
) -> ApiResult {
    require_scope(&auth, "shop:order")?;
    let endpoint = "POST /api/v1/shop/orders";
    let key = idem_key(&headers);
    with_idempotency(&state, auth.client_db_id, endpoint, key, || async {
        let Some(actor) = actor_user_id(&state, &auth).await else {
            return Err(err_json(StatusCode::FORBIDDEN, "no_actor", "Cannot determine the orderer (app mode requires a service member)."));
        };
        if body.items.is_empty() {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Order items are required."));
        }
        if body.orderer_name.trim().is_empty() || body.phone.trim().is_empty() || body.address.trim().is_empty() {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Recipient, contact, and address are required."));
        }

        // 품목 검증 + 도메인 줄 구성 — 읽기 전용 사전 검사. 재고 차감·주문 기록·배송비 규칙은
        // 웹 체크아웃과 같은 PlaceOrderService/리포지토리 트랜잭션이 담당한다(단일 경로, D-035).
        let mut lines: Vec<CartLine> = Vec::with_capacity(body.items.len());
        for it in &body.items {
            let Ok(qty) = Quantity::new(it.qty) else {
                return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Quantity must be at least 1."));
            };
            let prod: Option<(String, i64, bool)> =
                sqlx::query_as("SELECT name, price, is_active FROM shop_products WHERE id = $1")
                    .bind(it.product_id)
                    .fetch_optional(&state.pool)
                    .await
                    .map_err(db_500)?;
            let Some((name, price, active)) = prod else {
                return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Product not found."));
            };
            if !active {
                return Err(err_json(StatusCode::BAD_REQUEST, "unavailable", "This product is not for sale."));
            }
            let (has_opt,): (bool,) =
                sqlx::query_as("SELECT EXISTS(SELECT 1 FROM shop_product_options WHERE product_id = $1 AND is_active)")
                    .bind(it.product_id)
                    .fetch_one(&state.pool)
                    .await
                    .map_err(db_500)?;
            if has_opt {
                return Err(err_json(StatusCode::BAD_REQUEST, "options_unsupported", "Products with options don't support API ordering yet."));
            }
            let Ok(unit_price) = Money::new(price) else {
                return Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Product price error."));
            };
            lines.push(CartLine {
                product_id: it.product_id,
                option_id: None,
                product_name: name,
                option_name: String::new(),
                unit_price,
                qty,
            });
        }
        let Ok(orderer) = OrdererInfo::new(
            &body.orderer_name,
            &body.phone,
            &body.address,
            &body.memo,
            &body.depositor_name,
        ) else {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Recipient, contact, and address are required."));
        };
        let Ok(shipping) = crate::handlers::shop::shipping_policy(&state).await else {
            return Err(err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to look up the shipping policy."));
        };
        let service = PlaceOrderService::new(SqlxShopRepository::new(state.pool.clone()), shipping);
        let order_id = match service.place_lines(actor, lines, orderer).await {
            Ok(Ok(id)) => id,
            Ok(Err(PlaceFailure::OutOfStock(item))) => {
                return Err(err_json(
                    StatusCode::CONFLICT,
                    "out_of_stock",
                    &format!("Insufficient stock: {item}."),
                ));
            }
            Ok(Err(PlaceFailure::EmptyCart)) => {
                return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Order items are required."));
            }
            // 합계가 표현 범위를 넘음 (D-153) — 수량을 줄이면 해결된다
            Ok(Err(PlaceFailure::AmountTooLarge)) => {
                return Err(err_json(
                    StatusCode::BAD_REQUEST,
                    "amount_too_large",
                    "The order total is too large. Reduce the quantity.",
                ));
            }
            // 판매중지 상품·옵션 불일치 (D-138)
            Ok(Err(PlaceFailure::Unavailable)) => {
                return Err(err_json(
                    StatusCode::CONFLICT,
                    "unavailable",
                    "Some items are no longer available for purchase.",
                ));
            }
            Err(e) => return Err(db_500(e)),
        };
        // 응답·웹훅용 주문 정보(주문번호/총액은 유스케이스가 기록한 값을 읽는다 — 방금 생성했으니 반드시 존재)
        let (order_no, total): (String, i64) = sqlx::query_as(
            "SELECT order_no, total FROM shop_orders WHERE id = $1",
        )
        .bind(order_id)
        .fetch_one(&state.pool)
        .await
        .map_err(db_500)?;
        emit_event(&state, "order.created", json!({ "order_id": order_id, "order_no": order_no, "total": total })).await;
        Ok((
            StatusCode::CREATED,
            json!({ "data": { "order_id": order_id, "order_no": order_no, "total": total } }).to_string(),
        ))
    })
    .await
}

/// GET /api/v1/shop/orders/{id} (shop:order) — 본인(주문 귀속 회원) 주문만.
pub async fn order_view(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "shop:order")?;
    let Some(actor) = actor_user_id(&state, &auth).await else {
        return Err(err_json(StatusCode::FORBIDDEN, "no_actor", "Cannot determine the order requester."));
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
    .map_err(db_500)?;
    let Some(order) = order else {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Order not found."));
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
    .map_err(db_500)?;
    Ok(Json(json!({ "data": order, "items": items })).into_response())
}

// ───────────────────── 개발자 경험: OpenAPI + 문서 (Phase 3b) ─────────────────────

/// GET /api/openapi.json — 기계 가독 OpenAPI 3 스펙 (공개). Redoc가 이걸 렌더한다.
pub async fn openapi(State(state): State<AppState>) -> Response {
    let site = &state.config.site_url;
    let scopes = json!({
        "board:read": "Read boards/posts/comments",
        "wiki:read": "Wiki pages/search",
        "shop:read": "Products/categories",
        "search:read": "Unified search",
        "reserve:read": "Reservation events / seat availability",
        "book:read": "Published books (shelf/TOC/section)",
        "board:write": "Create posts/comments (approval required)",
        "shop:order": "Create/read orders (approval required)"
    });

    // 파라미터/응답/본문 헬퍼 — 반복 줄이기
    let p = |name: &str, loc: &str, typ: &str, req: bool, d: &str| {
        json!({ "name": name, "in": loc, "required": req, "description": d, "schema": { "type": typ } })
    };
    let idem = p("Idempotency-Key", "header", "string", false, "Idempotency key (arbitrary string). Repeating a request with the same key returns the original response.");
    let page = p("page", "query", "integer", false, "Page (default 1)");
    let per_page = p("per_page", "query", "integer", false, "Items per page (default 20, max 100)");
    // 오류 응답은 전 엔드포인트 공통 봉투다 — 한 번 정의하고 참조한다 (D-145).
    let err_ref = |desc: &str| {
        json!({ "description": desc, "content": { "application/json": {
            "schema": { "$ref": "#/components/schemas/Error" } } } })
    };
    // 성공 응답에 **실제 구조**를 붙인다. 예전에는 `{"200": {"description": "Success"}}` 뿐이라
    // 기계 가독 스펙에 필드 계약이 아예 없었고, 실질 문서가 HTML `<pre>` 예시 하나였다
    // (그 예시는 게이트 밖이라 이미 틀려 있었다 — `days` 응답 3필드 오기).
    let ok_ref = |schema: &str| {
        json!({ "description": "Success", "content": { "application/json": {
            "schema": { "$ref": format!("#/components/schemas/{schema}") } } } })
    };
    let r_get_of = |schema: &str| {
        json!({
            "200": ok_ref(schema),
            "401": err_ref("Invalid/missing token"),
            "403": err_ref("Insufficient scope"),
            "404": err_ref("Not found"),
            "429": err_ref("Rate limit exceeded")
        })
    };
    let r_get = r_get_of("Envelope");
    let r_post_of = |schema: &str| {
        json!({
            "201": ok_ref(schema),
            "400": err_ref("Bad request"),
            "401": err_ref("Invalid/missing token"),
            "403": err_ref("Insufficient scope"),
            "404": err_ref("Not found"),
            "409": err_ref("Idempotency conflict / insufficient stock"),
            "429": err_ref("Rate limit exceeded")
        })
    };
    let r_post = r_post_of("CreatedId");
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
- `search:read` 통합검색\n- `reserve:read` 예약 회차/좌석 가용성 조회 (D-112)\n- `book:read` 발행된 책 서가/목차/본문 조회 (D-112)\n\
- `board:write` 글·댓글 작성 (관리자 승인 필요)\n- `shop:order` 주문 생성/조회 (관리자 승인 필요)\n\n\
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
            { "name": "Read", "description": "Read public content" },
            { "name": "Write/order", "description": "JSON body · Idempotency-Key recommended" },
            { "name": "Auth", "description": "OAuth2 token issuance/management" }
        ],
        "components": {
            // 응답 스키마 (D-145) — 최소한 **봉투와 공통 오류**는 기계 가독이어야 한다.
            // 엔드포인트별 상세 필드까지 전부 적는 것은 유지보수 비용이 크고 실제와 어긋나기 쉬워,
            // 공통 구조 + 대표 객체만 정의하고 나머지는 `additionalProperties` 로 열어둔다.
            "schemas": {
                "Error": {
                    "type": "object",
                    "required": ["error"],
                    "properties": { "error": {
                        "type": "object",
                        "required": ["code", "message"],
                        "properties": {
                            "code": { "type": "string", "description": "Machine-readable error code" },
                            "message": { "type": "string" }
                        }
                    }}
                },
                "Page": {
                    "type": "object",
                    "properties": {
                        "page": { "type": "integer" },
                        "per_page": { "type": "integer" },
                        "total": { "type": "integer", "description": "Omitted on endpoints without a count" }
                    }
                },
                "Envelope": {
                    "type": "object",
                    "required": ["data"],
                    "description": "All read endpoints wrap their payload in `data`; list endpoints add `page`.",
                    "properties": {
                        "data": { "description": "Object or array depending on the endpoint" },
                        "page": { "$ref": "#/components/schemas/Page" }
                    }
                },
                "CreatedId": {
                    "type": "object",
                    "required": ["data"],
                    "properties": { "data": {
                        "type": "object",
                        "required": ["id"],
                        "properties": { "id": { "type": "integer" } }
                    }}
                }
            },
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
                "tags": ["Read"], "summary": "Board list", "description": "List of public (list level 1) boards.",
                "security": [{ "oauth2": ["board:read"] }], "responses": r_get
            }},
            "/boards/{slug}/posts": {
                "get": {
                    "tags": ["Read"], "summary": "Board post list",
                    "security": [{ "oauth2": ["board:read"] }],
                    "parameters": [ p("slug","path","string",true,"Board slug"), page.clone(), per_page.clone(), p("q","query","string",false,"Title search query"), p("cat","query","string",false,"Exact category filter (D-114)") ],
                    "responses": r_get
                },
                "post": {
                    "tags": ["Write/order"], "summary": "Create post", "description": "The author is the token subject (user/service member).",
                    "security": [{ "oauth2": ["board:write"] }],
                    "parameters": [ p("slug","path","string",true,"Board slug"), idem.clone() ],
                    "requestBody": body(json!(["title","content"]), json!({ "title": {"type":"string"}, "content": {"type":"string","description":"HTML (sanitized server-side)"} })),
                    "responses": r_post
                }
            },
            "/posts/{id}": { "get": {
                "tags": ["Read"], "summary": "Post detail (+comments)",
                "security": [{ "oauth2": ["board:read"] }],
                "parameters": [ p("id","path","integer",true,"Post ID") ], "responses": r_get
            }},
            "/posts/{id}/comments": { "post": {
                "tags": ["Write/order"], "summary": "Create comment",
                "security": [{ "oauth2": ["board:write"] }],
                "parameters": [ p("id","path","integer",true,"Post ID"), idem.clone() ],
                "requestBody": body(json!(["content"]), json!({ "content": {"type":"string"} })),
                "responses": r_post
            }},
            "/wiki/pages": { "get": {
                "tags": ["Read"], "summary": "Wiki page list/search",
                "security": [{ "oauth2": ["wiki:read"] }],
                "parameters": [ p("q","query","string",false,"Title/body search query"), page.clone(), per_page.clone() ], "responses": r_get
            }},
            "/wiki/pages/{title}": { "get": {
                "tags": ["Read"], "summary": "Wiki page",
                "security": [{ "oauth2": ["wiki:read"] }],
                "parameters": [ p("title","path","string",true,"Page title") ], "responses": r_get
            }},
            "/shop/products": { "get": {
                "tags": ["Read"], "summary": "Product list",
                "security": [{ "oauth2": ["shop:read"] }],
                "parameters": [ p("q","query","string",false,"Product name search"), p("category","query","integer",false,"Category ID"), page.clone(), per_page.clone() ], "responses": r_get
            }},
            "/shop/products/{id}": { "get": {
                "tags": ["Read"], "summary": "Product detail",
                "description": "Response is { data (product), rating (avg star 1-5 as float, null if none), review_count, reviews[] }. Each review has id, author, rating, content, created_at.",
                "security": [{ "oauth2": ["shop:read"] }],
                "parameters": [ p("id","path","integer",true,"Product ID") ], "responses": r_get
            }},
            "/shop/orders": { "post": {
                "tags": ["Write/order"], "summary": "Create order", "description": "Products without options. Stock is deducted in a transaction.",
                "security": [{ "oauth2": ["shop:order"] }],
                "parameters": [ idem.clone() ],
                "requestBody": body(
                    json!(["items","orderer_name","phone","address"]),
                    json!({
                        "items": { "type":"array", "description":"Order items", "items": { "type":"object", "required":["product_id","qty"], "properties": { "product_id": {"type":"integer"}, "qty": {"type":"integer","description":"1 or more"} } } },
                        "orderer_name": {"type":"string","description":"Recipient"},
                        "phone": {"type":"string"}, "address": {"type":"string"},
                        "memo": {"type":"string","description":"Delivery request (optional)"},
                        "depositor_name": {"type":"string","description":"Depositor name (defaults to recipient)"}
                    })
                ),
                "responses": r_post
            }},
            "/shop/orders/{id}": { "get": {
                "tags": ["Read"], "summary": "Read order (own)",
                "security": [{ "oauth2": ["shop:order"] }],
                "parameters": [ p("id","path","integer",true,"Order ID") ], "responses": r_get
            }},
            "/search": { "get": {
                "tags": ["Read"], "summary": "Unified search", "description": "Response is { posts, wiki }.",
                "security": [{ "oauth2": ["search:read"] }],
                "parameters": [ p("q","query","string",true,"Search query") ], "responses": r_get
            }},
            "/reserve/events": { "get": {
                "tags": ["Read"], "summary": "List reservation events",
                "description": "Active events with state (open/upcoming/soldout/closed), remaining/total. (D-112)",
                "security": [{ "oauth2": ["reserve:read"] }], "responses": r_get
            }},
            "/reserve/events/{id}/seats": { "get": {
                "tags": ["Read"], "summary": "Seat availability",
                "description": "Seats with confirmed-booking flags. Transient holds are not exposed.",
                "security": [{ "oauth2": ["reserve:read"] }],
                "parameters": [ p("id","path","integer",true,"Event (slot) ID") ], "responses": r_get
            }},
            "/reserve/events/{id}/days": { "get": {
                "tags": ["Read"], "summary": "Per-day occupancy (stay events)",
                "description": "Daily confirmed occupancy for calendar UIs. Range <= 92 days. (D-113)",
                "security": [{ "oauth2": ["reserve:read"] }],
                "parameters": [ p("id","path","integer",true,"Event (slot) ID"),
                                p("from","query","string",false,"Start date (YYYY-MM-DD, default today)"),
                                p("to","query","string",false,"End date (default from+60d)") ],
                "responses": r_get
            }},
            "/books": { "get": {
                "tags": ["Read"], "summary": "Published books shelf",
                "security": [{ "oauth2": ["book:read"] }], "responses": r_get
            }},
            "/books/{id}": { "get": {
                "tags": ["Read"], "summary": "Book cover + node tree (part/chapter/section)",
                "security": [{ "oauth2": ["book:read"] }],
                "parameters": [ p("id","path","integer",true,"Book ID") ], "responses": r_get
            }},
            "/books/{id}/nodes/{node}": { "get": {
                "tags": ["Read"], "summary": "Section content",
                "security": [{ "oauth2": ["book:read"] }],
                "parameters": [ p("id","path","integer",true,"Book ID"), p("node","path","integer",true,"Node ID") ],
                "responses": r_get
            }}
        }
    });
    Json(spec).into_response()
}

// ─────────────────────────────────────────────────────────────
// 헤드리스 읽기 API — reserve·books (D-112). 기존 도메인/애플리케이션 로직 재사용.
// ─────────────────────────────────────────────────────────────

/// 여행형 검색 파라미터 (D-118) — 트랙 A 목록과 동일 의미(filter_cards 공유).
#[derive(Deserialize)]
pub struct EventsQuery {
    #[serde(default)]
    pub q: String,
    pub date: Option<chrono::NaiveDate>,
    pub guests: Option<i64>,
}

/// GET /api/v1/reserve/events?q&date&guests — 활성 회차 목록(상태/잔여/총계).
/// 애플리케이션 계층 `reserve_booking::list_slots` 를 그대로 재사용(서버 렌더 목록과 동일 소스).
pub async fn reserve_events(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(f): Query<EventsQuery>,
) -> ApiResult {
    require_scope(&auth, "reserve:read")?;
    let cards = crate::application::reserve_booking::list_slots(&state)
        .await
        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to list events."))?;
    let cards = crate::application::reserve_booking::filter_cards(
        cards,
        &f.q,
        f.date,
        f.guests.unwrap_or(1).max(1),
    );
    Ok(Json(json!({ "data": cards })).into_response())
}

/// GET /api/v1/reserve/events/{id}/seats — 좌석 목록 + 예매여부(공개 가용성).
/// 확정 예매(bookings.status='confirmed')만 booked=true. 세션/Redis 홀드는 공개 API에서 제외.
pub async fn reserve_seats(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "reserve:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct S {
        seat_no: String,
        booked: bool,
    }
    let rows = sqlx::query_as::<_, S>(
        "SELECT s.seat_no,
                EXISTS(SELECT 1 FROM bookings b
                       WHERE b.slot_id = s.slot_id AND b.seat_no = s.seat_no AND b.status='confirmed') AS booked
         FROM reservation_seats s WHERE s.slot_id = $1 ORDER BY s.seat_no",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    // 등급별 가격 (D-118, 가산 확장) — 좌석별 price + 등급 맵. 등급가 없으면 기본가/빈 맵.
    let base: i64 = sqlx::query_scalar("SELECT price FROM reservation_slots WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await
        .map_err(db_500)?
        .unwrap_or(0);
    let grades: std::collections::HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT grade, price FROM reservation_grades WHERE slot_id = $1",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?
    .into_iter()
    .collect();
    let data: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|s| {
            json!({
                "seat_no": s.seat_no,
                "booked": s.booked,
                "price": crate::domain::reservation::seat_price(&s.seat_no, &grades, base),
            })
        })
        .collect();
    Ok(Json(json!({ "data": data, "grades": grades, "base_price": base })).into_response())
}

/// GET /api/v1/reserve/events/{id}/days?from&to — 기간형(숙박) 일자별 점유 (D-113).
/// 헤드리스 달력용. 범위는 최대 92일로 제한(과도 조회 방지).
#[derive(Deserialize)]
pub struct DaysQuery {
    pub from: Option<chrono::NaiveDate>,
    pub to: Option<chrono::NaiveDate>,
}

pub async fn reserve_days(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Query(q): Query<DaysQuery>,
) -> ApiResult {
    require_scope(&auth, "reserve:read")?;
    let Some(slot) = crate::application::reserve_booking::slot(&state, id)
        .await
        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to load event."))?
    else {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Event not found."));
    };
    let from = q.from.unwrap_or_else(|| crate::application::reserve_booking::today_in(state.config.timezone()));
    let to = q.to.unwrap_or(from + chrono::Duration::days(60));
    if to < from || (to - from).num_days() > 92 {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Range must be within 92 days."));
    }
    let days = crate::application::reserve_booking::stay_days(&state, slot.id, from, to)
        .await
        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to load days."))?;
    Ok(Json(json!({ "data": days, "capacity": slot.capacity, "kind": slot.kind })).into_response())
}

/// GET /api/v1/books — 공개 서가(읽을 수 있는 절 수 포함). books.rs `shelf` 쿼리 재사용.
pub async fn books_shelf(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
) -> ApiResult {
    require_scope(&auth, "book:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct B {
        id: i64,
        title: String,
        genre: String,
        logline: String,
        readable: i64,
        total: i64,
    }
    // 공개 조건은 리더(D-108 2단계)와 동일 — 발행(published)된 책만 노출한다.
    let mut rows = sqlx::query_as::<_, B>(
        "SELECT p.id, p.title, p.genre, p.logline, 0::bigint AS readable,
             (SELECT COUNT(*) FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section') AS total
         FROM book_projects p WHERE p.status = 'published' ORDER BY p.id DESC",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    // 읽을 수 있는 절 수는 **리더와 같은 규칙**으로 센다 (D-149) — 예전에는 "본문 있는 절"을
    // 그대로 세서, 검토 필요·미완성 절까지 공개분으로 광고했다.
    for b in &mut rows {
        b.readable = public_readable_nodes(&state, b.id).await?.len() as i64;
    }
    Ok(Json(json!({ "data": rows })).into_response())
}

/// 익명 API 독자에게 공개되는 절 id 집합 — 리더(`/books/{id}`)와 **같은 규칙** (D-149).
///
/// 규칙을 두 번 적으면 한쪽만 고쳐진다. 판정은 도메인 함수 하나
/// ([`crate::book::readable_for_viewer`])가 하고, 여기서는 입력만 모은다.
async fn public_readable_nodes(
    state: &AppState,
    project_id: i64,
) -> std::result::Result<std::collections::HashSet<i64>, Response> {
    let upto: Option<i64> =
        sqlx::query_scalar("SELECT published_upto FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(db_500)?
            .flatten();
    let rows: Vec<(i64, bool, String)> = sqlx::query_as(
        "SELECT id, content <> '', status FROM book_nodes
         WHERE project_id=$1 AND kind='section' ORDER BY order_index, id",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    let sections: Vec<crate::book::ReaderSection> = rows
        .into_iter()
        .map(|(id, has_body, status)| crate::book::ReaderSection { id, has_body, status })
        .collect();
    Ok(crate::book::readable_for_viewer(&sections, false, upto).into_iter().collect())
}

/// GET /api/v1/books/{id} — 표지 + 노드 트리(권/장/절).
pub async fn book_detail(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "book:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct P {
        id: i64,
        title: String,
        genre: String,
        logline: String,
    }
    // 발행된 책만 (리더와 동일 공개 조건, D-108 2단계)
    let proj = sqlx::query_as::<_, P>(
        "SELECT id, title, genre, logline FROM book_projects WHERE id=$1 AND status='published'",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some(proj) = proj else {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Book not found."));
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct N {
        id: i64,
        kind: String,
        title: String,
        depth: i64,
        has_content: bool,
    }
    let mut nodes = sqlx::query_as::<_, N>(
        "SELECT id, kind, title, depth, (content <> '') AS has_content
         FROM book_nodes WHERE project_id=$1 ORDER BY order_index, id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    // 본문 유무는 **공개 규칙 기준**으로 답한다 (D-149) — 클라이언트는 이 값으로 링크를 그리므로
    // 실제로는 404 가 나는 절을 "읽을 수 있음"으로 표시하면 안 된다.
    let readable = public_readable_nodes(&state, id).await?;
    for n in &mut nodes {
        if n.kind == "section" {
            n.has_content = readable.contains(&n.id);
        }
    }
    Ok(Json(json!({ "data": proj, "nodes": nodes })).into_response())
}

/// GET /api/v1/books/{id}/nodes/{node} — 절 본문.
pub async fn book_node(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path((id, node)): Path<(i64, i64)>,
) -> ApiResult {
    require_scope(&auth, "book:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct C {
        id: i64,
        title: String,
        kind: String,
        content: String,
    }
    // 발행된 책의 노드만 (리더와 동일 공개 조건, D-108 2단계)
    let row = sqlx::query_as::<_, C>(
        "SELECT n.id, n.title, n.kind, n.content FROM book_nodes n
         JOIN book_projects p ON p.id = n.project_id
         WHERE n.id=$1 AND n.project_id=$2 AND p.status='published'",
    )
    .bind(node)
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    // 발행됐어도 **공개 구간 밖의 절**은 없는 것으로 답한다 (D-149).
    if let Some(c) = &row {
        if c.kind == "section" && !public_readable_nodes(&state, id).await?.contains(&c.id) {
            return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Section not found."));
        }
    }
    match row {
        Some(c) => Ok(Json(json!({ "data": c })).into_response()),
        None => Err(err_json(StatusCode::NOT_FOUND, "not_found", "Node not found.")),
    }
}

