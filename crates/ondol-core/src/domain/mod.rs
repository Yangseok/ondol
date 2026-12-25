//! 도메인 층 (D-035, DDD-lite) — 프레임워크/DB에 의존하지 않는 순수 도메인 모델.
//!
//! 규칙과 불변식을 핸들러에서 이리로 끌어모은다. 여기 있는 타입은 Axum/SeaORM/sqlx를
//! 전혀 모르며, 따라서 DB·서버 없이 단위 테스트로 빠르게 검증된다(TDD).
//! 첫 적용 대상은 상점(주문) 컨텍스트 — 나머지 컨텍스트로 점진 확대한다.

pub mod access;
pub mod ai_cost;
/// 앱 로그인 (§11-1) — 세션 없는 클라이언트의 캡차 챌린지·1st-party 판정
pub mod app_auth;
/// Apple 로그인 (§11-1) — id_token 클레임 판정·JWKS 키 선택·client_secret 클레임
pub mod apple_auth;
pub mod blog;
/// 게시판 운영 판정 (D-287) — 운영 가능 게시판과 일괄 처리 대상 선별
pub mod board_admin;
/// 게시판 공개 대상 (D-246) — 사이트 공개 / 관리자 전용(내부) 판정
pub mod board_audience;
#[cfg(feature = "chat")]
pub mod chat;
pub mod classify;
pub mod comment;
/// 회원 디바이스 (D-172) — 기기 등록 검증·상한·last_seen 스로틀
pub mod device;
pub mod geo;
/// 가져온 원고를 회차로 나누는 규칙 (D-328).
#[cfg(feature = "studio")]
pub mod manuscript;
pub mod member;
/// OAuth2 사용자 위임·OIDC 로그인 (D-304) — 신원 스코프·앱별 로그인 허용 그룹·userinfo 클레임
pub mod oauth;
#[cfg(feature = "shop")]
pub mod order;
#[cfg(feature = "shop")]
pub mod payment;
pub mod point;
pub mod post;
/// 로그인 무차별 대입 완화의 판정 규칙 (D-179) — 저장소가 바뀌어도 판정은 하나
pub mod throttle;
pub mod profile;
pub mod promotion;
/// 설정 제안의 근거 구절 대조와 "같은 내용" 판정 (D-325)
#[cfg(feature = "studio")]
pub mod quote;
#[cfg(feature = "reserve")]
pub mod localize;
pub mod reservation;
pub mod setup;
#[cfg(feature = "shop")]
pub mod shop;
/// SNS 마케팅 발행 (D-253) — 채널별 렌더·실패 분류·백오프·발행 전 점검
pub mod social;
pub mod social_rule;
pub mod social_timing;
/// 회차에 따라 달라지는 설정 — 관계·사건·거둘 회차 (D-326).
pub mod storyline;
pub mod text;
#[cfg(feature = "studio")]
pub mod text_diff;
pub mod waf;
#[cfg(feature = "wiki")]
pub mod wiki;
#[cfg(feature = "studio")]
pub mod writing;
