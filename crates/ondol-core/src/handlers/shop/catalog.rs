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
    /// 누적 판매 수량 — 인기순 정렬의 기준이자 목록 표시용.
    sold: i64,
}

#[derive(Deserialize)]
pub struct ShopListParams {
    pub category: Option<i64>,
    pub q: Option<String>,
    pub page: Option<i64>,
    /// 정렬 키 (D-239) — `new`(기본) `popular` `price_asc` `price_desc`
    pub sort: Option<String>,
}

/// 목록 정렬 키 → `ORDER BY` 절 (D-239).
///
/// **화이트리스트다.** 쿼리 파라미터가 SQL 문자열에 닿는 길을 아예 만들지 않는다 —
/// 정렬은 사용자 입력을 SQL 로 흘려보내기 가장 쉬운 자리다.
/// 모르는 값은 기본값으로 떨어진다(에러가 아니다 — 링크를 손으로 고친 사람에게
/// 500 을 주는 것보다 목록을 보여 주는 편이 낫다).
///
/// 기본이 `p.created_at DESC` 인 이유: 예전에는 `p.id DESC` 였는데 그건 등록 시각의
/// **대용품**일 뿐이라, 시드나 이관으로 데이터를 넣으면 id 순서와 등록 시각이 어긋난다.
/// 실제로 데모 시드에서 홈("새로 들어온 것")과 목록의 순서가 정반대가 됐다.
pub fn sort_clause(key: &str) -> &'static str {
    match key {
        // 팔린 수가 같으면 후기 수로 가른다 — 아직 아무것도 안 팔린 상점에서도 순서가 생긴다
        "popular" => "sold DESC, review_count DESC, p.id DESC",
        "price_asc" => "p.price ASC, p.id DESC",
        "price_desc" => "p.price DESC, p.id DESC",
        _ => "p.created_at DESC, p.id DESC",
    }
}

/// 정렬 키를 알려진 값으로 정규화한다 — 템플릿이 활성 버튼을 표시할 때 쓴다.
pub fn sort_key(raw: Option<&str>) -> &'static str {
    match raw.unwrap_or("") {
        "popular" => "popular",
        "price_asc" => "price_asc",
        "price_desc" => "price_desc",
        _ => "new",
    }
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
    let sort = sort_key(params.sort.as_deref());
    let base = format!(
        r#"
        SELECT p.id, p.name, p.price, p.summary, p.image, c.name AS category_name,
               CASE WHEN EXISTS (SELECT 1 FROM shop_product_options o WHERE o.product_id = p.id AND o.is_active)
                    THEN (SELECT COALESCE(SUM(o.stock), 0) FROM shop_product_options o WHERE o.product_id = p.id AND o.is_active)
                    ELSE p.stock END::BIGINT AS effective_stock,
               (SELECT AVG(r.rating)::FLOAT8 FROM shop_reviews r WHERE r.product_id = p.id) AS rating,
               (SELECT COUNT(*) FROM shop_reviews r WHERE r.product_id = p.id) AS review_count,
               (SELECT COALESCE(SUM(i.qty), 0)::BIGINT FROM shop_order_items i
                  JOIN shop_orders so ON so.id = i.order_id
                 WHERE i.product_id = p.id AND so.status <> 'canceled') AS sold
        FROM shop_products p LEFT JOIN shop_categories c ON c.id = p.category_id
        WHERE p.is_active AND ($1 = '' OR p.name ILIKE $2)
          AND ($3::BIGINT IS NULL OR p.category_id = $3)
        ORDER BY {} LIMIT $4 OFFSET $5"#,
        // 사용자 입력이 아니라 화이트리스트가 고른 상수 문자열이다 (sort_clause)
        sort_clause(sort)
    );
    let products = sqlx::query_as::<_, ProductRow>(&base)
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
    ctx.insert("sort", &sort);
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

#[cfg(test)]
mod tests {
    use super::{sort_clause, sort_key};

    #[test]
    fn sort_is_a_whitelist_not_a_passthrough() {
        // 아는 값만 자기 절을 얻는다
        assert_eq!(sort_key(Some("popular")), "popular");
        assert_eq!(sort_key(Some("price_asc")), "price_asc");
        // 모르는 값·없는 값·**주입 시도**는 전부 기본값으로 떨어진다
        for hostile in ["", "id", "p.name; DROP TABLE shop_products--", "1) OR 1=1--"] {
            assert_eq!(sort_key(Some(hostile)), "new", "{hostile}");
        }
        assert_eq!(sort_key(None), "new");

        // 어떤 입력이 와도 ORDER BY 에 들어가는 것은 우리가 쓴 상수 네 개뿐이다
        let known: Vec<&str> = ["new", "popular", "price_asc", "price_desc"]
            .iter()
            .map(|k| sort_clause(k))
            .collect();
        assert!(known.iter().all(|c| !c.contains(';')), "절에 문장 구분자가 있으면 안 된다");
        assert_eq!(sort_clause("p.name; DROP TABLE x--"), sort_clause("new"));
    }

    #[test]
    fn default_sort_is_registration_time_not_id() {
        // id 역순은 등록 시각의 대용품일 뿐이다 — 시드·이관으로 넣으면 둘이 어긋난다.
        // 실제로 데모 시드에서 홈("새로 들어온 것")과 목록의 순서가 정반대가 됐다.
        assert!(sort_clause("new").starts_with("p.created_at DESC"));
    }
}
