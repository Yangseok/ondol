//! 상품 목록·상세 (D-032/D-033, D-162 분해).
//!
//! 옵션이 있는 상품은 재고를 **옵션 단위**로 관리한다(없으면 상품 단위) — 목록의 잔여
//! 표시가 `effective_stock` 인 이유다. 판매중지 옵션은 지우지 않고 숨긴다 (D-141).

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::handlers::{page_context, render, ui_lang};
use crate::AppState;

use super::{cart_count, cart_owner, PER_PAGE};

// ----- 상품 목록 / 상세 -----

#[derive(Serialize, sqlx::FromRow)]
struct ProductRow {
    id: i64,
    name: String,
    price: i64,
    effective_stock: i64,
    summary: String,
    image: String,
    category_name: Option<String>,
    rating: Option<f64>,
    review_count: i64,
}

#[derive(Deserialize)]
pub struct ShopListParams {
    pub category: Option<i64>,
    pub q: Option<String>,
    pub page: Option<i64>,
}

/// GET /shop — 상품 목록 (카테고리 탭 + 검색 + 페이지네이션)
pub async fn list(
    State(state): State<AppState>,
    session: Session,
    Query(params): Query<ShopListParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let categories: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, name FROM shop_categories ORDER BY sort_order, id",
    )
    .fetch_all(&state.pool)
    .await?;

    let page = params.page.unwrap_or(1).max(1);
    let q = params.q.as_deref().unwrap_or("").trim().to_string();
    let pattern = format!("%{q}%");
    // 옵션이 있는 상품은 옵션 재고 합으로 품절을 판정한다
    let base = r#"
        SELECT p.id, p.name, p.price, p.summary, p.image, c.name AS category_name,
               CASE WHEN EXISTS (SELECT 1 FROM shop_product_options o WHERE o.product_id = p.id AND o.is_active)
                    THEN (SELECT COALESCE(SUM(o.stock), 0) FROM shop_product_options o WHERE o.product_id = p.id AND o.is_active)
                    ELSE p.stock END::BIGINT AS effective_stock,
               (SELECT AVG(r.rating)::FLOAT8 FROM shop_reviews r WHERE r.product_id = p.id) AS rating,
               (SELECT COUNT(*) FROM shop_reviews r WHERE r.product_id = p.id) AS review_count
        FROM shop_products p LEFT JOIN shop_categories c ON c.id = p.category_id
        WHERE p.is_active AND ($1 = '' OR p.name ILIKE $2)
          AND ($3::BIGINT IS NULL OR p.category_id = $3)
        ORDER BY p.id DESC LIMIT $4 OFFSET $5"#;
    let products = sqlx::query_as::<_, ProductRow>(base)
        .bind(&q)
        .bind(&pattern)
        .bind(params.category)
        .bind(PER_PAGE)
        .bind((page - 1) * PER_PAGE)
        .fetch_all(&state.pool)
        .await?;
    let total_count: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM shop_products p
           WHERE p.is_active AND ($1 = '' OR p.name ILIKE $2)
             AND ($3::BIGINT IS NULL OR p.category_id = $3)"#,
    )
    .bind(&q)
    .bind(&pattern)
    .bind(params.category)
    .fetch_one(&state.pool)
    .await?;

    let owner = cart_owner(&session, &user).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("categories", &categories);
    ctx.insert("products", &products);
    ctx.insert("current_category", &params.category);
    ctx.insert("q", &q);
    ctx.insert("page", &page);
    ctx.insert("total_pages", &((total_count + PER_PAGE - 1) / PER_PAGE).max(1));
    ctx.insert("cart_count", &cart_count(&state, &owner).await?);
    // SEO (D-042): 상점 목록 canonical(필터/페이지 무관 정리 URL) — og 제목도 UI 언어 (D-093 후속)
    ctx.insert("og_title", &crate::i18n::translate(&ui_lang(&state, &session).await, "shop.title"));
    ctx.insert("og_url", &format!("{}/shop", state.config.site_url));
    Ok(render(&state, "shop/list.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ItemParams {
    pub error: Option<String>,
    pub msg: Option<String>,
}

/// GET /shop/item/{id} — 상품 상세 (옵션 + 후기)
pub async fn item(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(params): Query<ItemParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    #[derive(Serialize, sqlx::FromRow)]
    struct Detail {
        id: i64,
        name: String,
        price: i64,
        stock: i64,
        summary: String,
        content: String,
        image: String,
        category_name: Option<String>,
    }
    let Some(product) = sqlx::query_as::<_, Detail>(
        r#"SELECT p.id, p.name, p.price, p.stock, p.summary, p.content, p.image, c.name AS category_name
           FROM shop_products p LEFT JOIN shop_categories c ON c.id = p.category_id
           WHERE p.id = $1 AND p.is_active"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(Redirect::to("/shop").into_response());
    };

    #[derive(Serialize, sqlx::FromRow)]
    struct OptionRow {
        id: i64,
        name: String,
        extra_price: i64,
        stock: i64,
    }
    let options = sqlx::query_as::<_, OptionRow>(
        "SELECT id, name, extra_price, stock FROM shop_product_options WHERE product_id = $1 AND is_active ORDER BY sort_order, id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let in_stock = if options.is_empty() {
        product.stock > 0
    } else {
        options.iter().any(|o| o.stock > 0)
    };

    // 후기 (D-033)
    #[derive(Serialize, sqlx::FromRow)]
    struct ReviewRow {
        id: i64,
        user_id: i64,
        nickname: String,
        rating: i64,
        content: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let reviews = sqlx::query_as::<_, ReviewRow>(
        r#"SELECT r.id, r.user_id, u.nickname, r.rating, r.content, r.created_at
           FROM shop_reviews r JOIN users u ON u.id = r.user_id
           WHERE r.product_id = $1 ORDER BY r.id DESC LIMIT 30"#,
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let rating_avg: Option<f64> =
        sqlx::query_scalar("SELECT AVG(rating)::FLOAT8 FROM shop_reviews WHERE product_id = $1")
            .bind(id)
            .fetch_one(&state.pool)
            .await?;
    // 후기 작성 자격: 구매 확정(paid/shipping/done) 이력 + 미작성
    let can_review = if let Some(u) = &user {
        let purchased: Option<(i64,)> = sqlx::query_as(
            r#"SELECT i.id FROM shop_order_items i JOIN shop_orders o ON o.id = i.order_id
               WHERE i.product_id = $1 AND o.user_id = $2 AND o.status IN ('paid','shipping','done')
               LIMIT 1"#,
        )
        .bind(id)
        .bind(u.id)
        .fetch_optional(&state.pool)
        .await?;
        let reviewed: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM shop_reviews WHERE product_id = $1 AND user_id = $2")
                .bind(id)
                .bind(u.id)
                .fetch_optional(&state.pool)
                .await?;
        purchased.is_some() && reviewed.is_none()
    } else {
        false
    };

    let owner = cart_owner(&session, &user).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("product", &product);
    ctx.insert("site_url", &state.config.site_url);
    ctx.insert("options", &options);
    ctx.insert("in_stock", &in_stock);
    ctx.insert("reviews", &reviews);
    ctx.insert("rating_avg", &rating_avg);
    ctx.insert("can_review", &can_review);
    ctx.insert("cart_count", &cart_count(&state, &owner).await?);
    if params.error.as_deref() == Some("option") {
        ctx.insert(
            "error",
            &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "shop.err.option"),
        );
    }
    if params.msg.as_deref() == Some("review") {
        ctx.insert(
            "message",
            &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "shop.msg.review"),
        );
    }
    // SEO (D-041): OG/Twitter 공용 메타 + Product/BreadcrumbList JSON-LD
    let site_url = &state.config.site_url;
    let canonical = format!("{site_url}/shop/item/{}", product.id);
    let og_image = if product.image.is_empty() {
        String::new()
    } else {
        format!("{site_url}/uploads/{}", product.image)
    };
    ctx.insert("og_title", &product.name);
    ctx.insert("og_desc", &product.summary);
    ctx.insert("og_type", "product");
    ctx.insert("og_url", &canonical);
    ctx.insert("og_image", &og_image);

    let mut prod = serde_json::json!({
        "@type": "Product",
        "name": product.name,
        "url": canonical,
        "offers": {
            "@type": "Offer",
            "price": product.price,
            "priceCurrency": "KRW",
            "url": canonical,
            "availability": if in_stock { "https://schema.org/InStock" } else { "https://schema.org/OutOfStock" },
        },
    });
    if !product.summary.is_empty() {
        prod["description"] = product.summary.clone().into();
    }
    if !og_image.is_empty() {
        prod["image"] = og_image.clone().into();
    }
    if let Some(avg) = rating_avg {
        if !reviews.is_empty() {
            prod["aggregateRating"] = serde_json::json!({
                "@type": "AggregateRating",
                "ratingValue": (avg * 10.0).round() / 10.0,
                "reviewCount": reviews.len(),
            });
        }
    }
    let breadcrumb = serde_json::json!({
        "@type": "BreadcrumbList",
        "itemListElement": [
            { "@type": "ListItem", "position": 1, "name": crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "shop.title"), "item": format!("{site_url}/shop") },
            { "@type": "ListItem", "position": 2, "name": product.name, "item": canonical },
        ],
    });
    let graph = serde_json::json!({ "@context": "https://schema.org", "@graph": [prod, breadcrumb] });
    ctx.insert("jsonld", &crate::seo::ld_json(&graph));

    Ok(render(&state, "shop/item.html", &ctx)?.into_response())
}
