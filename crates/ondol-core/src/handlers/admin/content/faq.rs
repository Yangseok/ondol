//! FAQ 관리 (D-022, D-160 분해).
//!
//! 원본의 구역 주석은 `WAF 관리 (D-040)` 라고 적혀 있었지만 **실제 내용은 FAQ**였다
//! (WAF 관리는 `admin/settings.rs`). 분해하면서 사실에 맞췄다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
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

bulk_delete_handler!(faqs_bulk_delete, crate::entities::faqs::Entity, crate::entities::faqs::Column, Capability::Faqs, "/admin/faqs");

// ----- WAF 관리 (D-040) -----

#[derive(Deserialize)]
pub struct FaqForm {
    pub question: String,
    pub answer: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

/// GET /admin/faqs — FAQ 목록(질문 검색 + 페이지네이션). 등록/수정은 별도 페이지.
pub async fn faqs_list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Faqs>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM faqs WHERE ($1 = '' OR question ILIKE $2)")
            .bind(&q)
            .bind(&like)
            .fetch_one(&state.pool)
            .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    #[derive(Serialize, sqlx::FromRow)]
    struct FaqRow {
        id: i64,
        question: String,
        sort_order: i64,
    }
    let items = sqlx::query_as::<_, FaqRow>(
        "SELECT id, question, sort_order FROM faqs
         WHERE ($1 = '' OR question ILIKE $2)
         ORDER BY sort_order, id LIMIT $3 OFFSET $4",
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("faqs", &items);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/faqs.html", &ctx)?.into_response())
}

/// GET /admin/faqs/new — 새 FAQ 등록 폼
pub async fn faq_new_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Faqs>) -> Result<Response> {
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/faq_new.html", &ctx)?.into_response())
}

/// GET /admin/faqs/{id}/edit — FAQ 수정 폼
pub async fn faq_edit_form(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Faqs>,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(faq) = crate::entities::faqs::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/faqs").into_response());
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("faq", &faq);
    Ok(render(&state, "admin/faq_edit.html", &ctx)?.into_response())
}

/// POST /admin/faqs/{id}/edit — FAQ 수정
pub async fn faq_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Faqs>,
    Path(id): Path<i64>,
    Form(form): Form<FaqForm>,
) -> Result<Redirect> {
    let question = form.question.trim();
    let answer = form.answer.trim();
    if !question.is_empty() && !answer.is_empty() {
        if let Some(faq) = crate::entities::faqs::Entity::find_by_id(id).one(&state.db).await? {
            let mut am: crate::entities::faqs::ActiveModel = faq.into();
            am.question = Set(question.to_string());
            am.answer = Set(answer.to_string());
            am.sort_order = Set(form.sort_order.unwrap_or(0));
            am.update(&state.db).await?;
        }
    }
    Ok(Redirect::to("/admin/faqs"))
}

pub async fn faq_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Faqs>,
    Form(form): Form<FaqForm>,
) -> Result<Redirect> {
    let question = form.question.trim();
    let answer = form.answer.trim();
    if !question.is_empty() && !answer.is_empty() {
        crate::entities::faqs::ActiveModel {
            question: Set(question.to_string()),
            answer: Set(answer.to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/faqs"))
}

pub async fn faq_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Faqs>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    crate::entities::faqs::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/faqs"))
}
