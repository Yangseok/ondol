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
    ctx.insert("page_summary", &crate::domain::blog::excerpt(&page.content, 200));
    ctx.insert("site_url", &state.config.site_url);
    ctx.insert("page", &page);
    Ok(render(&state, "page_view.html", &ctx)?.into_response())
}
