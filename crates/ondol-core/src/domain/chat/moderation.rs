//! 신고 · 차단 (§11-3, D-198) — 무엇을 신고할 수 있고 차단이 무엇을 끊는가.
//!
//! 응용 포트는 `application/moderation_chat.rs`. 차단은 친구 관계를 해제하므로
//! [`block_verdict`] 가 그 파급까지 값으로 답한다 — 호출부가 잊지 않도록.
//!
//! 둘은 **짝으로 간다**: 신고만 있으면 처리될 때까지 계속 당하고, 차단만 있으면 가해자가
//! 다음 사람에게 간다.

/// 신고 스냅샷에 담는 앞뒤 메시지 수. 앱 `rules.ts::REPORT_SNAPSHOT_CONTEXT` 와 같은 값.
///
/// 이 숫자가 **프라이버시 경계**다: 크게 잡으면 관리자가 사적 대화를 넓게 읽게 되고,
/// 0 이면 맥락 없이 한 줄만 보고 판단해야 한다.
pub const REPORT_SNAPSHOT_CONTEXT: i64 = 5;

/// 신고 사유 — 스키마 CHECK 와 같은 집합·같은 순서(화면 정렬이 서버와 어긋나지 않게).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportReason {
    Spam,
    Abuse,
    Sexual,
    Illegal,
    Other,
}

impl ReportReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spam => "spam",
            Self::Abuse => "abuse",
            Self::Sexual => "sexual",
            Self::Illegal => "illegal",
            Self::Other => "other",
        }
    }
    /// 모르는 사유는 **거부한다**(`None`) — 임의로 `other` 로 바꾸면 사유 통계가 조용히 오염되고,
    /// 나중에 라벨로 쓸 때(D-136) 그 오염을 되돌릴 수 없다.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "spam" => Some(Self::Spam),
            "abuse" => Some(Self::Abuse),
            "sexual" => Some(Self::Sexual),
            "illegal" => Some(Self::Illegal),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

/// 이 메시지를 신고할 수 있는가 (순수) — 앱 `rules.ts::canReportMessage` 의 짝.
///
/// **삭제된 메시지도 신고할 수 있다.** 지우고 도망가는 것을 막는 것이 스냅샷의 목적이므로,
/// 삭제를 신고 차단 수단으로 쓸 수 있게 두면 안 된다.
/// 내 메시지는 신고 대상이 아니다 — 자기 신고는 큐를 오염시킬 뿐이다.
pub fn can_report_message(sender_id: Option<i64>, me: i64) -> bool {
    match sender_id {
        Some(id) => id != me,
        // 탈퇴 회원의 메시지(작성자 없음)는 신고해도 조치할 대상이 없다.
        None => false,
    }
}

/// 차단 상대의 메시지인가 (순수) — 앱 `rules.ts::isHiddenByBlock` 의 짝.
///
/// **지우지 않고 접는다**: 지워 버리면 대화 맥락에 구멍이 생겨 남은 사람들의 대화가 읽히지 않는다.
/// 이 판정은 **보여주는 쪽**의 일이라 서버는 목록에 그대로 실어 보내고, 접는 것은 화면이 한다 —
/// 서버가 빼 버리면 "펼쳐 보기"가 불가능해진다.
pub fn is_hidden_by_block(sender_id: Option<i64>, blocked_ids: &[i64]) -> bool {
    match sender_id {
        Some(id) => blocked_ids.contains(&id),
        None => false,
    }
}

/// 차단 상대와 direct 대화를 열 수 있는가 (순수) — 앱 `rules.ts::canOpenDirect` 의 짝.
///
/// **이미 같은 그룹에 있는 것은 막지 않는다** — 그룹 소속은 방장의 몫이고, 나는 메시지만
/// 안 보면 된다. 차단당한 사람을 그룹에서 내보내면 차단 사실이 그쪽에 드러난다.
pub fn can_open_direct(target_id: i64, blocked_ids: &[i64]) -> bool {
    !blocked_ids.contains(&target_id)
}

/// 차단이 기존 관계에 미치는 효과 (순수).
///
/// **차단하면 친구 관계가 해제된다.** 남겨 두면 "친구인데 메시지가 안 보이는" 상태가 되고,
/// 친구 목록에는 있는데 대화는 막힌 모순이 화면에 남는다.
///
/// 자기 자신은 차단할 수 없다 — 막지 않으면 자기 메시지가 자기 화면에서 접힌다.
#[derive(Debug, PartialEq, Eq)]
pub enum BlockVerdict {
    /// 차단하고, 친구 관계가 있으면 함께 지운다
    Block { unfriend: bool },
    Self_,
}

/// 차단 판정 (순수).
pub fn block_verdict(me: i64, target: i64, currently_friends: bool) -> BlockVerdict {
    if me == target {
        return BlockVerdict::Self_;
    }
    BlockVerdict::Block { unfriend: currently_friends }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deleted_message_can_still_be_reported() {
        // 지우고 도망가는 것을 막는 것이 스냅샷의 목적이다 — 삭제가 신고 차단 수단이 되면 안 된다.
        // (삭제 여부는 이 판정의 입력이 아니다. 그 사실 자체가 규칙이다.)
        assert!(can_report_message(Some(2), 1));
    }

    #[test]
    fn my_own_message_is_not_a_report_target() {
        // 자기 신고는 큐를 오염시킬 뿐이다.
        assert!(!can_report_message(Some(1), 1));
    }

    #[test]
    fn a_withdrawn_authors_message_has_nobody_to_act_against() {
        assert!(!can_report_message(None, 1));
    }

    #[test]
    fn only_known_report_reasons_are_accepted() {
        // 모르는 사유를 `other` 로 바꾸면 사유 통계가 조용히 오염되고, 나중에 라벨로 쓸 때
        // (D-136) 그 오염을 되돌릴 수 없다.
        assert_eq!(ReportReason::parse("spam"), Some(ReportReason::Spam));
        assert_eq!(ReportReason::parse("illegal"), Some(ReportReason::Illegal));
        assert_eq!(ReportReason::parse("SPAM"), None, "대소문자는 다른 값이다");
        assert_eq!(ReportReason::parse(""), None);
        assert_eq!(ReportReason::parse("없는사유"), None);
    }

    #[test]
    fn report_reasons_round_trip_through_their_strings() {
        // 스키마 CHECK 와 같은 집합이어야 한다 — 어긋나면 정상 신고가 DB 에서 거부된다.
        for r in [
            ReportReason::Spam,
            ReportReason::Abuse,
            ReportReason::Sexual,
            ReportReason::Illegal,
            ReportReason::Other,
        ] {
            assert_eq!(ReportReason::parse(r.as_str()), Some(r));
        }
    }

    #[test]
    fn blocked_senders_messages_are_folded_not_removed() {
        assert!(is_hidden_by_block(Some(2), &[2]));
        assert!(!is_hidden_by_block(Some(3), &[2]));
        // 탈퇴 회원의 메시지는 차단 판정 대상이 아니다(작성자가 없다).
        assert!(!is_hidden_by_block(None, &[2]));
    }

    #[test]
    fn a_direct_conversation_with_a_blocked_member_cannot_be_opened() {
        assert!(!can_open_direct(2, &[2]));
        assert!(can_open_direct(3, &[2]));
    }

    #[test]
    fn blocking_a_friend_also_ends_the_friendship() {
        // 남겨 두면 "친구인데 메시지가 안 보이는" 모순이 화면에 남는다.
        assert_eq!(block_verdict(1, 2, true), BlockVerdict::Block { unfriend: true });
        assert_eq!(block_verdict(1, 2, false), BlockVerdict::Block { unfriend: false });
    }

    #[test]
    fn you_cannot_block_yourself() {
        // 막지 않으면 자기 메시지가 자기 화면에서 접힌다.
        assert_eq!(block_verdict(1, 1, false), BlockVerdict::Self_);
    }

    const _: () = assert!(REPORT_SNAPSHOT_CONTEXT > 0 && REPORT_SNAPSHOT_CONTEXT <= 10);
}
