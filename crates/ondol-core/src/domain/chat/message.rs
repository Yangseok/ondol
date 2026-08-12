//! 메시지 (§11-4 2-1/2-2/2-4/2-11, D-199) — 전송 가능·삭제 권한·열람 범위·레이트리밋.
//!
//! 열람 범위는 **도메인이 자른다**(SQL 아님) — 판정이 두 곳에 살면 하나가 뒤처진다.

use super::*;

/// 전송 레이트리밋 창 (2-4) — 앱 `rules.ts::RATE_LIMITS` 와 같은 값.
///
/// **별도 카운터를 두지 않는다**: 메시지가 이미 테이블에 있으므로 창 안의 건수를 세면 그것이
/// 정확한 카운터다. 인스턴스가 늘어도 답이 갈리지 않는다 — D-179 의 함정을 애초에 만들지 않는다.
pub struct RateWindow {
    pub limit: i64,
    pub seconds: i64,
}

/// 10초에 20건 — 손으로 치는 속도를 한참 넘는다(붙여넣기 도배를 막는 창).
pub const RATE_BURST: RateWindow = RateWindow { limit: 20, seconds: 10 };
/// 1분에 60건 — 짧은 창을 피해 꾸준히 보내는 것을 막는다.
pub const RATE_SUSTAINED: RateWindow = RateWindow { limit: 60, seconds: 60 };

/// 두 창 중 하나라도 넘었는가 (순수).
///
/// 창을 둘 두는 이유: 짧은 창만 있으면 10초마다 19건씩 영원히 보낼 수 있고, 긴 창만 있으면
/// 1분 안에 60건을 1초에 쏟아부을 수 있다. 둘이 함께 있어야 두 형태가 다 막힌다.
pub fn rate_limited(count_in_burst: i64, count_in_minute: i64) -> bool {
    count_in_burst >= RATE_BURST.limit || count_in_minute >= RATE_SUSTAINED.limit
}

/// 보낼 수 있는 메시지인가 (순수) — 앱 `rules.ts::isSendable` 의 짝.
///
/// 본문 CHECK 이 0자를 허용하도록 완화되므로(첨부만 있는 메시지) **"둘 다 빈 메시지 금지"는
/// 도메인 규칙이다.** 스키마로는 표현할 수 없다 — 첨부는 다른 테이블에 있다.
pub fn is_sendable(content: &str, attachment_count: usize) -> bool {
    let trimmed = content.trim();
    if trimmed.chars().count() > MAX_CONTENT_LEN {
        return false;
    }
    !trimmed.is_empty() || attachment_count > 0
}

/// 이 대화에 쓸 수 있는가 (§11-5 공지 채널) — 앱 `rules.ts::canSendIn` 의 짝.
pub fn can_send_in(read_only: bool, my_role: Role) -> bool {
    !read_only || my_role == Role::Owner
}

/// 이 메시지를 지울 수 있는가 (2-2, 순수) — 앱 `rules.ts::canDeleteMessage` 의 짝.
///
/// 본인 또는 그룹 방장. **이미 지워진 메시지는 다시 지우지 않는다** — 두 번째 삭제가
/// `deleted_by` 를 덮으면 "누가 지웠는가"의 기록이 사라진다.
pub fn can_delete_message(
    sender_id: Option<i64>,
    already_deleted: bool,
    me: i64,
    my_role: Role,
) -> bool {
    if already_deleted {
        return false;
    }
    sender_id == Some(me) || my_role == Role::Owner
}

/// 가입 이전 메시지를 볼 수 있는가 (2-11, 순수) — 앱 `rules.ts::isWithinHistory` 의 짝.
///
/// 경계는 **포함**이다: 들어온 바로 그 순간의 메시지는 보인다. 초대되자마자 온 메시지가
/// 안 보이면 사용자는 대화가 비어 있다고 여긴다.
pub fn is_within_history(
    message_created_at: i64,
    visibility: HistoryVisibility,
    joined_at: i64,
) -> bool {
    match visibility {
        HistoryVisibility::All => true,
        HistoryVisibility::SinceJoin => message_created_at >= joined_at,
    }
}

/// 가입 이전 대화 열람 정책.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryVisibility {
    All,
    SinceJoin,
}

impl HistoryVisibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::SinceJoin => "since_join",
        }
    }
    /// 모르는 값은 **좁은 쪽**(`since_join`)으로 본다 — 열람 정책에서 모호함은
    /// 넓게 열지 말고 좁게 닫아야 한다(fail-closed).
    pub fn parse(raw: &str) -> Self {
        match raw {
            "all" => Self::All,
            _ => Self::SinceJoin,
        }
    }

    /// 종류별 기본값 — 사적 대화는 전부, 공개 채널은 가입 이후.
    ///
    /// **채널만 `since_join`** 이다: 누구나 들어올 수 있는 곳에서 가입 전 대화가 전부 열리면
    /// 참여가 곧 열람권이 된다. 초대로만 들어오는 대화는 초대한 쪽이 이미 그 판단을 했다.
    pub fn default_for(kind: Kind) -> Self {
        match kind {
            Kind::Direct | Kind::Group => Self::All,
            Kind::Channel => Self::SinceJoin,
        }
    }
}

/// 남의 업로드를 내 메시지에 붙일 수 있는가 (2-1, 순수).
///
/// 붙일 수 있으면 **남이 올린 파일을 내 이름으로 보낼 수 있다** — 업로더가 지웠다고 믿는
/// 파일이 다른 대화에 나타난다. 그리고 이미 다른 메시지에 붙은 첨부도 재사용할 수 없다.
pub fn can_attach(uploader_id: i64, me: i64, already_attached: bool) -> bool {
    uploader_id == me && !already_attached
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000;

    fn days_ago(n: i64) -> i64 {
        NOW - n * 86_400
    }

    #[test]
    fn an_attachment_only_message_is_sendable() {
        // 본문 CHECK 이 0자를 허용하므로 "둘 다 빈 메시지 금지"는 도메인의 일이다.
        assert!(is_sendable("", 1));
        assert!(is_sendable("   ", 1));
        assert!(!is_sendable("   ", 0), "둘 다 비면 보낼 수 없다");
        assert!(is_sendable("안녕", 0));
    }

    #[test]
    fn the_content_limit_is_counted_in_chars_like_the_schema() {
        // 바이트로 세면 한글이 4000자 한참 전에 거부돼 스키마 CHECK 와 어긋난다.
        assert!(is_sendable(&"가".repeat(MAX_CONTENT_LEN), 0));
        assert!(!is_sendable(&"가".repeat(MAX_CONTENT_LEN + 1), 0));
        // 첨부가 있어도 본문 상한은 지켜야 한다.
        assert!(!is_sendable(&"가".repeat(MAX_CONTENT_LEN + 1), 1));
    }

    #[test]
    fn only_the_owner_may_post_in_a_read_only_conversation() {
        assert!(!can_send_in(true, Role::Member));
        assert!(can_send_in(true, Role::Owner));
        assert!(can_send_in(false, Role::Member));
    }

    #[test]
    fn a_message_is_deleted_by_its_author_or_the_owner() {
        assert!(can_delete_message(Some(1), false, 1, Role::Member), "본인");
        assert!(!can_delete_message(Some(2), false, 1, Role::Member), "남의 메시지");
        assert!(can_delete_message(Some(2), false, 1, Role::Owner), "방장");
    }

    #[test]
    fn an_already_deleted_message_is_not_deleted_again() {
        // 두 번째 삭제가 `deleted_by` 를 덮으면 "누가 지웠는가"의 기록이 사라진다.
        assert!(!can_delete_message(Some(1), true, 1, Role::Owner));
    }

    #[test]
    fn a_withdrawn_authors_message_can_still_be_removed_by_the_owner() {
        // 작성자가 없으므로 본인 삭제는 불가능하지만, 방장은 대화를 관리할 수 있어야 한다.
        assert!(!can_delete_message(None, false, 1, Role::Member));
        assert!(can_delete_message(None, false, 1, Role::Owner));
    }

    #[test]
    fn history_visibility_all_shows_everything_before_i_joined() {
        assert!(is_within_history(days_ago(10), HistoryVisibility::All, days_ago(1)));
    }

    #[test]
    fn since_join_hides_what_happened_before_me_but_includes_the_boundary() {
        let joined = days_ago(1);
        assert!(!is_within_history(days_ago(10), HistoryVisibility::SinceJoin, joined));
        // 경계는 **포함**이다 — 초대되자마자 온 메시지가 안 보이면 대화가 비어 보인다.
        assert!(is_within_history(joined, HistoryVisibility::SinceJoin, joined));
        assert!(is_within_history(NOW, HistoryVisibility::SinceJoin, joined));
    }

    #[test]
    fn an_unknown_visibility_closes_rather_than_opens() {
        // 열람 정책에서 모호함은 넓게 열지 말고 좁게 닫아야 한다.
        assert_eq!(HistoryVisibility::parse("all"), HistoryVisibility::All);
        assert_eq!(HistoryVisibility::parse("since_join"), HistoryVisibility::SinceJoin);
        assert_eq!(HistoryVisibility::parse(""), HistoryVisibility::SinceJoin);
        assert_eq!(HistoryVisibility::parse("없는값"), HistoryVisibility::SinceJoin);
    }

    #[test]
    fn private_conversations_default_to_showing_everything() {
        assert_eq!(HistoryVisibility::default_for(Kind::Direct), HistoryVisibility::All);
        assert_eq!(HistoryVisibility::default_for(Kind::Group), HistoryVisibility::All);
    }

    #[test]
    fn two_rate_windows_are_needed_because_one_can_be_gamed() {
        // 짧은 창만 있으면 10초마다 19건씩 영원히 보낼 수 있고, 긴 창만 있으면
        // 1분 안의 60건을 1초에 쏟아부을 수 있다.
        assert!(!rate_limited(RATE_BURST.limit - 1, RATE_SUSTAINED.limit - 1));
        assert!(rate_limited(RATE_BURST.limit, 0), "짧은 창 초과");
        assert!(rate_limited(0, RATE_SUSTAINED.limit), "긴 창 초과");
    }

    #[test]
    fn you_cannot_attach_someone_elses_upload() {
        // 붙일 수 있으면 남이 올린 파일을 내 이름으로 보낼 수 있다.
        assert!(can_attach(1, 1, false));
        assert!(!can_attach(2, 1, false), "남의 업로드");
    }

    #[test]
    fn an_attachment_cannot_be_reused_in_a_second_message() {
        // 재사용을 허용하면 하나의 파일이 여러 대화에 나타나고, 삭제 범위가 흐려진다.
        assert!(!can_attach(1, 1, true));
    }

    #[test]
    fn only_channels_hide_history_from_newcomers_by_default() {
        assert_eq!(HistoryVisibility::default_for(Kind::Direct), HistoryVisibility::All);
        assert_eq!(HistoryVisibility::default_for(Kind::Group), HistoryVisibility::All);
        assert_eq!(
            HistoryVisibility::default_for(Kind::Channel),
            HistoryVisibility::SinceJoin
        );
    }

    const _: () = assert!(
        RATE_BURST.limit * RATE_SUSTAINED.seconds > RATE_SUSTAINED.limit * RATE_BURST.seconds
    );

    const _: () = assert!(RATE_BURST.limit < RATE_SUSTAINED.limit);
}
