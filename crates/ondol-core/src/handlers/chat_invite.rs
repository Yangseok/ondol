//! 채팅 초대 링크 웹 랜딩 (§11-5, D-171/D-215) — feature `chat` 전용.
//!
//! `handlers/api/public/invites.rs::invite_url`이 만드는 **사람이 읽는 주소**가 가리키는
//! 곳이 여기다: `POST /chat/conversations/{id}/invites`로 링크를 만들면 그 URL은
//! `{SITE_URL}/chat/invite/{code}`인데, 그 경로에 대응하는 화면이 지금까지 없어서
//! 브라우저로 열면 그냥 404였다(D-215). API 미리보기(`GET /api/v1/chat/invites/{code}`)는
//! 앱 전용 API 클라이언트 토큰이 있어야 부를 수 있어, 문자·메신저로 링크만 받은 사람은
//! 그 API 를 부를 방법이 없다 — 그래서 같은 `InviteService`를 세션 인증 없이 직접 부르는
//! 별도의 웹 페이지가 필요하다.
//!
//! 미리보기 규칙(§11-5)은 그대로 따른다: 로그인 없이도 보여주지만, 대화명·인원수·만료·
//! 사용 가능 여부까지만 — 참여자 명단도 메시지도 담지 않는다.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tower_sessions::Session;

use crate::application::chat_invites::{InviteRepository, InviteService, RandomCode};
use crate::auth::current_user;
use crate::error::Result;
use crate::handlers::{page_context, render};
use crate::infrastructure::chat_invite_repository::invite_repository;
use crate::AppState;

fn service(state: &AppState) -> InviteService<impl InviteRepository, RandomCode> {
    InviteService::new(invite_repository(state.pool.clone()), RandomCode)
}

/// GET /chat/invite/{code} — 사람이 읽는 초대 미리보기.
///
/// 코드가 없거나(폐기·오타) 이미 못 쓰게 됐어도 에러를 던지지 않는다 — 링크를 받은
/// 사람에게는 "찾을 수 없음/만료됨"을 안내하는 것 자체가 정상 응답이다.
pub async fn invite_landing(
    State(state): State<AppState>,
    session: Session,
    Path(code): Path<String>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let viewer = user.as_ref().map(|u| u.id);
    let preview = service(&state).preview(&code, viewer).await?;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("app_scheme", &state.config.chat_app_scheme);
    let status = match preview {
        Ok(p) => {
            ctx.insert("found", &true);
            ctx.insert("invite", &p);
            StatusCode::OK
        }
        Err(_) => {
            // `preview()`가 돌려주는 유일한 오류가 `NotFound`다 — 다른 사유(만료·폐기·상한·
            // 차단)는 전부 `usable: false`로 표현되지, 오류가 되지 않는다.
            ctx.insert("found", &false);
            StatusCode::NOT_FOUND
        }
    };
    Ok((status, render(&state, "chat_invite.html", &ctx)?).into_response())
}

pub fn routes() -> axum::Router<AppState> {
    use axum::routing::get;
    axum::Router::new().route("/chat/invite/{code}", get(invite_landing))
}
