//! 관리 권한 가드 추출기 (D-080) — 인증/인가를 핸들러 **시그니처**로 끌어올린다.
//!
//! 기존엔 핸들러 본문마다 `require_cap(&state,&session,Capability::X).await?`로 검사·리다이렉트를
//! 반복했다. 대신 `RequireCap<caps::X>`(또는 `Staff`)를 인자로 받으면, 추출 단계에서 세션→회원→권한을
//! 확인해 통과 시 `CurrentUser`를 주입하고, 부족하면 **홈으로 리다이렉트**하며 본문을 아예 실행하지 않는다.
//! (Spring 시큐리티의 메서드 권한 애노테이션에 해당 — AOP, D-034.)

use std::marker::PhantomData;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Redirect, Response};
use tower_sessions::Session;

use crate::auth::{current_user, CurrentUser};
use crate::domain::access::Capability;
use crate::AppState;

/// 타입으로 요구 권한을 표현하는 마커. `RequireCap<C>`가 `C::CAP`을 검사한다.
pub trait CapMarker {
    const CAP: Capability;
}

/// 권한별 제로사이즈 마커 타입들. `RequireCap<caps::Boards>`처럼 쓴다.
pub mod caps {
    use super::CapMarker;
    use crate::domain::access::Capability;
    macro_rules! marker {
        ($t:ident) => {
            pub struct $t;
            impl CapMarker for $t {
                const CAP: Capability = Capability::$t;
            }
        };
    }
    marker!(SuperAdmin);
    marker!(Members);
    marker!(Boards);
    marker!(Shop);
    marker!(Wiki);
    marker!(Pages);
    marker!(Promo);
    marker!(Polls);
    marker!(Faqs);
    marker!(Inquiries);
    marker!(Reports);
    marker!(Mail);
    marker!(Stats);
    marker!(Waf);
    marker!(Settings);
    marker!(Roles);
    marker!(Api);
    marker!(Studio);
    marker!(Reservations);
}

/// 세션에서 로그인 회원을 복원한다(없으면 None). 가드 추출기 공용.
/// 인프라 오류(DB 장애 등)는 "비로그인"으로 위장하지 않고 500 응답으로 구분한다 (D-101) —
/// 뭉개면 장애가 홈/로그인 리다이렉트로 보여 진단이 어렵고, 권한 판정도 오염된다.
async fn load_user(parts: &mut Parts, state: &AppState) -> Result<Option<CurrentUser>, Response> {
    let session = Session::from_request_parts(parts, state)
        .await
        .map_err(|e| e.into_response())?;
    current_user(&state.db, &session).await.map_err(|e| e.into_response())
}

/// 특정 관리 권한(`C::CAP`) 보유자만 통과. 부족하면 홈으로 리다이렉트(본문 미실행).
/// 통과 시 `user`에 `CurrentUser`를 담는다 — `RequireCap { user, .. }`로 구조분해.
pub struct RequireCap<C: CapMarker> {
    pub user: CurrentUser,
    _cap: PhantomData<C>,
}

impl<C: CapMarker> FromRequestParts<AppState> for RequireCap<C> {
    type Rejection = Response;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match load_user(parts, state).await? {
            Some(u) if u.has(C::CAP) => Ok(RequireCap {
                user: u,
                _cap: PhantomData,
            }),
            _ => Err(Redirect::to("/").into_response()),
        }
    }
}

/// 로그인 회원만 통과(회원 전용 화면·행동 — 쪽지/알림/프로필/스크랩 등).
/// 비로그인은 **로그인 페이지로 리다이렉트**(본문 미실행). `Member(user)`로 구조분해.
pub struct Member(pub CurrentUser);

impl FromRequestParts<AppState> for Member {
    type Rejection = Response;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match load_user(parts, state).await? {
            Some(u) => Ok(Member(u)),
            None => Err(Redirect::to("/login").into_response()),
        }
    }
}

/// 관리 권한을 하나라도 가진 스태프만 통과(대시보드 등 공통 진입). 부족하면 홈으로.
pub struct Staff(pub CurrentUser);

impl FromRequestParts<AppState> for Staff {
    type Rejection = Response;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match load_user(parts, state).await? {
            Some(u) if u.access().is_staff() => Ok(Staff(u)),
            _ => Err(Redirect::to("/").into_response()),
        }
    }
}
