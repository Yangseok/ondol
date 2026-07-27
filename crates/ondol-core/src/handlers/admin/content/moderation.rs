//! AI 판정 기록 검토 (D-136, D-160 분해) — 기록된 스팸 플래그에 정답 라벨을 붙인다.
//!
//! 차단은 하지 않고 **기록만** 한다(Phase 0). 여기서 붙인 라벨이 학습 데이터가 된다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

// ----- AI 판정 기록 검토 (D-136) — 기록된 스팸 플래그를 확인하고 정답 라벨을 붙인다 -----

#[derive(Serialize, sqlx::FromRow)]
struct ModEventRow {
    id: i64,
    action: String,
    target_kind: String,
    target_id: i64,
    title: String,
    body: String,
    reason: String,
    review: String,
    created_at: DateTime<Utc>,
}

/// GET /admin/moderation — AI가 스팸으로 플래그한 기록 목록(미검토 우선). 페이지네이션(D-043).
pub async fn moderation_list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reports>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM moderation_events WHERE action IN ('ml_spam','llm_spam','ml_risk')")
            .fetch_one(&state.pool)
            .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, ModEventRow>(
        r#"SELECT id, action, target_kind, target_id,
                  LEFT(title, 60) AS title, LEFT(body, 160) AS body, reason, review, created_at
           FROM moderation_events
           WHERE action IN ('ml_spam','llm_spam','ml_risk')
           ORDER BY (review = 'pending') DESC, id DESC
           LIMIT $1 OFFSET $2"#,
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("events", &rows);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/moderation.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ReviewForm {
    /// "confirmed"(실제 스팸) | "rejected"(오탐). 그 외는 무시.
    #[serde(default)]
    pub verdict: String,
}

/// POST /admin/moderation/{id}/review — 관리자 검토 결과 기록(= 재학습 정답 라벨).
pub async fn moderation_review(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Reports>,
    Path(id): Path<i64>,
    Form(form): Form<ReviewForm>,
) -> Result<Redirect> {
    let review = match form.verdict.as_str() {
        "confirmed" => "confirmed",
        "rejected" => "rejected",
        _ => return Ok(Redirect::to("/admin/moderation")),
    };
    sqlx::query("UPDATE moderation_events SET review = $1 WHERE id = $2")
        .bind(review)
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/moderation"))
}
