//! 비밀번호 찾기·재설정 (D-020, D-162 분해).
//!
//! 토큰은 유효기간이 있는 1회용이다. 메일은 **요청한 사람의 UI 언어**로 나간다 (D-151).

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Form;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter,
};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::users;
use crate::error::Result;
use crate::handlers::{page_context, render, setting_value, ui_lang};
use crate::AppState;

// ----- 비밀번호 찾기/재설정 (D-020) -----

#[derive(Deserialize)]
pub struct FindPasswordForm {
    pub username: String,
    pub email: String,
}

#[derive(Deserialize)]
pub struct ResetQuery {
    pub token: Option<String>,
}

#[derive(Deserialize)]
pub struct ResetPasswordForm {
    pub token: String,
    pub password: String,
    pub password2: String,
}

pub async fn find_password_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("smtp_configured", &state.mailer.is_enabled());
    Ok(render(&state, "find_password.html", &ctx)?.into_response())
}

pub async fn find_password(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<FindPasswordForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;

    if !state.mailer.is_enabled() {
        ctx.insert("smtp_configured", &false);
        ctx.insert(
            "error",
            &crate::i18n::translate(&ui_lang(&state, &session).await, "auth.err.smtp_off"),
        );
        return Ok(render(&state, "find_password.html", &ctx)?.into_response());
    }
    ctx.insert("smtp_configured", &true);

    let found = crate::entities::users::Entity::find()
        .filter(users::Column::Username.eq(form.username.trim()))
        .filter(users::Column::Email.eq(form.email.trim()))
        .one(&state.db)
        .await?;

    // 계정 존재 여부와 무관하게 같은 안내를 보여준다 (계정 탐색 방지)
    if let Some(target) = found {
        if !target.email.is_empty() {
            // 원본은 메일로만, DB에는 sha256 해시 저장(보안 D-059)
            let token = uuid::Uuid::new_v4().to_string();
            crate::entities::password_resets::ActiveModel {
                token: Set(crate::handlers::api::sha256_hex(&token)),
                user_id: Set(target.id),
                expires_at: Set((chrono::Utc::now() + chrono::Duration::hours(1)).fixed_offset()),
                used: Set(false),
            }
            .insert(&state.db)
            .await?;
            let link = format!("{}/reset-password?token={}", state.config.site_url, token);
            let site_name = setting_value(&state, "site_name", "Ondol").await?;
            let (subject, body) = crate::mail::render_template(
                &state.pool,
                "password_reset",
                &ui_lang(&state, &session).await, // 요청한 사람의 UI 언어로 (D-151)
                &[
                    ("nickname", &target.nickname),
                    ("username", &target.username),
                    ("link", &link),
                    ("site_name", &site_name),
                ],
            )
            .await?;
            let _ = state.mailer.send(&target.email, &subject, &body).await;
        }
    }
    ctx.insert(
        "message",
        &crate::i18n::translate(&ui_lang(&state, &session).await, "auth.msg.reset_sent"),
    );
    Ok(render(&state, "find_password.html", &ctx)?.into_response())
}

async fn valid_reset(state: &AppState, token: &str) -> Result<Option<crate::entities::password_resets::Model>> {
    let Some(row) = crate::entities::password_resets::Entity::find_by_id(crate::handlers::api::sha256_hex(token))
        .one(&state.db)
        .await?
    else {
        return Ok(None);
    };
    if row.used || row.expires_at < chrono::Utc::now() {
        return Ok(None);
    }
    Ok(Some(row))
}

pub async fn reset_password_form(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(q): axum::extract::Query<ResetQuery>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    let token = q.token.unwrap_or_default();
    match valid_reset(&state, &token).await? {
        Some(_) => ctx.insert("token", &token),
        None => ctx.insert(
            "error",
            &crate::i18n::translate(&ui_lang(&state, &session).await, "auth.err.reset_link"),
        ),
    }
    Ok(render(&state, "reset_password.html", &ctx)?.into_response())
}

pub async fn reset_password(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<ResetPasswordForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;

    let lang = ui_lang(&state, &session).await;
    let Some(reset) = valid_reset(&state, &form.token).await? else {
        ctx.insert("error", &crate::i18n::translate(&lang, "auth.err.reset_link"));
        return Ok(render(&state, "reset_password.html", &ctx)?.into_response());
    };
    if form.password.len() < 6 || form.password != form.password2 {
        ctx.insert("token", &form.token);
        ctx.insert("error", &crate::i18n::translate(&lang, "auth.err.reset_password_rule"));
        return Ok(render(&state, "reset_password.html", &ctx)?.into_response());
    }

    if let Some(target) = users::Entity::find_by_id(reset.user_id).one(&state.db).await? {
        let mut am: users::ActiveModel = target.into();
        am.password_hash = Set(crate::pwhash::hash(&form.password).await?);
        // 재설정으로 로컬 비밀번호가 생긴다 — 소셜 전용 계정이 비밀번호를 갖는 정식 경로다 (D-175).
        am.password_set_at = Set(Some(chrono::Utc::now().fixed_offset()));
        am.update(&state.db).await?;
    }
    let mut rm: crate::entities::password_resets::ActiveModel = reset.into();
    rm.used = Set(true);
    rm.update(&state.db).await?;

    ctx.insert("message", &crate::i18n::translate(&lang, "auth.msg.reset_done"));
    Ok(render(&state, "reset_password.html", &ctx)?.into_response())
}
