//! 앱 로그인 (§11-1, D-137) — `POST /api/v1/auth/login`.
//!
//! **이것은 ROPC 가 아니다.** 아이디와 비밀번호를 받는 문이므로 `api_clients.first_party` 가
//! 세워진 **우리 앱 하나에만** 열린다. 아무 등록 앱에나 열어 주면 서드파티가 우리 회원의
//! 비밀번호를 직접 받게 되고, 그것은 OAuth 를 둔 이유를 정면으로 무너뜨린다.
//!
//! ## 웹 로그인과 판정을 공유한다
//!
//! 자격 검증·차단·이메일 미인증·휴면·탈퇴 유예는 [`LoginService`] 가 정하고, 앱도 **그것을
//! 그대로 쓴다**. 웹과 앱이 다른 답을 내면 어느 쪽이 회사의 정책인지 아무도 답하지 못하게
//! 된다(D-175 의 교훈). 실패 카운터도 웹과 같은 `(IP, 아이디)` 키를 쓴다 — 축이 갈리면
//! 한쪽 문으로 무제한 시도할 수 있다.
//!
//! 갈리는 것은 **캡차를 주고받는 방식** 하나다. 웹은 문제와 정답을 세션에 두지만 앱에는
//! 세션이 없으므로, 챌린지를 `id` 로 묶어 서버가 보관한다(`security::captcha::issue_stateless`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;

use crate::application::login_member::LoginService;
use crate::domain::member::{LoginError, LoginOutcome};
use crate::domain::app_auth::{captcha_required, grant_scopes, verify_client, ClientVerdict};
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::AppState;
use super::*;

#[derive(Deserialize)]
pub struct LoginBody {
    pub client_id: String,
    pub login_id: String,
    pub password: String,
    /// `captcha_required` 를 받은 뒤 재시도할 때 채운다.
    #[serde(default)]
    pub captcha: Option<CaptchaAnswer>,
    /// 비우면 클라이언트에 승인된 스코프 전부.
    #[serde(default)]
    pub scope: String,
    /// 기기 등록(§12-2, D-172) — 없으면(웹 등) 기기 관리 대상에서 빠진다.
    #[serde(default)]
    pub device: Option<super::devices::DeviceInfo>,
    /// 이 로그인을 보낸 사람의 UI 언어 — 새 기기 알림 메일이 이 언어로 나간다(D-151과 같은
    /// 원칙: 메일은 그 메일을 유발한 요청 안에서 나가므로 별도 저장 없이 요청값을 쓴다).
    #[serde(default)]
    pub lang: String,
}

#[derive(Deserialize)]
pub struct CaptchaAnswer {
    pub id: String,
    pub answer: String,
}

/// 클라이언트 조회 결과: (내부 id, 활성, 1st-party, 승인 스코프)
type ClientRow = (i64, bool, bool, String);

/// POST /api/v1/auth/login
pub async fn app_login(
    State(state): State<AppState>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(body): Json<LoginBody>,
) -> ApiResult {
    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let login_id = body.login_id.trim().to_string();

    // 1st-party 판정을 **자격 검증보다 먼저** 한다. 순서를 뒤집으면 서드파티 앱이 이 경로로
    // 아이디·비밀번호 조합의 유효성을 확인할 수 있다 — 문을 닫아 두는 뜻이 없어진다.
    let (client_db, granted) = first_party_or_reject(&state, &body.client_id).await?;

    // 무차별 대입 완화 (D-059/D-179) — 웹 로그인과 **같은 키**를 쓴다.
    let throttle_key = format!("{}|{}", ip, login_id.to_lowercase());
    if state.login_throttle.is_locked(&throttle_key).await {
        return Err(err_json(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_attempts",
            "Too many attempts. Try again later.",
        ));
    }

    // 캡차는 잠금 **앞에 두는 완충**이다 — 임계를 넘었으면 문제를 함께 실어 돌려보낸다.
    // 자격 검증보다 먼저 하는 이유: 캡차의 목적이 bcrypt 를 돌리지 않는 것이다.
    let fails = failure_count(&state, &throttle_key).await;
    if captcha_required(fails) {
        let Some(answer) = body.captcha.as_ref() else {
            return Err(captcha_challenge_response(&state).await);
        };
        match crate::security::captcha::verify_stateless(&state, &answer.id, &answer.answer).await {
            Ok(true) => {}
            // 틀렸으면 **새 문제**를 준다. 같은 문제를 다시 주면 산술은 후보가 18개뿐이라
            // 전수로 뚫리고, 사용자 쪽에서도 답을 고쳤는지 화면이 알 수 없다.
            Ok(false) => return Err(captcha_challenge_response(&state).await),
            Err(e) => return Err(db_500(e.message)),
        }
    }

    let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let verdict = service
        .authenticate(&login_id, &body.password, &ip)
        .await
        .map_err(db_500)?;

    // 자격 실패는 **이유를 구분해 알려주지 않는다** — 차단·이메일 미인증·비밀번호 오류를
    // 나누어 답하면 그 계정이 존재하는지, 어떤 상태인지가 밖에서 읽힌다.
    // 웹은 로그인 화면에서 사유를 보여주지만, 웹은 그 사람이 이미 우리 화면 앞에 있다.
    let outcome = match verdict {
        Ok(o) => o,
        Err(e) => {
            state.login_throttle.note_failure(&throttle_key).await;
            let _: LoginError = e;
            return Err(err_json(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "Incorrect ID or password.",
            ));
        }
    };

    match outcome {
        // 탈퇴 유예 중인 계정은 **토큰을 주지 않고 복구 의사를 묻는다** (D-175).
        // 자격은 맞았으므로 스로틀은 풀어 준다 — 맞은 비밀번호를 실패로 세면 안 된다.
        LoginOutcome::WithdrawalPending { user_id } => {
            state.login_throttle.reset(&throttle_key).await;
            let purge_at = purge_at(&state, user_id).await.map_err(db_500)?;
            Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": { "code": "withdrawal_pending", "message": "This account is scheduled for deletion." },
                    "pending": { "purge_at": purge_at },
                })),
            )
                .into_response())
        }
        LoginOutcome::Granted(grant) => {
            state.login_throttle.reset(&throttle_key).await;
            let scopes = grant_scopes(&granted, &body.scope);
            let session = issue_session(
                &state, client_db, grant.user_id, &scopes, body.device.as_ref(), &ip, &body.lang,
            )
            .await?;
            Ok(Json(session).into_response())
        }
    }
}

/// GET /api/v1/auth/captcha/{id} — 이미지 캡차의 왜곡 SVG.
///
/// 챌린지를 **소진시키지 않는다**: 이미지를 다시 불러오는 것(새로고침·화면 회전)은 답하는
/// 행위가 아니다. 여기서 소진시키면 이미지를 두 번 본 사용자가 답할 기회를 잃는다.
pub async fn app_captcha_image(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match crate::security::captcha::challenge_image_code(&state, &id).await {
        Ok(Some(code)) => (
            [
                (axum::http::header::CONTENT_TYPE, "image/svg+xml"),
                // 캐시하면 새로고침해도 같은 이미지가 와서 왜곡의 뜻이 줄어든다.
                (axum::http::header::CACHE_CONTROL, "no-store"),
            ],
            crate::security::captcha::render_svg(&code),
        )
            .into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "not_found", "Challenge not found."),
        Err(e) => db_500(e.message),
    }
}

/// 현재 실패 누적 수 — 캡차 임계 판정용.
///
/// 조회 실패는 **0 으로 본다**(fail-open). 이 쿼리 하나의 실패로 전 사용자에게 캡차를 요구하면
/// 방어가 곧 장애가 된다 — 잠금 카운터와 같은 정책(D-179).
async fn failure_count(state: &AppState, key: &str) -> i32 {
    sqlx::query_scalar::<_, i32>("SELECT fails FROM login_attempts WHERE key = $1")
        .bind(key)
        .fetch_optional(&state.pool)
        .await
        .unwrap_or_default()
        .unwrap_or(0)
}

/// `403 captcha_required` + 새 챌린지.
///
/// 챌린지 발급이 실패하면 500 이다 — 문제 없이 `captcha_required` 만 주면 앱에 입력칸만
/// 생기고 무엇을 보고 답하는지가 없다.
async fn captcha_challenge_response(state: &AppState) -> Response {
    match crate::security::captcha::issue_stateless(state).await {
        Ok(c) => (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": { "code": "captcha_required", "message": "Captcha verification required." },
                "challenge": c,
            })),
        )
            .into_response(),
        Err(e) => db_500(e.message),
    }
}

/// 영구 삭제 예정일 — 유예가 0 이면(즉시 하드 삭제 정책) 유예 중인 계정 자체가 없다.
async fn purge_at(state: &AppState, user_id: i64) -> Result<Option<String>, sqlx::Error> {
    let grace: i64 = crate::handlers::setting_value(state, "withdraw_grace_days", "7")
        .await
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7);
    let deleted_at: Option<chrono::DateTime<Utc>> =
        sqlx::query_scalar("SELECT deleted_at FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&state.pool)
            .await?
            .flatten();
    Ok(deleted_at.map(|d| (d + chrono::Duration::days(grace)).to_rfc3339()))
}

/// 사용자 위임 토큰 발급 + 앱이 그릴 회원 요약.
///
/// `api_tokens.user_id` 가 채워진 **사용자 토큰**이다 — 채팅이 요구하는 그것(D-169).
/// 앱 토큰(client_credentials)으로는 "내 대화"가 성립하지 않는다.
///
/// `device`가 있으면 기기를 등록/갱신하고(§12-2, D-172) 발급하는 토큰에 `device_id`를
/// 같이 찍는다 — 그래야 나중에 이 기기를 원격 로그아웃할 때 이 토큰까지 폐기된다.
/// 처음 보는 기기면 새 기기 로그인 알림을 큐잉한다(로그인 응답을 SMTP 왕복으로 늦추지
/// 않도록 백그라운드로 던진다 — `moderation::score_signup_and_record`와 같은 패턴).
async fn issue_session(
    state: &AppState,
    client_db: i64,
    user_id: i64,
    scopes: &str,
    device: Option<&super::devices::DeviceInfo>,
    ip: &str,
    lang: &str,
) -> std::result::Result<serde_json::Value, Response> {
    // 기기 등록을 **토큰 삽입보다 먼저** 한다 — 그래야 검증을 통과한 device_id 를 그 토큰의
    // device_id 컬럼에 바로 찍는다(등록 실패·형식 오류면 device_id 없는 보통 토큰이 된다).
    let mut device_id: Option<String> = None;
    if let Some(info) = device {
        match super::devices::register_device(state, user_id, info, ip).await {
            Ok(Some((id, is_new))) => {
                device_id = Some(id);
                if is_new {
                    notify_new_device(state, user_id, info, lang);
                }
            }
            Ok(None) => {} // 형식이 잘못됨 — 로그인은 계속하되 기기 없는 토큰이 된다
            // 기기 등록 실패는 로그인 자체를 막지 않는다 — 부가 기능이다. 다만 삼키지
            // 않는다(D-102): 스키마 문제 등 실제 결함이라면 로그로 드러나야 한다.
            Err(e) => tracing::warn!("[app_auth] 기기 등록 실패(user {user_id}): {e}"),
        }
    }

    let access = rand_token("rbt");
    let refresh = rand_token("rbr");
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO api_tokens(token_hash, refresh_hash, client_id, user_id, scopes, expires_at, refresh_expires_at, device_id)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(sha256_hex(&access))
    .bind(sha256_hex(&refresh))
    .bind(client_db)
    .bind(user_id)
    .bind(scopes)
    .bind(now + chrono::Duration::hours(1))
    .bind(now + chrono::Duration::days(30))
    .bind(&device_id)
    .execute(&state.pool)
    .await
    .map_err(db_500)?;

    // 앱은 프로필 이미지를 `avatar` 로 받는다 (§11-4 2-9) — `users.avatar` 가 정본이다.
    let user: Option<(i64, String, String)> =
        sqlx::query_as("SELECT id, nickname, avatar FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(db_500)?;
    let (id, name, avatar) = user.unwrap_or((user_id, String::new(), String::new()));

    Ok(json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": 3600,
        "refresh_token": refresh,
        // 앱 계약은 배열이다(`AuthSession.scopes: string[]`) — 공백 구분 문자열을 쓰는
        // OAuth 토큰 응답과 다르다. 앱이 `includes()` 로 판정하므로 배열이 맞다.
        "scopes": scopes.split_whitespace().collect::<Vec<_>>(),
        "user": { "id": id, "name": name, "avatar": avatar },
    }))
}

/// 새 기기 로그인 알림(§12-2, D-172) — `site_settings.device_login_notify` 로 끈다.
/// 로그인 응답을 SMTP 왕복만큼 늦추지 않도록 백그라운드로 던진다
/// (`moderation::score_signup_and_record` 와 같은 패턴).
fn notify_new_device(state: &AppState, user_id: i64, info: &super::devices::DeviceInfo, lang: &str) {
    let state = state.clone();
    let info = info.clone();
    let lang = lang.to_string();
    tokio::spawn(async move {
        if let Err(e) = send_new_device_mail(&state, user_id, &info, &lang).await {
            tracing::warn!("[app_auth] 새 기기 알림 발송 실패(user {user_id}): {e}");
        }
    });
}

async fn send_new_device_mail(
    state: &AppState,
    user_id: i64,
    info: &super::devices::DeviceInfo,
    lang: &str,
) -> anyhow::Result<()> {
    let enabled = crate::handlers::setting_value(state, "device_login_notify", "1")
        .await
        .unwrap_or_else(|_| "1".to_string());
    if enabled != "1" {
        return Ok(());
    }
    let user: Option<(String, String)> =
        sqlx::query_as("SELECT email, nickname FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((email, nickname)) = user else { return Ok(()) };
    if email.is_empty() {
        return Ok(()); // 소셜 전용 회원 등 이메일이 없으면 보낼 곳이 없다
    }
    let device_label = if info.model.trim().is_empty() {
        info.platform.clone()
    } else {
        info.model.clone()
    };
    let site_name = crate::handlers::setting_value(state, "site_name", "Ondol")
        .await
        .unwrap_or_else(|_| "Ondol".to_string());
    let (subject, body) = crate::mail::render_template(
        &state.pool,
        "new_device_login",
        lang,
        &[("nickname", &nickname), ("device", &device_label), ("site_name", &site_name)],
    )
    .await?;
    state.mailer.send(&email, &subject, &body).await
}

// ─────────────────── 계정 삭제 (§11-4 2-12 · App Store 5.1.1(v)) ───────────────────

/// GET /api/v1/auth/withdrawal-options — 탈퇴 화면이 그릴 것.
///
/// **수단을 서버가 알려주는 이유**: 소셜 전용 회원은 비밀번호를 알 수 없다(가입 시 무작위 UUID,
/// D-175). 앱이 비밀번호 칸만 그리면 그 사람은 계정을 지울 수 없고, 5.1.1(v) 는 바로 그
/// 사용자에게 삭제 수단을 요구한다. 그래서 계정이 **실제로 가진** 수단만 내려보낸다.
///
/// 유예 일수도 함께 준다 — "며칠 뒤 영구 삭제"를 **누르기 전에** 알려야 삭제인지 비활성인지가
/// 분명해진다. 값은 웹과 같은 `withdraw_grace_days` 다(정책을 둘로 나누지 않는다).
pub async fn app_withdrawal_options(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<ApiAuth>,
) -> ApiResult {
    let user_id = require_user(&auth)?;
    // 트레이트를 이름으로 부른다 — `account_repository` 는 구체 타입을 감추므로(D-161)
    // 메서드는 트레이트를 통해서만 보인다.
    use crate::application::manage_member::MemberAccountRepository;
    let methods = MemberAccountRepository::reauth_methods(
        &crate::application::manage_member::account_repository(state.db.clone()),
        user_id,
    )
    .await
    .map_err(db_500)?;

    Ok(Json(json!({
        "has_password": methods.has_local_password,
        // **지금은 비어 있다.** 소셜 재인증은 "그 소셜 계정이 이 회원의 것"임을 서버가 확인한
        // 뒤에만 성립하는데(D-177), 그 확인 경로는 앱 소셜 로그인과 함께 온다. 실제 연결
        // 목록을 지금 내려보내면 앱이 **누르면 실패하는 버튼**을 그린다 — 없는 것보다 나쁘다.
        // (연결된 소셜이 있는지는 `methods.has_linked_social` 이 이미 안다: {})
        "social_providers": Vec::<String>::new(),
        "grace_days": grace_days(&state).await,
    })))
    .map(|r: Json<serde_json::Value>| r.into_response())
}

#[derive(Deserialize)]
pub struct DeleteAccountBody {
    /// `password` | `social`
    pub kind: String,
    #[serde(default)]
    pub password: String,
}

/// DELETE /api/v1/auth/account — 앱 내 계정 삭제.
///
/// **웹 탈퇴와 정확히 같은 동작**이다: 같은 `WithdrawService` 를 쓰고 유예 일수도 같은 설정에서
/// 읽는다. 웹은 유예, 앱은 즉시처럼 갈라지면 어느 쪽이 회사의 정책인지 아무도 답하지 못하게 된다.
pub async fn app_delete_account(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<ApiAuth>,
    Json(body): Json<DeleteAccountBody>,
) -> ApiResult {
    use crate::application::manage_member::{account_repository, WithdrawProof, WithdrawService};
    use crate::domain::member::AccountError;

    let user_id = require_user(&auth)?;
    let proof = match body.kind.as_str() {
        "password" => WithdrawProof::Password(body.password),
        // 소셜 증빙은 **소유 확인 없이 만들지 않는다** — 만들면 아무 소셜 계정으로 남의 계정을
        // 지울 수 있다(D-177). 확인 경로가 생기기 전까지 여기서 거부하는 것이 정직하다.
        "social" => {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "reauth_required",
                "Social re-authentication is not available on this endpoint yet.",
            ))
        }
        _ => {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "kind must be 'password' or 'social'.",
            ))
        }
    };

    let grace = grace_days(&state).await;
    let service = WithdrawService::new(account_repository(state.db.clone()));
    let outcome = service.withdraw(user_id, proof, grace).await.map_err(db_500)?;
    if let Err(e) = outcome {
        return Err(match e {
            // 비밀번호가 틀린 것과 수단이 없는 것은 사용자가 할 일이 다르다 — 구분해 답한다.
            // (여기서 계정 존재 여부가 새지 않는다: 이미 인증된 본인의 요청이다.)
            AccountError::NoReauthMethod => err_json(
                StatusCode::BAD_REQUEST,
                "no_reauth_method",
                "This account has no re-authentication method available in the app.",
            ),
            _ => err_json(StatusCode::UNAUTHORIZED, "invalid_credentials", "Incorrect password."),
        });
    }

    // **이 계정의 토큰을 전량 폐기한다.** 아니면 다음 요청이 401 로 튕기고 사용자는
    // "지웠는데 아직 로그인돼 있다"를 본다. 유예 삭제(소프트)에서도 폐기한다 — 유예는
    // "되돌릴 수 있다"는 뜻이지 "계속 쓴다"는 뜻이 아니다.
    if let Err(e) = sqlx::query("UPDATE api_tokens SET revoked = TRUE WHERE user_id = $1")
        .bind(user_id)
        .execute(&state.pool)
        .await
    {
        // 삭제 자체는 끝났다 — 폐기 실패로 200 을 뒤집으면 사용자는 지워진 계정을 다시 지우려 한다.
        // 삼키지도 않는다(D-102): 남은 토큰은 보안 사건이므로 반드시 로그에 남는다.
        tracing::error!("[app_auth] 탈퇴 후 토큰 폐기 실패(user {user_id}): {e}");
    }

    // 유예가 있으면 영구 삭제 예정일을, 없으면 null — 앱이 그 값으로 문구를 가른다.
    let purge_at = if grace > 0 { purge_at(&state, user_id).await.map_err(db_500)? } else { None };
    Ok(Json(json!({ "purge_at": purge_at })).into_response())
}

#[derive(Deserialize)]
pub struct RestoreBody {
    pub client_id: String,
    pub login_id: String,
    pub password: String,
    #[serde(default)]
    pub device: Option<super::devices::DeviceInfo>,
    #[serde(default)]
    pub lang: String,
}

/// POST /api/v1/auth/restore — 유예 중인 계정을 되살리고 로그인한다.
///
/// 로그인이 곧 복구 동의는 아니다(D-175) — 그래서 로그인 경로는 `withdrawal_pending` 으로
/// 멈추고, 되돌리는 것은 **사용자가 명시적으로 누른** 이 경로에서만 일어난다.
///
/// 자격을 다시 검증하는 이유: `withdrawal_pending` 응답만으로는 이 요청을 보낸 사람이 본인인지
/// 알 수 없다. 앱에는 세션이 없어 "방금 비밀번호를 맞혔다"를 담아 둘 곳도 없다.
pub async fn app_restore(
    State(state): State<AppState>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(body): Json<RestoreBody>,
) -> ApiResult {
    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let login_id = body.login_id.trim().to_string();
    let (client_db, granted) = first_party_or_reject(&state, &body.client_id).await?;

    let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let verdict = service
        .authenticate(&login_id, &body.password, &ip)
        .await
        .map_err(db_500)?;
    let user_id = match verdict {
        Ok(LoginOutcome::WithdrawalPending { user_id }) => user_id,
        // 유예 중이 아닌 계정에 이 경로를 쓰면 아무것도 되돌릴 것이 없다 — 조용히 로그인시키지
        // 않는다. 앱이 상태를 잘못 알고 있다는 신호이므로 그대로 알려 준다.
        Ok(LoginOutcome::Granted(_)) => {
            return Err(err_json(
                StatusCode::CONFLICT,
                "not_withdrawing",
                "This account is not scheduled for deletion.",
            ))
        }
        Err(_) => {
            state
                .login_throttle
                .note_failure(&format!("{}|{}", ip, login_id.to_lowercase()))
                .await;
            return Err(err_json(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "Incorrect ID or password.",
            ));
        }
    };

    crate::application::manage_member::WithdrawService::new(
        crate::application::manage_member::account_repository(state.db.clone()),
    )
    .restore(user_id)
    .await
    .map_err(db_500)?;
    state.login_throttle.reset(&format!("{}|{}", ip, login_id.to_lowercase())).await;

    let scopes = grant_scopes(&granted, "");
    let session = issue_session(
        &state, client_db, user_id, &scopes, body.device.as_ref(), &ip, &body.lang,
    )
    .await?;
    Ok(Json(session).into_response())
}

/// 사용자 위임 토큰인가 — 앱 토큰(client_credentials)에는 "나"가 없다.
// Err 에 완성된 JSON 응답을 담는 것이 이 계층의 관례다(`require_scope` 와 같은 이유) —
// Box 로 줄이면 모든 호출부가 역참조로 오염돼 실익이 없다.
#[allow(clippy::result_large_err)]
pub(super) fn require_user(auth: &ApiAuth) -> std::result::Result<i64, Response> {
    auth.user_id.ok_or_else(|| {
        err_json(
            StatusCode::FORBIDDEN,
            "user_token_required",
            "This endpoint requires a user-delegated token.",
        )
    })
}

/// 유예 일수 — 웹과 **같은 설정**에서 읽는다(정책을 둘로 나누지 않는다).
async fn grace_days(state: &AppState) -> i64 {
    crate::handlers::setting_value(state, "withdraw_grace_days", "7")
        .await
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7)
}

/// 1st-party 클라이언트 확인 — 로그인과 복구가 공유한다(관문이 갈리면 한쪽만 열린다).
async fn first_party_or_reject(
    state: &AppState,
    client_id: &str,
) -> std::result::Result<(i64, String), Response> {
    let row: Option<ClientRow> = sqlx::query_as(
        "SELECT id, is_active, first_party, scopes FROM api_clients WHERE client_id = $1",
    )
    .bind(client_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let third_party = || {
        err_json(
            StatusCode::FORBIDDEN,
            "client_not_first_party",
            "This client cannot use password login.",
        )
    };
    let Some((client_db, is_active, first_party, granted)) = row else {
        return Err(third_party());
    };
    match verify_client(is_active, first_party) {
        ClientVerdict::Allowed => Ok((client_db, granted)),
        ClientVerdict::Disabled => Err(err_json(
            StatusCode::FORBIDDEN,
            "client_disabled",
            "This app is suspended.",
        )),
        ClientVerdict::NotFirstParty => Err(third_party()),
    }
}

// ─────────────────── Apple 로그인 (§11-1 · App Store 4.8) ───────────────────

#[derive(Deserialize)]
pub struct AppleLoginBody {
    pub client_id: String,
    /// `expo-apple-authentication` 네이티브 시트가 준 `identityToken` (JWT).
    pub identity_token: String,
    /// 앱이 인가 요청에 심은 난스 — 보냈으면 토큰의 값과 일치해야 한다.
    #[serde(default)]
    pub nonce: Option<String>,
    /// Apple 은 **첫 로그인에만** 이름을 준다. 앱이 그때 받아서 함께 보낸다.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub device: Option<super::devices::DeviceInfo>,
    #[serde(default)]
    pub lang: String,
}

/// POST /api/v1/auth/social/apple — 네이티브 시트로 받은 `identityToken` 을 세션으로 바꾼다.
///
/// **App Store 4.8**: 소셜 로그인을 제공하는 앱은 동등한 프라이버시 보호 수단을 함께 제공해야
/// 하고, 실무상 그것을 만족시키는 것이 Sign in with Apple 이다 — 없으면 리젝된다.
///
/// 웹 OIDC 왕복(`/auth/apple`)과 **판정을 공유한다**: 같은 `verify_id_token`, 같은 연결 조회,
/// 같은 계정 생성 함수(`create_social_account`). 경로가 둘이어도 정책은 하나여야 한다.
pub async fn app_login_apple(
    State(state): State<AppState>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(body): Json<AppleLoginBody>,
) -> ApiResult {
    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let (client_db, granted) = first_party_or_reject(&state, &body.client_id).await?;

    // 자격증명이 없으면 **기능 자체가 없다** (D-026) — 켜지지 않은 기능을 500 으로 알리지 않는다.
    if !state.config.apple.enabled() {
        return Err(err_json(
            StatusCode::NOT_IMPLEMENTED,
            "provider_disabled",
            "Apple sign-in is not configured on this site.",
        ));
    }

    let now = Utc::now().timestamp();
    let Some(jwks) = crate::security::apple::fetch_jwks(&state.http, now).await else {
        // 공개키를 못 얻으면 검증할 수 없다 — 통과시키는 쪽이 사고다(fail-closed).
        return Err(err_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "provider_unavailable",
            "Could not reach the identity provider. Try again.",
        ));
    };

    let claims = match crate::security::apple::verify_id_token(
        &body.identity_token,
        &jwks,
        &state.config.apple.audiences(),
        body.nonce.as_deref(),
        now,
    ) {
        Ok(c) => c,
        Err(e) => {
            // 실패 이유는 로그에만 남긴다 — 어디가 틀렸는지 알려 주면 토큰을 다듬는 데 쓰인다.
            tracing::warn!("[apple] id_token 검증 실패: {e}");
            return Err(err_json(
                StatusCode::UNAUTHORIZED,
                "invalid_social_token",
                "The Apple token could not be verified.",
            ));
        }
    };

    // `sub` 가 `user_identities.provider_uid` 다 — Apple 계정의 안정적 식별자.
    let linked: Option<(i64,)> = sqlx::query_as(
        "SELECT user_id FROM user_identities WHERE provider = 'apple' AND provider_uid = $1",
    )
    .bind(&claims.sub)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;

    let user_id = match linked {
        Some((id,)) => id,
        None => signup_with_apple(&state, &claims, &body.name).await?,
    };

    // 차단·휴면·탈퇴 유예는 일반 로그인과 **같은 도메인 규칙**을 지난다 (D-175) —
    // 갈라놓으면 "웹은 묻고 소셜은 안 묻는" 정책 분열이 생긴다.
    let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let verdict = service.authenticate_social(user_id, &ip).await.map_err(db_500)?;
    match verdict {
        Ok(LoginOutcome::Granted(grant)) => {
            let scopes = grant_scopes(&granted, &body.scope);
            let session = issue_session(
                &state, client_db, grant.user_id, &scopes, body.device.as_ref(), &ip, &body.lang,
            )
            .await?;
            Ok(Json(session).into_response())
        }
        Ok(LoginOutcome::WithdrawalPending { user_id }) => {
            let purge_at = purge_at(&state, user_id).await.map_err(db_500)?;
            Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": { "code": "withdrawal_pending", "message": "This account is scheduled for deletion." },
                    "pending": { "purge_at": purge_at },
                })),
            )
                .into_response())
        }
        // 차단된 계정 — 이유는 구분해 알려주지 않는다.
        Err(_) => Err(err_json(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "This account cannot sign in.",
        )),
    }
}

/// 연결이 없는 Apple 계정 → 새 회원. **이메일이 겹치면 만들지 않는다.**
///
/// 자동 병합을 금지하는 것이 D-088 의 결정이다: 이메일이 같다는 것만으로 계정을 잇게 두면,
/// 남의 이메일을 쓰는 소셜 계정을 만들어 그 계정을 가져갈 수 있다. 그렇다고 두 번째 계정을
/// 조용히 만들면 사용자는 자기 글이 사라진 것처럼 느낀다 — 그래서 **알려 주고 멈춘다.**
async fn signup_with_apple(
    state: &AppState,
    claims: &crate::domain::apple_auth::AppleClaims,
    name: &str,
) -> std::result::Result<i64, Response> {
    // 확인되지 않은 이메일은 쓰지 않는다 — 그 주소로 보내는 메일이 남에게 갈 수 있다.
    let email = crate::domain::apple_auth::usable_email(claims).unwrap_or_default();

    if !email.is_empty() {
        let existing: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM users WHERE lower(email) = lower($1) AND deleted_at IS NULL")
                .bind(&email)
                .fetch_optional(&state.pool)
                .await
                .map_err(db_500)?;
        if existing.is_some() {
            return Err(err_json(
                StatusCode::CONFLICT,
                "social_email_taken",
                "An account with this email already exists. Sign in on the web and link Apple there.",
            ));
        }
    }

    // 웹 확인 화면과 **같은 함수**를 쓴다 — `password_set_at = NULL`·`signup_provider`·
    // `link_identity` 세 가지 중 하나라도 빠지면 그 계정은 탈퇴조차 못 하게 된다 (D-175).
    let created = crate::handlers::social::create_social_account(
        state,
        "apple",
        &claims.sub,
        name,
        &email,
        "Apple", // i18n-ok: 브랜드 고유명사
    )
    .await
    .map_err(|e| db_500(e.message))?;

    created.ok_or_else(|| {
        err_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "Could not create the account.",
        )
    })
}
