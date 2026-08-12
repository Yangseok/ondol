//! 채팅 도메인 모델 (D-169, 기획 D-137) — 대화 구성·참여자 권한·읽음 진행의 순수 규칙.
//!
//! DB/HTTP 무의존. 여기 있는 규칙은 **핸들러가 아니라 이 모듈이 정본**이다 (D-084):
//! "누가 초대할 수 있는가", "나간 방장의 자리는 누가 받는가", "무엇이 안읽음인가"를
//! SQL 조건문이나 if 문에 흩어두면 경로마다 답이 달라진다.
//!
//! # 왜 파일이 여럿인가 (D-230)
//!
//! 채팅은 애그리거트가 하나가 아니다. 응용·어댑터·핸들러 세 계층은 이미 그 경계대로
//! 갈라져 있는데(`application/{chat,friends,moderation_chat,chat_invites}.rs`) 도메인만
//! 한 파일이었다 — 규칙이 서로 다른데 그게 안 보이는 상태다(D-160 이 갓 파일을 자른 기준).
//!
//! | 여기(`mod.rs`) | 대화 자체 — 종류·역할·참여자·정원·읽음 커서 |
//! |---|---|
//! | [`friend`] | 누가 서로를 아는가 (§11-2) — `application/friends.rs` 와 짝 |
//! | [`moderation`] | 신고·차단 (§11-3) — `application/moderation_chat.rs` 와 짝 |
//! | [`message`] | 전송·삭제·열람 범위·레이트리밋 (§11-4) |
//! | [`settings`] | 대화별 음소거·고정·숨김 (§11-4 2-6) |
//! | [`invite`] | 초대 링크·공개 채널 (§11-5) — `application/chat_invites.rs` 와 짝 |
//! | [`retention`] | 보존 정책 (§11-6) — `chat_retention.rs` 워커와 짝 |
//! | [`push`] | 푸시 발송 판정 (§5-E) — `chat_push.rs` 워커와 짝 |
//!
//! 하위 모듈은 전부 `pub use` 로 재수출한다 — 호출부 19곳의 `domain::chat::X` 경로가
//! 그대로 유지된다(D-081 / D-160 과 같은 방식).

mod friend;
mod moderation;
mod message;
mod settings;
mod invite;
mod retention;
mod push;

pub use friend::*;
pub use moderation::*;
pub use message::*;
pub use settings::*;
pub use invite::*;
pub use retention::*;
pub use push::*;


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

    #[test]
    fn only_channels_are_gated_by_level() {
        for kind in [Kind::Direct, Kind::Group] {
            assert_eq!(ensure_channel_level(kind, 1, 10), Ok(()), "{kind:?}");
        }
    }

    #[test]
    fn a_custom_cap_allows_more_than_the_default_but_not_past_the_ceiling() {
        assert!(can_admit_participant(MAX_PARTICIPANTS - 2, 1, Some(MAX_PARTICIPANTS as i64)));
        assert!(!can_admit_participant(MAX_PARTICIPANTS - 1, 1, Some(MAX_PARTICIPANTS as i64)));
        assert!(can_admit_participant(MAX_PARTICIPANTS - 2, 1, None));
        assert!(!can_admit_participant(MAX_PARTICIPANTS - 1, 1, None));
    }

    #[test]
    fn a_channel_can_start_with_nobody_else() {
        assert_eq!(normalize_participants(Kind::Channel, 7, &[], None).unwrap(), vec![7]);
        assert_eq!(
            normalize_participants(Kind::Group, 7, &[], None).unwrap_err(),
            ChatError::GroupNeedsPeer
        );
    }
}
