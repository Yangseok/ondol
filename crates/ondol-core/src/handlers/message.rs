use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::{messages, users};
use crate::error::Result;
use crate::handlers::guard;
use crate::AppState;

use super::{page_context, render};

#[derive(Serialize, sqlx::FromRow)]
struct MessageRow {
    id: i64,
    content: String,
    is_read: bool,
    created_at: DateTime<Utc>,
    /// 받은쪽지면 보낸 사람, 보낸쪽지면 받는 사람
    other_nickname: String,
}

#[derive(Deserialize)]
pub struct SendForm {
    pub to: String,
    pub content: String,
}

async fn message_list(state: &AppState, user_id: i64, sent: bool) -> Result<Vec<MessageRow>> {
    let sql = if sent {
        r#"SELECT m.id, m.content, m.is_read, m.created_at, u.nickname AS other_nickname
           FROM messages m JOIN users u ON u.id = m.receiver_id
           WHERE m.sender_id = $1 ORDER BY m.id DESC LIMIT 100"#
    } else {
        r#"SELECT m.id, m.content, m.is_read, m.created_at, u.nickname AS other_nickname
           FROM messages m JOIN users u ON u.id = m.sender_id
           WHERE m.receiver_id = $1 ORDER BY m.id DESC LIMIT 100"#
    };
    Ok(sqlx::query_as::<_, MessageRow>(sql)
        .bind(user_id)
        .fetch_all(&state.pool)
        .await?)
}

async fn render_box(
    state: &AppState,
    session: &Session,
    sent: bool,
    error: &str,
    message: &str,
) -> Result<Response> {
    let user = current_user(&state.db, session).await?;
    let Some(u) = &user else {
        return Ok(Redirect::to("/login").into_response());
    };
    let rows = message_list(state, u.id, sent).await?;
    let mut ctx = page_context(state, session, &user).await?;
    ctx.insert("messages", &rows);
    ctx.insert("box_type", if sent { "sent" } else { "inbox" });
    if !error.is_empty() {
        ctx.insert("error", error);
    }
    if !message.is_empty() {
        ctx.insert("message", message);
    }
    Ok(render(state, "messages.html", &ctx)?.into_response())
}

pub async fn inbox(State(state): State<AppState>, session: Session) -> Result<Response> {
    render_box(&state, &session, false, "", "").await
}

pub async fn sent(State(state): State<AppState>, session: Session) -> Result<Response> {
    render_box(&state, &session, true, "", "").await
}

pub async fn send(
    State(state): State<AppState>,
    session: Session,
    guard::Member(u): guard::Member,
    Form(form): Form<SendForm>,
) -> Result<Response> {
    let content = form.content.trim();
    if content.is_empty() {
        return render_box(&state, &session, false, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "msg.err.empty"), "").await;
    }
    let receiver = users::Entity::find()
        .filter(users::Column::Username.eq(form.to.trim()))
        .one(&state.db)
        .await?;
    let Some(receiver) = receiver else {
        return render_box(&state, &session, false, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "msg.err.no_user"), "").await;
    };
    if receiver.id == u.id {
        return render_box(&state, &session, false, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "msg.err.self"), "").await;
    }
    messages::ActiveModel {
        sender_id: Set(u.id),
        receiver_id: Set(receiver.id),
        content: Set(content.to_string()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    let ui = super::ui_lang(&state, &session).await;
    let sent = crate::i18n::translate(&ui, "msg.sent_to").replace("{name}", &receiver.nickname);
    render_box(&state, &session, false, "", &sent).await
}

/// 받은 쪽지 열람: 읽음 처리 (목록에서 내용을 펼쳐 보여주므로 읽음 처리만 하고 돌아간다)
pub async fn mark_read(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(u): guard::Member,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if let Some(m) = messages::Entity::find_by_id(id).one(&state.db).await? {
        if m.receiver_id == u.id && !m.is_read {
            let mut am: messages::ActiveModel = m.into();
            am.is_read = Set(true);
            am.update(&state.db).await?;
        }
    }
    Ok(Redirect::to("/messages"))
}

pub async fn delete(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(u): guard::Member,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if let Some(m) = messages::Entity::find_by_id(id).one(&state.db).await? {
        if m.receiver_id == u.id || m.sender_id == u.id {
            let back = if m.sender_id == u.id { "/messages/sent" } else { "/messages" };
            messages::Entity::delete_by_id(id).exec(&state.db).await?;
            return Ok(Redirect::to(back));
        }
    }
    Ok(Redirect::to("/messages"))
}

/// 쪽지 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/messages", get(inbox).post(send))
        .route("/messages/sent", get(sent))
        .route("/messages/{id}/read", post(mark_read))
        .route("/messages/{id}/delete", post(delete))
}
