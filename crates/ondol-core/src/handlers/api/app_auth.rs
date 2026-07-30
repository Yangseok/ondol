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
    let row: Option<ClientRow> = sqlx::query_as(
        "SELECT id, is_active, first_party, scopes FROM api_clients WHERE client_id = $1",
    )
    .bind(&body.client_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some((client_db, is_active, first_party, granted)) = row else {
        // 없는 클라이언트와 서드파티를 **같은 코드로** 답한다 — client_id 의 존재 여부도 정보다.
        return Err(err_json(
            StatusCode::FORBIDDEN,
            "client_not_first_party",
            "This client cannot use password login.",
        ));
    };
    match verify_client(is_active, first_party) {
        ClientVerdict::Allowed => {}
        ClientVerdict::Disabled => {
            return Err(err_json(StatusCode::FORBIDDEN, "client_disabled", "This app is suspended."))
        }
        ClientVerdict::NotFirstParty => {
            return Err(err_json(
                StatusCode::FORBIDDEN,
                "client_not_first_party",
                "This client cannot use password login.",
            ))
        }
    }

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
            let session = issue_session(&state, client_db, grant.user_id, &scopes).await?;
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
async fn issue_session(
    state: &AppState,
    client_db: i64,
    user_id: i64,
    scopes: &str,
) -> std::result::Result<serde_json::Value, Response> {
    let access = rand_token("rbt");
    let refresh = rand_token("rbr");
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO api_tokens(token_hash, refresh_hash, client_id, user_id, scopes, expires_at, refresh_expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(sha256_hex(&access))
    .bind(sha256_hex(&refresh))
    .bind(client_db)
    .bind(user_id)
    .bind(scopes)
    .bind(now + chrono::Duration::hours(1))
    .bind(now + chrono::Duration::days(30))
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
