use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::domain::access::Capability;
use crate::entities::{
    boards, pages, reports,
};
use crate::error::Result;
use crate::AppState;
use crate::handlers::{page_context, render};
use super::{require_cap, IdsForm};

/// POST /admin/faqs/bulk-delete
pub async fn faqs_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Faqs).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::faqs::Entity::delete_many()
            .filter(crate::entities::faqs::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/faqs"))
}

/// POST /admin/pages/bulk-delete
pub async fn pages_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Pages).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        pages::Entity::delete_many()
            .filter(pages::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/pages"))
}

/// POST /admin/polls/bulk-delete (poll_items/poll_votes는 FK CASCADE)
pub async fn polls_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Polls).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::polls::Entity::delete_many()
            .filter(crate::entities::polls::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/polls"))
}

/// POST /admin/promo/popup/bulk-delete
pub async fn popups_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::popups::Entity::delete_many()
            .filter(crate::entities::popups::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

/// POST /admin/promo/banner/bulk-delete
pub async fn banners_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::banners::Entity::delete_many()
            .filter(crate::entities::banners::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

#[derive(Deserialize)]
pub struct PageForm {
    #[serde(default)]
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub content: String,
}

/// GET /admin/pages — 페이지 목록(제목/주소 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn pages_list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Pages).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM pages WHERE ($1 = '' OR title ILIKE $2 OR slug ILIKE $2)",
    )
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    #[derive(Serialize, sqlx::FromRow)]
    struct PageRow {
        id: i64,
        slug: String,
        title: String,
        updated_at: DateTime<Utc>,
    }
    let list = sqlx::query_as::<_, PageRow>(
        "SELECT id, slug, title, updated_at FROM pages
         WHERE ($1 = '' OR title ILIKE $2 OR slug ILIKE $2)
         ORDER BY id LIMIT $3 OFFSET $4",
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("pages", &list);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/pages.html", &ctx)?.into_response())
}

/// GET /admin/pages/new — 새 페이지 등록 폼(주소+제목 → 생성 후 내용 편집)
pub async fn page_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Pages).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/page_new.html", &ctx)?.into_response())
}

pub async fn page_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PageForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Pages).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let slug = form.slug.trim().to_lowercase();
    let title = form.title.trim();
    if !slug.is_empty()
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !title.is_empty()
    {
        let exists = pages::Entity::find()
            .filter(pages::Column::Slug.eq(&slug))
            .one(&state.db)
            .await?;
        if exists.is_none() {
            let created = pages::ActiveModel {
                slug: Set(slug),
                title: Set(title.to_string()),
                content: Set(String::new()),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
            return Ok(Redirect::to(&format!("/admin/pages/{}/edit", created.id)));
        }
    }
    Ok(Redirect::to("/admin/pages"))
}

pub async fn page_edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Pages).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(page) = pages::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/pages").into_response());
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("page", &page);
    Ok(render(&state, "admin/page_edit.html", &ctx)?.into_response())
}

pub async fn page_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<PageForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Pages).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let Some(page) = pages::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/pages"));
    };
    let title = form.title.trim();
    if !title.is_empty() {
        let mut am: pages::ActiveModel = page.into();
        am.title = Set(title.to_string());
        am.content = Set(crate::handlers::post::sanitize_html(form.content.trim()));
        am.updated_at = Set(chrono::Utc::now().fixed_offset());
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/pages"))
}

pub async fn page_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Pages).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    pages::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/pages"))
}

// ----- 신고 관리 (D-020) -----

#[derive(Serialize, sqlx::FromRow)]
struct ReportRow {
    id: i64,
    reason: String,
    resolved: bool,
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
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Reports).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM reports")
        .fetch_one(&state.pool)
        .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, ReportRow>(
        r#"SELECT r.id, r.reason, r.resolved, r.created_at, u.username AS reporter,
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

pub async fn report_resolve(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Reports).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if let Some(r) = reports::Entity::find_by_id(id).one(&state.db).await? {
        let mut am: reports::ActiveModel = r.into();
        am.resolved = Set(true);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/reports"))
}

/// POST /admin/reports/bulk-delete — 선택한 신고 건 일괄 삭제(신고 기록만 삭제, 대상 글/댓글은 보존).
pub async fn reports_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Reports).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        reports::Entity::delete_many()
            .filter(reports::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/reports"))
}

/// POST /admin/reports/{id}/delete — 신고 건 단일 삭제(대상 글/댓글은 보존).
pub async fn report_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Reports).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    reports::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/reports"))
}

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
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Faqs).await? else {
        return Ok(Redirect::to("/").into_response());
    };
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
pub async fn faq_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Faqs).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/faq_new.html", &ctx)?.into_response())
}

/// GET /admin/faqs/{id}/edit — FAQ 수정 폼
pub async fn faq_edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Faqs).await? else {
        return Ok(Redirect::to("/").into_response());
    };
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
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<FaqForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Faqs).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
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
    session: Session,
    Form(form): Form<FaqForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Faqs).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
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
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Faqs).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::faqs::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/faqs"))
}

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
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Inquiries).await? else {
        return Ok(Redirect::to("/").into_response());
    };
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
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<AnswerForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Inquiries).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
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
                message: Set(format!("1:1 문의 '{}'에 답변이 등록되었습니다. [내 문의]에서 확인하세요.", title_short)),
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
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Inquiries).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::inquiries::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/inquiries"))
}

/// POST /admin/inquiries/bulk-delete — 선택한 문의 일괄 삭제.
pub async fn inquiries_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Inquiries).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::inquiries::Entity::delete_many()
            .filter(crate::entities::inquiries::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/inquiries"))
}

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
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Polls).await? else {
        return Ok(Redirect::to("/").into_response());
    };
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
pub async fn poll_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Polls).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/poll_new.html", &ctx)?.into_response())
}

pub async fn poll_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PollForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Polls).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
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
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Polls).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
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
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Polls).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::polls::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/polls"))
}

// ----- 팝업/배너 관리 (D-023) -----

#[derive(Deserialize)]
pub struct PopupForm {
    pub title: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Deserialize)]
pub struct BannerForm {
    pub title: String,
    pub image_url: String,
    #[serde(default)]
    pub link_url: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

/// 팝업/배너 목록 파라미터: 두 리스트 각각 검색(pq/bq) + 페이지(pp/bp)
#[derive(serde::Deserialize)]
pub struct PromoListQuery {
    pub pq: Option<String>,
    pub pp: Option<i64>,
    pub bq: Option<String>,
    pub bp: Option<i64>,
}

/// GET /admin/promo — 팝업·배너 목록(각각 제목 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn promo_list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<PromoListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Promo).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let pq = params.pq.unwrap_or_default().trim().to_string();
    let bq = params.bq.unwrap_or_default().trim().to_string();
    let plike = format!("%{pq}%");
    let blike = format!("%{bq}%");

    // 팝업
    #[derive(Serialize, sqlx::FromRow)]
    struct PopupRow {
        id: i64,
        title: String,
        is_active: bool,
    }
    let (ptotal,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM popups WHERE ($1 = '' OR title ILIKE $2)")
            .bind(&pq)
            .bind(&plike)
            .fetch_one(&state.pool)
            .await?;
    let popup_pager = crate::handlers::paginate(params.pp.unwrap_or(1), ptotal, crate::handlers::ADMIN_PER_PAGE);
    let popup_list = sqlx::query_as::<_, PopupRow>(
        "SELECT id, title, is_active FROM popups WHERE ($1 = '' OR title ILIKE $2)
         ORDER BY id DESC LIMIT $3 OFFSET $4",
    )
    .bind(&pq)
    .bind(&plike)
    .bind(popup_pager.per_page)
    .bind(popup_pager.offset)
    .fetch_all(&state.pool)
    .await?;

    // 배너
    #[derive(Serialize, sqlx::FromRow)]
    struct BannerRow {
        id: i64,
        title: String,
        image_url: String,
        link_url: String,
        sort_order: i64,
    }
    let (btotal,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM banners WHERE ($1 = '' OR title ILIKE $2)")
            .bind(&bq)
            .bind(&blike)
            .fetch_one(&state.pool)
            .await?;
    let banner_pager = crate::handlers::paginate(params.bp.unwrap_or(1), btotal, crate::handlers::ADMIN_PER_PAGE);
    let banner_list = sqlx::query_as::<_, BannerRow>(
        "SELECT id, title, image_url, link_url, sort_order FROM banners WHERE ($1 = '' OR title ILIKE $2)
         ORDER BY sort_order, id LIMIT $3 OFFSET $4",
    )
    .bind(&bq)
    .bind(&blike)
    .bind(banner_pager.per_page)
    .bind(banner_pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("popup_list", &popup_list);
    ctx.insert("banner_list", &banner_list);
    ctx.insert("popup_pager", &popup_pager);
    ctx.insert("banner_pager", &banner_pager);
    ctx.insert("pq", &pq);
    ctx.insert("bq", &bq);
    ctx.insert("pp", &popup_pager.page);
    ctx.insert("bp", &banner_pager.page);
    Ok(render(&state, "admin/promo.html", &ctx)?.into_response())
}

/// GET /admin/promo/popup/new — 새 팝업 등록 폼
pub async fn popup_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Promo).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/popup_new.html", &ctx)?.into_response())
}

/// GET /admin/promo/banner/new — 새 배너 등록 폼
pub async fn banner_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Promo).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/banner_new.html", &ctx)?.into_response())
}

pub async fn popup_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PopupForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    if !title.is_empty() {
        crate::entities::popups::ActiveModel {
            title: Set(title.to_string()),
            content: Set(crate::handlers::post::sanitize_html(form.content.trim())),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn popup_toggle(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if let Some(p) = crate::entities::popups::Entity::find_by_id(id).one(&state.db).await? {
        let toggled = !p.is_active;
        let mut am: crate::entities::popups::ActiveModel = p.into();
        am.is_active = Set(toggled);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn popup_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::popups::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/promo"))
}

pub async fn banner_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<BannerForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    let image = form.image_url.trim();
    if !title.is_empty() && !image.is_empty() {
        crate::entities::banners::ActiveModel {
            title: Set(title.to_string()),
            image_url: Set(image.to_string()),
            link_url: Set(form.link_url.trim().to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn banner_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::banners::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/promo"))
}

// ----- 글 일괄 삭제 (D-023) -----

#[derive(Deserialize)]
pub struct PostsPageParams {
    pub board_id: Option<i64>,
    pub q: Option<String>,
    pub page: Option<i64>,
}

#[derive(Deserialize)]
pub struct BulkDeleteForm {
    #[serde(default)]
    pub ids: Vec<i64>,
    pub board_id: Option<i64>,
}

pub async fn posts_manage(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<PostsPageParams>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Boards).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct ManageRow {
        id: i64,
        title: String,
        nickname: String,
        is_draft: bool,
        created_at: DateTime<Utc>,
        comment_count: i64,
    }
    let boards_list = boards::Entity::find().order_by_asc(boards::Column::Id).all(&state.db).await?;
    let board_id = params.board_id.or(boards_list.first().map(|b| b.id)).unwrap_or(0);
    // 검색: 제목/글쓴이 (D-043)
    let q = params.q.unwrap_or_default();
    let q = q.trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = $1
             AND ($2 = '' OR p.title ILIKE $3 OR u.nickname ILIKE $3 OR p.guest_name ILIKE $3)"#,
    )
    .bind(board_id)
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, ManageRow>(
        r#"SELECT p.id, p.title, COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                  p.is_draft, p.created_at,
                  (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count
           FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = $1
             AND ($2 = '' OR p.title ILIKE $3 OR u.nickname ILIKE $3 OR p.guest_name ILIKE $3)
           ORDER BY p.id DESC LIMIT $4 OFFSET $5"#,
    )
    .bind(board_id)
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("boards", &boards_list);
    ctx.insert("sel_board", &board_id);
    ctx.insert("posts", &rows);
    ctx.insert("q", &q);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/posts.html", &ctx)?.into_response())
}

pub async fn posts_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<BulkDeleteForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        // 첨부파일 디스크 정리 후 글 삭제 (댓글/첨부 행은 CASCADE)
        let files: Vec<(String,)> = sqlx::query_as(
            "SELECT stored_name FROM attachments WHERE post_id = ANY($1)",
        )
        .bind(&form.ids)
        .fetch_all(&state.pool)
        .await?;
        for (stored,) in &files {
            let _ = tokio::fs::remove_file(
                std::path::Path::new(&state.config.upload_dir).join(stored),
            )
            .await;
        }
        sqlx::query("DELETE FROM posts WHERE id = ANY($1)")
            .bind(&form.ids)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to(&format!(
        "/admin/posts?board_id={}",
        form.board_id.unwrap_or(0)
    )))
}

// ----- 상점 관리 (D-032) -----

