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
use crate::auth::{current_user, CurrentUser};
use crate::error::Result;
use crate::AppState;

pub const STATUS_LABELS: [(&str, &str); 5] = [
    ("pending", "입금대기"),
    ("paid", "결제완료"),
    ("shipping", "배송중"),
    ("done", "배송완료"),
    ("cancelled", "취소"),
];

const PER_PAGE: i64 = 20;

pub fn status_label(status: &str) -> &'static str {
    STATUS_LABELS
        .iter()
        .find(|(s, _)| *s == status)
        .map(|(_, l)| *l)
        .unwrap_or("알 수 없음")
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
    sqlx::query(
        r#"INSERT INTO shop_cart (owner_key, product_id, option_id, qty)
           SELECT $1, product_id, option_id, qty FROM shop_cart WHERE owner_key = $2
           ON CONFLICT (owner_key, product_id, COALESCE(option_id, 0))
           DO UPDATE SET qty = LEAST(shop_cart.qty + EXCLUDED.qty, 999)"#,
    )
    .bind(&member)
    .bind(&guest)
    .execute(&state.pool)
    .await?;
    sqlx::query("DELETE FROM shop_cart WHERE owner_key = $1")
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
pub async fn notify_order(state: &AppState, user_id: Option<i64>, message: String) -> Result<()> {
    let Some(uid) = user_id else { return Ok(()) };
    use sea_orm::{ActiveModelTrait, ActiveValue::Set};
    crate::entities::notifications::ActiveModel {
        user_id: Set(uid),
        message: Set(message),
        post_id: Set(None),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(())
}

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
               CASE WHEN EXISTS (SELECT 1 FROM shop_product_options o WHERE o.product_id = p.id)
                    THEN (SELECT COALESCE(SUM(o.stock), 0) FROM shop_product_options o WHERE o.product_id = p.id)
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
        "SELECT id, name, extra_price, stock FROM shop_product_options WHERE product_id = $1 ORDER BY sort_order, id",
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
    ctx.insert("options", &options);
    ctx.insert("in_stock", &in_stock);
    ctx.insert("reviews", &reviews);
    ctx.insert("rating_avg", &rating_avg);
    ctx.insert("can_review", &can_review);
    ctx.insert("cart_count", &cart_count(&state, &owner).await?);
    if params.error.as_deref() == Some("option") {
        ctx.insert("error", "옵션을 선택해 주세요.");
    }
    if params.msg.as_deref() == Some("review") {
        ctx.insert("message", "후기가 등록되었습니다.");
    }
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
        sqlx::query_scalar("SELECT COUNT(*) FROM shop_product_options WHERE product_id = $1")
            .bind(form.product_id)
            .fetch_one(&state.pool)
            .await?;
    let option_id = if option_count > 0 {
        let Some(oid) = form.option_id else {
            return Ok(Redirect::to(&format!("/shop/item/{}?error=option", form.product_id)));
        };
        let valid: Option<(i64,)> = sqlx::query_as(
            "SELECT id FROM shop_product_options WHERE id = $1 AND product_id = $2",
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
}

/// 장바구니 행 (옵션 인지: 단가 = 상품가 + 옵션 추가금, 재고 = 옵션 재고 우선)
async fn cart_rows(state: &AppState, owner: &str) -> Result<Vec<CartRow>> {
    Ok(sqlx::query_as::<_, CartRow>(
        r#"SELECT c.id, p.id AS product_id, c.option_id, p.name,
                  COALESCE(o.name, '') AS option_name,
                  (p.price + COALESCE(o.extra_price, 0)) AS price,
                  COALESCE(o.stock, p.stock) AS stock,
                  p.image, c.qty,
                  ((p.price + COALESCE(o.extra_price, 0)) * c.qty) AS subtotal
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
    if params.error.as_deref() == Some("stock") {
        ctx.insert("error", "재고가 부족한 상품이 있습니다. 수량을 조정해 주세요.");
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
    let nickname = user.nickname.clone();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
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
}

/// POST /shop/checkout — 주문 생성: 트랜잭션 안에서 재고 차감(옵션 인지) → 주문/품목 기록 → 장바구니 비움
pub async fn checkout(
    State(state): State<AppState>,
    session: Session,
    axum::Form(form): axum::Form<CheckoutForm>,
) -> Result<Redirect> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    if form.orderer_name.trim().is_empty() || form.phone.trim().is_empty() || form.address.trim().is_empty() {
        return Ok(Redirect::to("/shop/checkout"));
    }
    let owner = format!("u:{}", user.id);
    let rows = cart_rows(&state, &owner).await?;
    if rows.is_empty() {
        return Ok(Redirect::to("/shop/cart"));
    }
    let subtotal: i64 = rows.iter().map(|r| r.subtotal).sum();
    let ship_fee = ship_fee_for(&state, subtotal).await?;
    let depositor = if form.depositor_name.trim().is_empty() {
        form.orderer_name.trim().to_string()
    } else {
        form.depositor_name.trim().to_string()
    };

    let mut tx = state.pool.begin().await?;
    // 재고 차감: 옵션 상품은 옵션 행, 아니면 상품 행 — 조건부 UPDATE라 음수 불가
    for r in &rows {
        let affected = if let Some(oid) = r.option_id {
            sqlx::query("UPDATE shop_product_options SET stock = stock - $1 WHERE id = $2 AND stock >= $1")
                .bind(r.qty)
                .bind(oid)
                .execute(&mut *tx)
                .await?
                .rows_affected()
        } else {
            sqlx::query("UPDATE shop_products SET stock = stock - $1 WHERE id = $2 AND stock >= $1")
                .bind(r.qty)
                .bind(r.product_id)
                .execute(&mut *tx)
                .await?
                .rows_affected()
        };
        if affected == 0 {
            tx.rollback().await?;
            return Ok(Redirect::to("/shop/cart?error=stock"));
        }
    }
    let order_no = format!(
        "{}-{}",
        chrono::Utc::now().format("%Y%m%d"),
        &uuid::Uuid::new_v4().simple().to_string()[..6].to_uppercase()
    );
    let (order_id,): (i64,) = sqlx::query_as(
        r#"INSERT INTO shop_orders
           (order_no, user_id, orderer_name, phone, address, memo, total, ship_fee, depositor_name)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id"#,
    )
    .bind(&order_no)
    .bind(user.id)
    .bind(form.orderer_name.trim())
    .bind(form.phone.trim())
    .bind(form.address.trim())
    .bind(form.memo.trim())
    .bind(subtotal + ship_fee)
    .bind(ship_fee)
    .bind(&depositor)
    .fetch_one(&mut *tx)
    .await?;
    for r in &rows {
        sqlx::query(
            r#"INSERT INTO shop_order_items (order_id, product_id, option_id, product_name, option_name, price, qty)
               VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
        )
        .bind(order_id)
        .bind(r.product_id)
        .bind(r.option_id)
        .bind(&r.name)
        .bind(&r.option_name)
        .bind(r.price)
        .bind(r.qty)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("DELETE FROM shop_cart WHERE owner_key = $1")
        .bind(&owner)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Redirect::to(&format!("/shop/order/{order_id}")))
}

/// 주문의 재고를 복원한다 (취소 시 — 옵션 품목은 옵션 행으로)
pub async fn restore_stock(state: &AppState, order_id: i64) -> Result<()> {
    sqlx::query(
        r#"UPDATE shop_product_options o SET stock = o.stock + i.qty
           FROM shop_order_items i
           WHERE i.order_id = $1 AND i.option_id = o.id"#,
    )
    .bind(order_id)
    .execute(&state.pool)
    .await?;
    sqlx::query(
        r#"UPDATE shop_products p SET stock = p.stock + i.qty
           FROM shop_order_items i
           WHERE i.order_id = $1 AND i.option_id IS NULL AND i.product_id = p.id"#,
    )
    .bind(order_id)
    .execute(&state.pool)
    .await?;
    Ok(())
}

/// POST /shop/order/{id}/cancel — 사용자 취소 (입금대기 상태만, 재고 복원)
pub async fn order_cancel(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    // 상태 조건부 UPDATE — 관리자가 동시에 입금확인해도 둘 중 하나만 성공한다
    let affected = sqlx::query(
        "UPDATE shop_orders SET status = 'cancelled' WHERE id = $1 AND user_id = $2 AND status = 'pending'",
    )
    .bind(id)
    .bind(user.id)
    .execute(&state.pool)
    .await?
    .rows_affected();
    if affected > 0 {
        restore_stock(&state, id).await?;
    }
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
        status_label: &'static str,
    }
    let views: Vec<OrderView> = rows
        .drain(..)
        .map(|r| OrderView { status_label: status_label(&r.status), row: r })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("orders", &views);
    Ok(render(&state, "shop/orders.html", &ctx)?.into_response())
}

/// GET /shop/order/{id} — 주문 상세 (본인 또는 관리자)
pub async fn order_view(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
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
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let Some(order) = sqlx::query_as::<_, OrderDetail>(
        r#"SELECT id, order_no, user_id, orderer_name, phone, address, memo, total, ship_fee,
                  depositor_name, courier, tracking_no, status, created_at
           FROM shop_orders WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(Redirect::to("/shop/orders").into_response());
    };
    if order.user_id != Some(user.id) && !user.is_admin {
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
    let label = status_label(&order.status);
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
    session: Session,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<ReviewForm>,
) -> Result<Redirect> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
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
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let row: Option<(i64, i64)> =
        sqlx::query_as("SELECT product_id, user_id FROM shop_reviews WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((product_id, owner_id)) = row else {
        return Ok(Redirect::to("/shop"));
    };
    if owner_id == user.id || user.is_admin {
        sqlx::query("DELETE FROM shop_reviews WHERE id = $1").bind(id).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/shop/item/{product_id}#reviews")))
}
