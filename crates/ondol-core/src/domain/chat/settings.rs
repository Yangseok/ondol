//! 대화별 설정 (§11-4 2-6, D-200) — 음소거·고정·숨김. **셋 다 시각이지 불리언이 아니다.**
//!
//! 시각 비교라 음소거는 스스로 풀리고(워커가 비우는 방식이면 워커가 멈춘 동안 계속 꺼져 있다),
//! 숨김은 "숨긴 뒤로 새 메시지가 없었는가"라 조건이 저절로 풀린다.
//!
//! **참여자 행에 산다**: 사람마다 다른 값이다. 대화 행에 두면 한 사람이 고정하면 모두에게
//! 고정되고, 한 사람이 알림을 끄면 모두가 못 받는다.

use super::*;

/// 나에게만 해당하는 대화 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct MySettings {
    /// 이 시각까지 알림을 받지 않는다 (unix secs). `None` = 알림 켬.
    pub muted_until: Option<i64>,
    pub pinned_at: Option<i64>,
    pub hidden_at: Option<i64>,
}

/// 알림을 끌 수 있는 기간(시간) — 앱 `rules.ts::MUTE_DURATIONS` 와 같은 집합.
/// `None` 은 무기한(먼 미래 시각으로 저장한다).
pub const MUTE_DURATIONS_HOURS: [Option<i64>; 4] = [Some(1), Some(8), Some(24 * 7), None];

/// 무기한 음소거를 표현하는 미래 거리(초) — 100년.
///
/// `NULL` 로 무기한을 표현하지 않는 이유: `NULL` 은 이미 "알림 켬"의 뜻이다. 한 컬럼에 두
/// 가지 뜻을 담으면 판정이 "값이 있는가"와 "시각이 지났는가" 둘로 갈린다.
pub const MUTE_FOREVER_SECS: i64 = 100 * 365 * 86_400;

/// 지금 알림이 꺼져 있는가 (순수) — 앱 `rules.ts::isMuted` 의 짝.
///
/// **시각 비교라 별도의 해제 작업이 필요 없다.** 기간이 지나면 스스로 풀린다 —
/// 워커가 돌며 값을 비우는 방식이면 워커가 멈춘 동안 알림이 계속 꺼져 있다.
pub fn is_muted(s: &MySettings, now_unix: i64) -> bool {
    s.muted_until.is_some_and(|until| until > now_unix)
}

/// 목록에서 감출 대화인가 (순수) — 앱 `rules.ts::isHiddenFromList` 의 짝.
///
/// **숨김은 나가기와 다르다**: 대화에서 빠지는 것이 아니라 목록에서 잠시 치우는 것이고,
/// **새 메시지가 오면 돌아온다.** 그래서 판정이 "숨겼는가"가 아니라
/// "숨긴 뒤로 새 메시지가 없었는가"다.
///
/// 값을 비우는 방식(새 메시지가 올 때 UPDATE)이 아니라 비교로 판정하는 이유: 비우려면
/// 메시지마다 모든 참여자의 행을 고쳐야 하고, 그건 메시지 한 건이 만드는 일을 참여자 수에
/// 비례하게 만든다(D-156 의 함정).
pub fn is_hidden_from_list(s: &MySettings, last_message_at: Option<i64>) -> bool {
    let Some(hidden) = s.hidden_at else {
        return false;
    };
    match last_message_at {
        // 메시지가 하나도 없으면 숨긴 상태가 유지된다.
        None => true,
        Some(at) => at <= hidden,
    }
}

/// 목록 정렬 키 (순수) — **고정이 먼저, 그다음 최근 활동순**.
///
/// 고정끼리는 **나중에 고정한 것이 위**다(가장 최근 의도를 존중한다).
/// 서버 쿼리와 앱 `rules.ts::sortConversations` 가 같은 순서를 내야 한다 —
/// 어긋나면 새로고침할 때마다 목록 순서가 바뀐다.
pub fn list_sort_key(s: &MySettings, updated_at: i64) -> (i64, i64) {
    // 고정된 것은 첫 키가 1 이라 앞에 온다. 두 번째 키는 고정 시각(또는 활동 시각)이고
    // 내림차순으로 쓰므로 최근이 위다.
    match s.pinned_at {
        Some(at) => (1, at),
        None => (0, updated_at),
    }
}

/// 대화 제목을 바꿀 수 있는가 (§11-4 2-3, 순수).
///
/// **1:1 은 제목이 없다** — 상대 이름으로 그리므로 바꿀 대상이 없다. 그룹·채널은 방장만.
pub fn can_rename(kind: Kind, my_role: Role) -> bool {
    match kind {
        Kind::Direct => false,
        Kind::Group | Kind::Channel => my_role == Role::Owner,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000;

    fn settings() -> MySettings {
        MySettings::default()
    }

    #[test]
    fn muting_expires_by_itself_because_the_check_compares_times() {
        // 워커가 값을 비우는 방식이면 워커가 멈춘 동안 알림이 계속 꺼져 있다.
        let s = MySettings { muted_until: Some(NOW + 3_600), ..settings() };
        assert!(is_muted(&s, NOW));
        assert!(!is_muted(&s, NOW + 3_600), "경계에서 풀린다");
        assert!(!is_muted(&s, NOW + 7_200));
    }

    #[test]
    fn no_mute_time_means_notifications_are_on() {
        assert!(!is_muted(&settings(), NOW));
    }

    #[test]
    fn forever_is_a_far_future_time_not_a_null() {
        // NULL 은 이미 "알림 켬"의 뜻이다 — 한 컬럼에 두 뜻을 담으면 판정이 둘로 갈린다.
        let s = MySettings { muted_until: Some(NOW + MUTE_FOREVER_SECS), ..settings() };
        assert!(is_muted(&s, NOW));
        assert!(is_muted(&s, NOW + 10 * 365 * 86_400), "10년 뒤에도 꺼져 있다");
    }

    #[test]
    fn hiding_ends_when_a_new_message_arrives() {
        // 숨김은 나가기와 다르다 — 새 메시지가 오면 목록에 돌아온다.
        let s = MySettings { hidden_at: Some(NOW), ..settings() };
        assert!(is_hidden_from_list(&s, Some(NOW - 10)), "숨긴 뒤로 새 메시지가 없다");
        assert!(is_hidden_from_list(&s, Some(NOW)), "같은 시각은 새 메시지가 아니다");
        assert!(!is_hidden_from_list(&s, Some(NOW + 1)), "새 메시지가 오면 돌아온다");
    }

    #[test]
    fn a_conversation_with_no_messages_stays_hidden() {
        let s = MySettings { hidden_at: Some(NOW), ..settings() };
        assert!(is_hidden_from_list(&s, None));
    }

    #[test]
    fn a_conversation_that_was_never_hidden_is_always_listed() {
        assert!(!is_hidden_from_list(&settings(), None));
        assert!(!is_hidden_from_list(&settings(), Some(NOW)));
    }

    #[test]
    fn pinned_conversations_sort_above_everything_else() {
        let pinned = MySettings { pinned_at: Some(NOW - 86_400), ..settings() };
        let plain = settings();
        // 고정은 **아무리 오래됐어도** 최근 활동한 대화보다 위다.
        assert!(list_sort_key(&pinned, NOW - 86_400) > list_sort_key(&plain, NOW));
    }

    #[test]
    fn among_pinned_the_most_recently_pinned_wins() {
        // 가장 최근 의도를 존중한다.
        let older = MySettings { pinned_at: Some(NOW - 100), ..settings() };
        let newer = MySettings { pinned_at: Some(NOW), ..settings() };
        assert!(list_sort_key(&newer, 0) > list_sort_key(&older, 0));
    }

    #[test]
    fn unpinned_conversations_sort_by_recent_activity() {
        let a = settings();
        assert!(list_sort_key(&a, NOW) > list_sort_key(&a, NOW - 100));
    }

    #[test]
    fn a_direct_conversation_has_no_title_to_rename() {
        // 상대 이름으로 그리므로 바꿀 대상이 없다.
        assert!(!can_rename(Kind::Direct, Role::Owner));
        assert!(!can_rename(Kind::Direct, Role::Member));
    }

    #[test]
    fn only_the_owner_renames_a_group() {
        assert!(can_rename(Kind::Group, Role::Owner));
        assert!(!can_rename(Kind::Group, Role::Member));
    }

    #[test]
    fn a_channel_owner_still_invites_and_kicks() {
        assert!(authorize_invite(Kind::Channel, Some(Role::Owner)).is_ok());
        assert_eq!(
            authorize_invite(Kind::Channel, Some(Role::Member)).unwrap_err(),
            ChatError::NotOwner
        );
        assert_eq!(
            authorize_removal(Kind::Channel, Some(Role::Owner), 1, 2).unwrap(),
            Removal::Kick
        );
        assert!(can_rename(Kind::Channel, Role::Owner));
    }
}
