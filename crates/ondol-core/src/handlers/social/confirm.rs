//! 소셜 가입 확인 흐름 (D-087) — 새 계정 생성 확인, 기존 계정 연결, 연결 해제.
//!
//! `handlers/social/mod.rs` 에서 갈라져 나왔다 (D-249). 로그인 흐름(`/auth/{p}` → 콜백)과 달리 여기는
//! **사용자에게 한 번 더 묻는** 구간이라, 재인증 유효시간·닉네임 중복 처리 등 규칙이 따로 붙는다.

use axum::extract::{Query, State};
use axum::response::{Redirect, Response};
use serde::Deserialize;
use tower_sessions::Session;

use crate::error::Result;
use crate::AppState;

use super::*;

#[derive(Deserialize)]
pub struct ConfirmParams {
    #[serde(default)]
    pub error: Option<String>,
}

pub async fn confirm_page(
    State(state): State<AppState>,
    session: Session,
    Query(params): Query<ConfirmParams>,
) -> Result<Response> {
    use axum::response::IntoResponse;
    let Some((provider, _uid, nickname, email)) =
        session.get::<(String, String, String, String)>(PENDING_KEY).await?
    else {
        return Ok(Redirect::to("/login?error=social").into_response());
    };
    let Some(m) = provider_of(&state, &provider) else {
        return Ok(Redirect::to("/login?error=social").into_response());
    };
    // 이메일이 같은 기존 계정 안내 (#2) — 로그인시켜 주지는 않는다(계정 탈취 벡터 차단)
    let existing_masked: Option<String> = if email.trim().is_empty() {
        None
    } else {
        sqlx::query_scalar::<_, String>("SELECT username FROM users WHERE email = $1 AND email <> '' LIMIT 1")
            .bind(email.trim())
            .fetch_optional(&state.pool)
            .await?
            .map(|u| mask_username(&u))
    };
    let user = current_user(&state.db, &session).await?;
    let mut ctx = crate::handlers::page_context(&state, &session, &user).await?;
    ctx.insert("provider_label", m.label());
    ctx.insert("provider", &provider); // 템플릿이 t("social." ~ provider)로 표시명을 번역 (D-093)
    ctx.insert("social_nickname", &nickname);
    ctx.insert("social_email", &email);
    ctx.insert("existing_masked", &existing_masked);
    // 연결 시도 실패 안내 (link-on-login, D-088)
    let link_error_key = match params.error.as_deref() {
        Some("cred") => "auth.err.bad_credentials",
        Some("locked") => "auth.err.throttled",
        _ => "",
    };
    if !link_error_key.is_empty() {
        let ui = crate::handlers::ui_lang(&state, &session).await;
        ctx.insert("link_error", &crate::i18n::translate(&ui, link_error_key));
    }
    Ok(crate::handlers::render(&state, "social_confirm.html", &ctx)?.into_response())
}

/// POST /auth/confirm — 확인 후 실제 계정 생성 + 로그인.
/// 가입은 공개 가입과 같은 유스케이스(형식/중복/포인트/그룹 규칙 공유), 닉네임 충돌은 접미사.
pub async fn confirm_create(State(state): State<AppState>, session: Session) -> Result<Redirect> {
    let Some((provider, uid, nickname, email)) =
        session.remove::<(String, String, String, String)>(PENDING_KEY).await?
    else {
        return Ok(Redirect::to("/login?error=social"));
    };
    let Some(m) = provider_of(&state, &provider) else {
        return Ok(Redirect::to("/login?error=social"));
    };
    let Some(user_id) = create_social_account(&state, &provider, &uid, &nickname, &email, m.label())
        .await?
    else {
        return Ok(Redirect::to("/login?error=social"));
    };
    crate::handlers::user::complete_login(&state, &session, user_id).await?;
    Ok(Redirect::to("/profile?msg=social_joined"))
}

/// 소셜 프로필로 계정을 만든다 — **웹 확인 화면과 앱 네이티브 경로가 공유한다**.
///
/// 공유하는 이유가 D-175 그 자체다: 이 함수가 하는 세 가지(`password_set_at = NULL`,
/// `signup_provider` 기록, `link_identity`)를 한 곳이라도 빠뜨리면 그 계정은 **탈퇴조차 할 수
/// 없게 된다**. 경로마다 다시 쓰면 언젠가 하나가 빠진다.
///
/// 가입 자체는 공개 가입과 **같은 유스케이스**를 쓴다(형식·중복·포인트·그룹 규칙 공유).
/// 닉네임/아이디 충돌은 접미사로 최대 5회 재시도한다.
pub(crate) async fn create_social_account(
    state: &AppState,
    provider: &str,
    uid: &str,
    nickname: &str,
    email: &str,
    provider_label: &str,
) -> Result<Option<i64>> {
    let base_username: String = format!(
        "{}_{}",
        provider,
        uid.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect::<String>().to_lowercase()
    );
    let base_nickname = if nickname.trim().is_empty() {
        format!("{provider_label}회원")
    } else {
        nickname.trim().chars().take(20).collect::<String>()
    };
    let service = RegisterMemberService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let mut created: Option<i64> = None;
    for attempt in 0..5u32 {
        let suffix = if attempt == 0 { String::new() } else { format!("{}", attempt + 1) };
        let password = uuid::Uuid::new_v4().simple().to_string(); // 로컬 로그인 불가(무작위)
        let request = RegisterRequest {
            username: format!("{base_username}{suffix}"),
            password: password.clone(),
            password2: password,
            nickname: format!("{base_nickname}{suffix}"),
            email: email.to_string(),
            // 제공자가 본인 인증을 대신하므로 즉시 활성 (관리자 등록과 동일 취급)
            email_verified: true,
        };
        match service.register(request).await? {
            Ok(id) => {
                created = Some(id);
                break;
            }
            Err(crate::domain::member::RegError::Duplicate) => continue,
            Err(e) => {
                tracing::warn!("[social] {provider} 자동 가입 실패: {e:?}");
                return Ok(None);
            }
        }
    }
    let Some(user_id) = created else {
        return Ok(None);
    };
    // 이 계정에는 **로컬 비밀번호가 없다** (D-175). 가입 유스케이스는 공개 가입과 공유하므로
    // 무작위 비밀번호가 들어가 있는데, 그 해시를 "비밀번호를 가졌다"로 읽으면 이 회원은
    // 알 수 없는 값을 요구받아 탈퇴조차 못 하게 된다 — 만든 쪽이 사실대로 표시한다.
    //
    // 가입 제공자도 여기서 남긴다 (D-172): `user_identities` 로 짐작할 수는 있지만, 나중에
    // 제공자를 더 연결하면 **최초 경로를 구분할 수 없게 된다**. 만든 쪽이 사실을 기록한다.
    sqlx::query(
        "UPDATE users SET password_set_at = NULL, signup_provider = $2 WHERE id = $1",
    )
    .bind(user_id)
    .bind(provider)
    .execute(&state.pool)
    .await?;
    link_identity(state, user_id, provider, uid, email).await?;
    Ok(Some(user_id))
}

#[derive(Deserialize)]
pub struct LinkForm {
    pub username: String,
    pub password: String,
}

/// POST /auth/confirm/link — link-on-login (D-088, XenForo "Associate Existing Account" 대응).
/// 확인 화면에서 기존 계정 자격을 그 자리에서 검증해, 새 계정을 만들지 않고 소셜을 연결한다.
/// 인증은 일반 로그인과 같은 유스케이스(차단/이메일 인증/휴면 복원)와 무차별 대입 잠금을 지난다.
pub async fn confirm_link(
    State(state): State<AppState>,
    session: Session,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    axum::Form(form): axum::Form<LinkForm>,
) -> Result<Redirect> {
    // 대기 중인 소셜 프로필이 없으면 이 폼에 올 수 없다(직접 POST 방지)
    let Some((provider, uid, _nickname, email)) =
        session.get::<(String, String, String, String)>(PENDING_KEY).await?
    else {
        return Ok(Redirect::to("/login?error=social"));
    };

    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let throttle_key = format!("{}|{}", ip, form.username.trim().to_lowercase());
    if state.login_throttle.is_locked(&throttle_key).await {
        return Ok(Redirect::to("/auth/confirm?error=locked"));
    }
    let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
    match service.authenticate(form.username.trim(), &form.password, &ip).await? {
        Ok(LoginOutcome::Granted(grant)) => {
            state.login_throttle.reset(&throttle_key).await;
            link_identity(&state, grant.user_id, &provider, &uid, &email).await?;
            let _: Option<(String, String, String, String)> = session.remove(PENDING_KEY).await?;
            crate::handlers::user::complete_login(&state, &session, grant.user_id).await?;
            Ok(Redirect::to("/profile?msg=social_linked"))
        }
        // 탈퇴 유예 중인 계정에 소셜을 새로 붙이지 않는다 — 먼저 계정을 되살릴지 정해야 한다.
        Ok(LoginOutcome::WithdrawalPending { user_id }) => {
            state.login_throttle.reset(&throttle_key).await;
            let _: Option<(String, String, String, String)> = session.remove(PENDING_KEY).await?;
            session.insert(crate::handlers::user::RESTORE_PENDING_KEY, user_id).await?;
            Ok(Redirect::to("/account/restore"))
        }
        Err(_) => {
            state.login_throttle.note_failure(&throttle_key).await;
            Ok(Redirect::to("/auth/confirm?error=cred"))
        }
    }
}

/// POST /auth/{provider}/unlink — 소셜 연결 해제 (D-087 개선안 #3).
/// 마지막 로그인 수단이면서 이메일도 없으면(복구 불가) 해제를 거부한다.
pub async fn unlink(
    State(state): State<AppState>,
    session: Session,
    crate::handlers::guard::Member(u): crate::handlers::guard::Member,
    Path(provider): Path<String>,
) -> Result<Redirect> {
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM user_identities WHERE user_id = $1")
            .bind(u.id)
            .fetch_one(&state.pool)
            .await?;
    let (email,): (String,) = sqlx::query_as("SELECT email FROM users WHERE id = $1")
        .bind(u.id)
        .fetch_one(&state.pool)
        .await?;
    if total <= 1 && email.trim().is_empty() {
        // 비밀번호를 모를 수 있는 소셜 계정 + 이메일 없음 → 해제하면 계정 복구 수단이 없다
        return Ok(Redirect::to("/profile?error=social_last"));
    }
    sqlx::query("DELETE FROM user_identities WHERE user_id = $1 AND provider = $2")
        .bind(u.id)
        .bind(&provider)
        .execute(&state.pool)
        .await?;
    // 연결을 끊었으면 그 제공자로 받아 둔 재인증도 근거를 잃는다 (D-176).
    drop_reauth(&session).await?;
    Ok(Redirect::to("/profile?msg=social_unlinked"))
}

