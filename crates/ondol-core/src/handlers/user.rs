use axum::extract::State;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use serde::Deserialize;
use tower_sessions::Session;

use crate::application::login_member::LoginService;
use crate::application::manage_member::{
    UpdateProfileRequest, UpdateProfileService, WithdrawService,
};
use crate::application::register_member::{RegisterMemberService, RegisterRequest};
use crate::auth::current_user;
use crate::entities::{point_history, users};
use crate::error::Result;
use crate::handlers::guard;
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::AppState;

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
    /// Turnstile 위젯 토큰 (D-091) — 위젯이 이 이름으로 심는다
    #[serde(rename = "cf-turnstile-response", default)]
    pub turnstile: String,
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
    ctx.insert("captcha", &crate::security::captcha_challenge(&state, &session).await?);
    render(&state, "register.html", &ctx)
}

/// GET /captcha/image — 이미지 캡차 SVG (D-091). 세션의 코드를 렌더한다
/// (폼 렌더 시 captcha_challenge가 저장; 직접 접근 등으로 없으면 새로 발급).
pub async fn captcha_image(
    State(_state): State<AppState>,
    session: Session,
) -> Result<axum::response::Response> {
    use crate::security::{image_code, render_svg, CAPTCHA_CODE_KEY};
    let code: Option<String> = session.get(CAPTCHA_CODE_KEY).await?;
    let code = match code {
        Some(c) => c,
        None => {
            let c = image_code();
            session.insert(CAPTCHA_CODE_KEY, &c).await?;
            c
        }
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "image/svg+xml"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        render_svg(&code),
    )
        .into_response())
}

pub async fn register(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<RegisterForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;

    let username = form.username.trim();
    let nickname = form.nickname.trim();
    // 이메일 인증 가입 (D-022): 설정이 켜져 있고 SMTP가 가능할 때만 (횡단 정책)
    let verify_email = super::setting_value(&state, "require_email_verification", "0").await? == "1"
        && state.mailer.is_enabled();

    // 약관 동의/캡차/이메일 필수는 컨트롤러가 거른다(도메인 외 정책). 형식/중복/생성은 유스케이스.
    let policy_error: Option<&str> =
        if form.agree_terms.is_none() || form.agree_privacy.is_none() {
            Some("이용약관과 개인정보 수집·이용에 동의해 주세요.")
        } else if !crate::security::captcha_verify(&state, &session, &form.captcha, &form.turnstile).await? {
            Some("자동등록 방지 답이 올바르지 않습니다.")
        } else if verify_email && form.email.trim().is_empty() {
            Some("이메일 인증 가입이 활성화되어 있습니다. 이메일을 입력해 주세요.")
        } else {
            None
        };

    let outcome: std::result::Result<i64, String> = if let Some(msg) = policy_error {
        Err(msg.to_string())
    } else {
        let service = RegisterMemberService::new(SeaOrmMemberRepository::new(state.db.clone()));
        let request = RegisterRequest {
            username: form.username.clone(),
            password: form.password.clone(),
            password2: form.password2.clone(),
            nickname: form.nickname.clone(),
            email: form.email.clone(),
            email_verified: !verify_email,
        };
        match service.register(request).await? {
            Ok(id) => Ok(id),
            Err(e) => Err(reg_error_message(&e).to_string()),
        }
    };

    let created_id = match outcome {
        Ok(id) => id,
        Err(error) => {
            let mut ctx = page_context(&state, &session, &user).await?;
            ctx.insert("error", &error);
            ctx.insert("captcha", &crate::security::captcha_challenge(&state, &session).await?);
            ctx.insert("form", &[("username", username), ("nickname", nickname), ("email", form.email.trim())]
                .into_iter().collect::<std::collections::HashMap<_, _>>());
            return Ok(render(&state, "register.html", &ctx)?.into_response());
        }
    };

    // 이메일 인증 가입: 로그인시키지 않고 인증 메일 발송 (D-022)
    if verify_email {
        // 토큰은 원본을 메일로만 보내고 DB에는 sha256 해시로 저장(유출 시 재사용 방지, 보안 D-059)
        let token = uuid::Uuid::new_v4().to_string();
        crate::entities::email_tokens::ActiveModel {
            token: Set(crate::handlers::api::sha256_hex(&token)),
            user_id: Set(created_id),
            expires_at: Set((chrono::Utc::now() + chrono::Duration::hours(24)).fixed_offset()),
            used: Set(false),
        }
        .insert(&state.db)
        .await?;
        let link = format!("{}/verify-email?token={}", state.config.site_url, token);
        let site_name = super::setting_value(&state, "site_name", "Ondol").await?;
        let (subject, body) = crate::mail::render_template(
            &state.pool,
            "verify_email",
            &[("nickname", nickname), ("username", username), ("link", &link), ("site_name", &site_name)],
        )
        .await?;
        let _ = state.mailer.send(form.email.trim(), &subject, &body).await;
        let user = current_user(&state.db, &session).await?;
        let mut ctx = page_context(&state, &session, &user).await?;
        ctx.insert("message", "가입 인증 메일을 보냈습니다. 메일의 링크를 눌러 가입을 완료한 뒤 로그인해 주세요.");
        return Ok(render(&state, "login.html", &ctx)?.into_response());
    }

    session.cycle_id().await?;
    session.insert("user_id", created_id).await?;
    Ok(Redirect::to("/").into_response())
}

/// 도메인 가입 오류 → 사용자 안내 문구
pub(crate) fn reg_error_message(e: &crate::domain::member::RegError) -> &'static str {
    use crate::domain::member::RegError::*;
    match e {
        InvalidUsername => "아이디는 3자 이상의 영문/숫자/밑줄만 가능합니다.",
        ShortPassword => "비밀번호는 6자 이상이어야 합니다.",
        PasswordMismatch => "비밀번호가 일치하지 않습니다.",
        EmptyNickname => "닉네임을 입력해 주세요.",
        Duplicate => "이미 사용 중인 아이디 또는 닉네임입니다.",
    }
}

pub async fn login_form(State(state): State<AppState>, session: Session) -> Result<Html<String>> {
    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    // 소셜 로그인 버튼 (D-087) — 설정된 제공자만 노출
    ctx.insert("social_providers", &crate::handlers::social::enabled_providers(&state));
    render(&state, "login.html", &ctx)
}

pub async fn login(
    State(state): State<AppState>,
    session: Session,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Form(form): Form<LoginForm>,
) -> Result<Response> {
    // 실 클라이언트 IP는 요청 단계에서만 얻을 수 있어 컨트롤러가 계산해 넘긴다 (D-028)
    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();

    // 무차별 대입 완화 (보안 D-059): (IP,아이디)별 실패 누적이 임계 초과면 시도 거부
    let throttle_key = format!("{}|{}", ip, form.username.trim().to_lowercase());
    if state.login_throttle.is_locked(&throttle_key) {
        let user = current_user(&state.db, &session).await?;
        let mut ctx = page_context(&state, &session, &user).await?;
        ctx.insert("error", "로그인 시도가 너무 많습니다. 잠시 후(약 15분) 다시 시도해 주세요.");
        return Ok(render(&state, "login.html", &ctx)?.into_response());
    }

    // 인증 판정/로그인 기록은 유스케이스에 위임 (DDD, D-036)
    let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
    match service.authenticate(form.username.trim(), &form.password, &ip).await? {
        Ok(grant) => {
            state.login_throttle.reset(&throttle_key);
            complete_login(&state, &session, grant.user_id).await?;
            // 자동 로그인 (D-017): 체크 시 30일, 아니면 브라우저 종료 시 만료
            if form.remember.is_some() {
                session.set_expiry(Some(tower_sessions::Expiry::OnInactivity(
                    tower_sessions::cookie::time::Duration::days(30),
                )));
            }
            // OAuth 동의 화면에서 왔다면 그리로 복귀 (D-057) — 로컬 authorize 경로만 허용
            let dest = match session.remove::<String>("oauth_return").await {
                Ok(Some(r)) if r.starts_with("/oauth/authorize") => r,
                _ => "/".to_string(),
            };
            Ok(Redirect::to(&dest).into_response())
        }
        Err(e) => {
            state.login_throttle.note_failure(&throttle_key);
            let user = current_user(&state.db, &session).await?;
            let mut ctx = page_context(&state, &session, &user).await?;
            ctx.insert("error", login_error_message(&e));
            Ok(render(&state, "login.html", &ctx)?.into_response())
        }
    }
}

/// 인증 통과 후 공통 세션 확립 — 일반 로그인과 소셜 로그인(D-087)이 공유한다.
/// 비회원 장바구니 병합(D-033) → 세션 고정 방지 cycle → user_id 기록 → 자동 등업 평가(D-058).
pub(crate) async fn complete_login(state: &AppState, session: &Session, user_id: i64) -> Result<()> {
    // 장바구니 병합은 cycle_id 전에 세션의 visitor_id를 읽어야 한다
    crate::handlers::shop::merge_guest_cart(state, session, user_id).await?;
    session.cycle_id().await?;
    session.insert("user_id", user_id).await?;
    // 자동 등업 평가 — 가입 경과일 같은 시간 조건을 로그인 시 따라잡는다. best-effort.
    if let Err(e) = crate::application::promote_member::evaluate(state, user_id).await {
        tracing::warn!("[promotion] 평가 실패(user {}): {}", user_id, e.message);
    }
    Ok(())
}

/// 도메인 로그인 오류 → 사용자 안내 문구
fn login_error_message(e: &crate::domain::member::LoginError) -> &'static str {
    use crate::domain::member::LoginError::*;
    match e {
        Blocked => "차단된 계정입니다. 관리자에게 문의하세요.",
        EmailUnverified => "이메일 인증이 완료되지 않은 계정입니다. 가입 시 받은 메일의 링크를 확인해 주세요.",
        BadCredentials => "아이디 또는 비밀번호가 올바르지 않습니다.",
    }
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
    // 다음 등급까지 진행 현황 (D-058)
    let promo_progress = crate::application::promote_member::member_progress(state, me.id).await?;
    // 소셜 로그인 연결 현황 (D-087 #3): 연결 목록 + 아직 연결 안 한 활성 제공자
    #[derive(serde::Serialize, sqlx::FromRow)]
    struct IdentityRow {
        provider: String,
        email: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    #[derive(serde::Serialize)]
    struct IdentityView {
        provider: String,
        label: String,
        email: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let identities: Vec<IdentityView> = sqlx::query_as::<_, IdentityRow>(
        "SELECT provider, email, created_at FROM user_identities WHERE user_id = $1 ORDER BY id",
    )
    .bind(me.id)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|i| IdentityView {
        label: crate::handlers::social::provider_label(&i.provider)
            .map(str::to_string)
            .unwrap_or_else(|| i.provider.clone()),
        provider: i.provider,
        email: i.email,
        created_at: i.created_at,
    })
    .collect();
    let linkable: Vec<(String, &'static str)> = crate::handlers::social::enabled_providers(state)
        .into_iter()
        .filter(|(id, _)| !identities.iter().any(|i| &i.provider == id))
        .collect();

    let mut ctx = page_context(state, session, &Some(cu)).await?;
    ctx.insert("me", &me);
    ctx.insert("point_history", &history);
    ctx.insert("promo_progress", &promo_progress);
    ctx.insert("social_identities", &identities);
    ctx.insert("social_linkable", &linkable);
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
        caps: Vec::new(), // 표시용(프로필 등) — 권한 검사는 current_user() 경유
        managed_boards: Vec::new(),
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
    guard::Member(u): guard::Member,
    axum::extract::Query(params): axum::extract::Query<ProfileParams>,
) -> Result<Response> {
    let me = users::Entity::find_by_id(u.id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;
    // 아바타 업로드 실패 사유 표시 (이전에는 조용히 실패해 "등록 안 됨"으로 보였음)
    let error = match params.error.as_deref() {
        Some("avatar_type") => "이미지 파일(jpg/jpeg/png/gif/webp)만 업로드할 수 있습니다.",
        Some("avatar_size") => "이미지가 너무 큽니다. 8MB 이하로 올려 주세요.",
        Some("avatar_none") => "업로드할 파일이 전달되지 않았습니다. 파일을 선택한 뒤 업로드를 눌러 주세요.",
        Some("social_last") => "마지막 로그인 수단은 해제할 수 없습니다. 먼저 이메일을 등록하고 비밀번호를 설정해 주세요.",
        Some("social_taken") => "이미 다른 계정에 연결된 소셜 계정입니다. 계정을 합치려면 관리자에게 병합을 요청하세요.",
        _ => "",
    };
    let message = match params.msg.as_deref() {
        Some("avatar") => "프로필 이미지가 등록되었습니다.",
        Some("social_linked") => "소셜 계정이 연결되었습니다. 이제 그 계정으로도 로그인할 수 있습니다.",
        Some("social_joined") => "소셜 계정으로 가입되었습니다. 환영합니다!",
        Some("social_unlinked") => "소셜 계정 연결이 해제되었습니다.",
        Some("social_already") => "이미 이 계정에 연결된 소셜 계정입니다.",
        _ => "",
    };
    profile_page(&state, &session, me, error, message).await
}

pub async fn profile_update(
    State(state): State<AppState>,
    session: Session,
    guard::Member(u): guard::Member,
    Form(form): Form<ProfileForm>,
) -> Result<Response> {

    // 검증/중복/갱신은 유스케이스에 위임 (DDD, D-036)
    let service = UpdateProfileService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let result = service
        .update(UpdateProfileRequest {
            user_id: u.id,
            current_password: form.current_password.clone(),
            nickname: form.nickname.clone(),
            email: form.email.clone(),
            new_password: form.new_password.clone(),
            new_password2: form.new_password2.clone(),
        })
        .await?;

    // 렌더용으로 (성공 시 갱신된) 회원 정보를 읽는다
    let me = users::Entity::find_by_id(u.id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;
    match result {
        Ok(()) => profile_page(&state, &session, me, "", "회원 정보가 수정되었습니다.").await,
        Err(e) => profile_page(&state, &session, me, profile_error_message(&e), "").await,
    }
}

/// 도메인 계정 오류 → 프로필 화면 안내 문구
fn profile_error_message(e: &crate::domain::member::AccountError) -> &'static str {
    use crate::domain::member::AccountError::*;
    match e {
        WrongPassword => "현재 비밀번호가 올바르지 않습니다.",
        EmptyNickname => "닉네임을 입력해 주세요.",
        DuplicateNickname => "이미 사용 중인 닉네임입니다.",
        ShortNewPassword => "새 비밀번호는 6자 이상이어야 합니다.",
        NewPasswordMismatch => "새 비밀번호가 일치하지 않습니다.",
    }
}

pub async fn profile_delete(
    State(state): State<AppState>,
    session: Session,
    guard::Member(u): guard::Member,
    Form(form): Form<DeleteForm>,
) -> Result<Response> {
    // 탈퇴 유예 (D-023): grace > 0이면 소프트 삭제(유예 중 로그인하면 철회), 0이면 즉시 삭제
    let grace: i64 = super::setting_value(&state, "withdraw_grace_days", "7")
        .await?
        .parse()
        .unwrap_or(7);

    // 비밀번호 확인 + 소프트/하드 삭제는 유스케이스에 위임 (DDD, D-036)
    let service = WithdrawService::new(SeaOrmMemberRepository::new(state.db.clone()));
    match service.withdraw(u.id, &form.password, grace).await? {
        Ok(()) => {
            session.flush().await?;
            Ok(Redirect::to("/").into_response())
        }
        Err(_) => {
            let me = users::Entity::find_by_id(u.id)
                .one(&state.db)
                .await?
                .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;
            profile_page(&state, &session, me, "비밀번호가 올바르지 않아 탈퇴할 수 없습니다.", "").await
        }
    }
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
        ctx.insert("error", "메일 발송(SMTP)이 설정되지 않아 비밀번호 찾기를 사용할 수 없습니다. 관리자에게 문의하세요.");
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
            let site_name = super::setting_value(&state, "site_name", "Ondol").await?;
            let (subject, body) = crate::mail::render_template(
                &state.pool,
                "password_reset",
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
    ctx.insert("message", "입력하신 정보와 일치하는 계정이 있으면 재설정 링크를 메일로 보냈습니다.");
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
        am.password_hash = Set(crate::pwhash::hash(&form.password).await?);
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
    _session: Session,
    guard::Member(u): guard::Member,
    mut multipart: axum::extract::Multipart,
) -> Result<Redirect> {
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
    let stored = format!("avatar/{}.{}", uuid::Uuid::new_v4(), ext);
    state.files.save(&stored, &bytes).await?;

    if let Some(me) = users::Entity::find_by_id(u.id).one(&state.db).await? {
        let old = me.avatar.clone();
        let mut am: users::ActiveModel = me.into();
        am.avatar = Set(stored);
        am.update(&state.db).await?;
        if !old.is_empty() {
            let _ = state.files.delete(&old).await;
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

    let row = crate::entities::email_tokens::Entity::find_by_id(crate::handlers::api::sha256_hex(&token))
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

/// 회원 라우트 — `core_router()`가 merge한다 (라우트 분산: 라우트를 핸들러와 같은 파일에).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/register", get(register_form).post(register))
        .route("/captcha/image", get(captcha_image))
        .route("/login", get(login_form).post(login))
        .route("/logout", get(logout))
        .route("/profile", get(profile_form).post(profile_update))
        .route("/profile/delete", post(profile_delete))
        .route("/profile/avatar", post(avatar_upload))
        .route("/find-password", get(find_password_form).post(find_password))
        .route("/reset-password", get(reset_password_form).post(reset_password))
        .route("/verify-email", get(verify_email))
}
