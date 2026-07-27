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

pub mod admin;
pub mod ai;
pub mod api;
pub mod appearance;
pub mod books;
pub mod comment;
pub mod faq;
pub mod feed;
pub mod files;
pub mod guard;
pub mod home;
pub mod inquiry;
pub mod message;
pub mod notification;
pub mod page;
pub mod pay;
pub mod poll;
pub mod reserve;
pub mod post;
pub mod search;
pub mod setup;
pub mod shop;
pub mod social;
pub mod studio;
pub mod upload;
pub mod user;
pub mod wiki;

// ── 공통 표현 설비 (D-159 분해) ──────────────────────────
pub mod context;
pub mod errors;
pub mod middleware;
pub mod ops;
pub mod pager;
pub mod render;

// 기존 경로 호환 재수출 — 파생 사이트와 코어 110여 곳의 호출부가 이걸 쓴다.
pub use context::{
    asset_version, build_menu_tree, check_write_interval, find_banned_word, mark_write,
    page_context, setting_value, ui_lang, MenuNode, SiteInfo, UI_LANG_KEY,
};
pub use errors::{error_page, not_found};
pub use middleware::{detect_lang, pick_accept_language, upload_limit_guard, visitor_track};
pub use ops::{health, metrics};
pub use pager::{paginate, ListQuery, Pager, ADMIN_PER_PAGE};
pub use render::{invalidate_skin_features, render, skin_features, skin_has, skin_template};
