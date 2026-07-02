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
        let row: Option<(String, Option<i64>, i64, i64, String)> = sqlx::query_as(
            "SELECT status, user_id, total, ship_fee, order_no FROM shop_orders WHERE id = $1",
        )
        .bind(order_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(status, user_id, total, ship_fee, order_no)| OrderSnapshot {
            status,
            user_id,
            total,
            ship_fee,
            order_no,
        }))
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
        sqlx::query(
            r#"UPDATE shop_products p SET stock = p.stock + i.qty
               FROM shop_order_items i
               WHERE i.order_id = $1 AND i.option_id IS NULL AND i.product_id = p.id"#,
        )
        .bind(order_id)
        .execute(&self.pool)
        .await?;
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
