//! 응용 층 (D-035, DDD-lite) — 유스케이스 오케스트레이션.
//!
//! 도메인 포트(리포지토리 트레이트)에만 의존하고 구체 DB는 모른다. 따라서 가짜
//! 리포지토리로 DB 없이 유스케이스를 단위 테스트할 수 있다. 핸들러(표현 층)는 여기를
//! 호출만 하고, 구체 리포지토리(인프라 층)는 합성 시점에 주입된다.

#[cfg(feature = "chat")]
pub mod chat;
/// 초대 링크·공개 채널 (§11-5) — "아직 안에 없는 사람"을 다루므로 포트도 따로 (D-160)
#[cfg(feature = "chat")]
pub mod chat_invites;
/// 친구·차단 (§11-2/§11-3) — 대화와 다른 애그리게이트라 포트를 따로 둔다 (D-160)
#[cfg(feature = "chat")]
pub mod friends;
/// 채팅 신고·차단 (§11-3) — 스냅샷 박제와 차단의 부수효과(친구 해제)
#[cfg(feature = "chat")]
pub mod moderation_chat;
pub mod edit_post;
pub mod login_member;
pub mod manage_member;
pub mod merge_member;
/// 글 일괄 운영 (D-287) — 삭제·이동·복사·공지와 요청 ids 재검증
pub mod post_bulk;
#[cfg(feature = "shop")]
pub mod order_status;
#[cfg(feature = "shop")]
pub mod place_order;
pub mod promote_member;
pub mod register_member;
#[cfg(feature = "reserve")]
pub mod reserve_booking;
/// 스튜디오 절(section)의 생애주기 (D-263) — 편집·재생성·비우기·되돌리기·승인이
/// 공유하는 불변식(진행 중 보호·리비전·하류 파급)을 한곳에.
#[cfg(feature = "studio")]
pub mod studio_draft;
#[cfg(feature = "studio")]
pub mod studio_section;
/// SNS 마케팅 발행 (D-263) — 문구 확정·승인 게이트·전달 생성 시점.
/// 계정/규칙/캠페인/슬롯의 단순 CRUD 는 여기 오지 않는다(과설계 금지, D-035 경계).
pub mod social_publish;
#[cfg(feature = "wiki")]
pub mod wiki;
pub mod write_comment;
pub mod write_post;
