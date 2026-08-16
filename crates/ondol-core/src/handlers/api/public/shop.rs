//! 공개 상점 주문 API (`shop:order`, D-160 분해).
//!
//! 장바구니 없이 품목을 직접 받되, 재고 차감·주문 기록은 서버 렌더 결제와 **같은
//! 트랜잭션 규칙**(`PlaceOrderService`)을 지난다 — 주문 경로가 둘로 갈라지지 않도록.

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::application::place_order::{PlaceFailure, PlaceOrderService};
use crate::domain::shop::{CartLine, Money, OrdererInfo, Quantity};
use crate::infrastructure::shop_repository::SqlxShopRepository;
use crate::AppState;
use super::super::*;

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
        // 품목 수만큼 쿼리를 돌지 않는다 (D-250) — 예전에는 줄마다 상품 조회 + 옵션 존재 확인으로
        // **2N 쿼리**가 나갔다. 줄 수 상한(도메인)이 생겼어도 100줄이면 200쿼리다. 한 번에 읽고
        // 판정은 메모리에서 한다. 판정 순서는 그대로라 오류 응답도 예전과 같다.
        let ids: Vec<i64> = body.items.iter().map(|it| it.product_id).collect();
        let prod_rows: Vec<(i64, String, i64, bool)> = sqlx::query_as(
            "SELECT id, name, price, is_active FROM shop_products WHERE id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(&state.pool)
        .await
        .map_err(db_500)?;
        let products: std::collections::HashMap<i64, (String, i64, bool)> =
            prod_rows.into_iter().map(|(id, n, p, a)| (id, (n, p, a))).collect();
        let opt_rows: Vec<(i64,)> = sqlx::query_as(
            "SELECT DISTINCT product_id FROM shop_product_options WHERE product_id = ANY($1) AND is_active",
        )
        .bind(&ids)
        .fetch_all(&state.pool)
        .await
        .map_err(db_500)?;
        let with_options: std::collections::HashSet<i64> =
            opt_rows.into_iter().map(|(id,)| id).collect();

        let mut lines: Vec<CartLine> = Vec::with_capacity(body.items.len());
        for it in &body.items {
            let Ok(qty) = Quantity::new(it.qty) else {
                return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Quantity must be at least 1."));
            };
            let Some((name, price, active)) = products.get(&it.product_id).cloned() else {
                return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Product not found."));
            };
            if !active {
                return Err(err_json(StatusCode::BAD_REQUEST, "unavailable", "This product is not for sale."));
            }
            if with_options.contains(&it.product_id) {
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
            // 줄 수 상한 초과 (D-250) — 나눠 주문하면 해결된다
            Ok(Err(PlaceFailure::TooManyLines)) => {
                return Err(err_json(
                    StatusCode::BAD_REQUEST,
                    "too_many_items",
                    "Too many items in one order. Split them into separate orders.",
                ));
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
        crate::events::emit_event(&state, "order.created", json!({ "order_id": order_id, "order_no": order_no, "total": total })).await;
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
