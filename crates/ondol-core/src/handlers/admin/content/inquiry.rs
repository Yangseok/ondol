//! 1:1 문의 관리 (D-022, D-160 분해) — 답변 등록·삭제.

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
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

// ----- 1:1 문의 관리 (D-022) -----

#[derive(Serialize, sqlx::FromRow)]
struct InquiryRow {
    id: i64,
    title: String,
    content: String,
    answer: Option<String>,
    created_at: DateTime<Utc>,
    username: String,
    nickname: String,
}

#[derive(Deserialize)]
pub struct AnswerForm {
    pub answer: String,
}

pub async fn inquiries_list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Inquiries>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM inquiries")
        .fetch_one(&state.pool)
        .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, InquiryRow>(
        r#"SELECT i.id, i.title, i.content, i.answer, i.created_at, u.username, u.nickname
           FROM inquiries i JOIN users u ON u.id = i.user_id
           ORDER BY (i.answer IS NOT NULL), i.id DESC LIMIT $1 OFFSET $2"#,
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("inquiries", &rows);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/inquiries.html", &ctx)?.into_response())
}

pub async fn inquiry_answer(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Inquiries>,
    Path(id): Path<i64>,
    Form(form): Form<AnswerForm>,
) -> Result<Redirect> {
    let answer = form.answer.trim();
    if let Some(inq) = crate::entities::inquiries::Entity::find_by_id(id).one(&state.db).await? {
        if !answer.is_empty() {
            let user_id = inq.user_id;
            let title_short: String = inq.title.chars().take(30).collect();
            let mut am: crate::entities::inquiries::ActiveModel = inq.into();
            am.answer = Set(Some(answer.to_string()));
            am.answered_at = Set(Some(chrono::Utc::now().fixed_offset()));
            am.update(&state.db).await?;
            // 답변 알림 (알림함에서 확인)
            crate::entities::notifications::ActiveModel {
                user_id: Set(user_id),
                message: Set(format!("nt.inquiry_answer\u{1f}{}", title_short)),
                post_id: Set(None),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to("/admin/inquiries"))
}

/// POST /admin/inquiries/{id}/delete — 문의 단일 삭제.
pub async fn inquiry_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Inquiries>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    crate::entities::inquiries::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/inquiries"))
}

// POST /admin/inquiries/bulk-delete — 선택한 문의 일괄 삭제.
bulk_delete_handler!(inquiries_bulk_delete, crate::entities::inquiries::Entity, crate::entities::inquiries::Column, Capability::Inquiries, "/admin/inquiries");
