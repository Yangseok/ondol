//! 주문 리포지토리 구현 (D-036) — [`OrderRepository`] 포트 어댑터.
//! 기존 admin::shop_order_status / shop::order_cancel 의 SQL이 이리로 모였다.
//! 복잡 쿼리(조인/조건부 UPDATE)는 sqlx, 단순 삽입은 SeaORM (D-003).

use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, DatabaseConnection};
use sqlx::PgPool;

use crate::application::order_status::{OrderRepository, OrderSnapshot};
use crate::entities::notifications;

pub struct SeaOrmOrderRepository {
    db: DatabaseConnection,
    pool: PgPool,
}

impl SeaOrmOrderRepository {
    pub fn new(db: DatabaseConnection, pool: PgPool) -> Self {
        Self { db, pool }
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

    async fn add_points_earned(&self, order_id: i64, delta: i64) -> anyhow::Result<()> {
        // 음수로 내려가지 않게 바닥을 둔다 — 회수는 실지급분만 하므로 정상 경로에선 0 이하로 갈 수 없지만,
        // 백필된 과거 주문 등 경계에서 방어한다 (D-138).
        sqlx::query(
            "UPDATE shop_orders SET points_earned = GREATEST(points_earned + $1, 0) WHERE id = $2",
        )
        .bind(delta)
        .bind(order_id)
        .execute(&self.pool)
        .await?;
        Ok(())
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

    async fn transition(&self, order_id: i64, from: &str, to: &str) -> anyhow::Result<bool> {
        let affected = sqlx::query("UPDATE shop_orders SET status = $1 WHERE id = $2 AND status = $3")
            .bind(to)
            .bind(order_id)
            .bind(from)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(affected > 0)
    }

    async fn cancel_owned_pending(&self, order_id: i64, user_id: i64) -> anyhow::Result<bool> {
        let affected = sqlx::query(
            "UPDATE shop_orders SET status = 'cancelled' WHERE id = $1 AND user_id = $2 AND status = 'pending'",
        )
        .bind(order_id)
        .bind(user_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected > 0)
    }

    async fn restore_stock(&self, order_id: i64) -> anyhow::Result<()> {
        // 옵션 품목은 옵션 행으로, 일반 품목은 상품 행으로 복원 (D-033)
        sqlx::query(
            r#"UPDATE shop_product_options o SET stock = o.stock + i.qty
               FROM shop_order_items i
               WHERE i.order_id = $1 AND i.option_id = o.id"#,
        )
        .bind(order_id)
        .execute(&self.pool)
        .await?;
        // 옵션 없이 주문한 품목만 상품 재고로 복원한다 (D-138).
        //
        // `option_id`는 ON DELETE SET NULL 이라, 관리자가 옵션을 지우면 옵션 주문이었던 품목도
        // `option_id IS NULL`이 된다. 그대로 두면 옵션 재고 대신 아무도 읽지 않는
        // `shop_products.stock`(옵션이 있는 상품에서는 유령 컬럼)에 더해져 수치만 부풀었다.
        // 주문 시점 `option_name`이 남아 있으므로 "옵션 주문이었는데 옵션이 사라진" 품목을 구분해
        // 제외한다 — 되돌릴 대상이 없으므로 복원하지 않는 것이 맞다.
        let restored = sqlx::query(
            r#"UPDATE shop_products p SET stock = p.stock + i.qty
               FROM shop_order_items i
               WHERE i.order_id = $1 AND i.option_id IS NULL AND i.option_name = ''
                 AND i.product_id = p.id"#,
        )
        .bind(order_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        // 복원되지 못한 옵션 주문이 있으면 운영자가 알아야 한다(수동 재고 조정 대상)
        let orphaned: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM shop_order_items
             WHERE order_id = $1 AND option_id IS NULL AND option_name <> ''",
        )
        .bind(order_id)
        .fetch_one(&self.pool)
        .await?;
        if orphaned > 0 {
            tracing::warn!(
                order = order_id,
                orphaned,
                restored,
                "취소된 주문에 삭제된 옵션 품목이 있어 재고를 복원하지 못했다 — 수동 조정 필요"
            );
        }
        Ok(())
    }

    async fn give_points(&self, user_id: i64, amount: i64, reason: &str) -> anyhow::Result<()> {
        crate::points::give(&self.db, user_id, amount, reason)
            .await
            .map_err(|e| anyhow::anyhow!("포인트 처리 실패: {}", e.message))?;
        Ok(())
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
