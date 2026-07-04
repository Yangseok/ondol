use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::pages;
use crate::error::Result;
use crate::AppState;

use super::{page_context, render};

/// 자유 페이지 보기 (D-020): /page/{slug}
pub async fn view(
    State(state): State<AppState>,
    session: Session,
    Path(slug): Path<String>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(page) = pages::Entity::find()
        .filter(pages::Column::Slug.eq(&slug))
        .one(&state.db)
        .await?
    else {
        return Ok(Redirect::to("/").into_response());
    };
    let mut ctx = page_context(&state, &session, &user).await?;
    // SEO 요약: 본문에서 발췌 (D-037)
    let summary = crate::domain::blog::excerpt(&page.content, 200);
    // SEO (D-042): 자유 페이지도 OG/canonical 적용
    ctx.insert("og_title", &page.title);
    ctx.insert("og_desc", &summary);
    ctx.insert("og_type", "article");
    ctx.insert("og_url", &format!("{}/page/{}", state.config.site_url, page.slug));
    ctx.insert("page_summary", &summary);
    ctx.insert("site_url", &state.config.site_url);
    ctx.insert("page", &page);
    Ok(render(&state, "page_view.html", &ctx)?.into_response())
}

/// 자유 페이지 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    axum::Router::new().route("/page/{slug}", axum::routing::get(view))
}
