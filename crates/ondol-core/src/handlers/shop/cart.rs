//! 장바구니 (D-032/D-033, D-162 분해).
//!
//! **비회원도 담을 수 있다** — `owner_key` 가 `u:{user_id}` 또는 `s:{visitor_id}` 이고,
//! 로그인 시 게스트 장바구니가 회원 것으로 병합된다(`merge_guest_cart`, 한 CTE 로 원자적 — D-153).

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::handlers::{page_context, render};
use crate::AppState;

use super::{cart_owner, ship_fee_for};

// ----- 장바구니 -----

#[derive(Deserialize)]
pub struct CartAddForm {
    pub product_id: i64,
    pub option_id: Option<i64>,
    pub qty: Option<i64>,
}

/// POST /shop/cart — 장바구니 담기 (이미 있으면 수량 합산, 옵션 상품은 옵션 필수)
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
    // 옵션 검증: 옵션이 있는 상품은 해당 상품의 옵션이어야 하고, 없으면 선택 강제
    let option_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM shop_product_options WHERE product_id = $1 AND is_active")
            .bind(form.product_id)
            .fetch_one(&state.pool)
            .await?;
    let option_id = if option_count > 0 {
        let Some(oid) = form.option_id else {
            return Ok(Redirect::to(&format!("/shop/item/{}?error=option", form.product_id)));
        };
        let valid: Option<(i64,)> = sqlx::query_as(
            "SELECT id FROM shop_product_options WHERE id = $1 AND product_id = $2 AND is_active",
        )
        .bind(oid)
        .bind(form.product_id)
        .fetch_optional(&state.pool)
        .await?;
        if valid.is_none() {
            return Ok(Redirect::to(&format!("/shop/item/{}?error=option", form.product_id)));
        }
        Some(oid)
    } else {
        None
    };
    sqlx::query(
        r#"INSERT INTO shop_cart (owner_key, product_id, option_id, qty) VALUES ($1, $2, $3, $4)
           ON CONFLICT (owner_key, product_id, COALESCE(option_id, 0))
           DO UPDATE SET qty = LEAST(shop_cart.qty + $4, 999)"#,
    )
    .bind(&owner)
    .bind(form.product_id)
    .bind(option_id)
    .bind(qty)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/shop/cart"))
}

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct CartRow {
    pub(super) id: i64,
    pub(super) product_id: i64,
    pub(super) option_id: Option<i64>,
    pub(super) name: String,
    pub(super) option_name: String,
    pub(super) price: i64,
    pub(super) stock: i64,
    pub(super) image: String,
    pub(super) qty: i64,
    pub(super) subtotal: i64,
    /// 주문 불가 여부 (D-138) — 판매중지됐거나, 옵션이 생긴 상품을 옵션 없이 담아둔 경우.
    /// 표시만 담당하고 실제 차단은 주문 트랜잭션(`place_tx`)이 한다.
    pub(super) unavailable: bool,
}

/// 장바구니 행 (옵션 인지: 단가 = 상품가 + 옵션 추가금, 재고 = 옵션 재고 우선)
pub(super) async fn cart_rows(state: &AppState, owner: &str) -> Result<Vec<CartRow>> {
    Ok(sqlx::query_as::<_, CartRow>(
        r#"SELECT c.id, p.id AS product_id, c.option_id, p.name,
                  COALESCE(o.name, '') AS option_name,
                  (p.price + COALESCE(o.extra_price, 0)) AS price,
                  COALESCE(o.stock, p.stock) AS stock,
                  p.image, c.qty,
                  ((p.price + COALESCE(o.extra_price, 0)) * c.qty) AS subtotal,
                  (NOT p.is_active
                   OR (c.option_id IS NULL
                       AND EXISTS(SELECT 1 FROM shop_product_options x WHERE x.product_id = p.id AND x.is_active))
                   OR (c.option_id IS NOT NULL AND NOT COALESCE(o.is_active, false))
                  ) AS unavailable
           FROM shop_cart c
           JOIN shop_products p ON p.id = c.product_id
           LEFT JOIN shop_product_options o ON o.id = c.option_id
           WHERE c.owner_key = $1 ORDER BY c.id"#,
    )
    .bind(owner)
    .fetch_all(&state.pool)
    .await?)
}

#[derive(Deserialize)]
pub struct CartPageParams {
    pub error: Option<String>,
    /// 재고 부족 품목명 (D-153) — 안내 문구의 `{item}` 자리에 들어간다.
    #[serde(default)]
    pub item: Option<String>,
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
    let subtotal: i64 = rows.iter().map(|r| r.subtotal).sum();
    let ship_fee = ship_fee_for(&state, subtotal).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("items", &rows);
    ctx.insert("subtotal", &subtotal);
    ctx.insert("ship_fee", &ship_fee);
    ctx.insert("total", &(subtotal + ship_fee));
    ctx.insert("cart_count", &rows.iter().map(|r| r.qty).sum::<i64>());
    // 주문 실패 안내 — 재고 부족과 판매중지/옵션 불일치를 구분한다 (D-138)
    if let Some(key) = match params.error.as_deref() {
        Some("stock") => Some("shop.err.stock"),
        Some("unavailable") => Some("shop.err.unavailable"),
        Some("too_large") => Some("shop.err.too_large"), // D-153: 합계가 표현 범위를 넘음
        _ => None,
    } {
        // 재고 부족은 **어느 품목인지** 넣어 준다 (D-153). 품목명이 없으면(구버전 링크)
        // 자리표시자를 지워 예전 문장 그대로 읽히게 한다.
        let msg = crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, key)
            .replace("{item}", params.item.as_deref().unwrap_or("").trim());
        ctx.insert("error", &msg);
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
