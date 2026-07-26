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

/// Referer에서 **같은 사이트 경로만** 추출한다 (D-093) — 절대 URL이면 경로+쿼리만 취하고,
/// `//host` 같은 프로토콜 상대 URL은 거부해 오픈 리다이렉트를 차단한다. 실패 시 홈("/").
fn safe_back_path(referer: Option<&str>) -> String {
    let Some(r) = referer else { return "/".into() };
    let path = if let Some(pos) = r.find("://") {
        // scheme://host[/path...] → 호스트 뒤 경로부터
        match r[pos + 3..].find('/') {
            Some(p) => &r[pos + 3 + p..],
            None => "/",
        }
    } else {
        r
    };
    if path.starts_with('/') && !path.starts_with("//") {
        path.to_string()
    } else {
        "/".into()
    }
}

/// GET /lang/{code} — UI 언어 전환 (D-093). 카탈로그가 있는 언어만 세션에 저장하고
/// 보던 페이지(Referer의 경로)로 돌아간다. 게스트 포함 세션 단위로 유지된다.
pub async fn switch_lang(
    session: Session,
    axum::extract::Path(code): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Redirect> {
    if crate::i18n::available().contains(&code) {
        session.insert(crate::handlers::UI_LANG_KEY, &code).await?;
    }
    let back = safe_back_path(
        headers
            .get(axum::http::header::REFERER)
            .and_then(|v| v.to_str().ok()),
    );
    Ok(Redirect::to(&back))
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
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Form(form): Form<RegisterForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;

    let username = form.username.trim();
    let nickname = form.nickname.trim();
    // 이메일 인증 가입 (D-022): 설정이 켜져 있고 SMTP가 가능할 때만 (횡단 정책)
    let verify_email = super::setting_value(&state, "require_email_verification", "0").await? == "1"
        && state.mailer.is_enabled();

    // 약관 동의/캡차/이메일 필수는 컨트롤러가 거른다(도메인 외 정책). 형식/중복/생성은 유스케이스.
    // 얼럿 문구는 카탈로그 키 → i18n::translate (D-093)
    let lang = super::ui_lang(&state, &session).await;
    let policy_error: Option<&str> =
        if form.agree_terms.is_none() || form.agree_privacy.is_none() {
            Some("auth.err.agree_required")
        } else if !crate::security::captcha_verify(&state, &session, &form.captcha, &form.turnstile).await? {
            Some("auth.err.captcha")
        } else if verify_email && form.email.trim().is_empty() {
            Some("auth.err.email_required")
        } else {
            None
        };

    let outcome: std::result::Result<i64, String> = if let Some(key) = policy_error {
        Err(crate::i18n::translate(&lang, key))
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
            Err(e) => Err(crate::i18n::translate(&lang, reg_error_key(&e))),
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

    // 가입 IP 기록 (D-136 B) — 어뷰저 ip_reuse 신호용. best-effort(실패해도 가입은 완료).
    let signup_ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let _ = sqlx::query("UPDATE users SET signup_ip = $1 WHERE id = $2")
        .bind(&signup_ip)
        .bind(created_id)
        .execute(&state.pool)
        .await;

    // AI 가입 위험 판정 (D-136 표 계열) — risk_scoring='on' + 모델 있을 때만. 기록만/차단 없음. best-effort.
    {
        let st = state.clone();
        let (uname, mail, ip) = (username.to_string(), form.email.trim().to_string(), signup_ip);
        tokio::spawn(async move {
            crate::moderation::score_signup_and_record(&st, created_id, &uname, &mail, &ip).await;
        });
    }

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
            &lang, // 가입한 사람의 UI 언어로 (D-151)
            &[("nickname", nickname), ("username", username), ("link", &link), ("site_name", &site_name)],
        )
        .await?;
        let _ = state.mailer.send(form.email.trim(), &subject, &body).await;
        let user = current_user(&state.db, &session).await?;
        let mut ctx = page_context(&state, &session, &user).await?;
        ctx.insert("message", &crate::i18n::translate(&lang, "auth.msg.verify_sent"));
        return Ok(render(&state, "login.html", &ctx)?.into_response());
    }

    // 가입 직후 로그인도 **로그인과 같은 경로**를 탄다 (D-153).
    // 예전에는 여기서 cycle_id + user_id 만 직접 넣어, `complete_login` 이 하는
    // **비회원 장바구니 병합(D-033)** 이 빠졌다 — 담아 두고 가입한 사람은 빈 장바구니를 본다.
    complete_login(&state, &session, created_id).await?;
    Ok(Redirect::to("/").into_response())
}

/// 도메인 가입 오류 → 사용자 안내 문구
/// 도메인 가입 오류 → 카탈로그 키 (문구는 i18n/<lang>.json, D-093)
pub(crate) fn reg_error_key(e: &crate::domain::member::RegError) -> &'static str {
    use crate::domain::member::RegError::*;
    match e {
        InvalidUsername => "auth.err.username_invalid",
        ShortPassword => "auth.err.password_short",
        PasswordMismatch => "auth.err.password_mismatch",
        EmptyNickname => "auth.err.nickname_empty",
        Duplicate => "auth.err.duplicate",
        DuplicateEmail => "auth.err.duplicate_email",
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
        ctx.insert(
            "error",
            &crate::i18n::translate(&super::ui_lang(&state, &session).await, "auth.err.throttled"),
        );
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
            ctx.insert(
                "error",
                &crate::i18n::translate(&super::ui_lang(&state, &session).await, login_error_key(&e)),
            );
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

/// 도메인 로그인 오류 → 카탈로그 키 (문구는 i18n/<lang>.json, D-093)
fn login_error_key(e: &crate::domain::member::LoginError) -> &'static str {
    use crate::domain::member::LoginError::*;
    match e {
        Blocked => "auth.err.blocked",
        EmailUnverified => "auth.err.email_unverified",
        BadCredentials => "auth.err.bad_credentials",
    }
}

pub async fn logout(session: Session) -> Result<Redirect> {
    session.flush().await?;
    Ok(Redirect::to("/"))
}

/// 공개 회원 프로필 (D-133) — `/user/{id}` : 그 회원이 쓴 **공개** 글을 모아 보여준다.
/// 게시판 목록 노출 규칙(D-019)과 같은 기준(방문자 등급 ≥ 게시판 목록등급, 비밀·임시 제외).
/// 노출 판정은 순수 도메인(`domain::profile::is_public_post`)이 단일 소스이며 SQL이 이를 반영한다.
pub async fn public_profile(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Response> {
    let viewer = current_user(&state.db, &session).await?;
    let viewer_level = crate::auth::level_of(&viewer);

    let Some(target) = users::Entity::find_by_id(id).one(&state.db).await? else {
        let ui = super::ui_lang(&state, &session).await;
        return Err(crate::error::AppError::not_found(crate::i18n::translate(
            &ui,
            "profile_public.not_found_member",
        )));
    };

    // 그 회원의 공개 글 — 방문자 등급이 게시판 목록등급 이상 + 비밀/임시 제외 (도메인 규칙과 동일).
    #[derive(serde::Serialize, sqlx::FromRow)]
    struct ProfilePostRow {
        id: i64,
        title: String,
        board_slug: String,
        board_name: String,
        category: String,
        likes: i64,
        comment_count: i64,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let posts = sqlx::query_as::<_, ProfilePostRow>(
        r#"SELECT p.id, p.title, b.slug AS board_slug, b.name AS board_name, p.category, p.likes,
                  (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count,
                  p.created_at
           FROM posts p JOIN boards b ON b.id = p.board_id
           WHERE p.user_id = $1 AND b.list_level <= $2
             AND NOT p.is_secret AND NOT p.is_draft
           ORDER BY p.id DESC LIMIT 100"#,
    )
    .bind(target.id)
    .bind(viewer_level)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &viewer).await?;
    #[derive(serde::Serialize)]
    struct ProfileUser {
        id: i64,
        nickname: String,
        avatar: Option<String>,
        created_at: chrono::DateTime<chrono::FixedOffset>,
        level: i64,
    }
    ctx.insert(
        "profile",
        &ProfileUser {
            id: target.id,
            nickname: target.nickname.clone(),
            avatar: if target.avatar.is_empty() { None } else { Some(target.avatar.clone()) },
            created_at: target.created_at,
            level: target.level,
        },
    );
    ctx.insert("post_count", &posts.len());
    ctx.insert("profile_posts", &posts);
    // 등급 라벨 (D-046)
    ctx.insert("level_label", &crate::permissions::level_label(target.level));
    Ok(render(&state, "profile_public.html", &ctx)?.into_response())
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
    let ui = super::ui_lang(state, session).await;
    let promo_progress = crate::application::promote_member::member_progress(state, me.id, &ui).await?;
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
    // 아바타 업로드 실패 사유 표시 — 문구는 카탈로그 키(profile.err/msg.*, D-093)
    let ui = super::ui_lang(&state, &session).await;
    let error = match params.error.as_deref() {
        Some(k @ ("avatar_type" | "avatar_size" | "avatar_none" | "social_last" | "social_taken")) => {
            crate::i18n::translate(&ui, &format!("profile.err.{k}"))
        }
        _ => String::new(),
    };
    let message = match params.msg.as_deref() {
        Some(k @ ("avatar" | "social_linked" | "social_joined" | "social_unlinked" | "social_already")) => {
            crate::i18n::translate(&ui, &format!("profile.msg.{k}"))
        }
        _ => String::new(),
    };
    profile_page(&state, &session, me, &error, &message).await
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
    let ui = super::ui_lang(&state, &session).await;
    match result {
        Ok(()) => {
            profile_page(&state, &session, me, "", &crate::i18n::translate(&ui, "profile.msg.updated")).await
        }
        Err(e) => {
            profile_page(&state, &session, me, &crate::i18n::translate(&ui, profile_error_key(&e)), "").await
        }
    }
}

/// 도메인 계정 오류 → 프로필 화면 안내 문구
fn profile_error_key(e: &crate::domain::member::AccountError) -> &'static str {
    use crate::domain::member::AccountError::*;
    match e {
        WrongPassword => "profile.err.wrong_password",
        EmptyNickname => "auth.err.nickname_empty",
        DuplicateNickname => "profile.err.duplicate_nickname",
        ShortNewPassword => "profile.err.new_password_short",
        NewPasswordMismatch => "profile.err.new_password_mismatch",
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
            let ui = super::ui_lang(&state, &session).await;
            profile_page(&state, &session, me, &crate::i18n::translate(&ui, "profile.err.withdraw_password"), "").await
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
        ctx.insert(
            "error",
            &crate::i18n::translate(&super::ui_lang(&state, &session).await, "auth.err.smtp_off"),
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
            let site_name = super::setting_value(&state, "site_name", "Ondol").await?;
            let (subject, body) = crate::mail::render_template(
                &state.pool,
                "password_reset",
                &super::ui_lang(&state, &session).await, // 요청한 사람의 UI 언어로 (D-151)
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
        &crate::i18n::translate(&super::ui_lang(&state, &session).await, "auth.msg.reset_sent"),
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
            &crate::i18n::translate(&super::ui_lang(&state, &session).await, "auth.err.reset_link"),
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

    let lang = super::ui_lang(&state, &session).await;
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
        am.update(&state.db).await?;
    }
    let mut rm: crate::entities::password_resets::ActiveModel = reset.into();
    rm.used = Set(true);
    rm.update(&state.db).await?;

    ctx.insert("message", &crate::i18n::translate(&lang, "auth.msg.reset_done"));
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
    let lang = super::ui_lang(&state, &session).await;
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
            ctx.insert("message", &crate::i18n::translate(&lang, "auth.msg.verify_done"));
        }
        None => {
            ctx.insert("error", &crate::i18n::translate(&lang, "auth.err.verify_link"));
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
        .route("/lang/{code}", get(switch_lang))
        .route("/login", get(login_form).post(login))
        .route("/logout", get(logout))
        .route("/profile", get(profile_form).post(profile_update))
        .route("/profile/delete", post(profile_delete))
        .route("/profile/avatar", post(avatar_upload))
        // 공개 회원 프로필 (D-133) — 작성자별 공개 글 목록
        .route("/user/{id}", get(public_profile))
        .route("/find-password", get(find_password_form).post(find_password))
        .route("/reset-password", get(reset_password_form).post(reset_password))
        .route("/verify-email", get(verify_email))
}

#[cfg(test)]
mod tests {
    use super::safe_back_path;

    #[test]
    fn back_path_takes_same_site_path_only() {
        // 절대 URL Referer는 경로+쿼리만 취한다 (호스트가 무엇이든 우리 서버 경로로만 이동)
        assert_eq!(safe_back_path(Some("http://localhost:3000/board/free?page=2")), "/board/free?page=2");
        assert_eq!(safe_back_path(Some("https://example.com")), "/", "경로 없는 절대 URL은 홈");
        // 상대 경로는 그대로
        assert_eq!(safe_back_path(Some("/wiki/문서")), "/wiki/문서");
        // 오픈 리다이렉트 차단: 프로토콜 상대(//host)·비경로 값·없음은 전부 홈
        assert_eq!(safe_back_path(Some("//evil.com/phish")), "/");
        assert_eq!(safe_back_path(Some("javascript:alert(1)")), "/");
        assert_eq!(safe_back_path(None), "/");
    }
}
