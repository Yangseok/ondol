//! PG 결제 페이지·리턴 라우트 (D-117 — D-092 설계의 구현).
//!
//! 흐름: checkout(수단 선택) → 주문 생성(pending) → GET /shop/pay/{id}(결제창)
//!       → PG 리다이렉트 → GET /shop/pay/{gw}/return → **서버-서버 confirm**
//!       → 금액/상태 판정([`crate::domain::payment`]) → shop_payments 기록(tx_id 멱등)
//!       → paid 전환([`ChangeOrderStatusService`] — 관리자 입금확인과 같은 단일 경로).

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use tower_sessions::Session;

use super::{page_context, render};
use crate::application::order_status::{ChangeOrderStatusService, ChangeStatusRequest};
use crate::domain::payment::{validate_confirm, ConfirmError};
use crate::error::Result;
use crate::handlers::guard;
use crate::infrastructure::order_repository::SeaOrmOrderRepository;
use crate::payments::{self, PayContext, PaymentInit};
use crate::AppState;

/// 결제 대상 주문 스냅샷 (소유·상태 검증용)
struct PayOrder {
    id: i64,
    order_no: String,
    status: String,
    total: i64,
    user_id: Option<i64>,
    orderer_name: String,
    payment_method: String,
}

async fn load_order_by(state: &AppState, field: &str, value: &str) -> Result<Option<PayOrder>> {
    // field 는 호출부 상수("id"|"order_no")만 — 사용자 입력이 컬럼명에 오지 않는다
    let sql = format!(
        "SELECT id, order_no, status, total, user_id, orderer_name, payment_method
         FROM shop_orders WHERE {field} = $1"
    );
    type Row = (i64, String, String, i64, Option<i64>, String, String);
    let row: Option<Row> =
        if field == "id" {
            sqlx::query_as(&sql)
                .bind(value.parse::<i64>().unwrap_or(0))
                .fetch_optional(&state.pool)
                .await?
        } else {
            sqlx::query_as(&sql).bind(value).fetch_optional(&state.pool).await?
        };
    Ok(row.map(|(id, order_no, status, total, user_id, orderer_name, payment_method)| PayOrder {
        id,
        order_no,
        status,
        total,
        user_id,
        orderer_name,
        payment_method,
    }))
}

fn pay_ctx(state: &AppState, o: &PayOrder) -> PayContext {
    PayContext {
        order_id: o.id,
        order_no: o.order_no.clone(),
        total: o.total,
        orderer_name: o.orderer_name.clone(),
        site_url: state.config.site_url.clone(),
    }
}

#[derive(serde::Deserialize)]
pub struct PayPageQuery {
    #[serde(default)]
    pub err: String,
}

/// GET /shop/pay/{id} — PG 결제창 페이지 (주문 소유자 + 입금대기 + PG 수단만)
pub async fn pay_page(
    State(state): State<AppState>,
    session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    Query(q): Query<PayPageQuery>,
) -> Result<Response> {
    let Some(order) = load_order_by(&state, "id", &id.to_string()).await? else {
        return Ok(Redirect::to("/shop/orders").into_response());
    };
    if order.user_id != Some(user.id) && !user.is_admin {
        return Ok(Redirect::to("/shop/orders").into_response());
    }
    if order.status != "pending" || order.payment_method == "bank" {
        return Ok(Redirect::to(&format!("/shop/order/{}", order.id)).into_response());
    }
    let Some((gw, keys)) = payments::active_gateway(&state, &order.payment_method).await? else {
        // 관리자가 수단을 비활성화한 사이 — 주문 화면에서 안내
        return Ok(Redirect::to(&format!("/shop/order/{}", order.id)).into_response());
    };
    let PaymentInit::ClientSdk { sdk_url, params } = gw.init(&keys, &pay_ctx(&state, &order))? else {
        return Ok(Redirect::to(&format!("/shop/order/{}", order.id)).into_response());
    };

    let lang = super::ui_lang(&state, &session).await;
    // 오류 표시는 pay.* i18n 키 화이트리스트만 번역 (reserve enter 의 err 패턴과 동일)
    let err_msg = if q.err.starts_with("pay.err_") {
        crate::i18n::translate(&lang, &q.err)
    } else {
        String::new()
    };

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("order_id", &order.id);
    ctx.insert("order_no", &order.order_no);
    ctx.insert("total", &order.total);
    ctx.insert("gateway", gw.id());
    ctx.insert("gateway_label", gw.label());
    ctx.insert("sdk_url", &sdk_url);
    ctx.insert("pg", &params);
    ctx.insert("err_msg", &err_msg);
    Ok(render(&state, "shop/pay.html", &ctx)?.into_response())
}

/// GET /shop/pay/{gw}/return — PG 리다이렉트 수신 → 서버-서버 확정 → paid 전환.
/// 인증을 요구하지 않는다(PG 경유로 세션이 유실될 수 있음) — 소유 판단은 주문번호+PG 확정으로.
pub async fn pay_return(
    State(state): State<AppState>,
    Path(gw_id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Redirect> {
    let Some((gw, keys)) = payments::active_gateway(&state, &gw_id).await? else {
        return Ok(Redirect::to("/shop"));
    };
    let Some(order_no) = params.get(gw.order_no_param()).cloned() else {
        return Ok(Redirect::to("/shop"));
    };
    let Some(order) = load_order_by(&state, "order_no", &order_no).await? else {
        return Ok(Redirect::to("/shop"));
    };
    // 주문 시점 스냅샷과 다른 수단의 리턴은 거부 (수단 바꿔치기 방지)
    if order.payment_method != gw.id() {
        return Ok(Redirect::to(&format!("/shop/order/{}", order.id)));
    }

    // ⓪ 복구 경로 (D-138) — "결제는 기록됐는데 주문이 pending에 멈춰 있는" 상태를 스스로 되돌린다.
    //
    // `shop_payments` 행은 PG 승인·금액대조를 통과한 뒤에만 삽입되므로, 그 행이 있는데 주문이
    // 아직 pending 이면 직전 시도가 거래 기록 후 paid 전환 전에 끊긴 것이다(프로세스 재시작·DB 순단).
    // 예전에는 이 상태에서 새로고침해도 ①의 confirm 이 "이미 처리됨"으로 실패하거나(토스)
    // ③의 `inserted == 0` 조기 반환에 걸려 **복구 경로가 구조적으로 막혀** 있었다 —
    // 돈은 빠져나갔는데 주문은 영구 pending. 이제 확정을 건너뛰고 전환만 다시 시도한다.
    // 재적립은 적립 스냅샷(D-138 수선 2)이 막으므로 여러 번 들어와도 안전하다.
    if order.status == "pending" {
        let recorded: Option<(i64,)> =
            sqlx::query_as("SELECT amount FROM shop_payments WHERE order_id = $1 LIMIT 1")
                .bind(order.id)
                .fetch_optional(&state.pool)
                .await?;
        if let Some((amount,)) = recorded {
            tracing::warn!(
                order = order.id,
                gateway = gw.id(),
                amount,
                "결제 기록은 있으나 주문이 pending — paid 전환 재시도(복구)"
            );
            settle_paid(&state, order.id).await?;
            return Ok(Redirect::to(&format!("/shop/order/{}", order.id)));
        }
    }

    // ① PG 서버 확정 (금액·상태는 이 응답만 신뢰)
    let ctx = pay_ctx(&state, &order);
    let confirm = match gw.confirm(&state.http, &keys, &ctx, &params).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(order = order.id, gateway = gw.id(), "PG confirm 실패: {e:#}");
            return Ok(Redirect::to(&format!("/shop/pay/{}?err=pay.err_confirm", order.id)));
        }
    };

    // ② 도메인 판정 — 금액 대조 + pending 한정
    if let Err(e) = validate_confirm(&order.status, order.total, confirm.amount) {
        return match e {
            ConfirmError::AmountMismatch { expected, actual } => {
                // 위·변조 의심 — paid 전환 금지 + 관리자 알림 (PAYMENTS.md §5-1)
                tracing::error!(
                    order = order.id,
                    gateway = gw.id(),
                    expected,
                    actual,
                    "PG 승인 금액 불일치 — paid 전환 거부"
                );
                notify_admins(
                    &state,
                    &format!(
                        "nt.pay_amount_alert\u{1f}{}\u{1f}{expected}\u{1f}{actual}",
                        order.order_no
                    ),
                )
                .await?;
                Ok(Redirect::to(&format!("/shop/pay/{}?err=pay.err_amount", order.id)))
            }
            // 이미 처리된 주문(중복 콜백) — 무해: 주문 화면으로
            ConfirmError::WrongState => Ok(Redirect::to(&format!("/shop/order/{}", order.id))),
        };
    }

    // ③ 거래 기록 (tx_id UNIQUE 멱등) — 이미 있으면 중복 콜백이므로 종료
    let inserted = sqlx::query(
        "INSERT INTO shop_payments (order_id, gateway, tx_id, amount, raw)
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (tx_id) DO NOTHING",
    )
    .bind(order.id)
    .bind(gw.id())
    .bind(&confirm.tx_id)
    .bind(confirm.amount)
    .bind(&confirm.raw)
    .execute(&state.pool)
    .await?
    .rows_affected();
    if inserted == 0 {
        // 같은 tx_id가 이미 있다 = 중복 콜백. ②에서 pending 임이 확인됐으므로 전환이 남아 있을 수 있다 —
        // 조기 반환하지 않고 전환을 마저 시도한다 (D-138). 이미 paid면 유스케이스가 NoChange로 무시한다.
        tracing::warn!(
            order = order.id,
            gateway = gw.id(),
            tx = %confirm.tx_id,
            "중복 거래 기록 — paid 전환 마저 시도"
        );
    }

    // ④ paid 전환 — 관리자 입금확인과 같은 유스케이스 (포인트 적립·알림 포함, D-036)
    settle_paid(&state, order.id).await?;
    tracing::info!(order = order.id, gateway = gw.id(), tx = %confirm.tx_id, "PG 결제 승인 → paid");
    Ok(Redirect::to(&format!("/shop/order/{}", order.id)))
}

/// 주문을 paid 로 전환한다 (포인트 적립·알림 포함, D-036).
/// 조건부 전이라 이미 paid면 무시되고, 재적립은 적립 스냅샷이 막는다 — **여러 번 불러도 안전**(D-138).
async fn settle_paid(state: &AppState, order_id: i64) -> Result<()> {
    let point_rate: i64 = super::setting_value(state, "shop_point_rate", "1")
        .await?
        .parse()
        .unwrap_or(1);
    let service = ChangeOrderStatusService::new(SeaOrmOrderRepository::new(
        state.db.clone(),
        state.pool.clone(),
    ));
    service
        .change(ChangeStatusRequest {
            order_id,
            new_status: "paid".to_string(),
            courier: String::new(),
            tracking_no: String::new(),
            point_rate,
        })
        .await?;
    Ok(())
}

/// 관리자 전원에게 알림 (금액 불일치 등 보안 경고). 메시지는 key\u{1f}params 인코딩(D-093).
async fn notify_admins(state: &AppState, message: &str) -> Result<()> {
    sqlx::query("INSERT INTO notifications (user_id, message) SELECT id, $1 FROM users WHERE is_admin")
        .bind(message)
        .execute(&state.pool)
        .await?;
    Ok(())
}

pub fn routes() -> axum::Router<AppState> {
    use axum::routing::get;
    axum::Router::new()
        .route("/shop/pay/{gw}/return", get(pay_return))
        .route("/shop/pay/{id}", get(pay_page))
}
