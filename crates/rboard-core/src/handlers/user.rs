use axum::extract::State;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::{point_history, users};
use crate::error::Result;
use crate::{points, AppState};

use super::{page_context, render};

#[derive(Deserialize)]
pub struct RegisterForm {
    pub username: String,
    pub password: String,
    pub password2: String,
    pub nickname: String,
    pub email: String,
    /// 자동등록 방지 답 (D-021)
    #[serde(default)]
    pub captcha: String,
    /// 약관/개인정보 동의 (D-022)
    #[serde(default)]
    pub agree_terms: Option<String>,
    #[serde(default)]
    pub agree_privacy: Option<String>,
}

#[derive(Deserialize)]
pub struct LoginForm {
    pub username: String,
    pub password: String,
    /// "로그인 유지" 체크박스 (D-017)
    #[serde(default)]
    pub remember: Option<String>,
}

#[derive(Deserialize)]
pub struct ProfileForm {
    pub nickname: String,
    pub email: String,
    pub current_password: String,
    pub new_password: String,
    pub new_password2: String,
}

#[derive(Deserialize)]
pub struct DeleteForm {
    pub password: String,
}

pub async fn register_form(State(state): State<AppState>, session: Session) -> Result<Html<String>> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("captcha_q", &crate::security::new_captcha(&session).await?);
    render(&state, "register.html", &ctx)
}

pub async fn register(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<RegisterForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let mut error = String::new();

    let username = form.username.trim();
    let nickname = form.nickname.trim();
    // 이메일 인증 가입 (D-022): 설정이 켜져 있고 SMTP가 가능할 때만 작동
    let verify_email = super::setting_value(&state, "require_email_verification", "0").await? == "1"
        && crate::mail::config_from_env().is_some();

    if form.agree_terms.is_none() || form.agree_privacy.is_none() {
        error = "이용약관과 개인정보 수집·이용에 동의해 주세요.".to_string();
    } else if !crate::security::verify_captcha(&session, &form.captcha).await? {
        error = "자동등록 방지 답이 올바르지 않습니다.".to_string();
    } else if verify_email && form.email.trim().is_empty() {
        error = "이메일 인증 가입이 활성화되어 있습니다. 이메일을 입력해 주세요.".to_string();
    } else if username.len() < 3 || !username.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        error = "아이디는 3자 이상의 영문/숫자/밑줄만 가능합니다.".to_string();
    } else if form.password.len() < 6 {
        error = "비밀번호는 6자 이상이어야 합니다.".to_string();
    } else if form.password != form.password2 {
        error = "비밀번호가 일치하지 않습니다.".to_string();
    } else if nickname.is_empty() {
        error = "닉네임을 입력해 주세요.".to_string();
    } else {
        let exists = users::Entity::find()
            .filter(
                users::Column::Username
                    .eq(username)
                    .or(users::Column::Nickname.eq(nickname)),
            )
            .one(&state.db)
            .await?;
        if exists.is_some() {
            error = "이미 사용 중인 아이디 또는 닉네임입니다.".to_string();
        }
    }

    if !error.is_empty() {
        let mut ctx = page_context(&state, &session, &user).await?;
        ctx.insert("error", &error);
        ctx.insert("captcha_q", &crate::security::new_captcha(&session).await?);
        ctx.insert("form", &[("username", username), ("nickname", nickname), ("email", form.email.trim())]
            .into_iter().collect::<std::collections::HashMap<_, _>>());
        return Ok(render(&state, "register.html", &ctx)?.into_response());
    }

    let created = users::ActiveModel {
        username: Set(username.to_string()),
        password_hash: Set(bcrypt::hash(&form.password, bcrypt::DEFAULT_COST)?),
        nickname: Set(nickname.to_string()),
        email: Set(form.email.trim().to_string()),
        is_admin: Set(false),
        point: Set(0),
        email_verified: Set(!verify_email),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;

    points::give(&state.db, created.id, points::SIGNUP, "회원가입 축하 포인트").await?;

    // 이메일 인증 가입: 로그인시키지 않고 인증 메일 발송 (D-022)
    if verify_email {
        if let Some(cfg) = crate::mail::config_from_env() {
            let token = uuid::Uuid::new_v4().to_string();
            crate::entities::email_tokens::ActiveModel {
                token: Set(token.clone()),
                user_id: Set(created.id),
                expires_at: Set((chrono::Utc::now() + chrono::Duration::hours(24)).fixed_offset()),
                used: Set(false),
            }
            .insert(&state.db)
            .await?;
            let link = format!("{}/verify-email?token={}", state.config.site_url, token);
            let body = format!(
                "{}님, 아래 링크를 눌러 가입을 완료해 주세요 (24시간 유효):\n\n{}",
                created.nickname, link
            );
            let _ = crate::mail::send(&cfg, &created.email, "[가입 인증] 이메일 주소를 확인해 주세요", &body).await;
        }
        let user = current_user(&state.db, &session).await?;
        let mut ctx = page_context(&state, &session, &user).await?;
        ctx.insert("message", "가입 인증 메일을 보냈습니다. 메일의 링크를 눌러 가입을 완료한 뒤 로그인해 주세요.");
        return Ok(render(&state, "login.html", &ctx)?.into_response());
    }

    session.cycle_id().await?;
    session.insert("user_id", created.id).await?;
    Ok(Redirect::to("/").into_response())
}

pub async fn login_form(State(state): State<AppState>, session: Session) -> Result<Html<String>> {
    let user = current_user(&state.db, &session).await?;
    let ctx = page_context(&state, &session, &user).await?;
    render(&state, "login.html", &ctx)
}

pub async fn login(
    State(state): State<AppState>,
    session: Session,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Form(form): Form<LoginForm>,
) -> Result<Response> {
    let found = users::Entity::find()
        .filter(users::Column::Username.eq(form.username.trim()))
        .one(&state.db)
        .await?;

    if let Some(u) = found {
        // 차단 회원 (D-021)
        if u.is_blocked {
            let user = current_user(&state.db, &session).await?;
            let mut ctx = page_context(&state, &session, &user).await?;
            ctx.insert("error", "차단된 계정입니다. 관리자에게 문의하세요.");
            return Ok(render(&state, "login.html", &ctx)?.into_response());
        }
        // 이메일 미인증 (D-022)
        if !u.email_verified {
            let user = current_user(&state.db, &session).await?;
            let mut ctx = page_context(&state, &session, &user).await?;
            ctx.insert("error", "이메일 인증이 완료되지 않은 계정입니다. 가입 시 받은 메일의 링크를 확인해 주세요.");
            return Ok(render(&state, "login.html", &ctx)?.into_response());
        }
        if bcrypt::verify(&form.password, &u.password_hash)? {
            // 휴면 해제 / 탈퇴 철회 / 마지막 로그인 기록 (D-023, IP는 D-028)
            let was_dormant = u.is_dormant;
            let was_withdrawing = u.deleted_at.is_some();
            let uid = u.id;
            let mut am: users::ActiveModel = u.into();
            am.last_login_at = Set(Some(chrono::Utc::now().fixed_offset()));
            am.last_login_ip =
                Set(crate::security::client_ip(&state.config, addr.ip(), &headers).to_string());
            am.is_dormant = Set(false);
            am.deleted_at = Set(None);
            am.update(&state.db).await?;
            if was_dormant || was_withdrawing {
                let msg = if was_withdrawing {
                    "탈퇴 신청이 철회되었습니다. 계정이 다시 활성화되었습니다."
                } else {
                    "휴면 상태가 해제되었습니다."
                };
                crate::entities::notifications::ActiveModel {
                    user_id: Set(uid),
                    message: Set(msg.to_string()),
                    post_id: Set(None),
                    ..Default::default()
                }
                .insert(&state.db)
                .await?;
            }
            // 비회원 장바구니 병합 (D-033) — cycle_id 전에 세션의 visitor_id를 읽어야 한다
            crate::handlers::shop::merge_guest_cart(&state, &session, uid).await?;
            // 세션 고정(fixation) 방지: 로그인 시 세션 id 교체
            session.cycle_id().await?;
            session.insert("user_id", uid).await?;
            // 자동 로그인 (D-017): 체크 시 30일, 아니면 브라우저 종료 시 만료
            if form.remember.is_some() {
                session.set_expiry(Some(tower_sessions::Expiry::OnInactivity(
                    tower_sessions::cookie::time::Duration::days(30),
                )));
            }
            return Ok(Redirect::to("/").into_response());
        }
    }

    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("error", "아이디 또는 비밀번호가 올바르지 않습니다.");
    Ok(render(&state, "login.html", &ctx)?.into_response())
}

pub async fn logout(session: Session) -> Result<Redirect> {
    session.flush().await?;
    Ok(Redirect::to("/"))
}

async fn profile_page(state: &AppState, session: &Session, me: users::Model, error: &str, message: &str) -> Result<Response> {
    let history = point_history::Entity::find()
        .filter(point_history::Column::UserId.eq(me.id))
        .order_by_desc(point_history::Column::Id)
        .limit(20)
        .all(&state.db)
        .await?;
    let cu = current_user_view(&me);
    let mut ctx = page_context(state, session, &Some(cu)).await?;
    ctx.insert("me", &me);
    ctx.insert("point_history", &history);
    if !error.is_empty() {
        ctx.insert("error", error);
    }
    if !message.is_empty() {
        ctx.insert("message", message);
    }
    Ok(render(state, "profile.html", &ctx)?.into_response())
}

fn current_user_view(u: &users::Model) -> crate::auth::CurrentUser {
    crate::auth::CurrentUser {
        id: u.id,
        username: u.username.clone(),
        nickname: u.nickname.clone(),
        is_admin: u.is_admin,
        level: if u.is_admin { 10 } else { u.level.clamp(1, 10) },
    }
}

#[derive(Deserialize)]
pub struct ProfileParams {
    pub error: Option<String>,
    pub msg: Option<String>,
}

pub async fn profile_form(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<ProfileParams>,
) -> Result<Response> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
    let me = users::Entity::find_by_id(u.id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;
    // 아바타 업로드 실패 사유 표시 (이전에는 조용히 실패해 "등록 안 됨"으로 보였음)
    let error = match params.error.as_deref() {
        Some("avatar_type") => "이미지 파일(jpg/jpeg/png/gif/webp)만 업로드할 수 있습니다.",
        Some("avatar_size") => "이미지가 너무 큽니다. 8MB 이하로 올려 주세요.",
        Some("avatar_none") => "업로드할 파일이 전달되지 않았습니다. 파일을 선택한 뒤 업로드를 눌러 주세요.",
        _ => "",
    };
    let message = match params.msg.as_deref() {
        Some("avatar") => "프로필 이미지가 등록되었습니다.",
        _ => "",
    };
    profile_page(&state, &session, me, error, message).await
}

pub async fn profile_update(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<ProfileForm>,
) -> Result<Response> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
    let me = users::Entity::find_by_id(u.id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;

    if !bcrypt::verify(&form.current_password, &me.password_hash)? {
        return profile_page(&state, &session, me, "현재 비밀번호가 올바르지 않습니다.", "").await;
    }

    let nickname = form.nickname.trim().to_string();
    if nickname.is_empty() {
        return profile_page(&state, &session, me, "닉네임을 입력해 주세요.", "").await;
    }
    let dup = users::Entity::find()
        .filter(users::Column::Nickname.eq(&nickname))
        .filter(users::Column::Id.ne(me.id))
        .one(&state.db)
        .await?;
    if dup.is_some() {
        return profile_page(&state, &session, me, "이미 사용 중인 닉네임입니다.", "").await;
    }

    let mut new_hash = None;
    if !form.new_password.is_empty() {
        if form.new_password.len() < 6 {
            return profile_page(&state, &session, me, "새 비밀번호는 6자 이상이어야 합니다.", "").await;
        }
        if form.new_password != form.new_password2 {
            return profile_page(&state, &session, me, "새 비밀번호가 일치하지 않습니다.", "").await;
        }
        new_hash = Some(bcrypt::hash(&form.new_password, bcrypt::DEFAULT_COST)?);
    }

    let mut am: users::ActiveModel = me.into();
    am.nickname = Set(nickname);
    am.email = Set(form.email.trim().to_string());
    if let Some(h) = new_hash {
        am.password_hash = Set(h);
    }
    let updated = am.update(&state.db).await?;
    profile_page(&state, &session, updated, "", "회원 정보가 수정되었습니다.").await
}

pub async fn profile_delete(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<DeleteForm>,
) -> Result<Response> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
    let me = users::Entity::find_by_id(u.id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;

    if !bcrypt::verify(&form.password, &me.password_hash)? {
        return profile_page(&state, &session, me, "비밀번호가 올바르지 않아 탈퇴할 수 없습니다.", "").await;
    }
    // 탈퇴 유예 (D-023): grace > 0이면 소프트 삭제(유예 중 로그인하면 철회), 0이면 즉시 삭제
    let grace: i64 = super::setting_value(&state, "withdraw_grace_days", "7")
        .await?
        .parse()
        .unwrap_or(7);
    if grace > 0 {
        let mut am: users::ActiveModel = me.into();
        am.deleted_at = Set(Some(chrono::Utc::now().fixed_offset()));
        am.update(&state.db).await?;
    } else {
        // 글/댓글/알림/포인트 내역은 FK ON DELETE CASCADE로 함께 삭제된다.
        users::Entity::delete_by_id(me.id).exec(&state.db).await?;
    }
    session.flush().await?;
    Ok(Redirect::to("/").into_response())
}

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
    ctx.insert("smtp_configured", &crate::mail::config_from_env().is_some());
    Ok(render(&state, "find_password.html", &ctx)?.into_response())
}

pub async fn find_password(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<FindPasswordForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;

    let Some(cfg) = crate::mail::config_from_env() else {
        ctx.insert("smtp_configured", &false);
        ctx.insert("error", "메일 발송(SMTP)이 설정되지 않아 비밀번호 찾기를 사용할 수 없습니다. 관리자에게 문의하세요.");
        return Ok(render(&state, "find_password.html", &ctx)?.into_response());
    };
    ctx.insert("smtp_configured", &true);

    let found = crate::entities::users::Entity::find()
        .filter(users::Column::Username.eq(form.username.trim()))
        .filter(users::Column::Email.eq(form.email.trim()))
        .one(&state.db)
        .await?;

    // 계정 존재 여부와 무관하게 같은 안내를 보여준다 (계정 탐색 방지)
    if let Some(target) = found {
        if !target.email.is_empty() {
            let token = uuid::Uuid::new_v4().to_string();
            crate::entities::password_resets::ActiveModel {
                token: Set(token.clone()),
                user_id: Set(target.id),
                expires_at: Set((chrono::Utc::now() + chrono::Duration::hours(1)).fixed_offset()),
                used: Set(false),
            }
            .insert(&state.db)
            .await?;
            let link = format!("{}/reset-password?token={}", state.config.site_url, token);
            let body = format!(
                "{}님, 아래 링크에서 비밀번호를 재설정할 수 있습니다 (1시간 유효):\n\n{}\n\n본인이 요청하지 않았다면 이 메일을 무시하세요.",
                target.nickname, link
            );
            let _ = crate::mail::send(&cfg, &target.email, "[rBoard] 비밀번호 재설정 안내", &body).await;
        }
    }
    ctx.insert("message", "입력하신 정보와 일치하는 계정이 있으면 재설정 링크를 메일로 보냈습니다.");
    Ok(render(&state, "find_password.html", &ctx)?.into_response())
}

async fn valid_reset(state: &AppState, token: &str) -> Result<Option<crate::entities::password_resets::Model>> {
    let Some(row) = crate::entities::password_resets::Entity::find_by_id(token.to_string())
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
        None => ctx.insert("error", "재설정 링크가 유효하지 않거나 만료되었습니다. 다시 요청해 주세요."),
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

    let Some(reset) = valid_reset(&state, &form.token).await? else {
        ctx.insert("error", "재설정 링크가 유효하지 않거나 만료되었습니다. 다시 요청해 주세요.");
        return Ok(render(&state, "reset_password.html", &ctx)?.into_response());
    };
    if form.password.len() < 6 || form.password != form.password2 {
        ctx.insert("token", &form.token);
        ctx.insert("error", "비밀번호는 6자 이상이며 두 입력이 일치해야 합니다.");
        return Ok(render(&state, "reset_password.html", &ctx)?.into_response());
    }

    if let Some(target) = users::Entity::find_by_id(reset.user_id).one(&state.db).await? {
        let mut am: users::ActiveModel = target.into();
        am.password_hash = Set(bcrypt::hash(&form.password, bcrypt::DEFAULT_COST)?);
        am.update(&state.db).await?;
    }
    let mut rm: crate::entities::password_resets::ActiveModel = reset.into();
    rm.used = Set(true);
    rm.update(&state.db).await?;

    ctx.insert("message", "비밀번호가 변경되었습니다. 새 비밀번호로 로그인해 주세요.");
    Ok(render(&state, "reset_password.html", &ctx)?.into_response())
}

// ----- 프로필 이미지 업로드 (D-020) -----

pub async fn avatar_upload(
    State(state): State<AppState>,
    session: Session,
    mut multipart: axum::extract::Multipart,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let mut data: Option<(String, axum::body::Bytes)> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.name() == Some("avatar") {
            let name = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    data = Some((name, bytes));
                }
            }
        }
    }
    let Some((filename, bytes)) = data else {
        return Ok(Redirect::to("/profile?error=avatar_none"));
    };
    let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
    if !["jpg", "jpeg", "png", "gif", "webp"].contains(&ext.as_str()) {
        return Ok(Redirect::to("/profile?error=avatar_type"));
    }
    if bytes.len() > 8 * 1024 * 1024 {
        return Ok(Redirect::to("/profile?error=avatar_size"));
    }
    // 용도별 하위 폴더 (D-027): 프로필 이미지는 avatar/. 과거 루트 저장 파일도 상대경로라 호환
    let upload_dir = std::path::Path::new(&state.config.upload_dir);
    tokio::fs::create_dir_all(upload_dir.join("avatar")).await.map_err(anyhow::Error::from)?;
    let stored = format!("avatar/{}.{}", uuid::Uuid::new_v4(), ext);
    tokio::fs::write(upload_dir.join(&stored), &bytes)
        .await
        .map_err(anyhow::Error::from)?;

    if let Some(me) = users::Entity::find_by_id(u.id).one(&state.db).await? {
        let old = me.avatar.clone();
        let mut am: users::ActiveModel = me.into();
        am.avatar = Set(stored);
        am.update(&state.db).await?;
        if !old.is_empty() {
            let _ = tokio::fs::remove_file(std::path::Path::new(&state.config.upload_dir).join(&old)).await;
        }
    }
    Ok(Redirect::to("/profile?msg=avatar"))
}

// ----- 이메일 인증 (D-022) -----

pub async fn verify_email(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(q): axum::extract::Query<ResetQuery>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    let token = q.token.unwrap_or_default();

    let row = crate::entities::email_tokens::Entity::find_by_id(token)
        .one(&state.db)
        .await?
        .filter(|t| !t.used && t.expires_at >= chrono::Utc::now());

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
            ctx.insert("message", "이메일 인증이 완료되었습니다. 이제 로그인할 수 있습니다.");
        }
        None => {
            ctx.insert("error", "인증 링크가 유효하지 않거나 만료되었습니다. 다시 가입을 진행해 주세요.");
        }
    }
    Ok(render(&state, "login.html", &ctx)?.into_response())
}
