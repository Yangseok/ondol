//! 상점 리포지토리 sqlx 구현 (D-035) — 도메인 포트 [`ShopRepository`]의 어댑터.
//! 기존 checkout 핸들러에 있던 장바구니 적재 + 주문 트랜잭션 SQL이 이리로 모였다.

use sqlx::PgPool;

use crate::application::place_order::{Placement, ShopRepository};
use crate::domain::shop::{CartLine, DraftOrder, Money, Quantity};

pub struct SqlxShopRepository {
    pool: PgPool,
}

impl SqlxShopRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct CartRow {
    product_id: i64,
    option_id: Option<i64>,
    name: String,
    option_name: String,
    price: i64,
    qty: i64,
}

impl ShopRepository for SqlxShopRepository {
    async fn cart_lines(&self, owner: &str) -> anyhow::Result<Vec<CartLine>> {
        let rows = sqlx::query_as::<_, CartRow>(
            r#"SELECT p.id AS product_id, c.option_id, p.name,
                      COALESCE(o.name, '') AS option_name,
                      (p.price + COALESCE(o.extra_price, 0)) AS price,
                      c.qty
               FROM shop_cart c
               JOIN shop_products p ON p.id = c.product_id
               LEFT JOIN shop_product_options o ON o.id = c.option_id
               WHERE c.owner_key = $1 ORDER BY c.id"#,
        )
        .bind(owner)
        .fetch_all(&self.pool)
        .await?;

        let mut lines = Vec::with_capacity(rows.len());
        for r in rows {
            lines.push(CartLine {
                product_id: r.product_id,
                option_id: r.option_id,
                product_name: r.name,
                option_name: r.option_name,
                unit_price: Money::new(r.price)
                    .map_err(|e| anyhow::anyhow!("장바구니 가격 오류: {e:?}"))?,
                qty: Quantity::new(r.qty)
                    .map_err(|e| anyhow::anyhow!("장바구니 수량 오류: {e:?}"))?,
            });
        }
        Ok(lines)
    }

    async fn place_order(&self, owner: &str, draft: &DraftOrder) -> anyhow::Result<Placement> {
        // owner는 회원 주문 키 "u:{id}" (비회원 주문은 아직 미지원, D-032 미해결)
        let user_id: i64 = owner
            .strip_prefix("u:")
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| anyhow::anyhow!("회원 주문만 지원합니다: {owner}"))?;
        self.place_tx(user_id, draft, Some(owner)).await
    }

    async fn place_order_items(&self, user_id: i64, draft: &DraftOrder) -> anyhow::Result<Placement> {
        self.place_tx(user_id, draft, None).await
    }
}

impl SqlxShopRepository {
    /// 주문 트랜잭션 본체 — 재고 차감(옵션 인지) → 주문/품목 기록 → (장바구니 주문이면) 비움.
    /// 웹 체크아웃과 외부 API 주문이 이 한 경로를 공유해 규칙이 갈라지지 않는다.
    async fn place_tx(
        &self,
        user_id: i64,
        draft: &DraftOrder,
        clear_cart_owner: Option<&str>,
    ) -> anyhow::Result<Placement> {
        let mut tx = self.pool.begin().await?;
        // 재고 차감(옵션 인지) — 조건부 UPDATE라 동시 주문에도 음수 불가
        for l in &draft.lines {
            let affected = if let Some(oid) = l.option_id {
                sqlx::query(
                    "UPDATE shop_product_options SET stock = stock - $1 WHERE id = $2 AND stock >= $1",
                )
                .bind(l.qty.value())
                .bind(oid)
                .execute(&mut *tx)
                .await?
                .rows_affected()
            } else {
                sqlx::query(
                    "UPDATE shop_products SET stock = stock - $1 WHERE id = $2 AND stock >= $1",
                )
                .bind(l.qty.value())
                .bind(l.product_id)
                .execute(&mut *tx)
                .await?
                .rows_affected()
            };
            if affected == 0 {
                tx.rollback().await?;
                return Ok(Placement::OutOfStock);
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
        .bind(user_id)
        .bind(&draft.orderer.name)
        .bind(&draft.orderer.phone)
        .bind(&draft.orderer.address)
        .bind(&draft.orderer.memo)
        .bind(draft.total.won())
        .bind(draft.ship_fee.won())
        .bind(&draft.orderer.depositor)
        .fetch_one(&mut *tx)
        .await?;

        for l in &draft.lines {
            sqlx::query(
                r#"INSERT INTO shop_order_items (order_id, product_id, option_id, product_name, option_name, price, qty)
                   VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
            )
            .bind(order_id)
            .bind(l.product_id)
            .bind(l.option_id)
            .bind(&l.product_name)
            .bind(&l.option_name)
            .bind(l.unit_price.won())
            .bind(l.qty.value())
            .execute(&mut *tx)
            .await?;
        }

        if let Some(owner) = clear_cart_owner {
            sqlx::query("DELETE FROM shop_cart WHERE owner_key = $1")
                .bind(owner)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(Placement::Placed(order_id))
    }
}
