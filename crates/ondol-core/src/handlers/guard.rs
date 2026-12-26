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

use sea_orm::{EntityTrait, QueryOrder};

use crate::auth::{can_manage_board, can_open_board_desk, current_user, CurrentUser};
use crate::domain::access::Capability;
use crate::entities::boards;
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
    marker!(SocialApprove);
}

/// 세션에서 로그인 회원을 복원한다(없으면 None). 가드 추출기 공용.
/// 인프라 오류(DB 장애 등)는 "비로그인"으로 위장하지 않고 500 응답으로 구분한다 (D-101) —
/// 뭉개면 장애가 홈/로그인 리다이렉트로 보여 진단이 어렵고, 권한 판정도 오염된다.
// Err 는 추출기가 그대로 돌려줄 완성된 응답이다(`handlers/api` 와 같은 관례).
#[allow(clippy::result_large_err)]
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

/// 관리자 첫 화면(`/admin`) 진입 (D-287) — 스태프이거나 운영할 게시판이 있는 담당자(D-049).
///
/// `Staff` 를 넓히지 않고 따로 두는 이유: `Staff` 는 "관리 권한 보유자"라는 뜻이고, 담당자는 관리
/// 권한이 없다. `Staff` 에 담당자를 넣으면 그 가드를 쓰는 다른 핸들러가 조용히 함께 열린다.
pub struct AdminEntry(pub CurrentUser);

impl FromRequestParts<AppState> for AdminEntry {
    type Rejection = Response;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match load_user(parts, state).await? {
            Some(u) => {
                let open = u.access().is_staff()
                    || can_open_board_desk(&state.pool, &u).await.map_err(|e| e.into_response())?;
                if open {
                    Ok(AdminEntry(u))
                } else {
                    Err(Redirect::to("/").into_response())
                }
            }
            None => Err(Redirect::to("/").into_response()),
        }
    }
}

/// 글 운영 화면 (`/admin/posts`, D-287) — `boards` 권한자와 게시판 담당자가 통과한다.
///
/// `boards` 에 **이 회원이 운영할 수 있는 게시판**을 담아 준다. 핸들러가 게시판을 따로 조회하면
/// 판정이 둘이 되므로, 목록·일괄 처리·대상 후보 모두 이 값만 쓰게 시그니처로 강제한다.
pub struct BoardDesk {
    pub user: CurrentUser,
    pub boards: Vec<boards::Model>,
}

impl FromRequestParts<AppState> for BoardDesk {
    type Rejection = Response;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let refused = || Redirect::to("/").into_response();
        let Some(user) = load_user(parts, state).await? else {
            return Err(refused());
        };
        if !can_open_board_desk(&state.pool, &user).await.map_err(|e| e.into_response())? {
            return Err(refused());
        }
        let all = boards::Entity::find()
            .order_by_asc(boards::Column::Id)
            .all(&state.db)
            .await
            .map_err(|e| crate::error::AppError::from(e).into_response())?;
        let boards = all.into_iter().filter(|b| can_manage_board(&user, b)).collect();
        Ok(BoardDesk { user, boards })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    /// 함수 이름 뒤 `(` 부터 **괄호 균형**을 맞춰 파라미터 전체를 잘라 온다.
    /// `Path(id): Path<i64>` 처럼 파라미터 안에 괄호가 있어 첫 `)` 로 자르면 뒤쪽 가드를 놓친다.
    fn param_list(src: &str, open_paren: usize) -> &str {
        let mut depth = 0usize;
        for (i, c) in src[open_paren..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return &src[open_paren + 1..open_paren + i];
                    }
                }
                _ => {}
            }
        }
        ""
    }

    fn rust_files(dir: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                rust_files(&p.to_string_lossy(), out);
            } else if p.extension().and_then(|x| x.to_str()) == Some("rs") {
                out.push(p.to_string_lossy().to_string());
            }
        }
    }

    /// `/admin/**` 라우트는 **핸들러 시그니처의 가드 추출기**로 인가를 건다 (D-080).
    ///
    /// 본문 안의 `if !has_cap(..) { redirect }` 는 새 핸들러에서 빠뜨려도 컴파일이 통과해
    /// 조용히 열린다. 시그니처에 있으면 타입이 강제한다 — 그 규약이 유지되는지 소스로 검사한다.
    /// (i18n 한글 게이트와 같은 방식의 정적 게이트다.)
    #[test]
    fn every_admin_route_is_guarded_in_its_signature() {
        // 예외는 **이유가 있는 것만** 등록한다. 이유를 적을 수 없으면 예외가 아니라 결함이다.
        let allowed: HashMap<&str, &str> = [
            // bulk_delete_handler! 매크로가 본문 첫 줄에서 require_cap 을 수행한다.
            // 매크로가 만든 함수라 시그니처가 소스에 문자로 존재하지 않는다.
            ("groups_bulk_delete", "매크로(require_cap)"),
            ("menus_bulk_delete", "매크로(require_cap)"),
            ("pages_bulk_delete", "매크로(require_cap)"),
            ("faqs_bulk_delete", "매크로(require_cap)"),
            ("polls_bulk_delete", "매크로(require_cap)"),
            ("popups_bulk_delete", "매크로(require_cap)"),
            ("banners_bulk_delete", "매크로(require_cap)"),
            ("inquiries_bulk_delete", "매크로(require_cap)"),
            ("reports_bulk_delete", "매크로(require_cap)"),
            // 리다이렉트가 아니라 401/403 조각을 돌려줘야 하는 XHR 엔드포인트 (D-231 동형).
            // 가드로 바꾸면 화면 조각 자리에 로그인 페이지가 통째로 그려진다.
            ("compose_search", "조각 응답(401/403)"),
            ("compose_source", "조각 응답(401/403)"),
        ]
        .into_iter()
        .collect();

        let root = format!("{}/src", env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        rust_files(&root, &mut files);

        // 1) 핸들러 이름 → 파라미터 목록
        let mut sigs: HashMap<String, Vec<String>> = HashMap::new();
        // 2) /admin 라우트가 가리키는 핸들러 이름
        let mut admin_handlers: Vec<(String, String)> = Vec::new();
        for f in &files {
            let Ok(src) = std::fs::read_to_string(f) else { continue };
            let bytes = src.as_bytes();
            let mut i = 0;
            while let Some(pos) = src[i..].find("fn ") {
                let at = i + pos;
                let rest = &src[at + 3..];
                let name: String =
                    rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                i = at + 3 + name.len().max(1);
                if name.is_empty() {
                    continue;
                }
                let Some(rel) = src[at..].find('(') else { continue };
                // 이름과 `(` 사이에 다른 토큰이 끼면 함수 정의가 아니다
                if src[at + 3 + name.len()..at + rel].trim() != "" {
                    continue;
                }
                sigs.entry(name).or_default().push(param_list(&src, at + rel).to_string());
                let _ = bytes;
            }
            for line in src.lines() {
                let Some(q1) = line.find(".route(\"") else { continue };
                let after = &line[q1 + 8..];
                let Some(q2) = after.find('"') else { continue };
                let path = &after[..q2];
                if !path.starts_with("/admin") {
                    continue;
                }
                for verb in ["get(", "post(", "put(", "patch(", "delete("] {
                    let mut from = 0;
                    while let Some(k) = after[from..].find(verb) {
                        let s = from + k + verb.len();
                        let h: String = after[s..]
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                            .collect();
                        let h = h.rsplit("::").next().unwrap_or("").to_string();
                        if !h.is_empty() {
                            admin_handlers.push((path.to_string(), h));
                        }
                        from = s;
                    }
                }
            }
        }

        assert!(
            admin_handlers.len() > 100,
            "라우트 스캔이 깨졌다 — /admin 핸들러를 {}개만 찾았다",
            admin_handlers.len()
        );

        const GUARDS: [&str; 8] = [
            "RequireCap",
            "guard::Member",
            "Member(",
            "Staff(",
            "StudioProject",
            "DeveloperUser",
            "AdminEntry(",
            "BoardDesk",
        ];
        let mut unguarded: Vec<String> = Vec::new();
        for (path, h) in &admin_handlers {
            if allowed.contains_key(h.as_str()) {
                continue;
            }
            let guarded = sigs
                .get(h)
                .map(|ps| ps.iter().any(|p| GUARDS.iter().any(|g| p.contains(g))))
                .unwrap_or(false);
            if !guarded {
                unguarded.push(format!("  {path} → {h}()"));
            }
        }
        unguarded.sort();
        unguarded.dedup();
        assert!(
            unguarded.is_empty(),
            "/admin 라우트 {}개가 시그니처에 가드가 없다 — `RequireCap<caps::X>`/`Staff` 를 인자로 받으세요 (D-080):\n{}",
            unguarded.len(),
            unguarded.join("\n")
        );
    }
}
