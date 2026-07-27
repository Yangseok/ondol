//! 설문조사 관리 (D-023, D-160 분해).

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

bulk_delete_handler!(polls_bulk_delete, crate::entities::polls::Entity, crate::entities::polls::Column, Capability::Polls, "/admin/polls");

// ----- 설문조사 관리 (D-023) -----

#[derive(Deserialize)]
pub struct PollForm {
    pub question: String,
    /// 줄바꿈으로 구분된 항목들
    pub items: String,
}

/// GET /admin/polls — 설문 목록(질문 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn polls_list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Polls>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM polls WHERE ($1 = '' OR question ILIKE $2)")
            .bind(&q)
            .bind(&like)
            .fetch_one(&state.pool)
            .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    #[derive(Serialize, sqlx::FromRow)]
    struct PollRow {
        id: i64,
        question: String,
        is_active: bool,
        created_at: DateTime<Utc>,
        total_votes: i64,
    }
    let rows = sqlx::query_as::<_, PollRow>(
        r#"SELECT p.id, p.question, p.is_active, p.created_at,
                  -- SUM(BIGINT)은 NUMERIC을 반환하므로 i64 디코딩을 위해 BIGINT로 캐스팅
                  COALESCE((SELECT SUM(i.votes) FROM poll_items i WHERE i.poll_id = p.id), 0)::BIGINT AS total_votes
           FROM polls p
           WHERE ($1 = '' OR p.question ILIKE $2)
           ORDER BY p.id DESC LIMIT $3 OFFSET $4"#,
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("polls", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/polls.html", &ctx)?.into_response())
}

/// GET /admin/polls/new — 새 설문 등록 폼
pub async fn poll_new_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Polls>) -> Result<Response> {
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/poll_new.html", &ctx)?.into_response())
}

pub async fn poll_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Polls>,
    Form(form): Form<PollForm>,
) -> Result<Redirect> {
    let question = form.question.trim();
    let items: Vec<&str> = form.items.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if !question.is_empty() && items.len() >= 2 {
        let poll = crate::entities::polls::ActiveModel {
            question: Set(question.to_string()),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
        for item in items {
            crate::entities::poll_items::ActiveModel {
                poll_id: Set(poll.id),
                title: Set(item.to_string()),
                votes: Set(0),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to("/admin/polls"))
}

pub async fn poll_toggle(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Polls>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if let Some(p) = crate::entities::polls::Entity::find_by_id(id).one(&state.db).await? {
        let toggled = !p.is_active;
        let mut am: crate::entities::polls::ActiveModel = p.into();
        am.is_active = Set(toggled);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/polls"))
}

pub async fn poll_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Polls>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    crate::entities::polls::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/polls"))
}

#[derive(Deserialize)]
pub struct PollQuestionForm {
    pub question: String,
}

/// POST /admin/polls/{id}/edit — 설문 질문 수정 (D-165).
///
/// 수정 라우트가 없어 **지우고 다시 만들어야 했고, 그러면 응답(득표)까지 사라졌다**.
/// 질문 문구 하나 고치는 일이 데이터 손실을 동반해서는 안 된다.
/// 항목 추가·삭제는 여전히 막는다 — 이미 던져진 표의 의미가 바뀌기 때문이다.
pub async fn poll_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Polls>,
    Path(id): Path<i64>,
    Form(form): Form<PollQuestionForm>,
) -> Result<Redirect> {
    let q = form.question.trim();
    if !q.is_empty() {
        sqlx::query("UPDATE polls SET question = $2 WHERE id = $1")
            .bind(id)
            .bind(q)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/polls"))
}

#[derive(Deserialize)]
pub struct PollItemForm {
    pub title: String,
}

/// POST /admin/polls/items/{id}/edit — 설문 항목 제목 수정 (D-165). 득표수는 건드리지 않는다.
pub async fn poll_item_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Polls>,
    Path(id): Path<i64>,
    Form(form): Form<PollItemForm>,
) -> Result<Redirect> {
    let t = form.title.trim();
    if !t.is_empty() {
        sqlx::query("UPDATE poll_items SET title = $2 WHERE id = $1")
            .bind(id)
            .bind(t)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/polls"))
}
