//! 이메일 변경 확인 (D-306) — 새 주소는 그 주소로 보낸 링크를 눌러야 `users.email` 이 된다.
//!
//! 이메일은 외부 앱(OIDC userinfo, D-304)에 신원으로 나간다. 확인 없이 바꾸게 두면 직원 A 가 자기
//! 이메일을 직원 B 의 주소로 바꿔, 이메일로 계정을 잇는 앱(Outline 위키)의 B 계정에 들어갈 수 있다.
//! 그래서 새 주소는 **확인 대기**로 두고, 그 사이 기존 이메일·인증 상태는 그대로다(로그인이 끊기지 않는다).
//!
//! 저장은 가입 인증과 같은 `email_tokens` 표(D-022/D-059 — 원본은 메일로만, DB 에는 sha256)를 쓰고
//! `new_email` 이 있는 행이 변경 토큰이다. 회원당 대기 중인 변경은 하나뿐 — 새로 요청하면 앞의 것은 지운다.

use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::handlers::guard;
use crate::handlers::{page_context, render, setting_value, ui_lang};
use crate::AppState;

use super::password::ResetQuery;

/// 확인 링크 유효 시간 — 가입 인증과 같다.
const TOKEN_HOURS: i64 = 24;
/// 다시 보내기 최소 간격 — 남의 우편함으로 메일 폭탄을 보내는 통로가 되지 않게.
const RESEND_GAP_SECS: i64 = 60;

/// 확인 대기 중인 새 이메일 (화면 표시용).
#[derive(serde::Serialize)]
pub(crate) struct PendingEmail {
    pub email: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// 이 회원의 확인 대기 중인 이메일 변경 — 만료·사용된 것은 없는 것으로 본다.
pub(crate) async fn pending_email(state: &AppState, user_id: i64) -> Result<Option<PendingEmail>> {
    let row: Option<(String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT new_email, expires_at FROM email_tokens
          WHERE user_id = $1 AND new_email IS NOT NULL AND NOT used AND expires_at >= now()
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(&state.pool)
    .await?;
    Ok(row.map(|(email, expires_at)| PendingEmail { email, expires_at }))
}

/// 새 주소로 확인 메일을 보낸다 — 앞서 대기 중이던 변경은 지운다(링크는 늘 마지막 것 하나만 산다).
pub(crate) async fn start_email_change(
    state: &AppState,
    user_id: i64,
    nickname: &str,
    new_email: &str,
    lang: &str,
) -> Result<()> {
    let token = uuid::Uuid::new_v4().to_string();
    let mut tx = state.pool.begin().await?;
    sqlx::query("DELETE FROM email_tokens WHERE user_id = $1 AND new_email IS NOT NULL")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO email_tokens (token, user_id, expires_at, used, new_email)
         VALUES ($1, $2, now() + make_interval(hours => $3::int), FALSE, $4)",
    )
    .bind(crate::handlers::api::sha256_hex(&token))
    .bind(user_id)
    .bind(TOKEN_HOURS as i32)
    .bind(new_email)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let link = format!("{}/profile/email/confirm?token={}", state.config.site_url, token);
    let site_name = setting_value(state, "site_name", "Ondol").await?;
    let (subject, body) = crate::mail::render_template(
        &state.pool,
        "email_change",
        lang,
        &[("nickname", nickname), ("link", &link), ("site_name", &site_name)],
    )
    .await?;
    if let Err(e) = state.mailer.send(new_email, &subject, &body).await {
        tracing::warn!("[email-change] 확인 메일 발송 실패 user={user_id}: {e}");
    }
    Ok(())
}

/// POST /profile/email/resend — 대기 중인 주소로 확인 메일을 다시 보낸다(새 토큰, 앞 링크는 무효).
pub async fn email_change_resend(
    State(state): State<AppState>,
    session: Session,
    guard::Member(u): guard::Member,
) -> Result<Redirect> {
    let row: Option<(String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT new_email, created_at FROM email_tokens
          WHERE user_id = $1 AND new_email IS NOT NULL AND NOT used AND expires_at >= now()
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(u.id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((new_email, created_at)) = row else {
        return Ok(Redirect::to("/profile?error=email_no_pending"));
    };
    if (chrono::Utc::now() - created_at).num_seconds() < RESEND_GAP_SECS {
        return Ok(Redirect::to("/profile?error=email_wait"));
    }
    let lang = ui_lang(&state, &session).await;
    start_email_change(&state, u.id, &u.nickname, &new_email, &lang).await?;
    Ok(Redirect::to("/profile?msg=email_resent"))
}

/// POST /profile/email/cancel — 대기 중인 변경을 버린다(링크도 무효).
pub async fn email_change_cancel(
    State(state): State<AppState>,
    guard::Member(u): guard::Member,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM email_tokens WHERE user_id = $1 AND new_email IS NOT NULL")
        .bind(u.id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/profile?msg=email_cancelled"))
}

/// 확인 링크 처리 결과.
enum Confirmed {
    /// 바뀌었다 — (회원 id, 닉네임, 옛 이메일, 새 이메일)
    Changed(i64, String, String, String),
    /// 토큰이 없거나 만료·사용됨
    BadLink,
    /// 그 사이 다른 회원이 이 주소를 쓰게 됐다
    Taken,
}

/// 토큰 소비 + 중복 재검사 + 변경을 **한 트랜잭션**으로 (D-306).
///
/// - 토큰은 `UPDATE … WHERE NOT used RETURNING` 으로 원자적으로 소비한다 — 같은 링크를 동시에 두 번 눌러도 한 번만 성립.
/// - 요청 때 비어 있던 주소를 그 사이 다른 회원이 가져갔을 수 있다 → 확인 시점에 다시 본다.
///   두 확인이 같은 순간 겹치면 부분 유니크 인덱스(`uq_users_email_ci`)가 막고, 그 위반도 `Taken` 으로 답한다.
async fn confirm(state: &AppState, token_hash: &str) -> Result<Confirmed> {
    let mut tx = state.pool.begin().await?;
    let consumed: Option<(i64, String)> = sqlx::query_as(
        "UPDATE email_tokens SET used = TRUE
          WHERE token = $1 AND NOT used AND expires_at >= now() AND new_email IS NOT NULL
          RETURNING user_id, new_email",
    )
    .bind(token_hash)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((user_id, new_email)) = consumed else {
        return Ok(Confirmed::BadLink);
    };
    let Some((old_email, nickname)): Option<(String, String)> =
        sqlx::query_as("SELECT email, nickname FROM users WHERE id = $1 FOR UPDATE")
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?
    else {
        return Ok(Confirmed::BadLink);
    };
    let taken: Option<(i64,)> = sqlx::query_as(
        "SELECT id FROM users WHERE lower(email) = lower($1) AND email <> '' AND id <> $2 LIMIT 1",
    )
    .bind(&new_email)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;
    if taken.is_some() {
        return Ok(Confirmed::Taken);
    }
    let updated = sqlx::query("UPDATE users SET email = $1, email_verified = TRUE WHERE id = $2")
        .bind(&new_email)
        .bind(user_id)
        .execute(&mut *tx)
        .await;
    match updated {
        Ok(_) => {}
        Err(sqlx::Error::Database(db)) if db.code().as_deref() == Some("23505") => return Ok(Confirmed::Taken),
        Err(e) => return Err(e.into()),
    }
    // 같은 회원의 다른 대기 링크도 이제 의미가 없다.
    sqlx::query("DELETE FROM email_tokens WHERE user_id = $1 AND new_email IS NOT NULL AND token <> $2")
        .bind(user_id)
        .bind(token_hash)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Confirmed::Changed(user_id, nickname, old_email, new_email))
}

/// GET /profile/email/confirm?token= — 새 주소의 우편함에서 누른 확인 링크.
///
/// 로그인을 요구하지 않는다: 토큰은 로그인한 본인이 자기 계정에 대해 만든 것이고, 링크를 눌렀다는 것이
/// 새 우편함의 소유 증명이다(가입 인증 `/verify-email` 과 같은 모델).
pub async fn email_change_confirm(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(q): axum::extract::Query<ResetQuery>,
) -> Result<Response> {
    let lang = ui_lang(&state, &session).await;
    let token = q.token.unwrap_or_default();
    let outcome = confirm(&state, &crate::handlers::api::sha256_hex(&token)).await?;
    let user = current_user(&state.db, &session).await?;
    let (key, is_error) = match outcome {
        Confirmed::Changed(user_id, nickname, old_email, new_email) => {
            // 옛 주소로 알림 (OWASP ASVS V2.5.6/V3 계정 변경 알림) — 본인이 아니면 바로 알아채게.
            // 새 주소는 가려서 보낸다. 발송 실패는 변경을 되돌리지 않는다(이미 확인된 변경이다).
            if !old_email.trim().is_empty() && !old_email.eq_ignore_ascii_case(&new_email) {
                let site_name = setting_value(&state, "site_name", "Ondol").await?;
                let masked = crate::domain::member::mask_email(&new_email);
                let (subject, body) = crate::mail::render_template(
                    &state.pool,
                    "email_changed",
                    &lang,
                    &[("nickname", &nickname), ("new_email", &masked), ("site_name", &site_name)],
                )
                .await?;
                if let Err(e) = state.mailer.send(old_email.trim(), &subject, &body).await {
                    tracing::warn!("[email-change] 변경 알림 발송 실패 user={user_id}: {e}");
                }
            }
            if user.as_ref().is_some_and(|u| u.id == user_id) {
                return Ok(Redirect::to("/profile?msg=email_changed").into_response());
            }
            ("auth.msg.email_changed", false)
        }
        Confirmed::BadLink => ("auth.err.email_change_link", true),
        Confirmed::Taken => ("auth.err.email_change_taken", true),
    };
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert(if is_error { "error" } else { "message" }, &crate::i18n::translate(&lang, key));
    Ok(render(&state, "login.html", &ctx)?.into_response())
}
