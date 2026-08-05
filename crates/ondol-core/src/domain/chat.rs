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
    /// 공개 채널 (§11-5) — **스스로 들어온다**. 디렉터리에서 찾거나 초대 링크로 참여하고,
    /// 참여자 상한이 없으며, 공지형(`read_only`)이면 방장만 쓴다.
    Channel,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Direct => "direct",
            Kind::Group => "group",
            Kind::Channel => "channel",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "direct" => Some(Kind::Direct),
            "group" => Some(Kind::Group),
            "channel" => Some(Kind::Channel),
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
    /// 공지 채널에서 멤버가 쓰려 했다 (§11-5).
    ReadOnly,
    /// 전송 창을 넘었다 (§11-4 2-4).
    RateLimited,
    /// 대상이 없다 — 또는 **참여하지 않은 대화의 것이라 없는 것으로 답한다**.
    NotFound,
    /// 할 권한이 없다(남의 메시지 삭제 등).
    Forbidden,
    /// 채널은 이름이 있어야 한다 (§11-5) — 디렉터리에서 찾는 수단이 이름뿐이다.
    TitleRequired,
    /// 공개 채널에는 주소(slug)가 있어야 하고, 비공개 대화에는 없어야 한다.
    SlugRequired,
    /// 주소 형식이 규칙에 맞지 않는다.
    InvalidSlug,
    /// 이미 쓰이고 있는 주소.
    SlugTaken,
    /// 초대 링크를 지금 쓸 수 없다 — 만료·폐기·상한 초과를 **구분하지 않는다**.
    InviteUnusable,
    /// 링크를 여는 것 자체가 막혔다 — 차단이 링크보다 세다 (§11-3 우선).
    BlockedFromConversation,
    /// 스스로 들어갈 수 없는 대화다(비공개 그룹·1:1).
    NotJoinable,
    /// 공개 채널 생성에 필요한 회원 레벨에 못 미친다 (§16-2, ROADMAP D-201 잔여).
    ChannelLevelTooLow,
    /// 방 정원을 2 미만으로 요청했다 (§16-3-A) — 혼자만 들어가는 "방"은 모순이다.
    CapacityTooLow,
    /// 방 정원을 상한의 상한(`MAX_PARTICIPANTS`)보다 크게 요청했다.
    CapacityTooHigh,
    /// 비밀번호가 걸린 방인데 입장 시 비밀번호를 안 보냈다.
    PasswordRequired,
    /// 보낸 비밀번호가 틀렸다.
    WrongPassword,
    /// 방 비밀번호가 너무 짧다.
    PasswordTooShort,
    /// 방 비밀번호가 너무 길다.
    PasswordTooLong,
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

/// 대화명 정규화.
///
/// 종류마다 다르다 — **채널만 이름을 요구한다**: 그룹은 참여자 이름으로 대신 그릴 수 있지만
/// (서로 아는 사람들이다), 디렉터리에서 처음 만나는 채널은 이름 말고 알아볼 단서가 없다.
pub fn normalize_title(kind: Kind, raw: &str) -> Result<String, ChatError> {
    if kind == Kind::Direct {
        return Ok(String::new());
    }
    let t = raw.trim();
    if t.chars().count() > MAX_TITLE_LEN {
        return Err(ChatError::TitleTooLong);
    }
    if kind == Kind::Channel && t.is_empty() {
        return Err(ChatError::TitleRequired);
    }
    Ok(t.to_string())
}

/// 대화 공개 범위 (§11-5).
///
/// `Default` 가 **Private** 인 것이 규칙이다: 값을 안 채우고 만든 대화가 공개되면 안 된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility {
    /// 초대받은 사람만 — 목록에도 나타나지 않는다.
    #[default]
    Private,
    /// 디렉터리에서 찾아 누구나 들어온다.
    Public,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }
    /// 모르는 값은 **닫힌 쪽**으로 읽는다 — 오타가 대화를 공개하는 쪽이 훨씬 위험하다.
    pub fn parse(raw: &str) -> Self {
        match raw {
            "public" => Self::Public,
            _ => Self::Private,
        }
    }
}

/// 공개 채널 주소의 길이 한계 — URL 로 다니는 값이라 짧고, 사람이 읽을 만큼은 길다.
pub const SLUG_MIN_LEN: usize = 3;
pub const SLUG_MAX_LEN: usize = 30;

/// 주소 정규화 (순수).
///
/// 소문자 영숫자와 하이픈만 남긴다. 대소문자를 허용하면 `News` 와 `news` 가 **다른 채널**이
/// 되어, 링크를 옮겨 적는 사이에 엉뚱한 곳으로 간다. 유니코드를 허용하면 눈으로 구별되지 않는
/// 글자로 남의 채널을 흉내 낼 수 있다.
pub fn normalize_slug(raw: &str) -> Result<String, ChatError> {
    let s = raw.trim().to_ascii_lowercase();
    let ok = s.len() >= SLUG_MIN_LEN
        && s.len() <= SLUG_MAX_LEN
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        // 하이픈으로 시작·끝나면 눈으로 경계가 보이지 않아 흉내 내기 쉬워진다.
        && !s.starts_with('-')
        && !s.ends_with('-');
    if ok { Ok(s) } else { Err(ChatError::InvalidSlug) }
}

/// 방 비밀번호 길이 한계 (§16-3-A). 계정 비밀번호가 아니라 **방 입장 확인**이라 짧아도
/// 된다 — 4자는 무차별 대입에 약하지만, 여기서 지키는 것은 "우연히 들어오는 것"이지
/// "작정하고 뚫는 것"이 아니다(작정한 시도는 레이트리밋이 막는다, 인프라 계층).
pub const ROOM_PASSWORD_MIN_LEN: usize = 4;
pub const ROOM_PASSWORD_MAX_LEN: usize = 64;

/// 방 비밀번호 형식 검증 (순수) — 해시는 하지 않는다(그건 async 라 인프라 몫이다, `pwhash`).
///
/// 빈 문자열/제거는 "비밀번호 없음"(자유 입장)과 다른 뜻이라 호출부가 `Option` 바깥 껍질로
/// 구분한다 — 이 함수는 **비밀번호를 걸겠다고 이미 결정된** 경우에만 불린다.
pub fn normalize_room_password(raw: &str) -> Result<String, ChatError> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if len < ROOM_PASSWORD_MIN_LEN {
        return Err(ChatError::PasswordTooShort);
    }
    if len > ROOM_PASSWORD_MAX_LEN {
        return Err(ChatError::PasswordTooLong);
    }
    Ok(trimmed.to_string())
}

/// 공개 범위와 주소는 **짝이다** (순수).
///
/// 공개인데 주소가 없으면 디렉터리에서 눌러도 갈 곳이 없고, 비공개인데 주소가 있으면
/// 주소를 아는 사람이 비공개 대화를 지목할 수 있게 된다.
pub fn normalize_visibility(
    kind: Kind,
    visibility: Visibility,
    raw_slug: &str,
) -> Result<(Visibility, Option<String>), ChatError> {
    // 채널이 아닌 대화는 공개할 수 없다 — 1:1 과 그룹은 초대로만 사람이 들어오는 곳이다.
    let visibility = match kind {
        Kind::Channel => visibility,
        _ => Visibility::Private,
    };
    match visibility {
        Visibility::Public => {
            if raw_slug.trim().is_empty() {
                return Err(ChatError::SlugRequired);
            }
            Ok((visibility, Some(normalize_slug(raw_slug)?)))
        }
        Visibility::Private => Ok((visibility, None)),
    }
}

/// 공개 채널 생성은 회원 레벨 문턱을 넘어야 한다 (§16-2, ROADMAP D-201 잔여) — 채널만
/// 스스로 디렉터리에 열려 스팸 노출 표면이 생긴다. 그룹·1:1 은 초대로만 사람이 들어오니
/// 문턱이 없다(문턱을 걸면 서로 아는 두 사람의 대화까지 막힌다).
pub fn ensure_channel_level(kind: Kind, actor_level: i64, min_level: i64) -> Result<(), ChatError> {
    if kind == Kind::Channel && actor_level < min_level {
        return Err(ChatError::ChannelLevelTooLow);
    }
    Ok(())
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
///
/// `custom_cap` 은 방장이 정한 정원(§16-3-A) — direct·group 생성 경로는 항상 `None` 을
/// 넘긴다(그 둘은 정원을 정하지 않는다). channel 은 애초에 혼자 시작해 여기서는 사실상
/// 항상 통과하지만, 시그니처를 하나로 두어 `can_admit_participant` 를 부르는 곳이 갈리지
/// 않게 한다.
pub fn normalize_participants(
    kind: Kind,
    creator: i64,
    requested: &[i64],
    custom_cap: Option<i64>,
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
        // **채널은 혼자 시작한다** — 사람은 나중에 스스로 들어온다. 그룹처럼 상대를
        // 요구하면 아무도 모르는 채널을 열 수 없고, 그건 공개 채널의 목적과 반대다.
        Kind::Channel => {}
    }
    if !can_admit_participant(0, peers.len(), custom_cap) {
        return Err(ChatError::TooManyParticipants);
    }
    let mut all = Vec::with_capacity(peers.len() + 1);
    all.push(creator);
    all.extend(peers);
    all.sort_unstable();
    Ok(all)
}

/// 방의 유효 정원(§16-3-A) — `custom_cap`(방장이 정한 값)과 `MAX_PARTICIPANTS`(상한의
/// 상한) 중 더 작은 쪽. `custom_cap` 이 없거나 0 이하면 전역 기본을 그대로 쓴다.
///
/// 커스텀 값이 상한의 상한을 넘어 저장되는 일은 `normalize_capacity` 가 생성·수정
/// 시점에 막지만, 혹시 모를 결손 데이터에도 안전하도록 여기서 한 번 더 자른다.
pub fn effective_capacity(custom_cap: Option<i64>) -> usize {
    match custom_cap {
        Some(c) if c > 0 => (c as usize).min(MAX_PARTICIPANTS),
        _ => MAX_PARTICIPANTS,
    }
}

/// 방장이 요청한 정원을 검증한다(§16-3-A). `None`(무제한 → 전역 기본)은 항상 허용하지만,
/// **명시적으로 값을 보냈다면** 상식적인 범위여야 한다 — 1명짜리 "방"은 모순이고(자기
/// 자신만 들어가는 방을 만들 이유가 없다), 상한의 상한을 넘는 값은 `effective_capacity`가
/// 어차피 잘라내므로 그 사실을 조용히 숨기지 않고 여기서 먼저 알려준다.
pub fn normalize_capacity(requested: Option<i64>) -> Result<Option<i64>, ChatError> {
    match requested {
        None => Ok(None),
        Some(c) if c < 2 => Err(ChatError::CapacityTooLow),
        Some(c) if c > MAX_PARTICIPANTS as i64 => Err(ChatError::CapacityTooHigh),
        Some(c) => Ok(Some(c)),
    }
}

/// 참여자를 더 받을 수 있는가 (순수) — 앱 `rules.ts::canAdmitParticipant` 의 짝.
///
/// 예전엔 공개 채널에 상한을 아예 안 걸었다(§11-5 최초 결정, D-156의 팬아웃 우려 때문에
/// direct·group 만 막았다). 이제 방장이 채널 정원을 직접 정할 수 있게 되면서(D-219,
/// §16-3-A) 채널도 이 규칙을 함께 탄다 — `custom_cap` 을 안 정하면 지금까지와 동일하게
/// `MAX_PARTICIPANTS`(100)가 상한이라 기존 채널의 동작은 바뀌지 않는다.
pub fn can_admit_participant(current: usize, adding: usize, custom_cap: Option<i64>) -> bool {
    current + adding < effective_capacity(custom_cap)
}

/// 초대 대상 정규화 — 이미 있는 사람과 중복을 걸러 **실제로 늘어나는 인원**만 남긴다.
/// 상한은 "기존 + 새로 들어올 사람" 합계로 판정한다. `custom_cap` 은 이 대화에 **이미
/// 저장돼 있는** 정원(호출부가 조회해 넘긴다) — 여기서 새로 검증하지 않는다.
pub fn normalize_invites(
    current: &[i64],
    requested: &[i64],
    custom_cap: Option<i64>,
) -> Result<Vec<i64>, ChatError> {
    let mut add: Vec<i64> = requested
        .iter()
        .copied()
        .filter(|id| *id > 0 && !current.contains(id))
        .collect();
    add.sort_unstable();
    add.dedup();
    // `current` 는 나를 포함한 기존 전원이라 여기서는 +1 을 빼고 센다.
    if !can_admit_participant(current.len().saturating_sub(1), add.len(), custom_cap) {
        return Err(ChatError::TooManyParticipants);
    }
    Ok(add)
}

/// 대화를 읽거나 메시지를 보낼 수 있는가 — 참여자인 것이 유일한 조건이다.
pub fn authorize_access(role: Option<Role>) -> Result<Role, ChatError> {
    role.ok_or(ChatError::NotParticipant)
}

/// 초대 권한 — 그룹·채널의 방장만.
pub fn authorize_invite(kind: Kind, actor: Option<Role>) -> Result<(), ChatError> {
    let role = authorize_access(actor)?;
    match kind {
        Kind::Direct => return Err(ChatError::DirectHasFixedParticipants),
        // 채널도 방장만 초대한다. 아무나 남을 끌어들이면 채널이 스팸 통로가 된다 —
        // 스스로 들어오는 것(join)과 남을 넣는 것(invite)은 다른 일이다.
        Kind::Group | Kind::Channel => {}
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
    match kind {
        Kind::Direct => return Err(ChatError::DirectHasFixedParticipants),
        // 채널에서도 방장은 내보낼 수 있다 — 스스로 들어온 곳이라고 해서 나가게 할
        // 수단이 없으면, 채널에는 조정 수단이 아예 없다는 뜻이 된다.
        Kind::Group | Kind::Channel => {}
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

// ───────────────────────────── 친구 (§11-2) ─────────────────────────────
//
// **관계는 행 하나다** — 양방향으로 미러링하지 않는다. 두 행으로 두면 수락·거절·차단이
// 두 곳을 고쳐야 하고, 한쪽만 고쳐지는 순간 "나는 친구인데 상대는 아니다"가 생긴다.
// 방향은 `requester_id` 가 갖고, 조회하는 쪽이 자기 기준으로 해석한다.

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

// ───────────────────────── 신고 · 차단 (§11-3) ─────────────────────────
//
// 둘은 **짝으로 간다**: 신고만 있으면 처리될 때까지 계속 당하고, 차단만 있으면 가해자가
// 다음 사람에게 간다.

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

// ───────────── 대화방 기능 — 메시지 (§11-4 2-1/2-2/2-4/2-11) ─────────────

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

// ───────────── 대화별 설정 (§11-4 2-6) ─────────────
//
// **참여자 행에 산다**: 사람마다 다른 값이다. 대화 행에 두면 한 사람이 고정하면 모두에게
// 고정되고, 한 사람이 알림을 끄면 모두가 못 받는다.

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

// ─────────────────── 초대 링크 · 공개 채널 (§11-5) ───────────────────

/// 초대 링크 기본 유효기간(일) — 앱 `rules.ts::INVITE_DEFAULT_TTL_DAYS` 와 같은 값.
pub const INVITE_DEFAULT_TTL_DAYS: i64 = 7;
/// 유효기간 상한(일). 상한이 없으면 "100년"으로 사실상 무기한 링크가 만들어져,
/// `expires_at NOT NULL` 이 지키려던 것이 무의미해진다.
pub const INVITE_MAX_TTL_DAYS: i64 = 90;

/// 링크 코드 바이트 수 — base64url 로 22자가 된다. 128bit 은 추측이 불가능한 범위다.
pub const INVITE_CODE_BYTES: usize = 16;

/// 요청받은 유효기간을 허용 범위로 (순수). 0 이하는 기본값으로 본다.
pub fn clamp_invite_ttl(requested_days: Option<i64>) -> i64 {
    match requested_days {
        Some(d) if d > 0 => d.min(INVITE_MAX_TTL_DAYS),
        _ => INVITE_DEFAULT_TTL_DAYS,
    }
}

/// 링크 판정에 필요한 사실들 — 앱 `rules.ts::InviteState` 의 짝.
#[derive(Debug, Clone, Copy)]
pub struct InviteState {
    pub expires_at: i64,
    pub max_uses: Option<i32>,
    pub used_count: i32,
    pub revoked_at: Option<i64>,
}

/// 이 링크를 지금 쓸 수 있는가 (순수) — 앱 `rules.ts::inviteUsable` 의 짝.
///
/// 만료는 **경계에서 이미 닫혀 있다**(`<=`): 만료 시각을 "아직 유효한 마지막 순간"으로 두면
/// 화면이 "만료됨"을 그리는 동안에도 서버는 받아 준다.
pub fn invite_usable(inv: &InviteState, now: i64) -> bool {
    if inv.revoked_at.is_some() {
        return false;
    }
    if inv.expires_at <= now {
        return false;
    }
    match inv.max_uses {
        Some(max) => inv.used_count < max,
        None => true,
    }
}

/// 링크로 들어갈 수 있는가 (순수) — 앱 `rules.ts::canAcceptInvite` 의 짝.
///
/// **차단이 링크보다 세다** (§11-3 우선). 방장이 차단한 사람은 링크를 손에 넣어도 못 들어온다 —
/// 그러지 않으면 차단당한 사람이 링크 하나로 차단을 무효화한다.
///
/// 서버의 **수락 경로는 이 함수를 쓰지 않는다**: 만료·폐기·상한의 판정은 어댑터의 한 문장이
/// 원자적으로 내리고(중복해 두면 앞의 검사가 시험되지 않은 채 남는다), 차단만 응용이 본다.
/// 여기는 **미리보기와 앱 화면의 명세**다 — 세 사유의 규칙이 어디에 있는지를 이 한 곳이 말한다.
pub fn can_accept_invite(
    inv: &InviteState,
    now: i64,
    blocked_by_owner: bool,
) -> Result<(), ChatError> {
    if blocked_by_owner {
        // **거부 사유를 나누지 않는다**: "차단당했습니다"를 돌려주면 링크를 주운 사람이
        // 자기가 그 방장에게 차단됐다는 사실을 알게 된다.
        return Err(ChatError::InviteUnusable);
    }
    if !invite_usable(inv, now) {
        return Err(ChatError::InviteUnusable);
    }
    Ok(())
}

/// 스스로 들어갈 수 있는 대화인가 (순수) — 디렉터리에서 누른 "참여".
///
/// 링크 없이 들어가는 유일한 경로라 조건이 가장 좁다: **공개된 채널만**.
/// 공개 여부만 보고 종류를 보지 않으면, 실수로 공개된 그룹에 아무나 들어온다.
pub fn authorize_join(
    kind: Kind,
    visibility: Visibility,
    blocked_by_owner: bool,
) -> Result<(), ChatError> {
    if kind != Kind::Channel || visibility != Visibility::Public {
        return Err(ChatError::NotJoinable);
    }
    if blocked_by_owner {
        return Err(ChatError::BlockedFromConversation);
    }
    Ok(())
}

/// 초대 링크를 만들거나 폐기할 수 있는가 (순수).
///
/// 방장만. 멤버가 링크를 만들 수 있으면 방장이 모르는 사이에 사람이 들어오고,
/// 그건 방장에게 초대 권한을 준 것과 같은 일이 된다.
pub fn can_manage_invites(kind: Kind, my_role: Role) -> bool {
    match kind {
        // 1:1 에 초대 링크를 두면 참여자 2명이라는 전제가 링크 한 번에 깨진다.
        Kind::Direct => false,
        Kind::Group | Kind::Channel => my_role == Role::Owner,
    }
}

// ───────────────────────────── 보존 (§11-6, D-136 연결) ─────────────────────────────

/// 보존 기간이 지난 메시지를 어떻게 지우는가. `hard`는 행을 없애고, `anonymize`는 본문만
/// 비우고 시각·발신자는 남긴다 — 앱 `types.ts::RetentionMode`와 같은 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionMode {
    Hard,
    Anonymize,
}

impl RetentionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            RetentionMode::Hard => "hard",
            RetentionMode::Anonymize => "anonymize",
        }
    }
    /// 모르는 값은 **덜 파괴적인 쪽**으로 — 오타 때문에 복구 불가능한 하드 삭제가 도는 쪽이
    /// 훨씬 위험하다(그룹·1:1 권한 파싱이 "가장 약한 쪽"으로 떨어지는 것과 같은 이유).
    pub fn parse(raw: &str) -> Self {
        if raw == "hard" {
            RetentionMode::Hard
        } else {
            RetentionMode::Anonymize
        }
    }
}

/// 실제로 적용되는 보존 일수. `0`은 무제한(뼈대 기본은 아무것도 지우지 않는다, D-026).
///
/// **대화별 설정은 전역보다 짧게만 유효하다** — 운영자가 정한 상한을 방장이 개별적으로
/// 뚫으면 정책이 정책이 아니게 된다. 그래서 둘 다 켜져 있으면 작은 쪽을 쓴다.
/// 앱 `rules.ts::effectiveRetentionDays`와 같은 계산 — 화면은 그 함수로, 워커는 이 함수로
/// 계산해야 두 곳의 답이 갈리지 않는다.
pub fn effective_retention_days(global_days: i64, conversation_days: Option<i64>) -> i64 {
    let global = (global_days > 0).then_some(global_days);
    let per = conversation_days.filter(|d| *d > 0);
    match (global, per) {
        (None, per) => per.unwrap_or(0),
        (Some(g), None) => g,
        (Some(g), Some(p)) => g.min(p),
    }
}

// ───────────── 푸시 발송 (§5-E, D-137, M5) ─────────────

/// 이 참여자에게 푸시를 보낼지 (순수) — **안읽음이면서 음소거가 아닐 때만**.
///
/// 두 판정을 하나로 묶는 이유: 워커가 각각 따로 부르면 한쪽만 적용하는 실수가 나기 쉽다
/// (예: 뮤트만 걸러내고 이미 읽은 사람에게도 보낸다). `is_unread`가 발신자 본인도 걸러낸다.
pub fn should_push(
    last_read: Option<i64>,
    msg_id: i64,
    sender_id: Option<i64>,
    me: i64,
    settings: &MySettings,
    now_unix: i64,
) -> bool {
    is_unread(last_read, msg_id, sender_id, me) && !is_muted(settings, now_unix)
}

/// Expo 푸시 티켓 오류로 토큰을 지울지 (순수) — `DeviceNotRegistered`만 지운다.
///
/// 다른 오류(`MessageTooBig`·`MessageRateExceeded` 등)는 토큰이 아니라 그 요청 자체의
/// 문제라, 지우면 다음 정상 메시지도 그 기기에 못 간다.
pub fn should_forget_push_token(expo_error_code: &str) -> bool {
    expo_error_code == "DeviceNotRegistered"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 하루 = 86400초. 테스트가 읽히도록 상대 시각으로 쓴다.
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

    // ───── 신고 · 차단 (§11-3) ─────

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

    /// 스냅샷 창은 **프라이버시 경계**다 — 크게 잡으면 관리자가 사적 대화를 넓게 읽고,
    /// 0 이면 맥락 없이 한 줄로 판단해야 한다. 상수이므로 컴파일 타임에 막는다 (D-195).
    const _: () = assert!(REPORT_SNAPSHOT_CONTEXT > 0 && REPORT_SNAPSHOT_CONTEXT <= 10);

    // ───── 대화방 기능 — 메시지 (§11-4) ─────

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

    /// 두 창이 **서로 다른 영역을 막아야** 뜻이 있다. 상수이므로 컴파일 타임에 막는다 (D-195).
    ///
    /// ① 짧은 창은 순간 속도를 **더 높게** 허용한다(20/10초 = 2/초 > 60/60초 = 1/초) —
    ///    그래야 "잠깐 몰아 보내는 것"이 실제로 허용된다. 낮으면 긴 창이 무의미하다.
    /// ② 그러나 절대 건수는 **더 적어야** 한다(20 < 60) — 아니면 긴 창이 먼저 걸릴 일이 없다.
    ///
    /// 이 부등호를 처음에 거꾸로 썼고 컴파일이 막았다. 상수 단언을 둔 이유가 이것이다.
    const _: () = assert!(
        RATE_BURST.limit * RATE_SUSTAINED.seconds > RATE_SUSTAINED.limit * RATE_BURST.seconds
    );
    const _: () = assert!(RATE_BURST.limit < RATE_SUSTAINED.limit);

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

    // ───── 대화별 설정 (§11-4 2-6) ─────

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
        assert_eq!(normalize_participants(Kind::Direct, 1, &[2], None).unwrap(), vec![1, 2]);
        // 나를 함께 보내도 결과는 같다
        assert_eq!(normalize_participants(Kind::Direct, 1, &[1, 2], None).unwrap(), vec![1, 2]);
        // 중복도 흡수한다
        assert_eq!(normalize_participants(Kind::Direct, 1, &[2, 2], None).unwrap(), vec![1, 2]);
        assert_eq!(
            normalize_participants(Kind::Direct, 1, &[2, 3], None).unwrap_err(),
            ChatError::DirectNeedsOnePeer
        );
        assert_eq!(
            normalize_participants(Kind::Direct, 1, &[1], None).unwrap_err(),
            ChatError::SelfConversation
        );
    }

    #[test]
    fn group_needs_at_least_one_peer_and_respects_cap() {
        assert_eq!(normalize_participants(Kind::Group, 1, &[3, 2], None).unwrap(), vec![1, 2, 3]);
        assert_eq!(
            normalize_participants(Kind::Group, 1, &[1], None).unwrap_err(),
            ChatError::GroupNeedsPeer
        );
        let many: Vec<i64> = (2..=(MAX_PARTICIPANTS as i64 + 1)).collect();
        assert_eq!(
            normalize_participants(Kind::Group, 1, &many, None).unwrap_err(),
            ChatError::TooManyParticipants
        );
    }

    #[test]
    fn invites_drop_existing_members_and_duplicates() {
        assert_eq!(normalize_invites(&[1, 2], &[2, 3, 3, 4], None).unwrap(), vec![3, 4]);
        // 전원이 이미 참여자면 실제로 늘어나는 인원은 없다(오류가 아니라 빈 목록).
        assert_eq!(normalize_invites(&[1, 2], &[1, 2], None).unwrap(), Vec::<i64>::new());
    }

    #[test]
    fn invite_cap_counts_existing_participants() {
        let current: Vec<i64> = (1..=(MAX_PARTICIPANTS as i64)).collect();
        assert_eq!(
            normalize_invites(&current, &[9999], None).unwrap_err(),
            ChatError::TooManyParticipants
        );
        // 커스텀 정원이 있어도 `MAX_PARTICIPANTS`(상한의 상한)를 넘어서지는 못한다 —
        // 이미 100명이면 정원을 아무리 크게 불러도(101) `effective_capacity`가 100으로 자른다.
        assert_eq!(
            normalize_invites(&current, &[9999], Some(MAX_PARTICIPANTS as i64 + 1)).unwrap_err(),
            ChatError::TooManyParticipants
        );
    }

    /// 커스텀 정원은 전역 기본보다 **더 좁게** 잡을 때 실제로 뜻이 있다(§16-3-A) — 방장이
    /// "20명짜리 방"을 만들면 20명째부터는 전역 기본(100)보다 훨씬 먼저 막힌다.
    #[test]
    fn a_custom_cap_smaller_than_the_default_kicks_in_earlier() {
        let current: Vec<i64> = (1..=19).collect();
        assert_eq!(normalize_invites(&current, &[9999], Some(20)).unwrap(), vec![9999]);
        let current: Vec<i64> = (1..=20).collect();
        assert_eq!(
            normalize_invites(&current, &[9999], Some(20)).unwrap_err(),
            ChatError::TooManyParticipants
        );
        // 같은 인원이어도 커스텀 정원이 없으면(전역 기본 100) 아직 여유가 있다.
        assert_eq!(normalize_invites(&current, &[9999], None).unwrap(), vec![9999]);
    }

    #[test]
    fn a_channel_with_no_custom_cap_still_maxes_at_the_global_ceiling() {
        // 예전엔 "채널은 상한이 없다"였다 — 방장이 정원을 정할 수 있게 되면서(D-219) 안 정한
        // 채널도 이제 전역 기본(100명)을 탄다. 기존 채널(커스텀 정원 없음)의 동작은 그대로다.
        let current: Vec<i64> = (1..=(MAX_PARTICIPANTS as i64)).collect();
        assert_eq!(
            normalize_invites(&current, &[9999], None).unwrap_err(),
            ChatError::TooManyParticipants
        );
    }

    #[test]
    fn effective_capacity_is_the_smaller_of_custom_and_the_global_ceiling() {
        assert_eq!(effective_capacity(None), MAX_PARTICIPANTS);
        assert_eq!(effective_capacity(Some(20)), 20);
        // 상한의 상한을 넘겨 저장된 결손 데이터가 있어도 여기서 한 번 더 자른다.
        assert_eq!(effective_capacity(Some(MAX_PARTICIPANTS as i64 + 50)), MAX_PARTICIPANTS);
        // 0 이하는 "정원 없음"과 같게 다룬다.
        assert_eq!(effective_capacity(Some(0)), MAX_PARTICIPANTS);
        assert_eq!(effective_capacity(Some(-5)), MAX_PARTICIPANTS);
    }

    #[test]
    fn normalize_capacity_rejects_absurd_requests() {
        assert_eq!(normalize_capacity(None).unwrap(), None);
        assert_eq!(normalize_capacity(Some(20)).unwrap(), Some(20));
        assert_eq!(normalize_capacity(Some(2)).unwrap(), Some(2));
        assert_eq!(normalize_capacity(Some(1)).unwrap_err(), ChatError::CapacityTooLow);
        assert_eq!(
            normalize_capacity(Some(MAX_PARTICIPANTS as i64 + 1)).unwrap_err(),
            ChatError::CapacityTooHigh
        );
    }

    #[test]
    fn room_password_has_sane_length_bounds() {
        assert_eq!(normalize_room_password("  1234  ").unwrap(), "1234");
        assert_eq!(normalize_room_password("abc").unwrap_err(), ChatError::PasswordTooShort);
        let too_long = "a".repeat(ROOM_PASSWORD_MAX_LEN + 1);
        assert_eq!(normalize_room_password(&too_long).unwrap_err(), ChatError::PasswordTooLong);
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

    // ───────────── 초대 링크 · 공개 채널 (§11-5) ─────────────

    fn invite() -> InviteState {
        InviteState {
            expires_at: NOW + 86_400,
            max_uses: None,
            used_count: 0,
            revoked_at: None,
        }
    }

    /// 이름 없는 채널은 디렉터리에서 아무것도 아니다 — 그룹과 달리 참여자 이름으로 대신
    /// 그릴 수 없다(처음 보는 사람들이다).
    #[test]
    fn a_channel_must_be_named_but_a_group_need_not_be() {
        assert_eq!(normalize_title(Kind::Group, "  ").unwrap(), "");
        assert_eq!(
            normalize_title(Kind::Channel, "  ").unwrap_err(),
            ChatError::TitleRequired
        );
        assert_eq!(normalize_title(Kind::Channel, " 공지 ").unwrap(), "공지");
    }

    #[test]
    fn a_slug_is_lowercase_ascii_and_bounded() {
        assert_eq!(normalize_slug("  News-2026 ").unwrap(), "news-2026");
        // 너무 짧거나 길거나, 하이픈이 끝에 붙거나, 아스키가 아니면 거부한다.
        for bad in ["ab", &"a".repeat(SLUG_MAX_LEN + 1), "-news", "news-", "뉴스", "ne ws", "ne_ws"] {
            assert_eq!(normalize_slug(bad).unwrap_err(), ChatError::InvalidSlug, "{bad}");
        }
    }

    /// 대소문자를 구분하면 `News` 와 `news` 가 다른 채널이 되어, 링크를 옮겨 적는 사이에
    /// 엉뚱한 곳으로 간다.
    #[test]
    fn slugs_that_differ_only_in_case_are_the_same_slug() {
        assert_eq!(normalize_slug("NEWS").unwrap(), normalize_slug("news").unwrap());
    }

    #[test]
    fn public_needs_a_slug_and_private_must_not_have_one() {
        assert_eq!(
            normalize_visibility(Kind::Channel, Visibility::Public, "  ").unwrap_err(),
            ChatError::SlugRequired
        );
        assert_eq!(
            normalize_visibility(Kind::Channel, Visibility::Public, "News").unwrap(),
            (Visibility::Public, Some("news".to_string()))
        );
        // 비공개는 주소를 버린다 — 남겨 두면 주소를 아는 사람이 비공개 대화를 지목한다.
        assert_eq!(
            normalize_visibility(Kind::Channel, Visibility::Private, "news").unwrap(),
            (Visibility::Private, None)
        );
    }

    /// 채널이 아닌 대화는 **공개할 수 없다** — 요청이 public 이어도 private 으로 눌러 담는다.
    #[test]
    fn only_a_channel_can_be_public() {
        for kind in [Kind::Direct, Kind::Group] {
            assert_eq!(
                normalize_visibility(kind, Visibility::Public, "news").unwrap(),
                (Visibility::Private, None),
                "{kind:?}"
            );
        }
    }

    /// 모르는 값은 닫힌 쪽으로 — 오타가 대화를 공개하는 쪽이 훨씬 위험하다.
    #[test]
    fn an_unknown_visibility_stays_private() {
        assert_eq!(Visibility::parse("public"), Visibility::Public);
        assert_eq!(Visibility::parse("Public"), Visibility::Private);
        assert_eq!(Visibility::parse(""), Visibility::Private);
    }

    #[test]
    fn channel_creation_needs_the_configured_level() {
        assert_eq!(
            ensure_channel_level(Kind::Channel, 2, 5).unwrap_err(),
            ChatError::ChannelLevelTooLow
        );
        // 문턱과 정확히 같은 레벨은 통과 — "이상"이다.
        assert_eq!(ensure_channel_level(Kind::Channel, 5, 5), Ok(()));
        assert_eq!(ensure_channel_level(Kind::Channel, 8, 5), Ok(()));
    }

    /// 그룹·1:1 은 초대로만 사람이 들어오므로 디렉터리 노출이 없다 — 문턱을 적용하지 않는다.
    #[test]
    fn only_channels_are_gated_by_level() {
        for kind in [Kind::Direct, Kind::Group] {
            assert_eq!(ensure_channel_level(kind, 1, 10), Ok(()), "{kind:?}");
        }
    }

    /// 모르는 값은 덜 파괴적인 anonymize 로 — 오타가 하드 삭제를 켜는 쪽이 훨씬 위험하다.
    #[test]
    fn unknown_retention_mode_falls_back_to_anonymize() {
        assert_eq!(RetentionMode::parse("hard"), RetentionMode::Hard);
        assert_eq!(RetentionMode::parse("anonymize"), RetentionMode::Anonymize);
        assert_eq!(RetentionMode::parse("Hard"), RetentionMode::Anonymize);
        assert_eq!(RetentionMode::parse(""), RetentionMode::Anonymize);
    }

    #[test]
    fn zero_on_both_axes_means_unlimited() {
        assert_eq!(effective_retention_days(0, None), 0);
        assert_eq!(effective_retention_days(0, Some(0)), 0);
    }

    #[test]
    fn only_the_global_axis_set_uses_it_directly() {
        assert_eq!(effective_retention_days(90, None), 90);
        assert_eq!(effective_retention_days(90, Some(0)), 90);
    }

    /// 전역이 무제한이어도 대화별 설정은 독립적으로 적용된다 — 아직 앱에 설정 UI는 없지만
    /// 워커·도메인 규칙은 미리 맞아야 한다.
    #[test]
    fn only_the_conversation_axis_set_uses_it_even_without_a_global_cap() {
        assert_eq!(effective_retention_days(0, Some(30)), 30);
    }

    /// 대화별 설정은 전역보다 **짧게만** 유효하다 — 더 길게 설정해도 전역이 상한이다.
    #[test]
    fn the_shorter_of_the_two_wins() {
        assert_eq!(effective_retention_days(90, Some(30)), 30);
        assert_eq!(effective_retention_days(30, Some(90)), 30, "대화가 전역보다 길면 전역이 상한");
        assert_eq!(effective_retention_days(30, Some(30)), 30);
    }

    /// 누구나 들어오는 곳에서 가입 전 대화가 전부 열리면 참여가 곧 열람권이 된다.
    #[test]
    fn only_channels_hide_history_from_newcomers_by_default() {
        assert_eq!(HistoryVisibility::default_for(Kind::Direct), HistoryVisibility::All);
        assert_eq!(HistoryVisibility::default_for(Kind::Group), HistoryVisibility::All);
        assert_eq!(
            HistoryVisibility::default_for(Kind::Channel),
            HistoryVisibility::SinceJoin
        );
    }

    #[test]
    fn an_invite_is_usable_until_it_expires_is_revoked_or_runs_out() {
        assert!(invite_usable(&invite(), NOW));
        assert!(!invite_usable(&InviteState { revoked_at: Some(NOW - 1), ..invite() }, NOW));
        assert!(!invite_usable(&InviteState { max_uses: Some(3), used_count: 3, ..invite() }, NOW));
        assert!(invite_usable(&InviteState { max_uses: Some(3), used_count: 2, ..invite() }, NOW));
    }

    /// 만료 시각을 "아직 유효한 마지막 순간"으로 두면 화면이 "만료됨"을 그리는 동안에도
    /// 서버는 받아 준다 — 경계에서 이미 닫혀 있어야 한다.
    #[test]
    fn an_invite_is_already_closed_at_its_expiry_instant() {
        let inv = InviteState { expires_at: NOW, ..invite() };
        assert!(!invite_usable(&inv, NOW));
        assert!(invite_usable(&inv, NOW - 1));
    }

    /// 차단이 링크보다 세다 — 그러지 않으면 차단당한 사람이 링크 하나로 차단을 무효화한다.
    #[test]
    fn a_block_beats_a_working_invite_link() {
        assert!(can_accept_invite(&invite(), NOW, false).is_ok());
        assert_eq!(
            can_accept_invite(&invite(), NOW, true).unwrap_err(),
            ChatError::InviteUnusable
        );
    }

    /// 거부 사유를 나누면 링크를 주운 사람이 자기가 차단됐다는 사실을 알게 된다 —
    /// 만료된 링크와 차단된 사람에게 **같은 답**을 준다.
    #[test]
    fn a_blocked_user_and_a_dead_link_get_the_same_answer() {
        let dead = InviteState { revoked_at: Some(NOW - 1), ..invite() };
        assert_eq!(
            can_accept_invite(&dead, NOW, false).unwrap_err(),
            can_accept_invite(&invite(), NOW, true).unwrap_err()
        );
    }

    #[test]
    fn invite_ttl_is_clamped_and_defaults() {
        assert_eq!(clamp_invite_ttl(None), INVITE_DEFAULT_TTL_DAYS);
        assert_eq!(clamp_invite_ttl(Some(0)), INVITE_DEFAULT_TTL_DAYS);
        assert_eq!(clamp_invite_ttl(Some(-3)), INVITE_DEFAULT_TTL_DAYS);
        assert_eq!(clamp_invite_ttl(Some(3)), 3);
        // 상한이 없으면 "36500일"로 사실상 무기한 링크가 만들어져,
        // `expires_at NOT NULL` 이 지키려던 것이 무의미해진다.
        assert_eq!(clamp_invite_ttl(Some(36_500)), INVITE_MAX_TTL_DAYS);
    }

    /// 방장이 정원을 크게 잡으면(§16-3-A) 전역 기본을 넘는 인원도 받을 수 있다 — 단
    /// `MAX_PARTICIPANTS`(상한의 상한)를 넘지는 못한다.
    #[test]
    fn a_custom_cap_allows_more_than_the_default_but_not_past_the_ceiling() {
        assert!(can_admit_participant(MAX_PARTICIPANTS - 2, 1, Some(MAX_PARTICIPANTS as i64)));
        assert!(!can_admit_participant(MAX_PARTICIPANTS - 1, 1, Some(MAX_PARTICIPANTS as i64)));
        assert!(can_admit_participant(MAX_PARTICIPANTS - 2, 1, None));
        assert!(!can_admit_participant(MAX_PARTICIPANTS - 1, 1, None));
    }

    /// 채널은 혼자 시작한다 — 그룹처럼 상대를 요구하면 아무도 모르는 채널을 열 수 없다.
    #[test]
    fn a_channel_can_start_with_nobody_else() {
        assert_eq!(normalize_participants(Kind::Channel, 7, &[], None).unwrap(), vec![7]);
        assert_eq!(
            normalize_participants(Kind::Group, 7, &[], None).unwrap_err(),
            ChatError::GroupNeedsPeer
        );
    }

    /// 링크 없이 들어가는 유일한 경로라 조건이 가장 좁다 — 공개 여부만 보고 종류를 보지
    /// 않으면 실수로 공개된 그룹에 아무나 들어온다.
    #[test]
    fn joining_requires_both_a_channel_and_public_visibility() {
        assert!(authorize_join(Kind::Channel, Visibility::Public, false).is_ok());
        for (k, v) in [
            (Kind::Channel, Visibility::Private),
            (Kind::Group, Visibility::Public),
            (Kind::Direct, Visibility::Public),
        ] {
            assert_eq!(
                authorize_join(k, v, false).unwrap_err(),
                ChatError::NotJoinable,
                "{k:?}/{v:?}"
            );
        }
    }

    /// 디렉터리에서 누른 참여에는 링크가 없다 — 숨길 것이 없으므로 차단은 차단이라고 말한다
    /// (링크 경로와 달리 "그 채널이 있다"는 사실이 이미 공개돼 있다).
    #[test]
    fn a_blocked_user_cannot_join_a_public_channel() {
        assert_eq!(
            authorize_join(Kind::Channel, Visibility::Public, true).unwrap_err(),
            ChatError::BlockedFromConversation
        );
    }

    #[test]
    fn only_the_owner_manages_invite_links_and_never_in_a_direct() {
        assert!(can_manage_invites(Kind::Group, Role::Owner));
        assert!(can_manage_invites(Kind::Channel, Role::Owner));
        assert!(!can_manage_invites(Kind::Group, Role::Member));
        // 1:1 에 링크를 두면 참여자 2명이라는 전제가 링크 한 번에 깨진다.
        assert!(!can_manage_invites(Kind::Direct, Role::Owner));
    }

    /// 채널에서도 방장은 초대하고 내보낼 수 있다 — 스스로 들어온 곳이라고 해서
    /// 조정 수단이 없으면 안 된다.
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

    // ───── 푸시 발송 (§5-E, D-137, M5) ─────

    #[test]
    fn pushes_only_the_unread_and_unmuted() {
        let s = settings();
        // 안읽음 + 알림 켬 → 보낸다.
        assert!(should_push(Some(5), 6, Some(1), 2, &s, NOW));
        // 이미 읽었다(last_read >= msg_id) → 안 보낸다.
        assert!(!should_push(Some(6), 6, Some(1), 2, &s, NOW));
        // 발신자 본인 → 안 보낸다(is_unread가 걸러낸다).
        assert!(!should_push(Some(5), 6, Some(2), 2, &s, NOW));
    }

    #[test]
    fn muted_participant_gets_no_push_even_if_unread() {
        let s = MySettings { muted_until: Some(NOW + 3_600), ..settings() };
        assert!(!should_push(Some(5), 6, Some(1), 2, &s, NOW));
    }

    #[test]
    fn expired_mute_does_not_block_a_push() {
        let s = MySettings { muted_until: Some(NOW - 1), ..settings() };
        assert!(should_push(Some(5), 6, Some(1), 2, &s, NOW));
    }

    #[test]
    fn device_not_registered_forgets_the_token() {
        assert!(should_forget_push_token("DeviceNotRegistered"));
    }

    #[test]
    fn other_expo_errors_keep_the_token() {
        // 이 오류들은 토큰이 아니라 요청 쪽 문제다 — 지우면 다음 정상 메시지도 못 받는다.
        assert!(!should_forget_push_token("MessageTooBig"));
        assert!(!should_forget_push_token("MessageRateExceeded"));
        assert!(!should_forget_push_token("InvalidCredentials"));
        assert!(!should_forget_push_token(""));
    }
}
