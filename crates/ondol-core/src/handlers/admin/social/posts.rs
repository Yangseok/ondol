//! ② 목록 + ④ 상세 — `/admin/social/list`, `/admin/social/{id}`(+retry/cancel/delete).
//!
//! 상태 전이(재시도·취소·삭제)는 규칙이 붙어 있어 [`crate::application::social_publish`] 로
//! 내려보낸다. 읽기 두 화면은 쿼리 모델이라 여기 그대로 둔다.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::{PostRow, POST_COLUMNS};
use crate::error::{AppError, Result};
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, paginate, render, ADMIN_PER_PAGE};
use crate::AppState;

#[derive(Deserialize)]
pub struct ListQuery {
    pub q: Option<String>,
    pub p: Option<i64>,
}

/// GET /admin/social/list — 상태·본문 검색이 있는 목록.
pub async fn list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(params): Query<ListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM social_posts WHERE ($1 = '' OR body ILIKE $2)")
            .bind(&q)
            .bind(&like)
            .fetch_one(&state.pool)
            .await?;
    let pager = paginate(params.p.unwrap_or(1), total, ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, PostRow>(&format!(
        r#"SELECT {POST_COLUMNS}
             FROM social_posts p
            WHERE ($1 = '' OR p.body ILIKE $2)
            ORDER BY p.id DESC LIMIT $3 OFFSET $4"#
    ))
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("rows", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/social_list.html", &ctx)?.into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct DeliveryRow {
    id: i64,
    label: String,
    kind: String,
    rendered_body: String,
    status: String,
    attempts: i32,
    failure_kind: String,
    last_error: String,
    external_ref: String,
    next_attempt_at: DateTime<Utc>,
    sent_at: Option<DateTime<Utc>>,
}

/// GET /admin/social/{id} — 전달별 상태·오류·재시도.
pub async fn detail(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Response> {
    let post = sqlx::query_as::<_, PostRow>(
        r#"SELECT p.id, p.body, p.link_url, p.status, p.scheduled_at, p.created_at,
                  NULL::text AS channels, 0::bigint AS failed
             FROM social_posts p WHERE p.id = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| AppError::not_found("social post"))?;

    let deliveries = sqlx::query_as::<_, DeliveryRow>(
        "SELECT d.id, a.label, a.kind, d.rendered_body, d.status, d.attempts,
                d.failure_kind, d.last_error, d.external_ref, d.next_attempt_at, d.sent_at
           FROM social_deliveries d JOIN social_accounts a ON a.id = d.account_id
          WHERE d.post_id = $1 ORDER BY d.id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    let reject_reason: String =
        sqlx::query_scalar("SELECT reject_reason FROM social_posts WHERE id = $1")
            .bind(id)
            .fetch_one(&state.pool)
            .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("post", &post);
    ctx.insert("deliveries", &deliveries);
    if !reject_reason.is_empty() {
        ctx.insert("reject_reason", &reject_reason);
    }
    Ok(render(&state, "admin/social_detail.html", &ctx)?.into_response())
}

/// POST /admin/social/{id}/retry — 실패한 전달을 다시 대기로.
pub async fn retry(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    state.social().retry(id).await?;
    Ok(Redirect::to(&format!("/admin/social/{id}")))
}

/// POST /admin/social/{id}/cancel — 아직 안 나간 예약을 되돌린다.
pub async fn cancel(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    state.social().cancel(id).await?;
    Ok(Redirect::to(&format!("/admin/social/{id}")))
}

/// POST /admin/social/{id}/delete
pub async fn delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    state.social().delete(id).await?;
    Ok(Redirect::to("/admin/social"))
}
