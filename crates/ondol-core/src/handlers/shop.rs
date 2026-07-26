//! 상점 (D-032 MVP → D-033 운영화): 상품(옵션)/장바구니/무통장 주문/후기.
//! - 장바구니는 비회원도 가능 (owner_key = "u:{user_id}" 또는 "s:{visitor_id}"),
//!   로그인 시 비회원 장바구니가 회원 것으로 병합된다 (user::login → merge_guest_cart)
//! - 옵션이 있는 상품은 재고를 옵션 단위로 관리한다 (없으면 상품 단위)
//! - 주문은 회원 전용, 무통장입금(입금자명 기록). 배송비는 설정(shop_ship_fee,
//!   shop_free_ship_threshold)으로 계산해 주문에 스냅샷
//! - 재고는 조건부 UPDATE(stock >= qty)로 차감 — 동시 주문에도 음수 불가
//! - 후기는 구매 확정(paid/shipping/done) 회원만, 상품당 1개

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::{page_context, render};
use crate::application::order_status::CancelOrderService;
use crate::application::place_order::{PlaceFailure, PlaceOrderService};
use crate::auth::{current_user, CurrentUser};
use crate::domain::access::Capability;
use crate::domain::shop::{Money, OrdererInfo, ShippingPolicy};
use crate::error::Result;
use crate::handlers::guard;
use crate::infrastructure::order_repository::SeaOrmOrderRepository;
use crate::infrastructure::shop_repository::SqlxShopRepository;
use crate::AppState;

/// 주문 상태 id — 표시명은 i18n 카탈로그 `shop.status.*` (D-093)
pub const STATUS_IDS: [&str; 5] = ["pending", "paid", "shipping", "done", "cancelled"];

const PER_PAGE: i64 = 20;

/// 주문 상태 표시명 (요청 언어로 번역, D-093)
pub fn status_label(lang: &str, status: &str) -> String {
    let key = if STATUS_IDS.contains(&status) {
        format!("shop.status.{status}")
    } else {
        "shop.status.unknown".to_string()
    };
    crate::i18n::translate(lang, &key)
}

/// 장바구니 소유 키: 회원은 "u:{id}", 비회원은 세션 visitor_id 기반 "s:{uuid}"
async fn cart_owner(session: &Session, user: &Option<CurrentUser>) -> Result<String> {
    if let Some(u) = user {
        return Ok(format!("u:{}", u.id));
    }
    let vid: String = match session.get::<String>("visitor_id").await? {
        Some(v) => v,
        None => {
            let v = uuid::Uuid::new_v4().to_string();
            session.insert("visitor_id", &v).await?;
            v
        }
    };
    Ok(format!("s:{vid}"))
}

/// 로그인 성공 시 비회원 장바구니를 회원 장바구니로 병합한다 (D-033, user::login에서 호출)
pub async fn merge_guest_cart(state: &AppState, session: &Session, user_id: i64) -> Result<()> {
    let Some(vid) = session.get::<String>("visitor_id").await? else {
        return Ok(());
    };
    let guest = format!("s:{vid}");
    let member = format!("u:{user_id}");
    // 옮기기와 비우기를 **한 문장으로** (D-153). 예전에는 INSERT 커밋 후 DELETE 가 따로라,
    // 사이에서 실패하면 게스트 장바구니가 그대로 남았다. `merge_guest_cart` 는 **매 로그인마다**
    // 호출되고 `visitor_id` 는 세션에 남으므로, 다시 로그인할 때마다 같은 수량이 합산돼
    // 999까지 불어난다 — 사용자는 담은 적 없는 수량을 결제하게 된다.
    // 게스트 행을 지우면서 그 결과를 그대로 회원 장바구니에 넣는다(CTE 한 문장 = 원자적).
    sqlx::query(
        r#"WITH moved AS (
               DELETE FROM shop_cart WHERE owner_key = $2
               RETURNING product_id, option_id, qty
           )
           INSERT INTO shop_cart (owner_key, product_id, option_id, qty)
           SELECT $1, product_id, option_id, qty FROM moved
           ON CONFLICT (owner_key, product_id, COALESCE(option_id, 0))
           DO UPDATE SET qty = LEAST(shop_cart.qty + EXCLUDED.qty, 999)"#,
    )
    .bind(&member)
    .bind(&guest)
    .execute(&state.pool)
    .await?;
    Ok(())
}

async fn cart_count(state: &AppState, owner: &str) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT COALESCE(SUM(qty), 0)::BIGINT FROM shop_cart WHERE owner_key = $1")
        .bind(owner)
        .fetch_one(&state.pool)
        .await?)
}

/// 배송비 계산 (D-033): 기본 배송비 shop_ship_fee, shop_free_ship_threshold(>0) 이상 구매 시 무료
async fn ship_fee_for(state: &AppState, subtotal: i64) -> Result<i64> {
    let fee: i64 = super::setting_value(state, "shop_ship_fee", "0").await?.parse().unwrap_or(0);
    let threshold: i64 = super::setting_value(state, "shop_free_ship_threshold", "0")
        .await?
        .parse()
        .unwrap_or(0);
    Ok(if fee <= 0 || (threshold > 0 && subtotal >= threshold) { 0 } else { fee })
}

/// 주문 상태 알림 (D-033): 회원 주문에만 발송 — 기존 알림함(/notifications)을 사용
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
    ctx.insert("og_title", &crate::i18n::translate(&super::ui_lang(&state, &session).await, "shop.title"));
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

// ----- 장바구니 -----

#[derive(Deserialize)]
pub struct CartAddForm {
    pub product_id: i64,
    pub option_id: Option<i64>,
    pub qty: Option<i64>,
}

/// POST /shop/cart — 장바구니 담기 (이미 있으면 수량 합산, 옵션 상품은 옵션 필수)
pub async fn cart_add(
    State(state): State<AppState>,
    session: Session,
    axum::Form(form): axum::Form<CartAddForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let owner = cart_owner(&session, &user).await?;
    let qty = form.qty.unwrap_or(1).clamp(1, 999);
    let exists: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM shop_products WHERE id = $1 AND is_active")
            .bind(form.product_id)
            .fetch_optional(&state.pool)
            .await?;
    if exists.is_none() {
        return Ok(Redirect::to("/shop"));
    }
    // 옵션 검증: 옵션이 있는 상품은 해당 상품의 옵션이어야 하고, 없으면 선택 강제
    let option_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM shop_product_options WHERE product_id = $1 AND is_active")
            .bind(form.product_id)
            .fetch_one(&state.pool)
            .await?;
    let option_id = if option_count > 0 {
        let Some(oid) = form.option_id else {
            return Ok(Redirect::to(&format!("/shop/item/{}?error=option", form.product_id)));
        };
        let valid: Option<(i64,)> = sqlx::query_as(
            "SELECT id FROM shop_product_options WHERE id = $1 AND product_id = $2 AND is_active",
        )
        .bind(oid)
        .bind(form.product_id)
        .fetch_optional(&state.pool)
        .await?;
        if valid.is_none() {
            return Ok(Redirect::to(&format!("/shop/item/{}?error=option", form.product_id)));
        }
        Some(oid)
    } else {
        None
    };
    sqlx::query(
        r#"INSERT INTO shop_cart (owner_key, product_id, option_id, qty) VALUES ($1, $2, $3, $4)
           ON CONFLICT (owner_key, product_id, COALESCE(option_id, 0))
           DO UPDATE SET qty = LEAST(shop_cart.qty + $4, 999)"#,
    )
    .bind(&owner)
    .bind(form.product_id)
    .bind(option_id)
    .bind(qty)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/shop/cart"))
}

#[derive(Serialize, sqlx::FromRow)]
struct CartRow {
    id: i64,
    product_id: i64,
    option_id: Option<i64>,
    name: String,
    option_name: String,
    price: i64,
    stock: i64,
    image: String,
    qty: i64,
    subtotal: i64,
    /// 주문 불가 여부 (D-138) — 판매중지됐거나, 옵션이 생긴 상품을 옵션 없이 담아둔 경우.
    /// 표시만 담당하고 실제 차단은 주문 트랜잭션(`place_tx`)이 한다.
    unavailable: bool,
}

/// 장바구니 행 (옵션 인지: 단가 = 상품가 + 옵션 추가금, 재고 = 옵션 재고 우선)
async fn cart_rows(state: &AppState, owner: &str) -> Result<Vec<CartRow>> {
    Ok(sqlx::query_as::<_, CartRow>(
        r#"SELECT c.id, p.id AS product_id, c.option_id, p.name,
                  COALESCE(o.name, '') AS option_name,
                  (p.price + COALESCE(o.extra_price, 0)) AS price,
                  COALESCE(o.stock, p.stock) AS stock,
                  p.image, c.qty,
                  ((p.price + COALESCE(o.extra_price, 0)) * c.qty) AS subtotal,
                  (NOT p.is_active
                   OR (c.option_id IS NULL
                       AND EXISTS(SELECT 1 FROM shop_product_options x WHERE x.product_id = p.id AND x.is_active))
                   OR (c.option_id IS NOT NULL AND NOT COALESCE(o.is_active, false))
                  ) AS unavailable
           FROM shop_cart c
           JOIN shop_products p ON p.id = c.product_id
           LEFT JOIN shop_product_options o ON o.id = c.option_id
           WHERE c.owner_key = $1 ORDER BY c.id"#,
    )
    .bind(owner)
    .fetch_all(&state.pool)
    .await?)
}

#[derive(Deserialize)]
pub struct CartPageParams {
    pub error: Option<String>,
    /// 재고 부족 품목명 (D-153) — 안내 문구의 `{item}` 자리에 들어간다.
    #[serde(default)]
    pub item: Option<String>,
}

/// GET /shop/cart — 장바구니
pub async fn cart_page(
    State(state): State<AppState>,
    session: Session,
    Query(params): Query<CartPageParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let owner = cart_owner(&session, &user).await?;
    let rows = cart_rows(&state, &owner).await?;
    let subtotal: i64 = rows.iter().map(|r| r.subtotal).sum();
    let ship_fee = ship_fee_for(&state, subtotal).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("items", &rows);
    ctx.insert("subtotal", &subtotal);
    ctx.insert("ship_fee", &ship_fee);
    ctx.insert("total", &(subtotal + ship_fee));
    ctx.insert("cart_count", &rows.iter().map(|r| r.qty).sum::<i64>());
    // 주문 실패 안내 — 재고 부족과 판매중지/옵션 불일치를 구분한다 (D-138)
    if let Some(key) = match params.error.as_deref() {
        Some("stock") => Some("shop.err.stock"),
        Some("unavailable") => Some("shop.err.unavailable"),
        Some("too_large") => Some("shop.err.too_large"), // D-153: 합계가 표현 범위를 넘음
        _ => None,
    } {
        // 재고 부족은 **어느 품목인지** 넣어 준다 (D-153). 품목명이 없으면(구버전 링크)
        // 자리표시자를 지워 예전 문장 그대로 읽히게 한다.
        let msg = crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, key)
            .replace("{item}", params.item.as_deref().unwrap_or("").trim());
        ctx.insert("error", &msg);
    }
    Ok(render(&state, "shop/cart.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct CartQtyForm {
    pub qty: i64,
}

/// POST /shop/cart/{id}/update — 수량 변경 (본인 소유만)
pub async fn cart_update(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<CartQtyForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let owner = cart_owner(&session, &user).await?;
    sqlx::query("UPDATE shop_cart SET qty = $1 WHERE id = $2 AND owner_key = $3")
        .bind(form.qty.clamp(1, 999))
        .bind(id)
        .bind(&owner)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/shop/cart"))
}

/// POST /shop/cart/{id}/delete — 항목 삭제 (본인 소유만)
pub async fn cart_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let owner = cart_owner(&session, &user).await?;
    sqlx::query("DELETE FROM shop_cart WHERE id = $1 AND owner_key = $2")
        .bind(id)
        .bind(&owner)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/shop/cart"))
}

// ----- 주문 -----

/// GET /shop/checkout — 주문서 작성 (회원 전용)
pub async fn checkout_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
    let owner = format!("u:{}", user.id);
    let rows = cart_rows(&state, &owner).await?;
    if rows.is_empty() {
        return Ok(Redirect::to("/shop/cart").into_response());
    }
    let subtotal: i64 = rows.iter().map(|r| r.subtotal).sum();
    let ship_fee = ship_fee_for(&state, subtotal).await?;
    let bank = super::setting_value(&state, "shop_bank_account", "").await?;
    // 활성 결제수단 (D-117) — 1개면 라디오 미노출(템플릿), 0개면 bank 폴백은 없다(설정 오류)
    let gateways: Vec<serde_json::Value> = crate::payments::active_gateways(&state)
        .await?
        .iter()
        .map(|(g, _)| serde_json::json!({ "id": g.id(), "label": g.label() }))
        .collect();
    let nickname = user.nickname.clone();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("gateways", &gateways);
    ctx.insert("items", &rows);
    ctx.insert("subtotal", &subtotal);
    ctx.insert("ship_fee", &ship_fee);
    ctx.insert("total", &(subtotal + ship_fee));
    ctx.insert("bank_account", &bank);
    ctx.insert("default_name", &nickname);
    Ok(render(&state, "shop/checkout.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct CheckoutForm {
    pub orderer_name: String,
    pub phone: String,
    pub address: String,
    #[serde(default)]
    pub memo: String,
    #[serde(default)]
    pub depositor_name: String,
    /// 결제수단 id (D-117) — 활성 목록에 없으면 거부(무통장 강등 없음)
    #[serde(default = "default_pay_method")]
    pub payment_method: String,
}

fn default_pay_method() -> String {
    "bank".to_string()
}

/// 설정값에서 배송비 정책(도메인 값 객체)을 구성한다 (DDD 합성, D-035)
pub(crate) async fn shipping_policy(state: &AppState) -> Result<ShippingPolicy> {
    let fee: i64 = super::setting_value(state, "shop_ship_fee", "0").await?.parse().unwrap_or(0);
    let threshold: i64 = super::setting_value(state, "shop_free_ship_threshold", "0")
        .await?
        .parse()
        .unwrap_or(0);
    Ok(ShippingPolicy {
        fee: Money::new(fee.max(0)).unwrap_or(Money::zero()),
        free_threshold: (threshold > 0).then(|| Money::new(threshold).unwrap_or(Money::zero())),
    })
}

/// POST /shop/checkout — 주문 생성 (DDD-lite, D-035).
/// 얇은 컨트롤러: 폼을 도메인 값으로 바꾸고 PlaceOrderService에 위임한 뒤 결과를 라우팅한다.
/// 재고 차감/주문 기록/장바구니 비움 트랜잭션은 SqlxShopRepository(인프라)가 담당한다.
pub async fn checkout(
    State(state): State<AppState>,
    session: Session,
    guard::Member(user): guard::Member,
    axum::Form(form): axum::Form<CheckoutForm>,
) -> Result<Redirect> {
    // 주문 완료 메일은 **주문한 사람의 UI 언어**로 보낸다 (D-151).
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let orderer = match OrdererInfo::new(
        &form.orderer_name,
        &form.phone,
        &form.address,
        &form.memo,
        &form.depositor_name,
    ) {
        Ok(o) => o,
        Err(_) => return Ok(Redirect::to("/shop/checkout")),
    };

    // 결제수단 검증 (D-117) — 활성 목록에 정확히 있어야 한다(비활성 수단 위조 제출 거부)
    let active = crate::payments::active_gateways(&state).await?;
    let enabled_ids: Vec<&str> = active.iter().map(|(g, _)| g.id()).collect();
    let Some(method) =
        crate::domain::payment::resolve_method(&form.payment_method, &enabled_ids)
    else {
        return Ok(Redirect::to("/shop/checkout"));
    };
    let method = method.to_string();

    let repo = SqlxShopRepository::new(state.pool.clone());
    let service = PlaceOrderService::new(repo, shipping_policy(&state).await?);
    let owner = format!("u:{}", user.id);
    match service.place(&owner, orderer).await? {
        Ok(order_id) => {
            // 수단 스냅샷 (D-033 스냅샷 원칙 — 이후 관리자가 수단 구성을 바꿔도 주문은 불변)
            sqlx::query("UPDATE shop_orders SET payment_method = $2 WHERE id = $1")
                .bind(order_id)
                .bind(&method)
                .execute(&state.pool)
                .await?;
            // AI 이상 주문 판정 (D-136 표 계열) — risk_scoring='on' + 모델 있을 때만. 기록만. best-effort.
            {
                let (st, uid) = (state.clone(), user.id);
                tokio::spawn(async move {
                    crate::moderation::score_order_and_record(&st, order_id, uid).await;
                });
            }
            if method == "bank" {
                // 무통장: 현행 그대로 — 주문 완료 메일 큐 적재 후 입금 안내 화면
                let _ = enqueue_order_complete_mail(&state, order_id, &user, &ui).await;
                Ok(Redirect::to(&format!("/shop/order/{order_id}")))
            } else {
                // PG: 결제창 페이지로 (완료 메일은 paid 전환 시가 아니라 주문 생성 기준 유지)
                let _ = enqueue_order_complete_mail(&state, order_id, &user, &ui).await;
                Ok(Redirect::to(&format!("/shop/pay/{order_id}")))
            }
        }
        Err(PlaceFailure::EmptyCart) => Ok(Redirect::to("/shop/cart")),
        // 어느 품목이 부족한지 함께 알린다 (D-153)
        Err(PlaceFailure::OutOfStock(item)) => Ok(Redirect::to(&format!(
            "/shop/cart?error=stock&item={}",
            form_urlencoded::byte_serialize(item.as_bytes()).collect::<String>()
        ))),
        // 판매중지 상품·옵션 불일치 (D-138) — 장바구니로 돌려보내 안내
        Err(PlaceFailure::Unavailable) => Ok(Redirect::to("/shop/cart?error=unavailable")),
        // 합계 폭주 (D-153) — 500이 아니라 "수량을 줄이세요"가 사용자가 할 수 있는 일이다
        Err(PlaceFailure::AmountTooLarge) => Ok(Redirect::to("/shop/cart?error=too_large")),
    }
}

/// 주문 완료 메일을 구매자 이메일로 큐 적재한다(D-068 order_complete 시나리오).
/// 이메일 미등록 회원은 건너뛴다. 큐 워커가 60초 주기로 실제 발송한다.
async fn enqueue_order_complete_mail(
    state: &AppState,
    order_id: i64,
    user: &crate::auth::CurrentUser,
    lang: &str,
) -> Result<()> {
    let row: Option<(String, i64, Option<String>)> = sqlx::query_as(
        "SELECT o.order_no, o.total, u.email FROM shop_orders o
         JOIN users u ON u.id = o.user_id WHERE o.id = $1",
    )
    .bind(order_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((order_no, total, Some(email))) = row else { return Ok(()) };
    if email.trim().is_empty() {
        return Ok(());
    }
    let link = format!("{}/shop/order/{}", state.config.site_url, order_id);
    let site_name = super::setting_value(state, "site_name", "Ondol").await?;
    let (subject, body) = crate::mail::render_template(
        &state.pool,
        "order_complete",
        lang,
        &[
            ("nickname", &user.nickname),
            ("order_no", &order_no),
            ("total", &total.to_string()),
            ("link", &link),
            ("site_name", &site_name),
        ],
    )
    .await?;
    sqlx::query("INSERT INTO mail_queue (to_email, subject, body) VALUES ($1, $2, $3)")
        .bind(email.trim())
        .bind(subject)
        .bind(body)
        .execute(&state.pool)
        .await?;
    Ok(())
}

/// 주문의 재고를 복원한다 (취소 시 — 옵션 품목은 옵션 행으로)
/// POST /shop/order/{id}/cancel — 사용자 취소 (입금대기 상태만, 재고 복원)
pub async fn order_cancel(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    // 본인 입금대기 주문만 취소 + 재고 복원은 유스케이스에 위임 (DDD, D-036)
    CancelOrderService::new(SeaOrmOrderRepository::new(state.clone()))
        .cancel(id, user.id)
        .await?;
    Ok(Redirect::to(&format!("/shop/order/{id}")))
}

#[derive(Serialize, sqlx::FromRow)]
struct OrderRow {
    id: i64,
    order_no: String,
    total: i64,
    status: String,
    created_at: chrono::DateTime<chrono::Utc>,
    item_count: i64,
    first_item: Option<String>,
}

/// GET /shop/orders — 내 주문 목록
pub async fn my_orders(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
    let mut rows = sqlx::query_as::<_, OrderRow>(
        r#"SELECT o.id, o.order_no, o.total, o.status, o.created_at,
                  (SELECT COUNT(*) FROM shop_order_items i WHERE i.order_id = o.id) AS item_count,
                  (SELECT i.product_name FROM shop_order_items i WHERE i.order_id = o.id ORDER BY i.id LIMIT 1) AS first_item
           FROM shop_orders o WHERE o.user_id = $1 ORDER BY o.id DESC LIMIT 50"#,
    )
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    #[derive(Serialize)]
    struct OrderView {
        #[serde(flatten)]
        row: OrderRow,
        status_label: String,
    }
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let views: Vec<OrderView> = rows
        .drain(..)
        .map(|r| OrderView { status_label: status_label(&ui, &r.status), row: r })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("orders", &views);
    Ok(render(&state, "shop/orders.html", &ctx)?.into_response())
}

/// GET /shop/order/{id} — 주문 상세 (본인 또는 관리자)
pub async fn order_view(
    State(state): State<AppState>,
    session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
) -> Result<Response> {
    #[derive(Serialize, sqlx::FromRow)]
    struct OrderDetail {
        id: i64,
        order_no: String,
        user_id: Option<i64>,
        orderer_name: String,
        phone: String,
        address: String,
        memo: String,
        total: i64,
        ship_fee: i64,
        depositor_name: String,
        courier: String,
        tracking_no: String,
        status: String,
        payment_method: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let Some(order) = sqlx::query_as::<_, OrderDetail>(
        r#"SELECT id, order_no, user_id, orderer_name, phone, address, memo, total, ship_fee,
                  depositor_name, courier, tracking_no, status, payment_method, created_at
           FROM shop_orders WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(Redirect::to("/shop/orders").into_response());
    };
    if order.user_id != Some(user.id) && !user.has(Capability::Shop) {
        return Ok(Redirect::to("/shop/orders").into_response());
    }
    #[derive(Serialize, sqlx::FromRow)]
    struct ItemRow {
        product_id: Option<i64>,
        product_name: String,
        option_name: String,
        price: i64,
        qty: i64,
    }
    let items = sqlx::query_as::<_, ItemRow>(
        "SELECT product_id, product_name, option_name, price, qty FROM shop_order_items WHERE order_id = $1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let bank = super::setting_value(&state, "shop_bank_account", "").await?;
    let label = status_label(&crate::handlers::ui_lang(&state, &session).await, &order.status);
    let can_cancel = order.status == "pending" && order.user_id == Some(user.id);
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("order", &order);
    ctx.insert("order_status_label", &label);
    ctx.insert("items", &items);
    ctx.insert("bank_account", &bank);
    ctx.insert("can_cancel", &can_cancel);
    Ok(render(&state, "shop/order_view.html", &ctx)?.into_response())
}

// ----- 후기 (D-033) -----

#[derive(Deserialize)]
pub struct ReviewForm {
    pub rating: i64,
    pub content: String,
}

/// POST /shop/item/{id}/review — 후기 작성 (구매 확정 회원, 상품당 1개)
pub async fn review_create(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<ReviewForm>,
) -> Result<Redirect> {
    let purchased: Option<(i64,)> = sqlx::query_as(
        r#"SELECT i.id FROM shop_order_items i JOIN shop_orders o ON o.id = i.order_id
           WHERE i.product_id = $1 AND o.user_id = $2 AND o.status IN ('paid','shipping','done')
           LIMIT 1"#,
    )
    .bind(id)
    .bind(user.id)
    .fetch_optional(&state.pool)
    .await?;
    let content = form.content.trim();
    if purchased.is_none() || content.is_empty() {
        return Ok(Redirect::to(&format!("/shop/item/{id}")));
    }
    sqlx::query(
        r#"INSERT INTO shop_reviews (product_id, user_id, rating, content) VALUES ($1, $2, $3, $4)
           ON CONFLICT (product_id, user_id) DO NOTHING"#,
    )
    .bind(id)
    .bind(user.id)
    .bind(form.rating.clamp(1, 5))
    .bind(content)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!("/shop/item/{id}?msg=review#reviews")))
}

/// POST /shop/review/{id}/delete — 본인 또는 관리자
pub async fn review_delete(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(i64, i64)> =
        sqlx::query_as("SELECT product_id, user_id FROM shop_reviews WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((product_id, owner_id)) = row else {
        return Ok(Redirect::to("/shop"));
    };
    if owner_id == user.id || user.has(Capability::Shop) {
        sqlx::query("DELETE FROM shop_reviews WHERE id = $1").bind(id).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/shop/item/{product_id}#reviews")))
}

/// 상점 라우트 (D-032) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/shop", get(list))
        .route("/shop/item/{id}", get(item))
        .route("/shop/cart", get(cart_page).post(cart_add))
        .route("/shop/cart/{id}/update", post(cart_update))
        .route("/shop/cart/{id}/delete", post(cart_delete))
        .route("/shop/checkout", get(checkout_form).post(checkout))
        .route("/shop/orders", get(my_orders))
        .route("/shop/order/{id}", get(order_view))
        .route("/shop/order/{id}/cancel", post(order_cancel))
        .route("/shop/item/{id}/review", post(review_create))
        .route("/shop/review/{id}/delete", post(review_delete))
}
