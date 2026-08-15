//! 주문·결제·취소 (D-032/D-033/D-139/D-140, D-162 분해).
//!
//! 재고 차감·주문 기록·장바구니 비움은 한 트랜잭션(`PlaceOrderService`)이다.
//! 상태 전이도 도메인이 결정하고 영속 계층이 한 번에 적용한다 (D-140).
//! **취소는 환불이 성공해야 성립한다** (D-139).

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::domain::access::Capability;
use crate::error::Result;
use crate::handlers::guard;
use crate::handlers::{page_context, render, setting_value};
use crate::AppState;

use super::ship_fee_for;

use crate::application::order_status::CancelOrderService;
use crate::application::place_order::{PlaceFailure, PlaceOrderService};
use crate::domain::shop::{Money, OrdererInfo, ShippingPolicy};
use crate::infrastructure::order_repository::SeaOrmOrderRepository;
use crate::infrastructure::shop_repository::SqlxShopRepository;
use super::cart::cart_rows;
use super::status_label;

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
    let bank = setting_value(&state, "shop_bank_account", "").await?;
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
    let fee: i64 = setting_value(state, "shop_ship_fee", "0").await?.parse().unwrap_or(0);
    let threshold: i64 = setting_value(state, "shop_free_ship_threshold", "0")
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
        // 웹 장바구니로는 닿기 어려운 상한이지만(D-250), 같은 유스케이스를 지나므로 안내는 갖춘다
        Err(PlaceFailure::TooManyLines) => Ok(Redirect::to("/shop/cart?error=too_many_items")),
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
    let site_name = setting_value(state, "site_name", "Ondol").await?;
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
    let bank = setting_value(&state, "shop_bank_account", "").await?;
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
