//! 인프라 층 (D-035, DDD-lite) — 도메인 포트(리포지토리 트레이트)의 구체 구현.
//!
//! sqlx/SeaORM 같은 영속 기술은 여기에만 둔다. 응용/도메인 층은 이 모듈을 모르고,
//! 합성 시점(핸들러)에 구현체가 주입된다(포트/어댑터).

#[cfg(feature = "reserve")]
pub mod booking_repository;
#[cfg(feature = "chat")]
pub mod chat_repository;
#[cfg(feature = "chat")]
pub mod chat_invite_repository;
pub mod comment_repository;
#[cfg(feature = "chat")]
pub mod friend_repository;
pub mod member_repository;
#[cfg(feature = "chat")]
pub mod moderation_chat_repository;
pub mod merge_repository;
#[cfg(feature = "shop")]
pub mod order_repository;
pub mod post_bulk_repository;
pub mod post_repository;
pub mod promotion_repository;
#[cfg(feature = "shop")]
pub mod shop_repository;
pub mod social_repository;
#[cfg(feature = "studio")]
pub mod studio_proposals;
#[cfg(feature = "studio")]
pub mod studio_repository;
#[cfg(feature = "wiki")]
pub mod wiki_repository;
