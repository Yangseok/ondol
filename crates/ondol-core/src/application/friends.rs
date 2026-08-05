//! 유스케이스: 친구 · 차단 (§11-2 · §11-3, D-171).
//!
//! 대화와 **다른 애그리게이트**라 포트를 따로 둔다(D-160: 파일이 아니라 책임으로 자른다).
//! 대화는 "누가 참여하는가"의 문제이고, 친구는 "누가 서로를 아는가"의 문제다 —
//! 한 트레이트에 밀어 넣으면 대화를 고칠 때 친구 리포지토리까지 다시 구현해야 한다.
//!
//! 판정은 전부 [`crate::domain::chat`] 에 있다. 여기가 하는 일은 **판정에 필요한 사실을 모으고,
//! 그 결론을 영속 계층에 적용하는 것**이다 — 순서를 지키는 것까지 포함해서.

use std::future::Future;

use crate::domain::chat::{
    can_respond_to_request, friend_request_outcome, pair_key, FriendRelation, FriendRequestFacts,
    FriendRequestOutcome, FriendStatus,
};
use crate::error::Result;

/// 친구 목록 조회 필터 — 앱 계약(`FriendListFilter`)과 같은 집합.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendFilter {
    Accepted,
    /// 내가 받은 요청 (응답할 수 있는 것)
    Incoming,
    /// 내가 보낸 요청 (취소할 수 있는 것)
    Outgoing,
}

impl FriendFilter {
    /// 모르는 값은 **친구 목록**으로 본다 — 목록 조회가 400 으로 죽는 것보다 낫고,
    /// 잘못된 값으로 요청함이 열려 남의 요청을 보게 되는 일도 없다.
    pub fn parse(raw: &str) -> Self {
        match raw {
            "incoming" => Self::Incoming,
            "outgoing" => Self::Outgoing,
            _ => Self::Accepted,
        }
    }
}

/// 목록 한 줄 — 상대의 요약 + 내 기준으로 해석된 관계.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FriendRow {
    pub user_id: i64,
    pub name: String,
    pub avatar: String,
    pub status: FriendStatus,
    /// true = 내가 보낸 요청
    pub outgoing: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub responded_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub trait FriendRepository: Send + Sync {
    /// 두 사람 사이의 관계를 **내 기준**으로 해석해 돌려준다.
    fn relation(
        &self,
        me: i64,
        other: i64,
    ) -> impl Future<Output = Result<Option<FriendRelation>>> + Send;

    /// 어느 방향이든 차단이 있는가 — 차단한 쪽만 보면 차단당한 쪽이 계속 말을 걸 수 있다.
    fn is_blocked_either_way(
        &self,
        a: i64,
        b: i64,
    ) -> impl Future<Output = Result<bool>> + Send;

    fn accepted_count(&self, me: i64) -> impl Future<Output = Result<i64>> + Send;

    /// 요청 행 생성. 경합으로 이미 있으면 `false` — 그때는 호출부가 다시 판정한다.
    fn insert_request(
        &self,
        requester: i64,
        addressee: i64,
        pair_key: &str,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// 기존 행의 상태를 바꾼다(수락·거절). `responded_at` 은 구현체가 `now()` 로 채운다.
    fn set_status(
        &self,
        pair_key: &str,
        status: FriendStatus,
    ) -> impl Future<Output = Result<()>> + Send;

    fn delete_relation(&self, pair_key: &str) -> impl Future<Output = Result<()>> + Send;

    fn list(
        &self,
        me: i64,
        filter: FriendFilter,
        limit: i64,
    ) -> impl Future<Output = Result<Vec<FriendRow>>> + Send;

    fn incoming_count(&self, me: i64) -> impl Future<Output = Result<i64>> + Send;

    /// 회원이 실제로 있는가 — 없는 id 는 FK 위반(500)이 아니라 거절이어야 한다.
    fn user_exists(&self, id: i64) -> impl Future<Output = Result<bool>> + Send;

    /// 실시간 이벤트(§16-3-F)의 `from_name` 에 쓸 표시 이름. 탈퇴 등으로 없으면 빈 문자열 —
    /// 이벤트 발행 자체를 막을 이유는 아니다(이름 하나 비어 있다고 알림을 안 보낼 순 없다).
    fn nickname(&self, id: i64) -> impl Future<Output = Result<String>> + Send;
}

pub struct FriendService<R: FriendRepository> {
    repo: R,
}

impl<R: FriendRepository> FriendService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 친구 요청. **결과 코드를 돌려준다** — 교차 성립·이미 친구·유예 중은 전부 정상 흐름이고,
    /// 화면이 각각 다른 문구를 보여줘야 한다(예외로 던지면 그 구분이 사라진다).
    pub async fn request(&self, me: i64, target: i64, now_unix: i64) -> Result<FriendRequestOutcome> {
        // 자기 자신 판정은 조회 전에 — 없는 상대를 조회할 이유가 없다.
        if me == target {
            return Ok(FriendRequestOutcome::Self_);
        }
        if !self.repo.user_exists(target).await? {
            // 없는 회원과 차단된 회원을 **같은 답으로** 돌려준다. 구분하면 id 를 넣어 보며
            // 회원의 존재 여부를 알아낼 수 있다.
            return Ok(FriendRequestOutcome::Blocked);
        }

        let facts = FriendRequestFacts {
            me,
            target,
            existing: self.repo.relation(me, target).await?,
            blocked: self.repo.is_blocked_either_way(me, target).await?,
            my_friend_count: self.repo.accepted_count(me).await?,
            now_unix,
        };
        let outcome = friend_request_outcome(&facts);
        let key = pair_key(me, target);

        match outcome {
            // 교차 요청이 성립했다 — 상대가 만든 **그 행**을 수락으로 바꾼다.
            // 새 행을 만들면 UNIQUE 에 걸리고, 걸리지 않게 만들면 관계가 둘이 된다.
            FriendRequestOutcome::Accepted => {
                self.repo.set_status(&key, FriendStatus::Accepted).await?;
            }
            FriendRequestOutcome::Requested => {
                let inserted = self.repo.insert_request(me, target, &key).await?;
                if !inserted {
                    // 행이 이미 있다 — 두 경우다: ① 내가 두 번 눌렀다(멱등하게 성공),
                    // ② 상대가 같은 순간에 요청했다(교차 성립). 다시 판정해 그 답을 따른다.
                    // 여기서 성공으로 끝내면 ②에서 두 사람이 서로 pending 으로 남는다.
                    let re = self.repo.relation(me, target).await?;
                    if let Some(rel) = &re {
                        if rel.status == FriendStatus::Pending && !rel.outgoing {
                            self.repo.set_status(&key, FriendStatus::Accepted).await?;
                            return Ok(FriendRequestOutcome::Accepted);
                        }
                    }
                }
            }
            // 거절 유예가 지나 다시 요청하는 경우는 위 `Requested` 로 들어온다 —
            // 그때 기존 거절 행이 남아 있으므로 상태를 pending 으로 되돌려야 한다.
            _ => {}
        }
        // 유예가 지난 재요청: 거절 행이 남아 있으면 pending 으로 되돌린다.
        if outcome == FriendRequestOutcome::Requested {
            if let Some(rel) = &facts.existing {
                if rel.status == FriendStatus::Rejected {
                    self.repo.set_status(&key, FriendStatus::Pending).await?;
                }
            }
        }
        Ok(outcome)
    }

    /// 받은 요청 수락. **받은 요청만** 수락할 수 있다 — 내가 보낸 것을 내가 수락하면
    /// 상대의 동의 없이 친구가 되고, 승인제를 둔 이유가 사라진다.
    pub async fn accept(&self, me: i64, other: i64) -> Result<bool> {
        let Some(rel) = self.repo.relation(me, other).await? else {
            return Ok(false);
        };
        if !can_respond_to_request(&rel) {
            return Ok(false);
        }
        self.repo.set_status(&pair_key(me, other), FriendStatus::Accepted).await?;
        Ok(true)
    }

    /// 받은 요청 거절 — **행을 남긴다**. 지우면 즉시 재요청이 가능해 거절이 무의미해진다.
    pub async fn reject(&self, me: i64, other: i64) -> Result<bool> {
        let Some(rel) = self.repo.relation(me, other).await? else {
            return Ok(false);
        };
        if !can_respond_to_request(&rel) {
            return Ok(false);
        }
        self.repo.set_status(&pair_key(me, other), FriendStatus::Rejected).await?;
        Ok(true)
    }

    /// 친구 끊기 · 보낸 요청 취소 — 둘 다 **행을 지운다**.
    ///
    /// 거절과 다르게 지우는 이유: 거절은 "상대의 요청을 받지 않겠다"는 판단이라 유예의 근거가
    /// 되어야 하지만, 친구 끊기는 내 쪽 정리이고 다시 친구가 되는 것을 막을 이유가 없다.
    pub async fn remove(&self, me: i64, other: i64) -> Result<()> {
        self.repo.delete_relation(&pair_key(me, other)).await
    }

    pub async fn list(&self, me: i64, filter: FriendFilter, limit: i64) -> Result<Vec<FriendRow>> {
        self.repo.list(me, filter, limit).await
    }

    pub async fn incoming_count(&self, me: i64) -> Result<i64> {
        self.repo.incoming_count(me).await
    }

    pub async fn nickname(&self, id: i64) -> Result<String> {
        self.repo.nickname(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::chat::FRIEND_REJECT_STRIKES;
    use std::sync::Mutex;

    /// 가짜 리포지토리 — DB 없이 **순서와 부수효과**를 검증한다 (D-035/D-159).
    /// 도메인 판정은 `domain::chat` 단위 테스트가 지키므로, 여기 관심은
    /// "그 판정에 따라 무엇을 썼는가"다.
    #[derive(Default)]
    struct Fake {
        relation: Option<FriendRelation>,
        /// `relation()` 두 번째 호출에 돌려줄 값 — 경합 재판정 경로를 흉내 낸다.
        relation_after_conflict: Option<FriendRelation>,
        relation_calls: Mutex<u32>,
        blocked: bool,
        count: i64,
        exists: bool,
        /// `insert_request` 가 성공할지 — false 면 경합(이미 행이 있다)
        insert_ok: bool,
        writes: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new() -> Self {
            Self { exists: true, insert_ok: true, ..Default::default() }
        }
        fn log(&self) -> Vec<String> {
            self.writes.lock().unwrap().clone()
        }
    }

    impl FriendRepository for Fake {
        async fn relation(&self, _me: i64, _other: i64) -> Result<Option<FriendRelation>> {
            let mut n = self.relation_calls.lock().unwrap();
            *n += 1;
            if *n > 1 {
                if let Some(r) = self.relation_after_conflict.clone() {
                    return Ok(Some(r));
                }
            }
            Ok(self.relation.clone())
        }
        async fn is_blocked_either_way(&self, _a: i64, _b: i64) -> Result<bool> {
            Ok(self.blocked)
        }
        async fn accepted_count(&self, _me: i64) -> Result<i64> {
            Ok(self.count)
        }
        async fn insert_request(&self, _r: i64, _a: i64, key: &str) -> Result<bool> {
            self.writes.lock().unwrap().push(format!("insert {key}"));
            Ok(self.insert_ok)
        }
        async fn set_status(&self, key: &str, status: FriendStatus) -> Result<()> {
            self.writes.lock().unwrap().push(format!("set {key} {}", status.as_str()));
            Ok(())
        }
        async fn delete_relation(&self, key: &str) -> Result<()> {
            self.writes.lock().unwrap().push(format!("delete {key}"));
            Ok(())
        }
        async fn list(&self, _me: i64, _f: FriendFilter, _l: i64) -> Result<Vec<FriendRow>> {
            Ok(Vec::new())
        }
        async fn incoming_count(&self, _me: i64) -> Result<i64> {
            Ok(0)
        }
        async fn user_exists(&self, _id: i64) -> Result<bool> {
            Ok(self.exists)
        }
        async fn nickname(&self, _id: i64) -> Result<String> {
            Ok("tester".into())
        }
    }

    const NOW: i64 = 1_700_000_000;

    fn rel(status: FriendStatus, outgoing: bool, responded_at: Option<i64>) -> FriendRelation {
        FriendRelation { status, outgoing, responded_at, reject_streak: 0 }
    }

    /// 유예(D-226: 연속 3번 이상 거절) 경로를 실제로 태우고 싶을 때 — `rel()` 은 항상
    /// `reject_streak: 0`(유예 미적용 경로)이라 그 문턱을 넘는 시나리오는 이걸 쓴다.
    fn rel_streak(status: FriendStatus, outgoing: bool, responded_at: Option<i64>, reject_streak: i32) -> FriendRelation {
        FriendRelation { status, outgoing, responded_at, reject_streak }
    }

    #[tokio::test]
    async fn a_first_request_inserts_one_row() {
        let svc = FriendService::new(Fake::new());
        assert_eq!(svc.request(1, 2, NOW).await.unwrap(), FriendRequestOutcome::Requested);
        assert_eq!(svc.repo.log(), vec!["insert 1:2"]);
    }

    #[tokio::test]
    async fn a_crossing_request_settles_the_existing_row_instead_of_inserting() {
        // 새 행을 만들면 UNIQUE 에 걸리고, 걸리지 않게 만들면 관계가 둘이 된다.
        let repo = Fake { relation: Some(rel(FriendStatus::Pending, false, None)), ..Fake::new() };
        let svc = FriendService::new(repo);
        assert_eq!(svc.request(1, 2, NOW).await.unwrap(), FriendRequestOutcome::Accepted);
        assert_eq!(svc.repo.log(), vec!["set 1:2 accepted"], "삽입이 아니라 갱신이어야 한다");
    }

    #[tokio::test]
    async fn a_simultaneous_crossing_request_is_re_decided_after_the_unique_conflict() {
        // 두 사람이 같은 순간에 누르는 흐름 — 삽입이 UNIQUE 로 실패한다. 거기서 성공으로
        // 끝내면 **두 사람이 서로 pending 으로 남는다**(둘 다 상대의 수락을 기다린다).
        let repo = Fake {
            relation: None,
            insert_ok: false,
            relation_after_conflict: Some(rel(FriendStatus::Pending, false, None)),
            ..Fake::new()
        };
        let svc = FriendService::new(repo);
        assert_eq!(svc.request(1, 2, NOW).await.unwrap(), FriendRequestOutcome::Accepted);
        assert_eq!(svc.repo.log(), vec!["insert 1:2", "set 1:2 accepted"]);
    }

    #[tokio::test]
    async fn pressing_request_twice_is_idempotent() {
        // 경합이 아니라 내가 두 번 눌렀을 뿐 — 이미 내가 보낸 요청이 있으면 그대로 성공이다.
        let repo = Fake {
            relation: None,
            insert_ok: false,
            relation_after_conflict: Some(rel(FriendStatus::Pending, true, None)),
            ..Fake::new()
        };
        let svc = FriendService::new(repo);
        assert_eq!(svc.request(1, 2, NOW).await.unwrap(), FriendRequestOutcome::Requested);
        // 상태를 건드리지 않는다 — 내가 보낸 요청을 내가 수락하면 승인제가 무의미해진다.
        assert_eq!(svc.repo.log(), vec!["insert 1:2"]);
    }

    #[tokio::test]
    async fn re_requesting_after_the_cooldown_revives_the_rejected_row() {
        // 거절 행이 남아 있으므로 새로 삽입할 수 없다 — pending 으로 되돌려야 한다.
        // 되돌리지 않으면 "요청됨"이라고 답하고 아무 일도 일어나지 않는다.
        // 스트릭을 문턱(3) 이상으로 둬야 이 시나리오가 실제로 유예 경로를 태운다 —
        // `rel()`(streak=0)이면 유예 자체를 안 봐서 "cooldown 이 지나서"가 아니라
        // "애초에 유예가 없어서" 통과한 것이 되어 이 테스트의 의도가 사라진다.
        let cooled =
            rel_streak(FriendStatus::Rejected, true, Some(NOW - 8 * 86_400), FRIEND_REJECT_STRIKES);
        let repo = Fake { relation: Some(cooled), ..Fake::new() };
        let svc = FriendService::new(repo);
        assert_eq!(svc.request(1, 2, NOW).await.unwrap(), FriendRequestOutcome::Requested);
        assert!(
            svc.repo.log().contains(&"set 1:2 pending".to_string()),
            "실제 기록: {:?}",
            svc.repo.log()
        );
    }

    #[tokio::test]
    async fn a_blocked_target_is_never_written_to() {
        let repo = Fake { blocked: true, ..Fake::new() };
        let svc = FriendService::new(repo);
        assert_eq!(svc.request(1, 2, NOW).await.unwrap(), FriendRequestOutcome::Blocked);
        assert!(svc.repo.log().is_empty(), "차단이면 아무것도 쓰지 않는다");
    }

    #[tokio::test]
    async fn an_unknown_member_answers_exactly_like_a_blocked_one() {
        // 구분하면 id 를 넣어 보며 **회원의 존재 여부**를 알아낼 수 있다.
        let repo = Fake { exists: false, ..Fake::new() };
        let svc = FriendService::new(repo);
        assert_eq!(svc.request(1, 999, NOW).await.unwrap(), FriendRequestOutcome::Blocked);
        assert!(svc.repo.log().is_empty());
    }

    #[tokio::test]
    async fn requesting_yourself_does_not_even_hit_the_database() {
        let svc = FriendService::new(Fake::new());
        assert_eq!(svc.request(1, 1, NOW).await.unwrap(), FriendRequestOutcome::Self_);
        assert_eq!(*svc.repo.relation_calls.lock().unwrap(), 0, "조회할 이유가 없다");
    }

    #[tokio::test]
    async fn only_a_received_request_can_be_accepted() {
        // 내가 보낸 요청 — 수락 대상이 아니다.
        let repo = Fake { relation: Some(rel(FriendStatus::Pending, true, None)), ..Fake::new() };
        let svc = FriendService::new(repo);
        assert!(!svc.accept(1, 2).await.unwrap());
        assert!(svc.repo.log().is_empty(), "쓰지 않는다");

        let repo = Fake { relation: Some(rel(FriendStatus::Pending, false, None)), ..Fake::new() };
        let svc = FriendService::new(repo);
        assert!(svc.accept(1, 2).await.unwrap());
        assert_eq!(svc.repo.log(), vec!["set 1:2 accepted"]);
    }

    #[tokio::test]
    async fn accepting_a_relation_that_does_not_exist_is_a_no_op() {
        let svc = FriendService::new(Fake::new());
        assert!(!svc.accept(1, 2).await.unwrap());
        assert!(svc.repo.log().is_empty());
    }

    #[tokio::test]
    async fn rejecting_keeps_the_row_so_the_cooldown_has_something_to_stand_on() {
        let repo = Fake { relation: Some(rel(FriendStatus::Pending, false, None)), ..Fake::new() };
        let svc = FriendService::new(repo);
        assert!(svc.reject(1, 2).await.unwrap());
        // 지우지 않는다 — 지우면 즉시 재요청이 가능해 거절이 무의미해진다.
        assert_eq!(svc.repo.log(), vec!["set 1:2 rejected"]);
    }

    #[tokio::test]
    async fn unfriending_deletes_the_row_unlike_rejecting() {
        // 친구 끊기는 내 쪽 정리다 — 다시 친구가 되는 것을 막을 이유가 없다.
        let svc = FriendService::new(Fake::new());
        svc.remove(1, 2).await.unwrap();
        assert_eq!(svc.repo.log(), vec!["delete 1:2"]);
    }

    #[tokio::test]
    async fn the_pair_key_is_the_same_whichever_side_acts() {
        let svc = FriendService::new(Fake::new());
        svc.remove(2, 1).await.unwrap();
        assert_eq!(svc.repo.log(), vec!["delete 1:2"], "정규화된 키를 써야 같은 행을 가리킨다");
    }

    #[test]
    fn an_unknown_filter_falls_back_to_the_friend_list_not_to_someone_elses_requests() {
        assert_eq!(FriendFilter::parse("incoming"), FriendFilter::Incoming);
        assert_eq!(FriendFilter::parse("outgoing"), FriendFilter::Outgoing);
        assert_eq!(FriendFilter::parse("accepted"), FriendFilter::Accepted);
        assert_eq!(FriendFilter::parse(""), FriendFilter::Accepted);
        assert_eq!(FriendFilter::parse("없는값"), FriendFilter::Accepted);
    }
}
