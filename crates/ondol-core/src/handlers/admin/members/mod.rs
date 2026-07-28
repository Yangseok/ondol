//! 회원·권한·등업 관리 화면 (D-160 분해).
//!
//! 1,033줄 한 파일에 계정 CRUD·RBAC·등업·감사 로그가 뒤섞여 있었다. 넷 다 "회원"을
//! 건드리지만 **권한 규칙이 서로 다르다** — 계정은 SuperAdmin 승격 차단, 역할은 액터 보유
//! 권한 내 부여, 등업은 그룹 부여 권한 검사. 한 파일에선 그 차이가 안 보인다.
//!
//! 재수출로 라우터(`admin/mod.rs`)의 기존 경로는 그대로 동작한다.

pub mod accounts;
pub mod audit_view;
pub mod promotion;
pub mod roles;

pub use accounts::*;
pub use audit_view::*;
pub use promotion::*;
pub use roles::*;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// 그룹 선택 드롭다운 옵션 — 회원 상세(그룹 배정)와 등업 규칙 화면이 공유한다.
#[derive(Serialize, sqlx::FromRow)]
pub(super) struct GroupOpt {
    pub id: i64,
    pub name: String,
    pub rank: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct MemberRow {
    pub id: i64,
    pub username: String,
    pub nickname: String,
    pub email: String,
    pub is_admin: bool,
    pub level: i64,
    pub point: i64,
    pub is_dormant: bool,
    pub withdrawing: bool,
    pub created_at: DateTime<Utc>,
    pub post_count: i64,
    /// 가입 경로 (D-172) — 기록만 하고 볼 수 없으면 없는 것과 같다.
    pub signup_channel: String,
    pub signup_provider: String,
}


#[derive(Deserialize)]
pub struct MemberUpdateForm {
    pub nickname: String,
    pub email: String,
    #[serde(default)]
    pub is_admin: Option<String>,
    // 순위(레벨)는 그룹 배정으로 관리한다 (D-048) — level 필드 폐지
    /// 차단 (D-021)
    #[serde(default)]
    pub is_blocked: Option<String>,
}

#[derive(Deserialize)]
pub struct PointForm {
    pub amount: i64,
    pub reason: String,
}
