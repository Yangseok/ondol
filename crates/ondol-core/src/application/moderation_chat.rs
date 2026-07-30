//! 유스케이스: 채팅 신고 · 차단 (§11-3, D-171).
//!
//! 신고와 차단은 **짝으로 간다**: 신고만 있으면 처리될 때까지 계속 당하고, 차단만 있으면
//! 가해자가 다음 사람에게 간다. 그래서 한 서비스에 둔다.
//!
//! ## 스냅샷이 이 유스케이스의 이유다
//!
//! 신고 직후 가해자가 메시지를 지우면 **증거가 사라진다**(§11-4 2-2 로 삭제가 가능해진다).
//! 신고 시점에 본문을 박제해 두면 원본이 지워져도 판단할 수 있고, 동시에 관리자가
//! **대화 전체를 열람하지 않아도 된다** — 열람 범위를 신고된 구간으로 좁히는 것이
//! 프라이버시 경계다.
//!
//! ## 차단은 친구 관계를 해제한다
//!
//! 남겨 두면 "친구인데 메시지가 안 보이는" 상태가 되고, 친구 목록에는 있는데 대화는 막힌
//! 모순이 화면에 남는다. 애그리게이트를 넘는 효과라 **유스케이스가 조율한다** —
//! 리포지토리 한쪽에 숨기면 다른 경로로 차단할 때 빠진다.

use std::future::Future;

use crate::domain::chat::{block_verdict, can_report_message, BlockVerdict, ReportReason};
use crate::error::Result;

/// 스냅샷에 담기는 메시지 한 줄 — **신고 시점의 사본**이다.
///
/// 원본을 참조하지 않고 값을 복사한다: 참조로 두면 원본이 지워질 때 스냅샷도 빈다.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SnapshotMessage {
    pub id: i64,
    pub sender_id: Option<i64>,
    pub sender_name: String,
    pub content: String,
    pub created_at: String,
    /// 신고 대상 그 메시지인가 — 관리자 화면이 강조해 보여준다.
    pub target: bool,
}

/// 신고 접수 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportReceipt {
    pub id: i64,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// 신고를 접수할 수 없는 이유.
#[derive(Debug, PartialEq, Eq)]
pub enum ReportError {
    /// 모르는 사유
    UnknownReason,
    /// 내 메시지이거나 작성자가 없다
    NotReportable,
    /// 그 대화의 참여자가 아니다 — 남의 대화를 신고할 수는 없다
    NotAParticipant,
    /// 같은 메시지를 이미 신고했다
    Duplicate,
}

pub struct BlockedUser {
    pub user_id: i64,
    pub name: String,
    pub avatar: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub trait ChatModerationRepository: Send + Sync {
    /// 신고 대상 메시지와 **앞뒤 맥락**을 신고 시점 값으로 가져온다.
    /// 반환값이 비어 있으면 그 메시지는 없다(또는 대화가 지워졌다).
    fn snapshot_around(
        &self,
        conversation_id: i64,
        message_id: Option<i64>,
        context: i64,
    ) -> impl Future<Output = Result<Vec<SnapshotMessage>>> + Send;

    /// 그 메시지의 작성자와 소속 대화 — 신고 가능 여부 판정의 입력.
    fn message_owner(
        &self,
        message_id: i64,
    ) -> impl Future<Output = Result<Option<(i64, Option<i64>)>>> + Send;

    fn is_participant(
        &self,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// 신고 저장. 중복(UNIQUE 충돌)이면 `None`.
    #[allow(clippy::too_many_arguments)]
    fn insert_report(
        &self,
        reporter: i64,
        reported_user: Option<i64>,
        conversation_id: Option<i64>,
        message_id: Option<i64>,
        reason: ReportReason,
        detail: &str,
        snapshot: &[SnapshotMessage],
    ) -> impl Future<Output = Result<Option<ReportReceipt>>> + Send;

    fn insert_block(&self, me: i64, target: i64) -> impl Future<Output = Result<()>> + Send;
    fn delete_block(&self, me: i64, target: i64) -> impl Future<Output = Result<()>> + Send;
    fn list_blocks(&self, me: i64) -> impl Future<Output = Result<Vec<BlockedUser>>> + Send;
    /// 내가 차단한 사람들의 id — 목록 응답에 실어 화면이 접을 수 있게 한다.
    fn blocked_ids(&self, me: i64) -> impl Future<Output = Result<Vec<i64>>> + Send;

    /// 두 사람이 지금 친구인가 — 차단 시 해제해야 하는지 판정하는 입력.
    fn are_friends(&self, a: i64, b: i64) -> impl Future<Output = Result<bool>> + Send;
    /// 친구 관계를 지운다 (차단의 부수효과).
    fn unfriend(&self, a: i64, b: i64) -> impl Future<Output = Result<()>> + Send;
}

pub struct ChatModerationService<R: ChatModerationRepository> {
    repo: R,
}

/// 신고 입력 — 컨트롤러가 파싱한 값.
pub struct ReportInput {
    pub conversation_id: Option<i64>,
    pub message_id: Option<i64>,
    pub reason: String,
    pub detail: String,
}

impl<R: ChatModerationRepository> ChatModerationService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 신고 접수 — **스냅샷을 함께 굳힌다**.
    pub async fn report(
        &self,
        me: i64,
        input: ReportInput,
    ) -> Result<std::result::Result<ReportReceipt, ReportError>> {
        let Some(reason) = ReportReason::parse(&input.reason) else {
            return Ok(Err(ReportError::UnknownReason));
        };

        // 대상 메시지가 있으면 그 작성자·대화를 서버가 알아낸다 — 클라이언트가 보낸
        // `reported_user_id` 를 믿으면 남을 지목해 신고할 수 있다.
        let (reported_user, conversation_id) = match input.message_id {
            Some(mid) => match self.repo.message_owner(mid).await? {
                Some((conv, sender)) => {
                    if !can_report_message(sender, me) {
                        return Ok(Err(ReportError::NotReportable));
                    }
                    (sender, Some(conv))
                }
                // 원본이 이미 없으면 스냅샷을 만들 수 없다 — 맥락 없는 신고는 판단할 수 없다.
                None => return Ok(Err(ReportError::NotReportable)),
            },
            // 메시지 없는 대화 신고 — 대상 회원은 지목하지 않는다.
            None => (None, input.conversation_id),
        };

        // **참여자만 신고할 수 있다.** 남의 대화를 신고하면 그 대화의 사본이 관리자에게
        // 전달되므로, 참여 확인 없이 열어 두면 그것이 곧 열람 수단이 된다.
        let Some(conv) = conversation_id else {
            return Ok(Err(ReportError::NotAParticipant));
        };
        if !self.repo.is_participant(conv, me).await? {
            return Ok(Err(ReportError::NotAParticipant));
        }

        let snapshot = self
            .repo
            .snapshot_around(conv, input.message_id, crate::domain::chat::REPORT_SNAPSHOT_CONTEXT)
            .await?;

        let receipt = self
            .repo
            .insert_report(
                me,
                reported_user,
                Some(conv),
                input.message_id,
                reason,
                input.detail.trim(),
                &snapshot,
            )
            .await?;
        // 중복은 **오류로 알린다**: 조용히 성공시키면 사용자는 두 번째 신고가 접수된 줄 알고,
        // 관리자 큐에는 하나만 있다.
        Ok(receipt.ok_or(ReportError::Duplicate))
    }

    /// 차단 — 친구였다면 **관계도 해제한다**.
    pub async fn block(&self, me: i64, target: i64) -> Result<bool> {
        let friends = self.repo.are_friends(me, target).await?;
        match block_verdict(me, target, friends) {
            BlockVerdict::Self_ => Ok(false),
            BlockVerdict::Block { unfriend } => {
                // 차단을 **먼저** 쓴다. 순서를 뒤집으면 친구만 끊긴 채 차단이 실패하는 창이
                // 생기고, 그건 사용자가 의도한 것과 다른 상태다.
                self.repo.insert_block(me, target).await?;
                if unfriend {
                    self.repo.unfriend(me, target).await?;
                }
                Ok(true)
            }
        }
    }

    /// 차단 해제 — **친구 관계를 되살리지 않는다**. 차단이 끊은 것을 해제가 되돌리면
    /// 사용자가 의도하지 않은 관계가 부활한다(다시 요청하면 된다).
    pub async fn unblock(&self, me: i64, target: i64) -> Result<()> {
        self.repo.delete_block(me, target).await
    }

    pub async fn list_blocks(&self, me: i64) -> Result<Vec<BlockedUser>> {
        self.repo.list_blocks(me).await
    }

    pub async fn blocked_ids(&self, me: i64) -> Result<Vec<i64>> {
        self.repo.blocked_ids(me).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        /// `message_owner` 의 답 — (대화 id, 작성자)
        owner: Option<(i64, Option<i64>)>,
        participant: bool,
        friends: bool,
        snapshot: Vec<SnapshotMessage>,
        duplicate: bool,
        writes: Mutex<Vec<String>>,
        /// `insert_report` 가 받은 스냅샷 — 굳혀졌는지 확인용
        saved_snapshot: Mutex<Vec<SnapshotMessage>>,
    }

    impl Fake {
        fn new() -> Self {
            Self { participant: true, ..Default::default() }
        }
        fn log(&self) -> Vec<String> {
            self.writes.lock().unwrap().clone()
        }
    }

    impl ChatModerationRepository for Fake {
        async fn snapshot_around(
            &self,
            _c: i64,
            _m: Option<i64>,
            _ctx: i64,
        ) -> Result<Vec<SnapshotMessage>> {
            Ok(self.snapshot.clone())
        }
        async fn message_owner(&self, _m: i64) -> Result<Option<(i64, Option<i64>)>> {
            Ok(self.owner)
        }
        async fn is_participant(&self, _c: i64, _u: i64) -> Result<bool> {
            Ok(self.participant)
        }
        async fn insert_report(
            &self,
            _r: i64,
            reported: Option<i64>,
            _c: Option<i64>,
            m: Option<i64>,
            reason: ReportReason,
            _d: &str,
            snapshot: &[SnapshotMessage],
        ) -> Result<Option<ReportReceipt>> {
            self.writes.lock().unwrap().push(format!(
                "report reported={reported:?} msg={m:?} reason={}",
                reason.as_str()
            ));
            *self.saved_snapshot.lock().unwrap() = snapshot.to_vec();
            if self.duplicate {
                return Ok(None);
            }
            Ok(Some(ReportReceipt { id: 1, created_at: chrono::Utc::now() }))
        }
        async fn insert_block(&self, _me: i64, t: i64) -> Result<()> {
            self.writes.lock().unwrap().push(format!("block {t}"));
            Ok(())
        }
        async fn delete_block(&self, _me: i64, t: i64) -> Result<()> {
            self.writes.lock().unwrap().push(format!("unblock {t}"));
            Ok(())
        }
        async fn list_blocks(&self, _me: i64) -> Result<Vec<BlockedUser>> {
            Ok(Vec::new())
        }
        async fn blocked_ids(&self, _me: i64) -> Result<Vec<i64>> {
            Ok(Vec::new())
        }
        async fn are_friends(&self, _a: i64, _b: i64) -> Result<bool> {
            Ok(self.friends)
        }
        async fn unfriend(&self, _a: i64, b: i64) -> Result<()> {
            self.writes.lock().unwrap().push(format!("unfriend {b}"));
            Ok(())
        }
    }

    fn msg(id: i64, target: bool) -> SnapshotMessage {
        SnapshotMessage {
            id,
            sender_id: Some(2),
            sender_name: "가해자".into(),
            content: format!("메시지 {id}"),
            created_at: "2026-07-30T00:00:00Z".into(),
            target,
        }
    }

    fn input(message_id: Option<i64>, reason: &str) -> ReportInput {
        ReportInput {
            conversation_id: Some(10),
            message_id,
            reason: reason.into(),
            detail: "  자세한 내용  ".into(),
        }
    }

    #[tokio::test]
    async fn a_report_freezes_the_surrounding_messages() {
        // 신고 직후 가해자가 지우면 증거가 사라진다 — 사본이 이 유스케이스의 이유다.
        let repo = Fake {
            owner: Some((10, Some(2))),
            snapshot: vec![msg(41, false), msg(42, true), msg(43, false)],
            ..Fake::new()
        };
        let svc = ChatModerationService::new(repo);
        let r = svc.report(1, input(Some(42), "abuse")).await.unwrap().unwrap();
        assert_eq!(r.id, 1);
        let saved = svc.repo.saved_snapshot.lock().unwrap().clone();
        assert_eq!(saved.len(), 3, "앞뒤 맥락이 함께 굳어야 한다");
        assert!(saved.iter().any(|m| m.target), "대상 메시지가 표시돼야 한다");
    }

    #[tokio::test]
    async fn the_server_decides_who_was_reported_not_the_client() {
        // 클라이언트가 보낸 대상 id 를 믿으면 **남을 지목해** 신고할 수 있다.
        let repo = Fake { owner: Some((10, Some(7))), ..Fake::new() };
        let svc = ChatModerationService::new(repo);
        svc.report(1, input(Some(42), "spam")).await.unwrap().unwrap();
        assert_eq!(svc.repo.log(), vec!["report reported=Some(7) msg=Some(42) reason=spam"]);
    }

    #[tokio::test]
    async fn you_cannot_report_your_own_message() {
        let repo = Fake { owner: Some((10, Some(1))), ..Fake::new() };
        let svc = ChatModerationService::new(repo);
        assert_eq!(svc.report(1, input(Some(42), "spam")).await.unwrap(), Err(ReportError::NotReportable));
        assert!(svc.repo.log().is_empty(), "쓰지 않는다");
    }

    #[tokio::test]
    async fn only_a_participant_may_report_a_conversation() {
        // 남의 대화를 신고하면 그 대화의 **사본이 관리자에게 전달된다** —
        // 참여 확인 없이 열어 두면 그것이 곧 열람 수단이 된다.
        let repo = Fake { owner: Some((10, Some(2))), participant: false, ..Fake::new() };
        let svc = ChatModerationService::new(repo);
        assert_eq!(
            svc.report(1, input(Some(42), "spam")).await.unwrap(),
            Err(ReportError::NotAParticipant)
        );
        assert!(svc.repo.log().is_empty());
    }

    #[tokio::test]
    async fn an_unknown_reason_is_refused_rather_than_mapped_to_other() {
        // `other` 로 바꾸면 사유 통계가 조용히 오염되고 라벨(D-136)을 되돌릴 수 없다.
        let repo = Fake { owner: Some((10, Some(2))), ..Fake::new() };
        let svc = ChatModerationService::new(repo);
        assert_eq!(
            svc.report(1, input(Some(42), "없는사유")).await.unwrap(),
            Err(ReportError::UnknownReason)
        );
        assert!(svc.repo.log().is_empty());
    }

    #[tokio::test]
    async fn a_duplicate_report_is_reported_as_such() {
        // 조용히 성공시키면 사용자는 두 번째 신고가 접수된 줄 알고, 큐에는 하나만 있다.
        let repo = Fake { owner: Some((10, Some(2))), duplicate: true, ..Fake::new() };
        let svc = ChatModerationService::new(repo);
        assert_eq!(svc.report(1, input(Some(42), "spam")).await.unwrap(), Err(ReportError::Duplicate));
    }

    #[tokio::test]
    async fn reporting_a_message_that_no_longer_exists_has_no_context_to_judge() {
        let repo = Fake { owner: None, ..Fake::new() };
        let svc = ChatModerationService::new(repo);
        assert_eq!(
            svc.report(1, input(Some(42), "spam")).await.unwrap(),
            Err(ReportError::NotReportable)
        );
    }

    #[tokio::test]
    async fn a_conversation_level_report_names_nobody() {
        // 메시지를 지목하지 않은 신고 — 대상 회원을 서버가 고를 근거가 없다.
        let repo = Fake { snapshot: vec![msg(41, false)], ..Fake::new() };
        let svc = ChatModerationService::new(repo);
        svc.report(1, input(None, "other")).await.unwrap().unwrap();
        assert_eq!(svc.repo.log(), vec!["report reported=None msg=None reason=other"]);
    }

    #[tokio::test]
    async fn blocking_a_friend_ends_the_friendship_too() {
        // 남겨 두면 "친구인데 메시지가 안 보이는" 모순이 화면에 남는다.
        let repo = Fake { friends: true, ..Fake::new() };
        let svc = ChatModerationService::new(repo);
        assert!(svc.block(1, 2).await.unwrap());
        // 차단이 **먼저**다 — 뒤집으면 친구만 끊긴 채 차단이 실패하는 창이 생긴다.
        assert_eq!(svc.repo.log(), vec!["block 2", "unfriend 2"]);
    }

    #[tokio::test]
    async fn blocking_a_stranger_touches_no_friendship() {
        let svc = ChatModerationService::new(Fake::new());
        assert!(svc.block(1, 2).await.unwrap());
        assert_eq!(svc.repo.log(), vec!["block 2"]);
    }

    #[tokio::test]
    async fn you_cannot_block_yourself() {
        // 막지 않으면 자기 메시지가 자기 화면에서 접힌다.
        let svc = ChatModerationService::new(Fake::new());
        assert!(!svc.block(1, 1).await.unwrap());
        assert!(svc.repo.log().is_empty());
    }

    #[tokio::test]
    async fn unblocking_does_not_resurrect_the_friendship() {
        // 차단이 끊은 것을 해제가 되돌리면 사용자가 의도하지 않은 관계가 부활한다.
        let svc = ChatModerationService::new(Fake::new());
        svc.unblock(1, 2).await.unwrap();
        assert_eq!(svc.repo.log(), vec!["unblock 2"], "친구 관계를 건드리지 않는다");
    }
}
