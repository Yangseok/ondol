//! 상점 (D-032, 영카트 대응 MVP): 상품 목록/상세, 장바구니, 무통장입금 주문.
//! - 장바구니는 비회원도 가능 (owner_key = "u:{user_id}" 또는 "s:{visitor_id}")
//! - 주문은 회원 전용. 결제는 무통장입금(site_settings.shop_bank_account 안내),
//!   관리자가 입금 확인(status=paid) 시 구매 포인트 적립 (shop_point_rate %)
//! - 재고는 주문 시 조건부 UPDATE(stock >= qty)로 차감 — 동시 주문에도 음수 불가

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

async fn cart_count(state: &AppState, owner: &str) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT COALESCE(SUM(qty), 0)::BIGINT FROM shop_cart WHERE owner_key = $1")
        .bind(owner)
        .fetch_one(&state.pool)
        .await?)
}

#[derive(Serialize, sqlx::FromRow)]
struct ProductRow {
    id: i64,
    name: String,
    price: i64,
    stock: i64,
    summary: String,
    image: String,
    category_name: Option<String>,
}

#[derive(Deserialize)]
pub struct ShopListParams {
    pub category: Option<i64>,
}

/// GET /shop — 상품 목록 (카테고리 탭)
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

    let products = if let Some(cid) = params.category {
        sqlx::query_as::<_, ProductRow>(
            r#"SELECT p.id, p.name, p.price, p.stock, p.summary, p.image, c.name AS category_name
               FROM shop_products p LEFT JOIN shop_categories c ON c.id = p.category_id
               WHERE p.is_active AND p.category_id = $1 ORDER BY p.id DESC"#,
        )
        .bind(cid)
        .fetch_all(&state.pool)
        .await?
    } else {
        sqlx::query_as::<_, ProductRow>(
            r#"SELECT p.id, p.name, p.price, p.stock, p.summary, p.image, c.name AS category_name
               FROM shop_products p LEFT JOIN shop_categories c ON c.id = p.category_id
               WHERE p.is_active ORDER BY p.id DESC"#,
        )
        .fetch_all(&state.pool)
        .await?
    };

    let owner = cart_owner(&session, &user).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("categories", &categories);
    ctx.insert("products", &products);
    ctx.insert("current_category", &params.category);
    ctx.insert("cart_count", &cart_count(&state, &owner).await?);
    Ok(render(&state, "shop/list.html", &ctx)?.into_response())
}

/// GET /shop/item/{id} — 상품 상세
pub async fn item(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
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

    let owner = cart_owner(&session, &user).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("product", &product);
    ctx.insert("cart_count", &cart_count(&state, &owner).await?);
    Ok(render(&state, "shop/item.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct CartAddForm {
    pub product_id: i64,
    pub qty: Option<i64>,
}

/// POST /shop/cart — 장바구니 담기 (이미 있으면 수량 합산)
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
    sqlx::query(
        r#"INSERT INTO shop_cart (owner_key, product_id, qty) VALUES ($1, $2, $3)
           ON CONFLICT (owner_key, product_id) DO UPDATE SET qty = LEAST(shop_cart.qty + $3, 999)"#,
    )
    .bind(&owner)
    .bind(form.product_id)
    .bind(qty)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/shop/cart"))
}

#[derive(Serialize, sqlx::FromRow)]
struct CartRow {
    id: i64,
    product_id: i64,
    name: String,
    price: i64,
    stock: i64,
    image: String,
    qty: i64,
    subtotal: i64,
}

async fn cart_rows(state: &AppState, owner: &str) -> Result<Vec<CartRow>> {
    Ok(sqlx::query_as::<_, CartRow>(
        r#"SELECT c.id, p.id AS product_id, p.name, p.price, p.stock, p.image, c.qty,
                  (p.price * c.qty) AS subtotal
           FROM shop_cart c JOIN shop_products p ON p.id = c.product_id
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
    let total: i64 = rows.iter().map(|r| r.subtotal).sum();
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("items", &rows);
    ctx.insert("total", &total);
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
    let total: i64 = rows.iter().map(|r| r.subtotal).sum();
    let bank = super::setting_value(&state, "shop_bank_account", "").await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("items", &rows);
    ctx.insert("total", &total);
    ctx.insert("bank_account", &bank);
    Ok(render(&state, "shop/checkout.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct CheckoutForm {
    pub orderer_name: String,
    pub phone: String,
    pub address: String,
    #[serde(default)]
    pub memo: String,
}

/// POST /shop/checkout — 주문 생성: 트랜잭션 안에서 재고 차감 → 주문/품목 기록 → 장바구니 비움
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

    let mut tx = state.pool.begin().await?;
    // 재고 차감: 조건부 UPDATE라 동시 주문이 겹쳐도 음수가 되지 않는다
    for r in &rows {
        let affected = sqlx::query("UPDATE shop_products SET stock = stock - $1 WHERE id = $2 AND stock >= $1")
            .bind(r.qty)
            .bind(r.product_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if affected == 0 {
            tx.rollback().await?;
            return Ok(Redirect::to("/shop/cart?error=stock"));
        }
    }
    let total: i64 = rows.iter().map(|r| r.subtotal).sum();
    let order_no = format!(
        "{}-{}",
        chrono::Utc::now().format("%Y%m%d"),
        &uuid::Uuid::new_v4().simple().to_string()[..6].to_uppercase()
    );
    let (order_id,): (i64,) = sqlx::query_as(
        r#"INSERT INTO shop_orders (order_no, user_id, orderer_name, phone, address, memo, total)
           VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id"#,
    )
    .bind(&order_no)
    .bind(user.id)
    .bind(form.orderer_name.trim())
    .bind(form.phone.trim())
    .bind(form.address.trim())
    .bind(form.memo.trim())
    .bind(total)
    .fetch_one(&mut *tx)
    .await?;
    for r in &rows {
        sqlx::query(
            "INSERT INTO shop_order_items (order_id, product_id, product_name, price, qty) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(order_id)
        .bind(r.product_id)
        .bind(&r.name)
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
        status: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let Some(order) = sqlx::query_as::<_, OrderDetail>("SELECT id, order_no, user_id, orderer_name, phone, address, memo, total, status, created_at FROM shop_orders WHERE id = $1")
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
        price: i64,
        qty: i64,
    }
    let items = sqlx::query_as::<_, ItemRow>(
        "SELECT product_id, product_name, price, qty FROM shop_order_items WHERE order_id = $1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let bank = super::setting_value(&state, "shop_bank_account", "").await?;
    let label = status_label(&order.status);
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("order", &order);
    ctx.insert("order_status_label", &label);
    ctx.insert("items", &items);
    ctx.insert("bank_account", &bank);
    Ok(render(&state, "shop/order_view.html", &ctx)?.into_response())
}
