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

        // 가용성 검증 (D-138) — 재고 부족과 구분해서 먼저 막는다. 트랜잭션 안이라 검사와 차감 사이에
        // 상품이 바뀌어도 일관적이다. 웹·API가 이 경로를 공유하므로 규칙이 갈라지지 않는다.
        for l in &draft.lines {
            let row: Option<(bool, bool)> = sqlx::query_as(
                "SELECT p.is_active,
                        EXISTS(SELECT 1 FROM shop_product_options o WHERE o.product_id = p.id AND o.is_active)
                 FROM shop_products p WHERE p.id = $1",
            )
            .bind(l.product_id)
            .fetch_optional(&mut *tx)
            .await?;
            let Some((is_active, has_options)) = row else {
                tx.rollback().await?;
                return Ok(Placement::Unavailable); // 삭제된 상품
            };
            // 판매중지 상품 — 예전에는 장바구니에 담아둔 뒤 그대로 결제됐다(웹만; API는 막고 있었다)
            if !is_active {
                tx.rollback().await?;
                return Ok(Placement::Unavailable);
            }
            match l.option_id {
                // 옵션이 생긴 상품을 옵션 없이 담아둔 경우 — 그대로 두면 옵션 재고가 아니라
                // 쓰이지 않는 `shop_products.stock`(유령 컬럼)에서 차감돼, 상세는 품절인데 주문이 성립한다
                None if has_options => {
                    tx.rollback().await?;
                    return Ok(Placement::Unavailable);
                }
                Some(oid) => {
                    let belongs: Option<(i64,)> = sqlx::query_as(
                        "SELECT id FROM shop_product_options WHERE id = $1 AND product_id = $2 AND is_active",
                    )
                    .bind(oid)
                    .bind(l.product_id)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if belongs.is_none() {
                        tx.rollback().await?;
                        return Ok(Placement::Unavailable); // 삭제됐거나 다른 상품의 옵션
                    }
                }
                None => {}
            }
        }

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
                // 어느 줄에서 막혔는지 남긴다 (D-153) — 뭉뚱그리면 사용자가 장바구니를
                // 하나씩 지우며 범인을 찾아야 한다. 이름은 주문 시점 스냅샷 값.
                return Ok(Placement::OutOfStock(l.product_name.clone()));
            }
        }

        let order_no = format!(
            "{}-{}",
            chrono::Utc::now().format("%Y%m%d"),
            uuid::Uuid::new_v4().simple().to_string()[..6].to_uppercase()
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
