use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::notifications;
use crate::error::Result;
use crate::AppState;

use super::{page_context, render};

pub async fn list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = &user else {
        return Ok(Redirect::to("/login").into_response());
    };

    let items = notifications::Entity::find()
        .filter(notifications::Column::UserId.eq(u.id))
        .order_by_desc(notifications::Column::Id)
        .limit(50)
        .all(&state.db)
        .await?;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("notifications", &items);
    Ok(render(&state, "notifications.html", &ctx)?.into_response())
}

/// 알림 클릭: 읽음 처리 후 해당 글로 이동
pub async fn go(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let Some(n) = notifications::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/notifications"));
    };
    if n.user_id != u.id {
        return Ok(Redirect::to("/notifications"));
    }
    let post_id = n.post_id;
    let mut am: notifications::ActiveModel = n.into();
    am.is_read = Set(true);
    am.update(&state.db).await?;

    Ok(match post_id {
        Some(pid) => Redirect::to(&format!("/post/{}#comments", pid)),
        None => Redirect::to("/notifications"),
    })
}

pub async fn read_all(State(state): State<AppState>, session: Session) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    notifications::Entity::update_many()
        .col_expr(notifications::Column::IsRead, sea_orm::sea_query::Expr::value(true))
        .filter(notifications::Column::UserId.eq(u.id))
        .filter(notifications::Column::IsRead.eq(false))
        .exec(&state.db)
        .await?;
    Ok(Redirect::to("/notifications"))
}

/// 알림 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/notifications", get(list))
        .route("/notifications/{id}/go", get(go))
        .route("/notifications/read-all", post(read_all))
}
