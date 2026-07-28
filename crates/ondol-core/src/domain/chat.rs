//! 채팅 도메인 모델 (D-169, 기획 D-137) — 대화 구성·참여자 권한·읽음 진행의 순수 규칙.
//!
//! DB/HTTP 무의존. 여기 있는 규칙은 **핸들러가 아니라 이 파일이 정본**이다 (D-084):
//! "누가 초대할 수 있는가", "나간 방장의 자리는 누가 받는가", "무엇이 안읽음인가"를
//! SQL 조건문이나 if 문에 흩어두면 경로마다 답이 달라진다.

/// 메시지 본문 최대 길이(문자) — 스키마 CHECK(`chat_messages.content`)와 같은 값이어야 한다.
pub const MAX_CONTENT_LEN: usize = 4000;
/// 그룹명 최대 길이(문자) — 스키마 CHECK(`chat_conversations.title`)와 같은 값.
pub const MAX_TITLE_LEN: usize = 100;
/// 한 대화의 참여자 상한. 그룹 팬아웃(WS·푸시)이 참여자 수에 비례하므로 상한이 없으면
/// 메시지 한 건이 만드는 일이 무한정 커진다 (D-156 "상한 없는 증폭"과 같은 이유).
pub const MAX_PARTICIPANTS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 1:1 — 참여자 정확히 2명. 같은 두 사람의 direct 대화는 하나뿐이다.
    Direct,
    /// 그룹 — 방장(owner) 1명 + 멤버. 초대·내보내기가 가능하다.
    Group,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Direct => "direct",
            Kind::Group => "group",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "direct" => Some(Kind::Direct),
            "group" => Some(Kind::Group),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner,
    Member,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Member => "member",
        }
    }
    /// 모르는 값은 **가장 약한 권한**으로 읽는다 — 오타가 방장 권한을 주는 쪽이 훨씬 위험하다.
    pub fn parse(raw: &str) -> Self {
        if raw == "owner" {
            Role::Owner
        } else {
            Role::Member
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatError {
    EmptyContent,
    ContentTooLong,
    TitleTooLong,
    /// 대화에 속하지 않은 사람의 접근 — 조회·전송 모두 여기서 막힌다.
    NotParticipant,
    /// 그룹 방장만 할 수 있는 일(초대·내보내기)을 멤버가 시도했다.
    NotOwner,
    /// direct 는 참여자가 고정이다 — 초대도 내보내기도 없다.
    DirectHasFixedParticipants,
    /// direct 생성인데 상대가 정확히 1명이 아니다.
    DirectNeedsOnePeer,
    /// 그룹 생성인데 나 말고 아무도 없다.
    GroupNeedsPeer,
    TooManyParticipants,
    /// 나 자신과의 대화는 만들 수 없다.
    SelfConversation,
    /// 존재하지 않는(또는 탈퇴한) 회원을 참여자로 지정했다.
    UnknownParticipant,
}

/// 메시지 본문 — 트림 후 비어있지 않고 상한 이하.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Content(String);

impl Content {
    pub fn new(raw: &str) -> Result<Self, ChatError> {
        let t = raw.trim();
        if t.is_empty() {
            return Err(ChatError::EmptyContent);
        }
        if t.chars().count() > MAX_CONTENT_LEN {
            return Err(ChatError::ContentTooLong);
        }
        Ok(Content(t.to_string()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 그룹명 — 없어도 된다(클라이언트가 참여자 이름으로 대체 표시). direct 는 항상 빈 문자열.
pub fn normalize_title(kind: Kind, raw: &str) -> Result<String, ChatError> {
    if kind == Kind::Direct {
        return Ok(String::new());
    }
    let t = raw.trim();
    if t.chars().count() > MAX_TITLE_LEN {
        return Err(ChatError::TitleTooLong);
    }
    Ok(t.to_string())
}

/// 1:1 대화의 유일성 키 — 두 회원 id 를 정렬해 `"작은:큰"` 으로 만든다.
/// `chat_conversations.direct_key` UNIQUE 가 이 값을 받아 **경합까지** 막는다.
pub fn direct_key(a: i64, b: i64) -> String {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    format!("{lo}:{hi}")
}

/// 생성 요청의 참여자 목록을 정규화한다 — 나를 포함시키고, 중복을 제거하고, 정렬한다.
///
/// 반환값은 **대화에 들어갈 전체 인원**(나 포함)이다. 클라이언트가 나를 빼고 보내든
/// 넣어서 보내든 같은 결과가 되도록 여기서 흡수한다.
pub fn normalize_participants(
    kind: Kind,
    creator: i64,
    requested: &[i64],
) -> Result<Vec<i64>, ChatError> {
    let mut peers: Vec<i64> = requested
        .iter()
        .copied()
        .filter(|id| *id != creator && *id > 0)
        .collect();
    peers.sort_unstable();
    peers.dedup();

    match kind {
        Kind::Direct => {
            if peers.len() != 1 {
                // 상대가 0명이면 자기 자신과의 대화, 2명 이상이면 그건 그룹이다.
                return Err(if peers.is_empty() {
                    if requested.contains(&creator) {
                        ChatError::SelfConversation
                    } else {
                        ChatError::DirectNeedsOnePeer
                    }
                } else {
                    ChatError::DirectNeedsOnePeer
                });
            }
        }
        Kind::Group => {
            if peers.is_empty() {
                return Err(ChatError::GroupNeedsPeer);
            }
        }
    }
    if peers.len() + 1 > MAX_PARTICIPANTS {
        return Err(ChatError::TooManyParticipants);
    }
    let mut all = Vec::with_capacity(peers.len() + 1);
    all.push(creator);
    all.extend(peers);
    all.sort_unstable();
    Ok(all)
}

/// 초대 대상 정규화 — 이미 있는 사람과 중복을 걸러 **실제로 늘어나는 인원**만 남긴다.
/// 상한은 "기존 + 새로 들어올 사람" 합계로 판정한다.
pub fn normalize_invites(
    current: &[i64],
    requested: &[i64],
) -> Result<Vec<i64>, ChatError> {
    let mut add: Vec<i64> = requested
        .iter()
        .copied()
        .filter(|id| *id > 0 && !current.contains(id))
        .collect();
    add.sort_unstable();
    add.dedup();
    if current.len() + add.len() > MAX_PARTICIPANTS {
        return Err(ChatError::TooManyParticipants);
    }
    Ok(add)
}

/// 대화를 읽거나 메시지를 보낼 수 있는가 — 참여자인 것이 유일한 조건이다.
pub fn authorize_access(role: Option<Role>) -> Result<Role, ChatError> {
    role.ok_or(ChatError::NotParticipant)
}

/// 초대 권한 — 그룹의 방장만.
pub fn authorize_invite(kind: Kind, actor: Option<Role>) -> Result<(), ChatError> {
    let role = authorize_access(actor)?;
    if kind == Kind::Direct {
        return Err(ChatError::DirectHasFixedParticipants);
    }
    if role != Role::Owner {
        return Err(ChatError::NotOwner);
    }
    Ok(())
}

/// 참여자 제거의 두 가지 성격 — 스스로 나가는 것과 방장이 내보내는 것은 다른 일이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    Leave,
    Kick,
}

/// 제거 권한 — 본인은 언제든 나갈 수 있고, 남을 빼는 것은 그룹 방장만 할 수 있다.
///
/// direct 에서 상대를 빼는 것은 금지다(1:1 이 0:1 이 되면 대화가 아니다). 다만 **나가는 것**은
/// direct 에서도 허용한다 — 나갈 수 없는 대화는 차단 수단이 없다는 뜻이 된다.
pub fn authorize_removal(
    kind: Kind,
    actor: Option<Role>,
    actor_id: i64,
    target_id: i64,
) -> Result<Removal, ChatError> {
    let role = authorize_access(actor)?;
    if actor_id == target_id {
        return Ok(Removal::Leave);
    }
    if kind == Kind::Direct {
        return Err(ChatError::DirectHasFixedParticipants);
    }
    if role != Role::Owner {
        return Err(ChatError::NotOwner);
    }
    Ok(Removal::Kick)
}

/// 방장이 나갔을 때 자리를 물려받을 사람 — **가장 먼저 들어온 남은 참여자**.
///
/// 남은 사람이 없으면 `None`(빈 대화가 되며, 마지막 참여자가 나가면 대화도 정리된다).
/// 주인 없는 그룹을 허용하면 그 방은 영원히 초대도 정리도 못 하는 방이 된다.
pub fn successor_owner(remaining: &[(i64, i64)]) -> Option<i64> {
    remaining
        .iter()
        .min_by_key(|(user_id, joined_seq)| (*joined_seq, *user_id))
        .map(|(user_id, _)| *user_id)
}

/// 읽음 커서 전진 — **뒤로 가지 않는다**.
///
/// 읽음 처리는 순서가 뒤바뀐 재시도(오프라인 큐·재연결)로 옛 id 가 늦게 도착할 수 있다.
/// 그대로 쓰면 이미 읽은 대화가 다시 안읽음으로 살아난다.
pub fn advance_read(current: Option<i64>, up_to: i64) -> Option<i64> {
    match current {
        Some(c) if c >= up_to => Some(c),
        _ if up_to > 0 => Some(up_to),
        _ => current,
    }
}

/// 읽음 커서를 **실재하는 메시지**로 제한한다.
///
/// 클라이언트가 보낸 `up_to_message_id` 를 그대로 믿으면, 큰 수(`i64::MAX`)를 한 번 보내는
/// 것만으로 **앞으로 올 메시지까지 미리 읽음 처리**된다 — 그 대화는 영영 안읽음 배지가 뜨지
/// 않는다. 커서는 지금까지 존재하는 메시지 범위를 넘지 못한다.
pub fn clamp_read(up_to: i64, latest_message_id: Option<i64>) -> i64 {
    match latest_message_id {
        Some(latest) => up_to.min(latest),
        // 메시지가 하나도 없는 대화에서는 읽을 것도 없다.
        None => 0,
    }
}

/// 안읽음 판정 — 내 커서보다 뒤에 있고, 내가 보낸 것이 아닌 메시지.
///
/// 목록 조회는 이 규칙을 SQL COUNT 로 수행한다(대화당 전건 로딩은 불가능하므로).
/// 조건이 갈라지지 않도록 **SQL 은 이 함수를 그대로 옮긴 형태**여야 한다:
/// `id > COALESCE(last_read_message_id, 0) AND (sender_id IS NULL OR sender_id <> me)`
pub fn is_unread(last_read: Option<i64>, msg_id: i64, sender_id: Option<i64>, me: i64) -> bool {
    msg_id > last_read.unwrap_or(0) && sender_id != Some(me)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_trims_and_rejects_empty() {
        assert_eq!(Content::new("  안녕  ").unwrap().as_str(), "안녕");
        assert_eq!(Content::new("   ").unwrap_err(), ChatError::EmptyContent);
        assert_eq!(Content::new("\n\t").unwrap_err(), ChatError::EmptyContent);
    }

    #[test]
    fn content_length_is_counted_in_chars_not_bytes() {
        // 한글은 UTF-8 3바이트다. 바이트로 세면 4000자 한참 전에 거부돼 스키마 CHECK 와 어긋난다.
        let ok = "가".repeat(MAX_CONTENT_LEN);
        assert!(Content::new(&ok).is_ok());
        let too_long = "가".repeat(MAX_CONTENT_LEN + 1);
        assert_eq!(Content::new(&too_long).unwrap_err(), ChatError::ContentTooLong);
    }

    #[test]
    fn direct_key_is_order_independent() {
        assert_eq!(direct_key(7, 3), direct_key(3, 7));
        assert_eq!(direct_key(3, 7), "3:7");
    }

    #[test]
    fn direct_needs_exactly_one_peer() {
        assert_eq!(normalize_participants(Kind::Direct, 1, &[2]).unwrap(), vec![1, 2]);
        // 나를 함께 보내도 결과는 같다
        assert_eq!(normalize_participants(Kind::Direct, 1, &[1, 2]).unwrap(), vec![1, 2]);
        // 중복도 흡수한다
        assert_eq!(normalize_participants(Kind::Direct, 1, &[2, 2]).unwrap(), vec![1, 2]);
        assert_eq!(
            normalize_participants(Kind::Direct, 1, &[2, 3]).unwrap_err(),
            ChatError::DirectNeedsOnePeer
        );
        assert_eq!(
            normalize_participants(Kind::Direct, 1, &[1]).unwrap_err(),
            ChatError::SelfConversation
        );
    }

    #[test]
    fn group_needs_at_least_one_peer_and_respects_cap() {
        assert_eq!(normalize_participants(Kind::Group, 1, &[3, 2]).unwrap(), vec![1, 2, 3]);
        assert_eq!(
            normalize_participants(Kind::Group, 1, &[1]).unwrap_err(),
            ChatError::GroupNeedsPeer
        );
        let many: Vec<i64> = (2..=(MAX_PARTICIPANTS as i64 + 1)).collect();
        assert_eq!(
            normalize_participants(Kind::Group, 1, &many).unwrap_err(),
            ChatError::TooManyParticipants
        );
    }

    #[test]
    fn invites_drop_existing_members_and_duplicates() {
        assert_eq!(normalize_invites(&[1, 2], &[2, 3, 3, 4]).unwrap(), vec![3, 4]);
        // 전원이 이미 참여자면 실제로 늘어나는 인원은 없다(오류가 아니라 빈 목록).
        assert_eq!(normalize_invites(&[1, 2], &[1, 2]).unwrap(), Vec::<i64>::new());
    }

    #[test]
    fn invite_cap_counts_existing_participants() {
        let current: Vec<i64> = (1..=(MAX_PARTICIPANTS as i64)).collect();
        assert_eq!(
            normalize_invites(&current, &[9999]).unwrap_err(),
            ChatError::TooManyParticipants
        );
    }

    #[test]
    fn non_participant_cannot_access() {
        assert_eq!(authorize_access(None).unwrap_err(), ChatError::NotParticipant);
        assert_eq!(authorize_access(Some(Role::Member)).unwrap(), Role::Member);
    }

    #[test]
    fn only_group_owner_invites() {
        assert!(authorize_invite(Kind::Group, Some(Role::Owner)).is_ok());
        assert_eq!(
            authorize_invite(Kind::Group, Some(Role::Member)).unwrap_err(),
            ChatError::NotOwner
        );
        assert_eq!(
            authorize_invite(Kind::Direct, Some(Role::Owner)).unwrap_err(),
            ChatError::DirectHasFixedParticipants
        );
        assert_eq!(authorize_invite(Kind::Group, None).unwrap_err(), ChatError::NotParticipant);
    }

    #[test]
    fn anyone_can_leave_but_only_owner_kicks() {
        assert_eq!(
            authorize_removal(Kind::Group, Some(Role::Member), 5, 5).unwrap(),
            Removal::Leave
        );
        assert_eq!(
            authorize_removal(Kind::Group, Some(Role::Owner), 5, 9).unwrap(),
            Removal::Kick
        );
        assert_eq!(
            authorize_removal(Kind::Group, Some(Role::Member), 5, 9).unwrap_err(),
            ChatError::NotOwner
        );
        // 1:1 은 나가기만 가능하다 — 상대를 뺄 수는 없다.
        assert_eq!(
            authorize_removal(Kind::Direct, Some(Role::Member), 5, 5).unwrap(),
            Removal::Leave
        );
        assert_eq!(
            authorize_removal(Kind::Direct, Some(Role::Member), 5, 9).unwrap_err(),
            ChatError::DirectHasFixedParticipants
        );
    }

    #[test]
    fn ownership_passes_to_earliest_joined() {
        // (user_id, joined_seq)
        assert_eq!(successor_owner(&[(9, 30), (4, 10), (7, 20)]), Some(4));
        // 동시 가입이면 id 로 안정적으로 결정한다(비결정적 승계 금지).
        assert_eq!(successor_owner(&[(9, 10), (4, 10)]), Some(4));
        assert_eq!(successor_owner(&[]), None);
    }

    #[test]
    fn read_cursor_never_moves_backwards() {
        assert_eq!(advance_read(Some(10), 20), Some(20));
        assert_eq!(advance_read(Some(20), 10), Some(20)); // 늦게 도착한 옛 확인
        assert_eq!(advance_read(None, 5), Some(5));
        assert_eq!(advance_read(None, 0), None);
    }

    #[test]
    fn read_cursor_cannot_run_ahead_of_existing_messages() {
        assert_eq!(clamp_read(i64::MAX, Some(42)), 42);
        assert_eq!(clamp_read(10, Some(42)), 10);
        assert_eq!(clamp_read(10, None), 0);
    }

    #[test]
    fn unread_excludes_my_own_and_already_read() {
        assert!(is_unread(Some(10), 11, Some(2), 1));
        assert!(!is_unread(Some(10), 10, Some(2), 1)); // 이미 읽음
        assert!(!is_unread(Some(10), 11, Some(1), 1)); // 내가 보낸 것
        assert!(is_unread(None, 1, Some(2), 1)); // 커서 없음 = 전부 안읽음
        assert!(is_unread(None, 1, None, 1)); // 탈퇴 회원의 메시지도 안읽음이다
    }

    #[test]
    fn unknown_role_is_read_as_member() {
        assert_eq!(Role::parse("owner"), Role::Owner);
        assert_eq!(Role::parse("Owner"), Role::Member);
        assert_eq!(Role::parse(""), Role::Member);
    }

    #[test]
    fn title_is_empty_for_direct_and_bounded_for_group() {
        assert_eq!(normalize_title(Kind::Direct, "무시된다").unwrap(), "");
        assert_eq!(normalize_title(Kind::Group, "  팀방  ").unwrap(), "팀방");
        assert_eq!(
            normalize_title(Kind::Group, &"가".repeat(MAX_TITLE_LEN + 1)).unwrap_err(),
            ChatError::TitleTooLong
        );
    }
}
