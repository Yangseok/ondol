//! 이메일 인증 (D-022, D-162 분해) — 가입 후 발송된 토큰 확인.

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, EntityTrait,
};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::users;
use crate::error::Result;
use crate::handlers::{page_context, render, ui_lang};
use crate::AppState;

// 토큰 쿼리 타입은 비밀번호 재설정과 공유한다 — 둘 다 `?token=` 하나만 받는다.
use super::password::ResetQuery;

// ----- 이메일 인증 (D-022) -----

pub async fn verify_email(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(q): axum::extract::Query<ResetQuery>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    let lang = ui_lang(&state, &session).await;
    let token = q.token.unwrap_or_default();

    let row = crate::entities::email_tokens::Entity::find_by_id(crate::handlers::api::sha256_hex(&token))
        .one(&state.db)
        .await?
        // 이메일 변경 토큰(new_email 있음, D-306)은 여기서 받지 않는다 — `/profile/email/confirm` 몫이다.
        .filter(|t| !t.used && t.expires_at >= chrono::Utc::now() && t.new_email.is_none());

    match row {
        Some(t) => {
            if let Some(target) = users::Entity::find_by_id(t.user_id).one(&state.db).await? {
                let mut am: users::ActiveModel = target.into();
                am.email_verified = Set(true);
                am.update(&state.db).await?;
            }
            let mut tm: crate::entities::email_tokens::ActiveModel = t.into();
            tm.used = Set(true);
            tm.update(&state.db).await?;
            ctx.insert("message", &crate::i18n::translate(&lang, "auth.msg.verify_done"));
        }
        None => {
            ctx.insert("error", &crate::i18n::translate(&lang, "auth.err.verify_link"));
        }
    }
    Ok(render(&state, "login.html", &ctx)?.into_response())
}
