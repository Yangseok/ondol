use axum::extract::State;
use axum::response::{IntoResponse, Response};
use sea_orm::{EntityTrait, QueryOrder};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::faqs;
use crate::error::Result;
use crate::AppState;

use super::{page_context, render};

/// FAQ 공개 페이지 (D-022)
pub async fn list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let items = faqs::Entity::find()
        .order_by_asc(faqs::Column::SortOrder)
        .order_by_asc(faqs::Column::Id)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("faqs", &items);
    // SEO (D-042) — og 제목도 UI 언어를 따른다 (D-093 후속)
    ctx.insert("og_title", &crate::i18n::translate(&super::ui_lang(&state, &session).await, "faq.title"));
    ctx.insert("og_url", &format!("{}/faq", state.config.site_url));
    Ok(render(&state, "faq.html", &ctx)?.into_response())
}

/// FAQ 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    axum::Router::new().route("/faq", axum::routing::get(list))
}
