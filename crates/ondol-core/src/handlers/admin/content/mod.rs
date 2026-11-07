//! 콘텐츠·운영 관리 화면 (D-160 분해).
//!
//! 992줄 한 파일에 정적 페이지·신고·AI 판정 검토·FAQ·문의·설문·팝업/배너·글 일괄삭제가
//! 들어 있었다. 공통점은 "관리자가 본다"뿐이고 **요구 권한이 전부 다르다**
//! (Pages/Reports/Moderation/Faqs/Inquiries/Polls/Promo). 기능별로 갈랐다.
//!
//! 재수출로 라우터(`admin/mod.rs`)의 기존 경로는 그대로 동작한다.

#[cfg(feature = "chat")]
pub mod chat_history;
#[cfg(feature = "chat")]
pub mod chat_reports;
pub mod faq;
pub mod tags;
pub mod inquiry;
pub mod moderation;
pub mod pages;
pub mod polls;
pub mod posts_bulk;
pub mod promo;
pub mod reports;

#[cfg(feature = "chat")]
pub use chat_history::*;
#[cfg(feature = "chat")]
pub use chat_reports::*;
pub use faq::*;
pub use tags::*;
pub use inquiry::*;
pub use moderation::*;
pub use pages::*;
pub use polls::*;
pub use posts_bulk::*;
pub use promo::*;
pub use reports::*;
