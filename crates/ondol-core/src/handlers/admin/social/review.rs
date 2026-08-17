//! ⑥ 승인 흐름 (D-259, Phase 2.5) — `/admin/social/review`.
//!
//! 위키 승인 화면(D-038)은 diff 를 안 보여주고 승인/반려 시 작성자에게 알림도 안 간다.
//! PRD §4-4 가 요구하는 셋 — ①이력 ②알림 ③반려 — 을 여기서 채운다. 승인 이후
//! 재수정→재검토 되돌리기는 만들지 않는다: 예약된 포스트를 편집하는 기능 자체가 이
//! 코드베이스에 없다(취소/재시도/삭제뿐). 없는 진입점의 방어는 추측성 설계다(D-259).
//!
//! 승인 판정(전달을 언제 만드는가·수정이면 리비전·작성자 알림)은
//! [`crate::application::social_publish`] 에 있다 — 이 파일은 폼과 리다이렉트만 다룬다.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::{flash_error, FlashQuery};
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

#[derive(Serialize, sqlx::FromRow)]
struct ReviewRow {
    id: i64,
    body: String,
    link_url: String,
    scheduled_at: Option<DateTime<Utc>>,
    author_name: Option<String>,
    pending_account_ids: String,
}

#[derive(Deserialize)]
pub struct ReviewActionForm {
    /// 수정 후 승인일 때만 채워진다(그대로 승인이면 폼에 없거나 원문과 같다).
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub reason: String,
}

/// GET /admin/social/review — 검토 대기 목록.
pub async fn page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::SocialApprove>,
    Query(q): Query<FlashQuery>,
) -> Result<Response> {
    let rows = sqlx::query_as::<_, ReviewRow>(
        "SELECT p.id, p.body, p.link_url, p.scheduled_at, u.nickname AS author_name,
                p.pending_account_ids
           FROM social_posts p LEFT JOIN users u ON u.id = p.author_id
          WHERE p.status = 'review' ORDER BY p.scheduled_at",
    )
    .fetch_all(&state.pool)
    .await?;
    let accounts = state.social().active_accounts().await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("reviews", &rows);
    ctx.insert("accounts", &accounts);
    if let Some(e) = flash_error(q.error.as_deref(), &["input"]) {
        ctx.insert("error", e);
    }
    ctx.insert("ok", &q.ok.is_some());
    Ok(render(&state, "admin/social_review.html", &ctx)?.into_response())
}

/// POST /admin/social/review/{id}/approve — 그대로 승인.
pub async fn approve(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::SocialApprove>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    state.social().approve(id, user.id, &user.nickname, None, "").await?;
    Ok(Redirect::to("/admin/social/review?ok=1"))
}

/// POST /admin/social/review/{id}/edit_approve — 그 자리에서 고친 뒤 승인(§4-4 인라인 수정).
pub async fn edit_approve(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::SocialApprove>,
    Path(id): Path<i64>,
    Form(form): Form<ReviewActionForm>,
) -> Result<Redirect> {
    let body = form.body.trim();
    if body.is_empty() {
        return Ok(Redirect::to("/admin/social/review?error=input"));
    }
    state.social().approve(id, user.id, &user.nickname, Some(body), form.reason.trim()).await?;
    Ok(Redirect::to("/admin/social/review?ok=1"))
}

/// POST /admin/social/review/{id}/reject — 반려. 방향 자체가 틀린 글은 고치는 게 아니라
/// 되돌린다(§4-4) — 승인자가 고쳐 쓰는 게 기본이 되면 그건 승인이 아니라 대필이다.
pub async fn reject(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::SocialApprove>,
    Path(id): Path<i64>,
    Form(form): Form<ReviewActionForm>,
) -> Result<Redirect> {
    state.social().reject(id, &user.nickname, form.reason.trim()).await?;
    Ok(Redirect::to("/admin/social/review?ok=1"))
}
