//! 상품 후기 (D-033, D-162 분해) — 구매 확정(paid/shipping/done) 회원만, 상품당 1개.

use axum::extract::{Path, State};
use axum::response::Redirect;
use serde::Deserialize;
use tower_sessions::Session;

use crate::domain::access::Capability;
use crate::error::Result;
use crate::handlers::guard;
use crate::AppState;


// ----- 후기 (D-033) -----

#[derive(Deserialize)]
pub struct ReviewForm {
    pub rating: i64,
    pub content: String,
}

/// POST /shop/item/{id}/review — 후기 작성 (구매 확정 회원, 상품당 1개)
pub async fn review_create(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<ReviewForm>,
) -> Result<Redirect> {
    let purchased: Option<(i64,)> = sqlx::query_as(
        r#"SELECT i.id FROM shop_order_items i JOIN shop_orders o ON o.id = i.order_id
           WHERE i.product_id = $1 AND o.user_id = $2 AND o.status IN ('paid','shipping','done')
           LIMIT 1"#,
    )
    .bind(id)
    .bind(user.id)
    .fetch_optional(&state.pool)
    .await?;
    let content = form.content.trim();
    if purchased.is_none() || content.is_empty() {
        return Ok(Redirect::to(&format!("/shop/item/{id}")));
    }
    sqlx::query(
        r#"INSERT INTO shop_reviews (product_id, user_id, rating, content) VALUES ($1, $2, $3, $4)
           ON CONFLICT (product_id, user_id) DO NOTHING"#,
    )
    .bind(id)
    .bind(user.id)
    .bind(form.rating.clamp(1, 5))
    .bind(content)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!("/shop/item/{id}?msg=review#reviews")))
}

/// POST /shop/review/{id}/delete — 본인 또는 관리자
pub async fn review_delete(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(i64, i64)> =
        sqlx::query_as("SELECT product_id, user_id FROM shop_reviews WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((product_id, owner_id)) = row else {
        return Ok(Redirect::to("/shop"));
    };
    if owner_id == user.id || user.has(Capability::Shop) {
        sqlx::query("DELETE FROM shop_reviews WHERE id = $1").bind(id).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/shop/item/{product_id}#reviews")))
}
