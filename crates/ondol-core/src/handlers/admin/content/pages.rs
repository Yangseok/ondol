//! 정적 페이지 관리 (D-160 분해) — 목록·등록·수정·삭제.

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
use crate::entities::pages;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

bulk_delete_handler!(pages_bulk_delete, pages::Entity, pages::Column, Capability::Pages, "/admin/pages");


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
    RequireCap { user, .. }: RequireCap<caps::Pages>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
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
pub async fn page_new_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Pages>) -> Result<Response> {
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/page_new.html", &ctx)?.into_response())
}

pub async fn page_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Pages>,
    Form(form): Form<PageForm>,
) -> Result<Redirect> {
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
    RequireCap { user, .. }: RequireCap<caps::Pages>,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(page) = pages::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/pages").into_response());
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("page", &page);
    Ok(render(&state, "admin/page_edit.html", &ctx)?.into_response())
}

pub async fn page_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Pages>,
    Path(id): Path<i64>,
    Form(form): Form<PageForm>,
) -> Result<Redirect> {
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
    _session: Session,
    _: RequireCap<caps::Pages>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    pages::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/pages"))
}
