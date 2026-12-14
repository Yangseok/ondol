//! 회원 가입 (D-162 분해) — 폼·처리·캡차 이미지.
//!
//! 가입만의 규칙: 캡차(D-091 프로바이더 선택제)·아이디/이메일 중복(부분 유니크 + 앱 검사
//! 2층, D-147)·약관 동의. 판정은 `RegisterMemberService` 가 한다.

use axum::extract::State;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set,
};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::handlers::{page_context, render, setting_value, ui_lang};
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::AppState;

use super::session::complete_login;
use super::RegisterForm;
use crate::application::register_member::{RegisterMemberService, RegisterRequest};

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
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Form(form): Form<RegisterForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;

    let username = form.username.trim();
    let nickname = form.nickname.trim();
    // 이메일 인증 가입 (D-022): 설정이 켜져 있고 SMTP가 가능할 때만 (횡단 정책)
    let verify_email = setting_value(&state, "require_email_verification", "0").await? == "1"
        && state.mailer.is_enabled();

    // 약관 동의/캡차/이메일 필수는 컨트롤러가 거른다(도메인 외 정책). 형식/중복/생성은 유스케이스.
    // 얼럿 문구는 카탈로그 키 → i18n::translate (D-093)
    let lang = ui_lang(&state, &session).await;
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

    // 가입 경로 기록 (D-136 B 의 IP + D-172 의 채널/제공자/UA) — best-effort(실패해도 가입은 완료).
    // **소급이 안 되는 데이터**라 가입하는 그 순간에 남겨야 한다. 여기는 웹 폼 경로이므로
    // 채널은 'web', 제공자는 'local' 이다(소셜 가입은 `handlers/social/` 이 자기 값으로 덮는다).
    let signup_ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let user_agent = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .chars()
        .take(300)
        .collect::<String>();
    let _ = sqlx::query(
        "UPDATE users SET signup_ip = $1, signup_channel = 'web', signup_user_agent = $2
          WHERE id = $3",
    )
    .bind(&signup_ip)
    .bind(&user_agent)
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
            new_email: Set(None),
            created_at: Set(chrono::Utc::now().fixed_offset()),
        }
        .insert(&state.db)
        .await?;
        let link = format!("{}/verify-email?token={}", state.config.site_url, token);
        let site_name = setting_value(&state, "site_name", "Ondol").await?;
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
