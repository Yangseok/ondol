//! 유스케이스: 계정 병합 (D-088) — **관리자 도구** (Discourse "Transfer & Delete" 대응).
//!
//! 소셜 로그인 등으로 생긴 중복 계정(source)의 콘텐츠·포인트·연결을 존속 계정(target)으로
//! 이관하고 source를 삭제한다. 업계 관행대로 셀프서비스가 아니라 관리자 권한 작업이다
//! (실수·악용 시 되돌릴 수 없어서). 전 과정이 한 트랜잭션 — 중간 실패 시 아무 일도 없다.
//!
//! 안전 규칙: ①source=target 금지 ②source가 스태프(관리자/관리 권한 보유)면 거부 —
//! 권한 흡수·관리 계정 증발 방지. target이 스태프인 것은 허용(관리자 본인 계정으로 흡수).

use std::future::Future;

use crate::error::Result;

#[derive(Debug, PartialEq, Eq)]
pub enum MergeError {
    SameAccount,
    NotFound,
    /// 스태프(관리자·관리 권한 보유) 계정은 병합(삭제) 대상이 될 수 없다
    SourceIsStaff,
}

/// 관리자 안내용 이관 요약.
#[derive(Debug, serde::Serialize)]
pub struct MergeSummary {
    pub posts: u64,
    pub comments: u64,
    pub points: i64,
    pub source_username: String,
}

/// 사전 판정에 필요한 source 계정 정보(조회 결과의 순수 표현).
#[derive(Debug, Clone, Copy)]
pub struct SourceAccount {
    pub is_admin: bool,
    /// 관리 권한(capability)을 가진 그룹 소속 여부
    pub has_admin_caps: bool,
}

/// 병합 안전 규칙(D-088) 판정 — 순수 함수(DB 무의존, 단위 테스트 대상).
/// ①source=target 금지 ②양쪽 존재 ③source 스태프 거부 (target 스태프는 허용).
pub fn check_preconditions(
    source_id: i64,
    target_id: i64,
    source: Option<SourceAccount>,
    target_exists: bool,
) -> std::result::Result<(), MergeError> {
    if source_id == target_id {
        return Err(MergeError::SameAccount);
    }
    let Some(src) = source else {
        return Err(MergeError::NotFound);
    };
    if !target_exists {
        return Err(MergeError::NotFound);
    }
    if src.is_admin || src.has_admin_caps {
        return Err(MergeError::SourceIsStaff);
    }
    Ok(())
}

/// source 계정 조회 결과 — 판정에 필요한 값 + 이관에 쓸 값.
pub struct SourceSnapshot {
    pub username: String,
    pub point: i64,
    pub account: SourceAccount,
}

/// 병합 영속 포트 — 조회 3건과 **이관 트랜잭션 하나**.
///
/// 트랜잭션 경계가 포트 메서드 하나와 정확히 겹친다. 유스케이스는 "전부 아니면 전무"만
/// 알면 되고, 그걸 보장하는 수단(BEGIN/COMMIT, 테이블 목록)은 인프라의 몫이다.
pub trait MergeRepository: Send + Sync {
    fn load_source(
        &self,
        user_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<SourceSnapshot>>> + Send;

    fn user_exists(&self, user_id: i64) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// source 의 소유물 전부를 target 으로 옮기고 source 를 삭제한다 — **한 트랜잭션**.
    /// 돌려주는 값은 (옮긴 글 수, 옮긴 댓글 수).
    fn transfer_and_delete(
        &self,
        source_id: i64,
        target_id: i64,
        source_point: i64,
        source_username: &str,
    ) -> impl Future<Output = anyhow::Result<(u64, u64)>> + Send;
}

/// 계정 병합 유스케이스.
pub struct MergeService<R> {
    repo: R,
}

impl<R: MergeRepository> MergeService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// source의 모든 소유물을 target으로 이관하고 source를 삭제한다.
    /// 인프라 오류는 `Err`(→500), 도메인 거부는 `Ok(Err(MergeError))`.
    pub async fn merge(
        &self,
        source_id: i64,
        target_id: i64,
    ) -> Result<std::result::Result<MergeSummary, MergeError>> {
        let src = self.repo.load_source(source_id).await?;
        let target_exists = self.repo.user_exists(target_id).await?;
        let account = src.as_ref().map(|s| s.account);
        if let Err(e) = check_preconditions(source_id, target_id, account, target_exists) {
            return Ok(Err(e));
        }
        let src = src.expect("check_preconditions가 존재를 보장");

        let (posts, comments) = self
            .repo
            .transfer_and_delete(source_id, target_id, src.point, &src.username)
            .await?;

        Ok(Ok(MergeSummary {
            posts,
            comments,
            points: src.point,
            source_username: src.username,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member() -> SourceAccount {
        SourceAccount { is_admin: false, has_admin_caps: false }
    }

    #[test]
    fn rejects_merging_account_into_itself() {
        assert_eq!(
            check_preconditions(7, 7, Some(member()), true),
            Err(MergeError::SameAccount)
        );
    }

    #[test]
    fn rejects_when_source_or_target_missing() {
        assert_eq!(check_preconditions(1, 2, None, true), Err(MergeError::NotFound));
        assert_eq!(check_preconditions(1, 2, Some(member()), false), Err(MergeError::NotFound));
    }

    #[test]
    fn rejects_staff_source_by_admin_flag_or_caps() {
        let admin = SourceAccount { is_admin: true, has_admin_caps: false };
        let capped = SourceAccount { is_admin: false, has_admin_caps: true };
        assert_eq!(check_preconditions(1, 2, Some(admin), true), Err(MergeError::SourceIsStaff));
        assert_eq!(check_preconditions(1, 2, Some(capped), true), Err(MergeError::SourceIsStaff));
    }

    #[test]
    fn allows_plain_member_into_any_target() {
        // target이 스태프여도 허용(관리자 본인 계정으로 흡수) — target 정보는 아예 안 본다
        assert_eq!(check_preconditions(1, 2, Some(member()), true), Ok(()));
    }

    #[test]
    fn same_account_takes_precedence_over_staff() {
        let admin = SourceAccount { is_admin: true, has_admin_caps: true };
        assert_eq!(check_preconditions(3, 3, Some(admin), true), Err(MergeError::SameAccount));
    }
}
