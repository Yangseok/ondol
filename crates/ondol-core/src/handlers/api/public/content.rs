//! 공개 읽기 API — 게시판·글·위키·상품·통합검색 (D-057/D-112, D-160 분해).
//!
//! 앱 토큰은 **비로그인 주체**라 공개 레벨(`PUBLIC_LEVEL`) 콘텐츠만 본다.
//! 비밀글·비밀댓글은 존재만 알리고 내용은 비운다 (D-142).

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;

use crate::AppState;
use super::super::*;
use super::{paging, PageQuery, PUBLIC_LEVEL};

pub async fn boards(State(state): State<AppState>, Extension(auth): Extension<ApiAuth>) -> ApiResult {
    require_scope(&auth, "board:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct Board { id: i64, slug: String, name: String, description: String }
    let rows = sqlx::query_as::<_, Board>(
        "SELECT id, slug, name, description FROM boards WHERE list_level <= $1 AND audience = 'site' ORDER BY id",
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
         WHERE b.slug=$1 AND b.list_level<=$2 AND b.audience='site' AND NOT p.is_secret AND NOT p.is_draft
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
         WHERE b.slug=$1 AND b.list_level<=$2 AND b.audience='site' AND NOT p.is_secret AND NOT p.is_draft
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
         WHERE p.id=$1 AND b.list_level<=$2 AND b.audience='site' AND NOT p.is_secret AND NOT p.is_draft",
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

#[cfg(feature = "wiki")]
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

#[cfg(feature = "wiki")]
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

#[cfg(feature = "shop")]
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

#[cfg(feature = "shop")]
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
    // 예전에는 `reviews.len()`(= LIMIT 30 으로 잘린 **페이지 길이**)이었다 (D-165).
    // 후기가 30개를 넘는 순간 "30개"에서 멈춰, 클라이언트가 페이지네이션 여부를 판단할 수 없었다.
    let (review_count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM shop_reviews WHERE product_id = $1")
            .bind(id)
            .fetch_one(&state.pool)
            .await
            .map_err(db_500)?;
    Ok(Json(json!({
        "data": p,
        "rating": rating,
        "review_count": review_count,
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
         WHERE b.list_level<=$1 AND b.audience='site' AND NOT p.is_secret AND NOT p.is_draft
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
