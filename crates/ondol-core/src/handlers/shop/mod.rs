//! 상점 (D-032 MVP → D-033 운영화, D-162 분해) — 상품·장바구니·주문·후기.
//!
//! 930줄 한 파일에 네 화면이 들어 있었다. 넷은 **누가 쓸 수 있는지가 다르다** —
//! 상품은 누구나, 장바구니는 비회원 포함, 주문·후기는 회원(후기는 구매 확정자)만.
//!
//! 여기 남는 것은 네 화면이 공유하는 것뿐이다: 장바구니 소유키 규칙·배송비 계산·
//! 주문 상태 표시명. 재수출로 라우터와 기존 경로(`shop::merge_guest_cart` 등)는 그대로 동작한다.

pub(crate) mod cart;
pub(crate) mod catalog;
pub(crate) mod order;
pub(crate) mod review;

pub use cart::*;
pub use catalog::*;
pub use order::*;
pub use review::*;


use tower_sessions::Session;

use crate::auth::CurrentUser;
use crate::error::Result;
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
