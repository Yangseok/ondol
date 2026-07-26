//! 주문 리포지토리 구현 (D-036) — [`OrderRepository`] 포트 어댑터.
//! 기존 admin::shop_order_status / shop::order_cancel 의 SQL이 이리로 모였다.
//! 복잡 쿼리(조인/조건부 UPDATE)는 sqlx, 단순 삽입은 SeaORM (D-003).

use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, DatabaseConnection};
use sqlx::PgPool;

use crate::application::order_status::{OrderRepository, OrderSnapshot, TransitionCommand};
use crate::entities::notifications;

pub struct SeaOrmOrderRepository {
    db: DatabaseConnection,
    pool: PgPool,
    /// 환불(PG 취소)은 게이트웨이 레지스트리·키·공유 HTTP 클라이언트가 필요해 상태를 함께 받는다 (D-139).
    state: crate::AppState,
}

impl SeaOrmOrderRepository {
    pub fn new(state: crate::AppState) -> Self {
        Self { db: state.db.clone(), pool: state.pool.clone(), state }
    }
}

impl OrderRepository for SeaOrmOrderRepository {
    async fn snapshot(&self, order_id: i64) -> anyhow::Result<Option<OrderSnapshot>> {
        let row: Option<(String, Option<i64>, i64, i64, String, i64)> = sqlx::query_as(
            "SELECT status, user_id, total, ship_fee, order_no, points_earned \
             FROM shop_orders WHERE id = $1",
        )
        .bind(order_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(status, user_id, total, ship_fee, order_no, points_earned)| OrderSnapshot {
            status,
            user_id,
            total,
            ship_fee,
            order_no,
            points_earned,
        }))
    }

    /// 결제된 주문이면 PG 취소를 시도하고 원장에 환불 행을 남긴다 (D-139).
    ///
    /// 반환 `false` = 취소를 진행하면 안 된다. 다음 두 경우다 —
    /// (1) 결제 수단이 취소를 지원하지 않음, (2) PG 취소 호출이 실패함.
    /// 둘 다 "돈은 PG 에 남았는데 주문만 취소되는" 상태를 만들므로 전이를 막는다.
    async fn refund_if_paid(&self, order_id: i64) -> anyhow::Result<bool> {
        use crate::domain::payment::{plan_refund, RefundPlan};

        // 승인 기록만 본다(이미 취소된 건은 제외). 부분 취소는 미지원이라 최신 승인 1건이면 충분하다.
        let approved: Option<(String, String, i64)> = sqlx::query_as(
            "SELECT gateway, tx_id, amount FROM shop_payments
             WHERE order_id = $1 AND status = 'approved'
             ORDER BY id DESC LIMIT 1",
        )
        .bind(order_id)
        .fetch_optional(&self.pool)
        .await?;

        let Some((gateway_id, tx_id, amount)) = approved else {
            return Ok(true); // 미결제(무통장 입금 전 등) — 환불 대상 없음
        };
        // 주문 시점 수단이 그 사이 비활성화됐을 수 있으므로 레지스트리에서 직접 찾는다.
        // AppError → anyhow 로 변환(포트 시그니처는 anyhow 계약)
        let looked_up = crate::payments::gateway_with_keys(&self.state, &gateway_id)
            .await
            .map_err(|e| anyhow::anyhow!("결제수단 조회 실패: {:?}", e.source))?;
        let Some((gw, keys)) = looked_up
        else {
            tracing::error!(order = order_id, gateway = %gateway_id, "환불 불가 — 결제수단을 찾을 수 없음");
            return Ok(false);
        };

        match plan_refund(Some((&tx_id, amount)), gw.supports_cancel()) {
            RefundPlan::NotNeeded => Ok(true),
            RefundPlan::Unsupported => {
                tracing::error!(
                    order = order_id,
                    gateway = %gateway_id,
                    "환불 불가 — 이 결제수단은 취소를 지원하지 않는다. 수동 환불 후 취소하세요"
                );
                Ok(false)
            }
            RefundPlan::Required { tx_id, amount } => {
                let reason = format!("주문 취소 (#{order_id})");
                match gw.cancel(&self.state.http, &keys, &tx_id, amount, &reason).await {
                    Ok(c) => {
                        // 원장에 환불 행을 남기고 승인 행을 취소 처리 — 한 트랜잭션으로.
                        let mut tx = self.pool.begin().await?;
                        sqlx::query(
                            "INSERT INTO shop_payments (order_id, gateway, tx_id, amount, status, raw)
                             VALUES ($1,$2,$3,$4,'canceled',$5) ON CONFLICT (tx_id) DO NOTHING",
                        )
                        .bind(order_id)
                        .bind(&gateway_id)
                        .bind(&c.tx_id)
                        .bind(c.amount)
                        .bind(&c.raw)
                        .execute(&mut *tx)
                        .await?;
                        sqlx::query(
                            "UPDATE shop_payments SET status = 'canceled' WHERE order_id = $1 AND tx_id = $2",
                        )
                        .bind(order_id)
                        .bind(&tx_id)
                        .execute(&mut *tx)
                        .await?;
                        tx.commit().await?;
                        tracing::info!(order = order_id, gateway = %gateway_id, amount = c.amount, "PG 환불 완료");
                        Ok(true)
                    }
                    Err(e) => {
                        // 실패를 삼키지 않는다 — 취소를 막고 운영자가 알 수 있게 남긴다 (D-101/D-102)
                        tracing::error!(order = order_id, gateway = %gateway_id, "PG 환불 실패: {e:#}");
                        Ok(false)
                    }
                }
            }
        }
    }

    /// 전이와 부수효과를 **한 트랜잭션**으로 적용한다 (D-140).
    ///
    /// 순서: 조건부 전이 → (재고 복원) → (포인트 지급/회수 + 내역) → (적립 스냅샷).
    /// 조건부 전이가 0행이면 즉시 롤백하고 false — 경합에서 진 쪽은 아무 흔적도 남기지 않는다.
    async fn apply_transition(&self, cmd: TransitionCommand<'_>) -> anyhow::Result<bool> {
        let mut tx = self.pool.begin().await?;

        let affected = sqlx::query("UPDATE shop_orders SET status = $1 WHERE id = $2 AND status = $3")
            .bind(cmd.to)
            .bind(cmd.order_id)
            .bind(cmd.from)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if affected == 0 {
            return Ok(false); // tx drop = rollback
        }

        if cmd.restore_stock {
            // 옵션 품목은 옵션 행으로 (D-033)
            sqlx::query(
                r#"UPDATE shop_product_options o SET stock = o.stock + i.qty
                   FROM shop_order_items i
                   WHERE i.order_id = $1 AND i.option_id = o.id"#,
            )
            .bind(cmd.order_id)
            .execute(&mut *tx)
            .await?;
            // 옵션 없이 주문한 품목만 상품 재고로 (D-138) — 옵션이 삭제된 품목은 되돌릴 대상이 없다
            sqlx::query(
                r#"UPDATE shop_products p SET stock = p.stock + i.qty
                   FROM shop_order_items i
                   WHERE i.order_id = $1 AND i.option_id IS NULL AND i.option_name = ''
                     AND i.product_id = p.id"#,
            )
            .bind(cmd.order_id)
            .execute(&mut *tx)
            .await?;
            let orphaned: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM shop_order_items
                 WHERE order_id = $1 AND option_id IS NULL AND option_name <> ''",
            )
            .bind(cmd.order_id)
            .fetch_one(&mut *tx)
            .await?;
            if orphaned > 0 {
                tracing::warn!(
                    order = cmd.order_id,
                    orphaned,
                    "취소된 주문에 삭제된 옵션 품목이 있어 재고를 복원하지 못했다 — 수동 조정 필요"
                );
            }
        }

        // 포인트 — `points::give` 와 동등한 두 문장을 트랜잭션 안에서 수행한다.
        // (SeaORM 핸들은 이 트랜잭션에 참여하지 않으므로 여기서는 sqlx 로 직접 쓴다.)
        if cmd.points_delta != 0 {
            if let Some(uid) = cmd.points_user {
                sqlx::query("UPDATE users SET point = point + $1 WHERE id = $2")
                    .bind(cmd.points_delta)
                    .bind(uid)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query(
                    "INSERT INTO point_history (user_id, amount, reason) VALUES ($1,$2,$3)",
                )
                .bind(uid)
                .bind(cmd.points_delta)
                .bind(cmd.points_reason)
                .execute(&mut *tx)
                .await?;
                // 지급/회수와 같은 값을 주문 스냅샷에 누적 (D-138). 음수 바닥 방어.
                sqlx::query(
                    "UPDATE shop_orders SET points_earned = GREATEST(points_earned + $1, 0) WHERE id = $2",
                )
                .bind(cmd.points_delta)
                .bind(cmd.order_id)
                .execute(&mut *tx)
                .await?;
            }
        }

        tx.commit().await?;
        Ok(true)
    }

    async fn update_tracking(&self, order_id: i64, courier: &str, tracking_no: &str) -> anyhow::Result<()> {
        sqlx::query("UPDATE shop_orders SET courier = $1, tracking_no = $2 WHERE id = $3")
            .bind(courier)
            .bind(tracking_no)
            .bind(order_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 본인 + 입금대기 주문만 취소하고, **같은 트랜잭션에서** 재고를 복원한다 (D-140).
    /// 예전에는 취소와 복원이 별개 문장이라 중간 실패 시 주문만 취소되고 재고가 증발했다.
    async fn cancel_owned_pending(&self, order_id: i64, user_id: i64) -> anyhow::Result<bool> {
        let mut tx = self.pool.begin().await?;
        let affected = sqlx::query(
            "UPDATE shop_orders SET status = 'cancelled' WHERE id = $1 AND user_id = $2 AND status = 'pending'",
        )
        .bind(order_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if affected == 0 {
            return Ok(false); // tx drop = rollback
        }
        sqlx::query(
            r#"UPDATE shop_product_options o SET stock = o.stock + i.qty
               FROM shop_order_items i
               WHERE i.order_id = $1 AND i.option_id = o.id"#,
        )
        .bind(order_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            r#"UPDATE shop_products p SET stock = p.stock + i.qty
               FROM shop_order_items i
               WHERE i.order_id = $1 AND i.option_id IS NULL AND i.option_name = ''
                 AND i.product_id = p.id"#,
        )
        .bind(order_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn notify(&self, user_id: Option<i64>, message: &str) -> anyhow::Result<()> {
        let Some(uid) = user_id else {
            return Ok(());
        };
        notifications::ActiveModel {
            user_id: Set(uid),
            message: Set(message.to_string()),
            post_id: Set(None),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;
        Ok(())
    }
}
