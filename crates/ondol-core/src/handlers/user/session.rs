//! 로그인 세션 (D-162 분해) — 로그인·로그아웃·표시 언어 전환.
//!
//! 로그인만의 규칙: 무차별 대입 스로틀(`LoginThrottle`, D-059/D-152)이 비밀번호 검증보다
//! **앞선다**. `complete_login` 은 세션 고정 방지(cycle_id)·자동 로그인·장바구니 병합을
//! 한 곳에 모은 단일 경로라 소셜 로그인(D-087)과 설치 마법사(D-124)도 이걸 지난다.
//! 언어 전환이 여기 있는 이유는 세션에 쓰는 일이라서다 (D-093).

use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::handlers::{page_context, render, ui_lang};
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::AppState;

use super::{safe_back_path, LoginForm};
use crate::application::login_member::LoginService;
use crate::domain::member::LoginOutcome;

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

pub async fn login_form(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(q): axum::extract::Query<super::LoginQuery>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    // 이미 로그인했으면 폼 대신 목적지로 (D-295) — 다른 탭에서 로그인한 뒤 이 탭을 새로고침한 경우다.
    if user.is_some() {
        let dest = crate::handlers::middleware::login_destination(None, Some(q.next.as_str()));
        return Ok(Redirect::to(&dest).into_response());
    }
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("next", &safe_next(&q.next));
    // 소셜 로그인 버튼 (D-087) — 설정된 제공자만 노출
    ctx.insert("social_providers", &crate::handlers::social::enabled_providers(&state));
    Ok(render(&state, "login.html", &ctx)?.into_response())
}

/// 폼에 다시 실을 `next` — 사이트 밖 주소는 버린다(빈 값이면 로그인 뒤 홈).
fn safe_next(next: &str) -> String {
    match crate::handlers::middleware::login_destination(None, Some(next)).as_str() {
        "/" => String::new(),
        d => d.to_string(),
    }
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
    if state.login_throttle.is_locked(&throttle_key).await {
        let user = current_user(&state.db, &session).await?;
        let mut ctx = page_context(&state, &session, &user).await?;
        ctx.insert("next", &safe_next(&form.next));
        ctx.insert(
            "error",
            &crate::i18n::translate(&ui_lang(&state, &session).await, "auth.err.throttled"),
        );
        return Ok(render(&state, "login.html", &ctx)?.into_response());
    }

    // 인증 판정/로그인 기록은 유스케이스에 위임 (DDD, D-036)
    let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
    match service.authenticate(form.username.trim(), &form.password, &ip).await? {
        // 탈퇴 유예 중인 계정은 **로그인시키지 않고 복구 의사를 묻는다** (D-175).
        // 자격은 맞았으므로 스로틀은 풀어 주되, 세션은 만들지 않고 확인 화면으로 보낸다 —
        // 예전에는 여기서 조용히 되살아났고, 그러면 사용자가 누른 "삭제"가 삭제가 아니게 된다.
        Ok(LoginOutcome::WithdrawalPending { user_id }) => {
            state.login_throttle.reset(&throttle_key).await;
            session.insert(RESTORE_PENDING_KEY, user_id).await?;
            Ok(Redirect::to("/account/restore").into_response())
        }
        Ok(LoginOutcome::Granted(grant)) => {
            state.login_throttle.reset(&throttle_key).await;
            complete_login(&state, &session, grant.user_id).await?;
            // 자동 로그인 (D-017): 체크 시 30일, 아니면 브라우저 종료 시 만료
            if form.remember.is_some() {
                session.set_expiry(Some(tower_sessions::Expiry::OnInactivity(
                    tower_sessions::cookie::time::Duration::days(30),
                )));
            }
            // OAuth 동의 화면(D-057) → 로그인 전에 열려던 관리자 화면(D-289) → 홈 순서로 복귀.
            // 로그인 뒤 세션은 cycle_id 로 새 ID 가 되지만 값은 그대로 옮겨 온다.
            let oauth = session.remove::<String>("oauth_return").await.ok().flatten();
            let dest = crate::handlers::middleware::login_destination(oauth.as_deref(), Some(form.next.as_str()));
            Ok(Redirect::to(&dest).into_response())
        }
        Err(e) => {
            state.login_throttle.note_failure(&throttle_key).await;
            let user = current_user(&state.db, &session).await?;
            let mut ctx = page_context(&state, &session, &user).await?;
            ctx.insert("next", &safe_next(&form.next));
            ctx.insert(
                "error",
                &crate::i18n::translate(&ui_lang(&state, &session).await, login_error_key(&e)),
            );
            Ok(render(&state, "login.html", &ctx)?.into_response())
        }
    }
}

/// 인증 통과 후 공통 세션 확립 — 일반 로그인과 소셜 로그인(D-087)이 공유한다.
/// 비회원 장바구니 병합(D-033) → 세션 고정 방지 cycle → user_id 기록 → 자동 등업 평가(D-058).
pub(crate) async fn complete_login(state: &AppState, session: &Session, user_id: i64) -> Result<()> {
    // 장바구니 병합은 cycle_id 전에 세션의 visitor_id를 읽어야 한다
    // 로그인 → 게스트 장바구니 병합 (D-033). 상점을 끄면 이 연결도 사라진다 (D-163).
    // 코어의 로그인 경로가 상점을 아는 유일한 지점이라, 여기만 `#[cfg]` 로 끊으면 된다.
    #[cfg(feature = "shop")]
    crate::handlers::shop::merge_guest_cart(state, session, user_id).await?;
    session.cycle_id().await?;
    session.insert("user_id", user_id).await?;
    // 자동 등업 평가 — 가입 경과일 같은 시간 조건을 로그인 시 따라잡는다. best-effort.
    if let Err(e) = state.promotions().evaluate(user_id).await {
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

// ──────────────── 탈퇴 철회는 명시적으로 (D-175) ────────────────

/// 자격은 통과했지만 탈퇴 유예 중이라 **로그인시키지 않은** 회원의 id.
///
/// 세션에만 있고 만료와 함께 사라진다 — 자격 검증을 통과해야 심기므로, 이 값이 있다는 것 자체가
/// "방금 비밀번호(또는 소셜)로 본인임을 보였다"는 뜻이다.
pub(crate) const RESTORE_PENDING_KEY: &str = "restore_pending_user";

/// GET /account/restore — "삭제 예정입니다. 복구할까요?"
///
/// 예전에는 이 화면 없이 로그인 한 번으로 조용히 복원됐다. 사용자가 누른 "삭제"가 삭제로
/// 남으려면, 되돌리는 것도 **누군가 명시적으로 눌러야** 한다.
pub async fn restore_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user_id) = session.get::<i64>(RESTORE_PENDING_KEY).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
    let mut ctx = page_context(&state, &session, &None).await?;
    // 영구 삭제 예정일을 반드시 보여준다 — 언제까지 되돌릴 수 있는지 모르면 결정할 수 없다.
    if let Some(deletes_at) = purge_date(&state, user_id).await? {
        ctx.insert("deletes_at", &deletes_at);
    }
    Ok(render(&state, "account_restore.html", &ctx)?.into_response())
}

/// POST /account/restore — 복구하고 로그인한다.
pub async fn restore(State(state): State<AppState>, session: Session) -> Result<Redirect> {
    let Some(user_id) = session.remove::<i64>(RESTORE_PENDING_KEY).await? else {
        return Ok(Redirect::to("/login"));
    };
    let service = crate::application::manage_member::WithdrawService::new(
        SeaOrmMemberRepository::new(state.db.clone()),
    );
    service.restore(user_id).await?;
    complete_login(&state, &session, user_id).await?;
    Ok(Redirect::to("/?msg=restored"))
}

/// POST /account/restore/cancel — 복구하지 않는다. 세션 표식만 지우고 로그아웃 상태로 돌아간다.
/// 계정은 예정대로 삭제된다.
pub async fn restore_decline(session: Session) -> Result<Redirect> {
    session.flush().await?;
    Ok(Redirect::to("/"))
}

/// 영구 삭제 예정일 = `deleted_at` + 유예일수. 유예가 0이면(즉시 하드 삭제 정책) 해당 없음.
async fn purge_date(state: &AppState, user_id: i64) -> Result<Option<String>> {
    let grace: i64 = crate::handlers::setting_value(state, "withdraw_grace_days", "7")
        .await?
        .parse()
        .unwrap_or(7);
    if grace <= 0 {
        return Ok(None);
    }
    let deleted_at: Option<chrono::DateTime<chrono::FixedOffset>> =
        sqlx::query_scalar("SELECT deleted_at FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&state.pool)
            .await?
            .flatten();
    Ok(deleted_at.map(|d| (d + chrono::Duration::days(grace)).to_rfc3339()))
}
