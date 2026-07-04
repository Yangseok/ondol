use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::inquiries;
use crate::error::Result;
use crate::AppState;

use super::{page_context, render};

#[derive(Deserialize)]
pub struct InquiryForm {
    pub title: String,
    pub content: String,
}

/// 내 1:1 문의 목록 + 작성 폼 (D-022)
pub async fn my_list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = &user else {
        return Ok(Redirect::to("/login").into_response());
    };
    let items = inquiries::Entity::find()
        .filter(inquiries::Column::UserId.eq(u.id))
        .order_by_desc(inquiries::Column::Id)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("inquiries", &items);
    Ok(render(&state, "inquiry.html", &ctx)?.into_response())
}

pub async fn create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<InquiryForm>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let title = form.title.trim();
    let content = form.content.trim();
    if !title.is_empty() && !content.is_empty() {
        inquiries::ActiveModel {
            user_id: Set(u.id),
            title: Set(title.to_string()),
            content: Set(content.to_string()),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/inquiry"))
}

/// 1:1 문의 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::get;
    axum::Router::new().route("/inquiry", get(my_list).post(create))
}
