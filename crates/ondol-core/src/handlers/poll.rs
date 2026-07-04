use axum::extract::{Path, State};
use axum::response::Redirect;
use axum::Form;
use sea_orm::sea_query::Expr;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::{poll_items, poll_votes, polls};
use crate::error::Result;
use crate::AppState;

#[derive(Deserialize)]
pub struct VoteForm {
    pub item_id: i64,
}

/// 설문 투표 (D-023): 회원만, 설문당 1회
pub async fn vote(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<VoteForm>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let Some(poll) = polls::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    if !poll.is_active {
        return Ok(Redirect::to("/"));
    }
    // 항목이 이 설문의 것인지 확인
    let item = poll_items::Entity::find_by_id(form.item_id)
        .one(&state.db)
        .await?
        .filter(|i| i.poll_id == id);
    let Some(item) = item else {
        return Ok(Redirect::to("/"));
    };
    let already = poll_votes::Entity::find()
        .filter(poll_votes::Column::PollId.eq(id))
        .filter(poll_votes::Column::UserId.eq(u.id))
        .one(&state.db)
        .await?;
    if already.is_none() {
        poll_votes::ActiveModel {
            poll_id: Set(id),
            user_id: Set(u.id),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
        poll_items::Entity::update_many()
            .col_expr(poll_items::Column::Votes, Expr::col(poll_items::Column::Votes).add(1))
            .filter(poll_items::Column::Id.eq(item.id))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/"))
}

/// 설문 투표 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    axum::Router::new().route("/poll/{id}/vote", axum::routing::post(vote))
}
