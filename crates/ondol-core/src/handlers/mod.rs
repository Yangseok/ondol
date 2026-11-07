//! 표현 층 루트 — 기능별 핸들러 모듈 + **공통 표현 설비**.
//!
//! 공통 설비는 예전에 이 파일 하나에 723줄로 뭉쳐 있었다(미들웨어·렌더·페이저·메뉴·i18n·
//! 설정·헬스까지 6개 책임). 파생 사이트가 실제로 임포트하는 지점이라 더 그랬다 —
//! 여기가 뚱뚱하면 "코어가 무엇을 제공하는가"가 안 읽힌다. 책임별로 갈랐다 (D-159):
//!
//! | 모듈 | 책임 |
//! |---|---|
//! | [`middleware`] | 방문 기록 · 언어 감지 · 업로드 총량 가드 |
//! | [`context`] | `page_context`(모든 렌더의 공통 입력) · 메뉴 트리 · UI 언어 · 설정 조회 |
//! | [`render`] | Tera 렌더 · 스킨 템플릿 해석 · 스킨 feature |
//! | [`errors`] | 자기완결 에러 페이지 · 404 · 에러 변환 미들웨어 |
//! | [`pager`] | 관리자 목록 페이지네이션 |
//! | [`ops`] | 헬스체크 · Prometheus 지표 |
//!
//! **아래 재수출이 공개 계약이다** — `handlers::{page_context, render, guard}` 같은 기존
//! 임포트 경로는 그대로 동작한다(D-081 유예 정책상 파괴적 변경 금지). 새 코드는 어느 쪽을
//! 써도 되지만, 하위 모듈 경로가 어디에 무엇이 있는지 더 잘 드러낸다.

pub(crate) mod admin;
pub mod ai;
pub mod api;
pub(crate) mod appearance;
#[cfg(feature = "studio")]
pub(crate) mod books;
#[cfg(feature = "chat")]
pub(crate) mod chat_invite;
pub(crate) mod comment;
pub(crate) mod faq;
pub(crate) mod feed;
pub(crate) mod files;
pub mod guard;
pub mod localize;
pub(crate) mod home;
pub(crate) mod inquiry;
pub(crate) mod message;
pub(crate) mod notification;
pub(crate) mod page;
#[cfg(feature = "shop")]
pub(crate) mod pay;
pub(crate) mod poll;
#[cfg(feature = "reserve")]
pub(crate) mod reserve;
pub(crate) mod post;
pub(crate) mod search;
pub(crate) mod setup;
#[cfg(feature = "shop")]
pub(crate) mod shop;
/// 소셜 로그인 (D-087). **공개 확장점** — `SiteHooks::oauth_providers()` 가 여기
/// `OauthProvider` 트레이트를 돌려준다 (D-164).
pub mod social;
#[cfg(feature = "studio")]
pub(crate) mod studio;
pub(crate) mod upload;
pub(crate) mod user;
#[cfg(feature = "wiki")]
pub(crate) mod wiki;

// ── 공통 표현 설비 (D-160 분해) ──────────────────────────
// 모듈 자체는 크레이트 내부용이다 (D-161). 파생 사이트가 쓰는 것은 **아래 재수출**뿐이며,
// 그 목록이 곧 계약이다(`tests/public_contract.rs` 가 강제). 라우터가 부르는 핸들러 함수를
// 일일이 공개하지 않아도 되게, 기능별 모듈도 같은 이유로 `pub(crate)` 로 내렸다.
pub(crate) mod context;
pub(crate) mod errors;
pub(crate) mod middleware;
pub(crate) mod ops;
pub(crate) mod pager;
pub(crate) mod render;

// 기존 경로 호환 재수출 — 파생 사이트와 코어 110여 곳의 호출부가 이걸 쓴다.
pub use context::{
    asset_version, build_menu_tree, check_write_interval, find_banned_word, localize_menu_tree,
    mark_active_menu,
    mark_write, menu_matches, page_context, setting_value, ui_lang, MenuNode, SiteInfo, UI_LANG_KEY,
};
pub use errors::{error_page, not_found};
pub use middleware::{
    admin_login_gate, current_request_path, detect_lang, pick_accept_language, track_request_path,
    upload_limit_guard, visitor_track,
};
pub use ops::{health, metrics};
pub use pager::{paginate, search_page, ListQuery, Pager, ADMIN_PER_PAGE};
// 파생 사이트가 자기 글쓰기 화면에서도 코어와 같은 정화 정책을 쓰도록 공개한다 (D-288).
pub use post::sanitize_html;
pub use render::{invalidate_package_caches, render, skin_features, skin_has, skin_template};
