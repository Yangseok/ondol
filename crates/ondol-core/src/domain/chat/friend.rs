//! 친구 관계 (§11-2, D-197) — 요청·수락·거절 유예의 순수 규칙.
//!
//! **대화와 다른 애그리거트다** — 대화는 "누가 참여하는가", 친구는 "누가 서로를 아는가"의
//! 문제다(D-197). 응용 포트도 `application/friends.rs` 로 따로 있고, 도메인도 여기서 따로 산다.
//!
//! **관계는 행 하나다** — 양방향으로 미러링하지 않는다. 두 행으로 두면 수락·거절·차단이
//! 두 곳을 고쳐야 하고, 한쪽만 고쳐지는 순간 "나는 친구인데 상대는 아니다"가 생긴다.
//! 방향은 `requester_id` 가 갖고, 조회하는 쪽이 자기 기준으로 해석한다.

/// 친구 수 상한. 무제한이면 목록 화면과 스팸 방어가 동시에 무너진다 (§11-2).
/// 앱 `src/data/rules.ts` 의 `MAX_FRIENDS` 와 같은 값이어야 한다.
pub const MAX_FRIENDS: i64 = 2000;

/// 거절당한 뒤 다시 요청하기까지의 유예(일).
pub const FRIEND_REREQUEST_DAYS: i64 = 7;

/// 이 값 미만의 연속 거절은 유예를 걸지 않는다(D-226) — 실수로 한 번 거절했을 수도
/// 있으니, "패턴"이 보일 때(연속 3번)만 진짜로 막는다. 앱 `src/data/rules.ts` 의
/// `FRIEND_REJECT_STRIKES` 와 같은 값이어야 한다.
pub const FRIEND_REJECT_STRIKES: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendStatus {
    Pending,
    Accepted,
    Rejected,
}

impl FriendStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "accepted" => Some(Self::Accepted),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// 나와 상대 사이에 이미 있는 관계 — **내 기준**으로 해석된 형태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FriendRelation {
    pub status: FriendStatus,
    /// true = 내가 보낸 요청, false = 상대가 보낸 요청
    pub outgoing: bool,
    /// 수락·거절이 일어난 시각(unix secs). 아직 응답이 없으면 `None`.
    pub responded_at: Option<i64>,
    /// 연속 거절 횟수(D-226) — 수락되면 0으로 리셋, 재요청 허용(pending 복귀)은 건드리지
    /// 않는다. `FRIEND_REJECT_STRIKES` 미만이면 [`rejection_cooled_down`] 을 아예 안 본다.
    pub reject_streak: i32,
}

/// 친구 요청을 보냈을 때 무슨 일이 일어나는가.
///
/// `AlreadyFriends` 와 `Accepted` 를 나누는 이유: 둘 다 성공이지만 화면 문구가 다르다
/// (교차 요청으로 **방금** 친구가 된 것과, 원래 친구였던 것).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendRequestOutcome {
    Requested,
    /// 상대가 이미 나에게 요청해 둔 상태 → 새 행을 만들지 않고 그 행이 성립한다
    Accepted,
    AlreadyFriends,
    Self_,
    Blocked,
    LimitReached,
    /// 거절당한 뒤 유예 기간이 안 지났다
    RejectedRecently,
}

impl FriendRequestOutcome {
    /// 앱 계약(`FriendRequestOutcome`)이 쓰는 문자열 — 화면이 이 값으로 문구를 고른다.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Accepted => "accepted",
            Self::AlreadyFriends => "already_friends",
            Self::Self_ => "self",
            Self::Blocked => "blocked",
            Self::LimitReached => "limit_reached",
            Self::RejectedRecently => "rejected_recently",
        }
    }
}

/// 요청 판정에 필요한 사실들 (조회는 영속 계층이, 판정은 여기가).
#[derive(Debug, Clone)]
pub struct FriendRequestFacts {
    pub me: i64,
    pub target: i64,
    pub existing: Option<FriendRelation>,
    /// **어느 방향이든** 차단이 있으면 true — 차단은 친구보다 세다
    pub blocked: bool,
    pub my_friend_count: i64,
    pub now_unix: i64,
}

/// 친구 요청 판정 (순수) — 앱 `rules.ts::friendRequestOutcome` 의 짝.
///
/// **순서가 규칙이다**: 자기 자신 → 차단 → 기존 관계 → 상한.
/// 차단을 상한보다 뒤에 두면 "친구가 꽉 찼습니다"가 **차단 사실을 흘린다** —
/// 차단은 상대가 알아서는 안 되는 정보다(알면 우회 계정을 만드는 신호가 된다).
pub fn friend_request_outcome(f: &FriendRequestFacts) -> FriendRequestOutcome {
    use FriendRequestOutcome as O;
    if f.me == f.target {
        return O::Self_;
    }
    if f.blocked {
        return O::Blocked;
    }
    if let Some(rel) = &f.existing {
        match rel.status {
            FriendStatus::Accepted => return O::AlreadyFriends,
            // 교차 요청은 즉시 성립한다 — 아니면 서로 요청해 놓고 둘 다 상대의 수락을 기다린다.
            FriendStatus::Pending => {
                return if rel.outgoing { O::Requested } else { O::Accepted }
            }
            // 거절은 행을 남긴다(지우면 즉시 재요청이 가능해 거절이 무의미해진다).
            // 단 **거절한 쪽이 먼저 요청하면 즉시 성립**한다 — 마음이 바뀐 경우다.
            FriendStatus::Rejected => {
                if !rel.outgoing {
                    return O::Requested;
                }
                // 연속 거절이 FRIEND_REJECT_STRIKES 미만이면 유예를 아예 안 본다 — 실수로
                // 한두 번 거절했을 수도 있는데 곧장 7일을 막으면 사용자는 자기가 뭘
                // 잘못했는지도 모른 채 갇힌다. "패턴"(연속 3번)이 보일 때만 진짜로 막는다.
                if rel.reject_streak >= FRIEND_REJECT_STRIKES
                    && !rejection_cooled_down(rel, f.now_unix)
                {
                    return O::RejectedRecently;
                }
            }
        }
    }
    if f.my_friend_count >= MAX_FRIENDS {
        return O::LimitReached;
    }
    O::Requested
}

/// 거절 유예가 지났는가 (순수).
///
/// 응답 시각이 없는 거절 행은 **유예를 걸지 않는다** — 데이터 결손 때문에 사용자가 영구히
/// 잠기면, 고칠 방법이 없는 상태가 된다(fail-open 이 맞는 드문 경우다).
pub fn rejection_cooled_down(rel: &FriendRelation, now_unix: i64) -> bool {
    let Some(at) = rel.responded_at else {
        return true;
    };
    now_unix.saturating_sub(at) >= FRIEND_REREQUEST_DAYS * 86_400
}

/// 두 회원 id 를 순서 무관하게 정규화한 키 (순수) — `chat_friends.pair_key` 의 값.
///
/// **UNIQUE 제약의 근거다.** 같은 두 사람 사이에 행이 둘 생기면 한쪽은 친구이고 한쪽은
/// 아닌 상태가 만들어진다. 응용이 먼저 확인하더라도 동시 요청은 DB 가 막아야 한다
/// (D-138 의 원칙: 경합은 DB 가 막는다).
pub fn pair_key(a: i64, b: i64) -> String {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    format!("{lo}:{hi}")
}

/// 요청을 수락/거절할 수 있는가 (순수).
///
/// **받은 요청만** 응답할 수 있다. 내가 보낸 요청을 내가 수락하면 상대의 동의 없이 친구가 되고,
/// 승인제를 둔 이유가 사라진다.
pub fn can_respond_to_request(rel: &FriendRelation) -> bool {
    rel.status == FriendStatus::Pending && !rel.outgoing
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000;

    fn days_ago(n: i64) -> i64 {
        NOW - n * 86_400
    }

    fn facts() -> FriendRequestFacts {
        FriendRequestFacts {
            me: 1,
            target: 2,
            existing: None,
            blocked: false,
            my_friend_count: 0,
            now_unix: NOW,
        }
    }

    fn rel(status: FriendStatus, outgoing: bool, responded_at: Option<i64>) -> FriendRelation {
        rel_with_streak(status, outgoing, responded_at, 0)
    }

    fn rel_with_streak(
        status: FriendStatus,
        outgoing: bool,
        responded_at: Option<i64>,
        reject_streak: i32,
    ) -> FriendRelation {
        FriendRelation { status, outgoing, responded_at, reject_streak }
    }

    #[test]
    fn you_cannot_befriend_yourself() {
        let f = FriendRequestFacts { target: 1, ..facts() };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::Self_);
    }

    #[test]
    fn a_first_request_stays_pending() {
        assert_eq!(friend_request_outcome(&facts()), FriendRequestOutcome::Requested);
    }

    #[test]
    fn crossing_requests_settle_immediately() {
        // 아니면 서로 요청해 놓고 둘 다 상대의 수락을 기다린다.
        let f = FriendRequestFacts {
            existing: Some(rel(FriendStatus::Pending, false, None)),
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::Accepted);
    }

    #[test]
    fn resending_my_own_request_changes_nothing() {
        let f = FriendRequestFacts {
            existing: Some(rel(FriendStatus::Pending, true, None)),
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::Requested);
    }

    #[test]
    fn already_friends_succeeds_without_changing_anything() {
        let f = FriendRequestFacts {
            existing: Some(rel(FriendStatus::Accepted, true, Some(days_ago(30)))),
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::AlreadyFriends);
    }

    #[test]
    fn a_block_beats_friendship() {
        let f = FriendRequestFacts { blocked: true, ..facts() };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::Blocked);
    }

    #[test]
    fn the_block_check_comes_before_the_limit_check() {
        // "친구가 꽉 찼습니다"가 차단 사실을 흘리면 안 된다 — 차단은 상대가 알아서는 안 되는
        // 정보다(알면 우회 계정을 만드는 신호가 된다).
        let f = FriendRequestFacts { blocked: true, my_friend_count: MAX_FRIENDS, ..facts() };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::Blocked);
    }

    #[test]
    fn a_single_rejection_does_not_block_re_requesting() {
        // D-226: 실수로 한 번(또는 두 번) 거절했을 수도 있다 — 패턴(연속 3번)이 보이기
        // 전에는 유예를 안 건다. `rejection_cooled_down` 을 아예 안 보므로 응답 직후라도 통과한다.
        let f = FriendRequestFacts {
            existing: Some(rel_with_streak(FriendStatus::Rejected, true, Some(days_ago(1)), 1)),
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::Requested);

        let f2 = FriendRequestFacts {
            existing: Some(rel_with_streak(FriendStatus::Rejected, true, Some(days_ago(1)), 2)),
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f2), FriendRequestOutcome::Requested);
    }

    #[test]
    fn a_third_consecutive_rejection_blocks_re_requesting() {
        // 연속 3번째부터 "패턴"으로 보고 유예를 건다 — 지우면 즉시 재요청이 가능해
        // 거절이 무의미해진다.
        let f = FriendRequestFacts {
            existing: Some(rel_with_streak(FriendStatus::Rejected, true, Some(days_ago(1)), 3)),
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::RejectedRecently);
    }

    #[test]
    fn after_the_cooldown_you_may_ask_again() {
        let f = FriendRequestFacts {
            existing: Some(rel_with_streak(
                FriendStatus::Rejected,
                true,
                Some(days_ago(FRIEND_REREQUEST_DAYS)),
                FRIEND_REJECT_STRIKES,
            )),
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::Requested);
    }

    #[test]
    fn the_one_who_rejected_may_ask_without_waiting() {
        // 내가 거절했던 상대에게 내가 요청하는 경우 — 마음이 바뀐 것이므로 유예가 없다.
        // 스트릭이 상한을 넘겨도(5) 무관하다는 것까지 확인한다 — 이 분기는 스트릭을 안 본다.
        let f = FriendRequestFacts {
            existing: Some(rel_with_streak(FriendStatus::Rejected, false, Some(NOW), 5)),
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::Requested);
    }

    #[test]
    fn a_rejection_row_without_a_timestamp_does_not_lock_anyone_out() {
        // 데이터 결손 때문에 영구히 잠기면 고칠 방법이 없는 상태가 된다.
        assert!(rejection_cooled_down(&rel(FriendStatus::Rejected, true, None), NOW));
    }

    #[test]
    fn a_clock_going_backwards_does_not_shorten_the_cooldown() {
        // saturating_sub 라 음수 경과가 되지 않는다.
        let future = rel(FriendStatus::Rejected, true, Some(NOW + 86_400));
        assert!(!rejection_cooled_down(&future, NOW));
    }

    #[test]
    fn the_friend_limit_is_enforced() {
        let f = FriendRequestFacts { my_friend_count: MAX_FRIENDS, ..facts() };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::LimitReached);
    }

    #[test]
    fn an_existing_relation_is_settled_before_the_limit_is_checked() {
        // 친구 수가 꽉 찼어도 **이미 친구인 사람**에게 요청하면 성공이어야 한다 —
        // 아니면 상한에 닿은 사용자가 기존 친구에게 "꽉 찼다"는 답을 받는다.
        let f = FriendRequestFacts {
            existing: Some(rel(FriendStatus::Accepted, true, Some(days_ago(30)))),
            my_friend_count: MAX_FRIENDS,
            ..facts()
        };
        assert_eq!(friend_request_outcome(&f), FriendRequestOutcome::AlreadyFriends);
    }

    #[test]
    fn pair_key_is_the_same_whichever_way_round_you_ask() {
        // 같은 두 사람 사이에 행이 둘 생기면 한쪽은 친구이고 한쪽은 아닌 상태가 만들어진다.
        assert_eq!(pair_key(1, 2), pair_key(2, 1));
        assert_eq!(pair_key(1, 2), "1:2");
        assert_eq!(pair_key(2, 1), "1:2");
        assert_ne!(pair_key(1, 2), pair_key(1, 3));
    }

    #[test]
    fn pair_key_does_not_confuse_ids_that_share_digits() {
        // "1:12" 와 "11:2" 가 구분되지 않으면 서로 다른 두 관계가 한 행을 다툰다.
        assert_ne!(pair_key(1, 12), pair_key(11, 2));
    }

    #[test]
    fn only_received_requests_can_be_answered() {
        // 내가 보낸 요청을 내가 수락하면 상대의 동의 없이 친구가 되고, 승인제가 무의미해진다.
        assert!(can_respond_to_request(&rel(FriendStatus::Pending, false, None)));
        assert!(!can_respond_to_request(&rel(FriendStatus::Pending, true, None)));
    }

    #[test]
    fn a_settled_relation_cannot_be_answered_again() {
        assert!(!can_respond_to_request(&rel(FriendStatus::Accepted, false, Some(NOW))));
        assert!(!can_respond_to_request(&rel(FriendStatus::Rejected, false, Some(NOW))));
    }
}
