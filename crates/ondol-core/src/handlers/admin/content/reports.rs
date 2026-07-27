//! 신고 처리 (D-020, D-160 분해).
//!
//! 처리 결과는 ML 라벨로 보존된다 (D-136) — "관리자가 스팸으로 판정했다"는
//! 사후 학습의 정답지라, 신고를 지워도 판단은 남긴다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter,
};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::domain::access::Capability;
use crate::entities::{comments, posts, reports};
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

// ----- 신고 관리 (D-020) -----

#[derive(Serialize, sqlx::FromRow)]
struct ReportRow {
    id: i64,
    reason: String,
    resolved: bool,
    resolution: String,
    created_at: DateTime<Utc>,
    reporter: String,
    post_id: Option<i64>,
    comment_id: Option<i64>,
    target_post_id: Option<i64>,
    summary: Option<String>,
}

pub async fn reports_list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reports>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM reports")
        .fetch_one(&state.pool)
        .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, ReportRow>(
        r#"SELECT r.id, r.reason, r.resolved, r.resolution, r.created_at, u.username AS reporter,
                  r.post_id, r.comment_id,
                  COALESCE(r.post_id, c.post_id) AS target_post_id,
                  COALESCE(p.title, LEFT(c.content, 40)) AS summary
           FROM reports r
           JOIN users u ON u.id = r.reporter_id
           LEFT JOIN posts p ON p.id = r.post_id
           LEFT JOIN comments c ON c.id = r.comment_id
           ORDER BY r.resolved, r.id DESC LIMIT $1 OFFSET $2"#,
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("reports", &rows);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/reports.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ResolveForm {
    /// "spam" = 신고 정당(악성 확정), 그 외 = 기각. 템플릿의 hidden 필드.
    #[serde(default)]
    pub verdict: String,
}

pub async fn report_resolve(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reports>,
    Path(id): Path<i64>,
    Form(form): Form<ResolveForm>,
) -> Result<Redirect> {
    if let Some(r) = reports::Entity::find_by_id(id).one(&state.db).await? {
        let is_spam = form.verdict == "spam";
        // ML 라벨 보존(D-136): 스팸 확정 시 대상 본문 스냅샷을 조정 이벤트로 남긴다.
        // 관리자가 신고를 인정하되 글을 지우지 않을 수도 있어(경고만) 확정 시점에 라벨을 고정한다.
        if is_spam {
            let action = crate::moderation::report_resolution_action(true);
            if let Some(cid) = r.comment_id {
                if let Some(c) = comments::Entity::find_by_id(cid).one(&state.db).await? {
                    let board_id = posts::Entity::find_by_id(c.post_id)
                        .one(&state.db)
                        .await?
                        .map(|p| p.board_id);
                    crate::moderation::record(
                        &state.db, "comment", c.id, action, Some(user.id), board_id,
                        c.user_id, &c.guest_name, "", &c.content, "report",
                    )
                    .await;
                }
            } else if let Some(pid) = r.post_id {
                if let Some(p) = posts::Entity::find_by_id(pid).one(&state.db).await? {
                    crate::moderation::record(
                        &state.db, "post", p.id, action, Some(user.id), Some(p.board_id),
                        p.user_id, &p.guest_name, &p.title, &p.content, "report",
                    )
                    .await;
                }
            }
        }
        let mut am: reports::ActiveModel = r.into();
        am.resolved = Set(true);
        am.resolution = Set(crate::moderation::resolution_value(is_spam).to_string());
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/reports"))
}

// POST /admin/reports/bulk-delete — 신고 기록만 삭제(대상 글/댓글은 보존, FK 없음).
bulk_delete_handler!(reports_bulk_delete, reports::Entity, reports::Column, Capability::Reports, "/admin/reports");

/// POST /admin/reports/{id}/delete — 신고 건 단일 삭제(대상 글/댓글은 보존).
pub async fn report_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Reports>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    reports::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/reports"))
}
