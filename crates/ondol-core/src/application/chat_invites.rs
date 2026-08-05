//! 유스케이스: 초대 링크 · 공개 채널 (§11-5, D-171).
//!
//! 대화와 **다른 애그리게이트**라 포트도 파일도 따로다 (D-160). 대화는 "안에 있는 사람들의
//! 것"이고, 초대 링크는 "아직 안에 없는 사람"을 다루는 물건이라 권한 판정의 출발점부터 다르다.
//!
//! ## 사람을 모으는 두 경로
//!
//! | | 초대 링크 | 공개 채널 참여 |
//! |---|---|---|
//! | 대화의 존재 | 링크를 가진 사람만 안다 | 디렉터리에 공개돼 있다 |
//! | 거부 사유 | **나누지 않는다**(만료·폐기·상한·차단이 한 답) | 차단은 차단이라고 말한다 |
//! | 판정 위치 | 차단은 여기, 나머지는 어댑터의 한 문장 | 전부 여기 |
//! | 종류 | 그룹·채널 | 공개 채널만 |
//!
//! 거부 사유를 다르게 두는 이유는 **숨길 것이 다르기 때문**이다. 링크는 주운 사람이 있을 수
//! 있어 "당신은 차단됐습니다"가 곧 정보 유출이지만, 공개 채널은 그 채널이 있다는 사실이 이미
//! 공개돼 있어 숨길 것이 남지 않는다.

use std::future::Future;

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

use crate::domain::chat as dom;
use crate::domain::chat::{ChatError, InviteState, Kind, Role, Visibility};
use crate::error::Result;

/// 초대 링크 한 건 — 방장이 관리 화면에서 보는 형태.
#[derive(Debug, Clone, Serialize)]
pub struct Invite {
    pub id: i64,
    pub code: String,
    pub conversation_id: i64,
    pub expires_at: DateTime<Utc>,
    pub max_uses: Option<i32>,
    pub used_count: i32,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl Invite {
    fn state(&self) -> InviteState {
        InviteState {
            expires_at: self.expires_at.timestamp(),
            max_uses: self.max_uses,
            used_count: self.used_count,
            revoked_at: self.revoked_at.map(|t| t.timestamp()),
        }
    }
}

/// 링크를 연 사람에게 보여 줄 것 — **대화명과 인원수까지가 한계다**.
///
/// 참여자 명단도 최근 메시지도 담지 않는다: 링크를 주운 사람에게 대화를 보여 주면
/// 링크가 곧 열람권이 되고, 그건 참여 승인을 둔 이유를 없앤다.
#[derive(Debug, Clone, Serialize)]
pub struct InvitePreview {
    pub code: String,
    pub conversation_title: String,
    pub conversation_kind: String,
    pub participant_count: i64,
    pub expires_at: DateTime<Utc>,
    /// 만료·폐기·상한 초과를 **서버가 이미 판정해 준다** — 화면이 같은 규칙을 또 쓰다가
    /// 시계 차이로 서버와 다른 답을 내는 것을 막는다.
    pub usable: bool,
}

/// 디렉터리 한 줄.
#[derive(Debug, Clone, Serialize)]
pub struct ChannelCard {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub participant_count: i64,
    pub read_only: bool,
    /// 이미 참여 중이면 화면이 "참여"를 "열기"로 바꾼다.
    pub joined: bool,
    /// 정원(§16-3-A) — `None` 이면 전역 기본. 목록의 "12/30" 표시에 쓴다.
    pub max_members: Option<i64>,
    /// 비밀번호가 걸려 있는가 — 목록의 자물쇠 표시.
    pub locked: bool,
    /// 최신순 정렬 기준(§16-3-F).
    pub created_at: DateTime<Utc>,
}

/// 디렉터리 정렬 기준(§16-3-F) — 기본은 **인기순**이다. 갓 만든 빈 방보다 사람이 있는 방이
/// 먼저 보여야 "들어가 볼 만한 방"을 바로 찾는다. 최신순은 원하는 사람만 눌러서 본다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelSort {
    Popular,
    Recent,
}

impl ChannelSort {
    /// 모르는 값은 **기본(인기순)** 으로 본다 — 목록 조회가 400 으로 죽을 이유가 없다.
    pub fn parse(raw: &str) -> Self {
        match raw {
            "recent" => Self::Recent,
            _ => Self::Popular,
        }
    }
}

/// 참여 판정에 필요한 방의 사실들(§16-3-A) — `conversation_facts` 의 반환 타입.
///
/// 튜플로 두면 필드가 늘 때마다 호출부 전부를 고쳐야 한다 — 이름 있는 구조체로 그 비용을 없앤다.
#[derive(Debug, Clone)]
pub struct RoomFacts {
    pub kind: Kind,
    pub visibility: Visibility,
    /// 방장 회원 id — 차단 판정의 기준이다.
    pub owner_id: Option<i64>,
    pub max_members: Option<i64>,
    pub password_hash: Option<String>,
}

/// 링크 수락 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcceptOutcome {
    pub conversation_id: i64,
    /// false = 이미 참여 중이었다. **링크 자리를 먹지 않았다** —
    /// 앱이 링크를 두 번 열었을 뿐인데 남은 자리가 줄면 안 된다.
    pub joined: bool,
}

/// 링크가 가리키는 대화의 사실들 — 판정에 필요한 만큼만.
#[derive(Debug, Clone)]
pub struct InviteTarget {
    pub invite: Invite,
    pub title: String,
    pub kind: String,
    pub participant_count: i64,
    /// 방장 회원 id — 차단 판정의 기준이다(대화에는 주인이 있다).
    pub owner_id: Option<i64>,
}

/// 초대·채널 영속화 포트 — 어댑터는 `infrastructure::chat_invite_repository`.
pub trait InviteRepository: Send + Sync {
    fn membership(
        &self,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<Option<(Role, Kind)>>> + Send;

    fn insert_invite(
        &self,
        conversation_id: i64,
        created_by: i64,
        code: &str,
        expires_at: DateTime<Utc>,
        max_uses: Option<i32>,
    ) -> impl Future<Output = Result<Invite>> + Send;

    fn list_invites(&self, conversation_id: i64) -> impl Future<Output = Result<Vec<Invite>>> + Send;

    /// 폐기. **대화 id 로 한정한다** — 코드만으로 지우면 남의 대화 링크를 코드 추측으로
    /// 폐기할 수 있게 된다.
    fn revoke_invite(
        &self,
        conversation_id: i64,
        code: &str,
    ) -> impl Future<Output = Result<bool>> + Send;

    fn find_by_code(&self, code: &str) -> impl Future<Output = Result<Option<InviteTarget>>> + Send;

    /// **원자적 소비 + 참여** — 상한 판정과 증가를 한 문장으로 묶는다 (D-152).
    ///
    /// 만료·폐기·상한의 판정은 **여기가 유일한 곳**이다. 응용 층에 같은 판정을 또 두면
    /// 답을 내는 것은 언제나 이쪽이고 앞의 검사는 시험되지 않은 채 남는다 — 실제로 그랬다
    /// (사보타주에서 이 조건을 지워도 통합 테스트가 전부 통과했다). 세 사유가 모두 같은
    /// 코드로 답하므로 앞에서 나눠 봐야 얻는 것도 없다.
    ///
    /// 쓸 수 없으면 `None`. 그때는 참여도 기록도 남지 않는다(트랜잭션이 통째로 되돈다).
    fn consume_and_join(
        &self,
        invite_id: i64,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<Option<AcceptOutcome>>> + Send;

    /// `blocker` 가 `target` 을 차단했는가.
    fn is_blocked(&self, blocker: i64, target: i64) -> impl Future<Output = Result<bool>> + Send;

    fn channels(
        &self,
        q: &str,
        me: i64,
        sort: ChannelSort,
        limit: i64,
        offset: i64,
    ) -> impl Future<Output = Result<Vec<ChannelCard>>> + Send;

    fn count_channels(&self, q: &str) -> impl Future<Output = Result<i64>> + Send;

    /// 참여 판정에 필요한 사실 — 종류·공개범위·방장.
    fn conversation_facts(
        &self,
        conversation_id: i64,
    ) -> impl Future<Output = Result<Option<RoomFacts>>> + Send;

    /// 채널 참여. 호출 시점엔 이미 참여자가 아님이 확인된 상태다(응용 층의 `membership`
    /// 선확인) — 여기서 보는 것은 오직 정원이다(§16-3-A). 자리가 있으면 `true`, 그새
    /// 다른 사람들이 자리를 채웠으면(동시 입장 경합) `false`. 판정과 삽입을 한 트랜잭션
    /// 안에서 `FOR UPDATE` 로 직렬화해 두 사람이 같은 마지막 자리를 먹지 않게 한다.
    fn join(
        &self,
        conversation_id: i64,
        user_id: i64,
        capacity: i64,
    ) -> impl Future<Output = Result<bool>> + Send;
}

/// 링크 코드 생성기 — 테스트가 시간·난수에 매이지 않도록 포트로 뺀다.
pub trait CodeGenerator: Send + Sync {
    fn generate(&self) -> String;
}

/// 운영용 — CSPRNG 128bit 을 base64url 로. 추측으로 남의 대화에 들어올 수 없어야 한다.
pub struct RandomCode;

impl CodeGenerator for RandomCode {
    fn generate(&self) -> String {
        use base64::Engine;
        use rand::RngCore;
        let mut buf = [0u8; dom::INVITE_CODE_BYTES];
        rand::rngs::OsRng.fill_bytes(&mut buf);
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)
    }
}

pub struct InviteService<R: InviteRepository, G: CodeGenerator> {
    repo: R,
    codes: G,
}

impl<R: InviteRepository, G: CodeGenerator> InviteService<R, G> {
    pub fn new(repo: R, codes: G) -> Self {
        Self { repo, codes }
    }

    /// 링크 생성 — 방장만. 만료는 항상 붙는다(요청이 없으면 기본 7일).
    pub async fn create(
        &self,
        actor: i64,
        conversation_id: i64,
        ttl_days: Option<i64>,
        max_uses: Option<i32>,
    ) -> Result<std::result::Result<Invite, ChatError>> {
        // 참여자가 아니면 **없는 것으로 답한다** — id 를 넣어 보며 남의 대화의 존재를
        // 알아낼 수 없어야 한다.
        let Some((role, kind)) = self.repo.membership(conversation_id, actor).await? else {
            return Ok(Err(ChatError::NotFound));
        };
        if !dom::can_manage_invites(kind, role) {
            return Ok(Err(if kind == Kind::Direct {
                ChatError::DirectHasFixedParticipants
            } else {
                ChatError::NotOwner
            }));
        }
        let days = dom::clamp_invite_ttl(ttl_days);
        let expires_at = Utc::now() + Duration::days(days);
        // 0 이하의 상한은 "쓸 수 없는 링크"라 만들 이유가 없다 — 무제한으로 읽는다.
        let max_uses = max_uses.filter(|m| *m > 0);
        let inv = self
            .repo
            .insert_invite(conversation_id, actor, &self.codes.generate(), expires_at, max_uses)
            .await?;
        Ok(Ok(inv))
    }

    /// 방장의 링크 목록.
    pub async fn list(
        &self,
        actor: i64,
        conversation_id: i64,
    ) -> Result<std::result::Result<Vec<Invite>, ChatError>> {
        let Some((role, kind)) = self.repo.membership(conversation_id, actor).await? else {
            return Ok(Err(ChatError::NotFound));
        };
        if !dom::can_manage_invites(kind, role) {
            return Ok(Err(ChatError::NotOwner));
        }
        Ok(Ok(self.repo.list_invites(conversation_id).await?))
    }

    /// 폐기 — 방장만. 없는 코드도 **성공**이다(멱등): 두 번 눌렀거나 다른 기기에서 이미
    /// 폐기한 경우인데, 404 를 주면 화면이 "실패"를 그리고 사용자는 링크가 아직 살아 있다고 여긴다.
    pub async fn revoke(
        &self,
        actor: i64,
        conversation_id: i64,
        code: &str,
    ) -> Result<std::result::Result<(), ChatError>> {
        let Some((role, kind)) = self.repo.membership(conversation_id, actor).await? else {
            return Ok(Err(ChatError::NotFound));
        };
        if !dom::can_manage_invites(kind, role) {
            return Ok(Err(ChatError::NotOwner));
        }
        self.repo.revoke_invite(conversation_id, code).await?;
        Ok(Ok(()))
    }

    /// 미리보기 — **로그인 없이도 볼 수 있다**(`viewer` 가 없을 수 있다).
    ///
    /// 앱이 링크를 열었을 때 "어디에 들어가는 것인지"를 먼저 보여 주기 위한 것이라,
    /// 로그인을 요구하면 사용자는 무엇에 로그인하는지 모른 채 로그인해야 한다.
    pub async fn preview(
        &self,
        code: &str,
        viewer: Option<i64>,
    ) -> Result<std::result::Result<InvitePreview, ChatError>> {
        let Some(t) = self.repo.find_by_code(code).await? else {
            return Ok(Err(ChatError::NotFound));
        };
        let blocked = self.blocked_by_owner(t.owner_id, viewer).await?;
        // 차단당한 사람에게도 **못 쓴다는 사실만** 알린다 — 차단이라고 말하지 않는다.
        let usable = !blocked && dom::invite_usable(&t.invite.state(), Utc::now().timestamp());
        Ok(Ok(InvitePreview {
            code: t.invite.code,
            conversation_title: t.title,
            conversation_kind: t.kind,
            participant_count: t.participant_count,
            expires_at: t.invite.expires_at,
            usable,
        }))
    }

    /// 링크 수락.
    pub async fn accept(
        &self,
        actor: i64,
        code: &str,
    ) -> Result<std::result::Result<AcceptOutcome, ChatError>> {
        let Some(t) = self.repo.find_by_code(code).await? else {
            return Ok(Err(ChatError::NotFound));
        };
        // 이미 참여 중이면 링크를 소비하지 않고 그대로 들여보낸다 — 링크를 두 번 연 것뿐이다.
        if self.repo.membership(t.invite.conversation_id, actor).await?.is_some() {
            return Ok(Ok(AcceptOutcome {
                conversation_id: t.invite.conversation_id,
                joined: false,
            }));
        }
        // **차단만 여기서 본다.** 만료·폐기·상한은 보지 않는다 — 그 셋의 판정을 여기에도
        // 두면 같은 규칙이 두 곳에 살고, 실제로 답을 내는 것은 언제나 뒤쪽(어댑터의 한 문장)이라
        // 앞의 검사는 **시험되지 않은 채 초록으로 남는다**(사보타주로 확인했다: SQL 에서
        // 상한 조건을 지워도 통합 테스트가 통과했다). 세 사유가 모두 같은 코드로 답하므로
        // 앞에서 나눠 봐야 얻는 것도 없다.
        //
        // 차단은 다르다: SQL 이 볼 수 없는 사실이고, 이 한 줄이 유일한 방어다.
        if self.blocked_by_owner(t.owner_id, Some(actor)).await? {
            return Ok(Err(ChatError::InviteUnusable));
        }
        match self
            .repo
            .consume_and_join(t.invite.id, t.invite.conversation_id, actor)
            .await?
        {
            Some(out) => Ok(Ok(out)),
            None => Ok(Err(ChatError::InviteUnusable)),
        }
    }

    /// 공개 채널 디렉터리.
    pub async fn channels(
        &self,
        me: i64,
        q: &str,
        sort: ChannelSort,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<ChannelCard>, i64)> {
        let rows = self.repo.channels(q, me, sort, limit, offset).await?;
        let total = self.repo.count_channels(q).await?;
        Ok((rows, total))
    }

    /// 디렉터리에서 누른 참여 — 공개 채널만.
    /// `password` 는 비밀방(§16-3-A, `visibility=public` + 비밀번호)에서만 뜻이 있다 —
    /// 잠기지 않은 방에는 넘겨도 무시된다.
    pub async fn join(
        &self,
        actor: i64,
        conversation_id: i64,
        password: Option<&str>,
    ) -> Result<std::result::Result<AcceptOutcome, ChatError>> {
        let Some(facts) = self.repo.conversation_facts(conversation_id).await? else {
            return Ok(Err(ChatError::NotFound));
        };
        if self.repo.membership(conversation_id, actor).await?.is_some() {
            return Ok(Ok(AcceptOutcome { conversation_id, joined: false }));
        }
        let blocked = self.blocked_by_owner(facts.owner_id, Some(actor)).await?;
        if let Err(e) = dom::authorize_join(facts.kind, facts.visibility, blocked) {
            return Ok(Err(e));
        }
        // 비밀번호는 차단 다음, 정원보다 먼저 본다 — 정원이 찼다는 사실보다 "여긴 잠겨
        // 있다"를 먼저 알려주는 게 사용자에게 더 쓸모 있는 정보다.
        if let Some(hash) = &facts.password_hash {
            let supplied = password.map(str::trim).filter(|p| !p.is_empty());
            let Some(pw) = supplied else {
                return Ok(Err(ChatError::PasswordRequired));
            };
            if !crate::pwhash::verify(pw, hash).await {
                return Ok(Err(ChatError::WrongPassword));
            }
        }
        let capacity = dom::effective_capacity(facts.max_members) as i64;
        let joined = self.repo.join(conversation_id, actor, capacity).await?;
        if !joined {
            return Ok(Err(ChatError::TooManyParticipants));
        }
        Ok(Ok(AcceptOutcome { conversation_id, joined }))
    }

    /// 방장이 이 사람을 차단했는가. 방장이 없거나(탈퇴) 보는 사람이 없으면(비로그인) 차단은 없다.
    async fn blocked_by_owner(&self, owner: Option<i64>, viewer: Option<i64>) -> Result<bool> {
        match (owner, viewer) {
            (Some(o), Some(v)) if o != v => self.repo.is_blocked(o, v).await,
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// 고정 코드 생성기 — 무작위가 테스트를 흔들지 않게 한다.
    struct FixedCode(&'static str);
    impl CodeGenerator for FixedCode {
        fn generate(&self) -> String {
            self.0.to_string()
        }
    }

    /// 대화 사실 한 줄 — (id, 종류, 공개범위, 방장, 정원, 비밀번호 해시).
    type ConvRow = (i64, Kind, Visibility, Option<i64>, Option<i64>, Option<String>);

    #[test]
    fn an_unknown_channel_sort_falls_back_to_popular_not_to_a_400() {
        assert_eq!(ChannelSort::parse("recent"), ChannelSort::Recent);
        assert_eq!(ChannelSort::parse("popular"), ChannelSort::Popular);
        assert_eq!(ChannelSort::parse(""), ChannelSort::Popular);
        assert_eq!(ChannelSort::parse("없는값"), ChannelSort::Popular);
    }

    #[derive(Default)]
    struct Fake {
        /// (conversation_id, user_id) → (역할, 종류)
        members: RefCell<Vec<(i64, i64, Role, Kind)>>,
        invites: RefCell<Vec<Invite>>,
        /// (blocker, target)
        blocks: RefCell<Vec<(i64, i64)>>,
        /// conversation_id → (종류, 공개범위, 방장)
        conversations: RefCell<Vec<ConvRow>>,
        joined: RefCell<Vec<(i64, i64)>>,
    }

    // 단일 스레드 테스트라 안전하다. 포트가 Send 를 요구해 필요한 선언.
    unsafe impl Sync for Fake {}

    impl Fake {
        fn with_group(owner: i64) -> Self {
            let f = Fake::default();
            f.members.borrow_mut().push((1, owner, Role::Owner, Kind::Group));
            f.conversations.borrow_mut().push((
                1,
                Kind::Group,
                Visibility::Private,
                Some(owner),
                None,
                None,
            ));
            f
        }
        fn invite(&self, id: i64, code: &str, expires_in_days: i64, max_uses: Option<i32>) {
            self.invites.borrow_mut().push(Invite {
                id,
                code: code.to_string(),
                conversation_id: 1,
                expires_at: Utc::now() + Duration::days(expires_in_days),
                max_uses,
                used_count: 0,
                revoked_at: None,
                created_at: Utc::now(),
            });
        }
    }

    impl InviteRepository for Fake {
        async fn membership(&self, c: i64, u: i64) -> Result<Option<(Role, Kind)>> {
            Ok(self
                .members
                .borrow()
                .iter()
                .find(|(cc, uu, _, _)| *cc == c && *uu == u)
                .map(|(_, _, r, k)| (*r, *k)))
        }
        async fn insert_invite(
            &self,
            conversation_id: i64,
            _created_by: i64,
            code: &str,
            expires_at: DateTime<Utc>,
            max_uses: Option<i32>,
        ) -> Result<Invite> {
            let inv = Invite {
                id: self.invites.borrow().len() as i64 + 1,
                code: code.to_string(),
                conversation_id,
                expires_at,
                max_uses,
                used_count: 0,
                revoked_at: None,
                created_at: Utc::now(),
            };
            self.invites.borrow_mut().push(inv.clone());
            Ok(inv)
        }
        async fn list_invites(&self, c: i64) -> Result<Vec<Invite>> {
            Ok(self.invites.borrow().iter().filter(|i| i.conversation_id == c).cloned().collect())
        }
        async fn revoke_invite(&self, c: i64, code: &str) -> Result<bool> {
            let mut inv = self.invites.borrow_mut();
            match inv.iter_mut().find(|i| i.conversation_id == c && i.code == code) {
                Some(i) => {
                    i.revoked_at = Some(Utc::now());
                    Ok(true)
                }
                None => Ok(false),
            }
        }
        async fn find_by_code(&self, code: &str) -> Result<Option<InviteTarget>> {
            let inv = self.invites.borrow().iter().find(|i| i.code == code).cloned();
            Ok(inv.map(|invite| {
                let owner_id = self
                    .conversations
                    .borrow()
                    .iter()
                    .find(|(id, ..)| *id == invite.conversation_id)
                    .and_then(|(_, _, _, o, ..)| *o);
                InviteTarget {
                    invite,
                    title: "팀방".into(),
                    kind: "group".into(),
                    participant_count: 3,
                    owner_id,
                }
            }))
        }
        async fn consume_and_join(&self, id: i64, c: i64, u: i64) -> Result<Option<AcceptOutcome>> {
            let mut inv = self.invites.borrow_mut();
            let Some(i) = inv.iter_mut().find(|i| i.id == id) else {
                return Ok(None);
            };
            // 어댑터의 SQL 게이트를 흉내낸다 — 판정과 증가가 한 문장이다.
            if i.revoked_at.is_some()
                || i.expires_at <= Utc::now()
                || i.max_uses.is_some_and(|m| i.used_count >= m)
            {
                return Ok(None);
            }
            i.used_count += 1;
            self.members.borrow_mut().push((c, u, Role::Member, Kind::Group));
            self.joined.borrow_mut().push((c, u));
            Ok(Some(AcceptOutcome { conversation_id: c, joined: true }))
        }
        async fn is_blocked(&self, blocker: i64, target: i64) -> Result<bool> {
            Ok(self.blocks.borrow().contains(&(blocker, target)))
        }
        async fn channels(
            &self,
            _q: &str,
            _me: i64,
            _sort: ChannelSort,
            _l: i64,
            _o: i64,
        ) -> Result<Vec<ChannelCard>> {
            Ok(vec![])
        }
        async fn count_channels(&self, _q: &str) -> Result<i64> {
            Ok(0)
        }
        async fn conversation_facts(&self, c: i64) -> Result<Option<RoomFacts>> {
            Ok(self.conversations.borrow().iter().find(|(id, ..)| *id == c).map(
                |(_, k, v, o, mm, ph)| RoomFacts {
                    kind: *k,
                    visibility: *v,
                    owner_id: *o,
                    max_members: *mm,
                    password_hash: ph.clone(),
                },
            ))
        }
        async fn join(&self, c: i64, u: i64, capacity: i64) -> Result<bool> {
            // 실제 어댑터(FOR UPDATE + COUNT)를 흉내낸다 — 현재 인원이 정원 미만일 때만 넣는다.
            let current = self.members.borrow().iter().filter(|(cc, ..)| *cc == c).count() as i64;
            if current >= capacity {
                return Ok(false);
            }
            self.members.borrow_mut().push((c, u, Role::Member, Kind::Group));
            self.joined.borrow_mut().push((c, u));
            Ok(true)
        }
    }

    fn svc(f: Fake) -> InviteService<Fake, FixedCode> {
        InviteService::new(f, FixedCode("CODE"))
    }

    // ── 생성 ──────────────────────────────────────────────────────────────

    #[tokio::test]
    async fn only_the_owner_creates_a_link() {
        let f = Fake::with_group(10);
        f.members.borrow_mut().push((1, 11, Role::Member, Kind::Group));
        let s = svc(f);
        assert!(s.create(10, 1, None, None).await.unwrap().is_ok());
        assert_eq!(s.create(11, 1, None, None).await.unwrap().unwrap_err(), ChatError::NotOwner);
    }

    /// 참여하지 않은 대화는 **없는 것으로 답한다** — id 를 넣어 보며 존재를 알아낼 수 없어야 한다.
    #[tokio::test]
    async fn a_stranger_is_told_the_conversation_does_not_exist() {
        let s = svc(Fake::with_group(10));
        assert_eq!(s.create(99, 1, None, None).await.unwrap().unwrap_err(), ChatError::NotFound);
    }

    /// 만료 없는 링크는 만들 수 없다 — 요청이 없어도 기본값이 붙는다.
    #[tokio::test]
    async fn every_link_gets_an_expiry_even_when_none_was_asked_for() {
        let s = svc(Fake::with_group(10));
        let inv = s.create(10, 1, None, None).await.unwrap().unwrap();
        // 정확한 초를 단언하면 실행 시간에 따라 흔들린다 — **기본값 근처의 미래**임이 규칙이다.
        assert!(inv.expires_at > Utc::now());
        let hours = (inv.expires_at - Utc::now()).num_hours();
        assert!(
            hours > dom::INVITE_DEFAULT_TTL_DAYS * 24 - 2 && hours <= dom::INVITE_DEFAULT_TTL_DAYS * 24,
            "기본 {}일이어야 하는데 {hours}시간이 남았다",
            dom::INVITE_DEFAULT_TTL_DAYS
        );
    }

    #[tokio::test]
    async fn an_absurd_expiry_is_clamped_not_accepted() {
        let s = svc(Fake::with_group(10));
        let inv = s.create(10, 1, Some(36_500), None).await.unwrap().unwrap();
        assert!(inv.expires_at < Utc::now() + Duration::days(dom::INVITE_MAX_TTL_DAYS + 1));
    }

    /// 0회 쓸 수 있는 링크는 만들 이유가 없다 — 무제한으로 읽는다.
    #[tokio::test]
    async fn a_zero_use_cap_means_unlimited_not_dead_on_arrival() {
        let s = svc(Fake::with_group(10));
        assert_eq!(s.create(10, 1, None, Some(0)).await.unwrap().unwrap().max_uses, None);
        assert_eq!(s.create(10, 1, None, Some(5)).await.unwrap().unwrap().max_uses, Some(5));
    }

    /// 1:1 에 링크를 두면 참여자 2명이라는 전제가 링크 한 번에 깨진다.
    #[tokio::test]
    async fn a_direct_conversation_cannot_have_an_invite_link() {
        let f = Fake::default();
        f.members.borrow_mut().push((1, 10, Role::Owner, Kind::Direct));
        assert_eq!(
            svc(f).create(10, 1, None, None).await.unwrap().unwrap_err(),
            ChatError::DirectHasFixedParticipants
        );
    }

    // ── 수락 ──────────────────────────────────────────────────────────────

    #[tokio::test]
    async fn accepting_a_live_link_joins_the_conversation() {
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, None);
        let s = svc(f);
        let out = s.accept(20, "abc").await.unwrap().unwrap();
        assert_eq!(out, AcceptOutcome { conversation_id: 1, joined: true });
        assert_eq!(s.repo.invites.borrow()[0].used_count, 1);
    }

    /// 링크를 두 번 열었을 뿐인데 남은 자리가 줄면 안 된다.
    #[tokio::test]
    async fn opening_the_same_link_twice_does_not_burn_a_second_seat() {
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, Some(1));
        let s = svc(f);
        s.accept(20, "abc").await.unwrap().unwrap();
        let again = s.accept(20, "abc").await.unwrap().unwrap();
        assert!(!again.joined, "이미 참여 중이면 새로 들어간 것이 아니다");
        assert_eq!(s.repo.invites.borrow()[0].used_count, 1, "자리는 한 번만 소비된다");
    }

    #[tokio::test]
    async fn an_expired_or_revoked_or_exhausted_link_is_refused() {
        for (label, setup) in [
            ("만료", -1i64),
            ("살아있음", 7),
        ] {
            let f = Fake::with_group(10);
            f.invite(1, "abc", setup, None);
            let r = svc(f).accept(20, "abc").await.unwrap();
            if label == "만료" {
                assert_eq!(r.unwrap_err(), ChatError::InviteUnusable);
            } else {
                assert!(r.is_ok());
            }
        }
        // 폐기
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, None);
        f.invites.borrow_mut()[0].revoked_at = Some(Utc::now());
        assert_eq!(
            svc(f).accept(20, "abc").await.unwrap().unwrap_err(),
            ChatError::InviteUnusable
        );
        // 상한 초과
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, Some(1));
        f.invites.borrow_mut()[0].used_count = 1;
        assert_eq!(
            svc(f).accept(20, "abc").await.unwrap().unwrap_err(),
            ChatError::InviteUnusable
        );
    }

    /// 차단당한 사람이 링크 하나로 차단을 무효화하면 차단이 차단이 아니다.
    #[tokio::test]
    async fn a_blocked_user_cannot_walk_in_through_a_link() {
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, None);
        f.blocks.borrow_mut().push((10, 20));
        let s = svc(f);
        assert_eq!(s.accept(20, "abc").await.unwrap().unwrap_err(), ChatError::InviteUnusable);
        assert_eq!(s.repo.invites.borrow()[0].used_count, 0, "거부는 자리를 먹지 않는다");
    }

    #[tokio::test]
    async fn an_unknown_code_is_simply_not_found() {
        let s = svc(Fake::with_group(10));
        assert_eq!(s.accept(20, "nope").await.unwrap().unwrap_err(), ChatError::NotFound);
    }

    // ── 미리보기 ──────────────────────────────────────────────────────────

    /// 로그인 없이도 어디에 들어가는지는 볼 수 있다 — 그렇지 않으면 사용자는
    /// 무엇에 로그인하는지 모른 채 로그인해야 한다.
    #[tokio::test]
    async fn a_preview_works_without_a_logged_in_viewer() {
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, None);
        let p = svc(f).preview("abc", None).await.unwrap().unwrap();
        assert_eq!(p.conversation_title, "팀방");
        assert_eq!(p.participant_count, 3);
        assert!(p.usable);
    }

    /// 화면이 같은 규칙을 또 쓰다가 시계 차이로 다른 답을 내지 않도록 서버가 판정해 준다.
    #[tokio::test]
    async fn the_server_decides_usability_not_the_screen() {
        let f = Fake::with_group(10);
        f.invite(1, "abc", -1, None);
        assert!(!svc(f).preview("abc", None).await.unwrap().unwrap().usable);
    }

    /// 차단당한 사람에게도 **못 쓴다는 사실만** 알린다 — 차단이라고 말하면 그 사실이 샌다.
    #[tokio::test]
    async fn a_blocked_viewer_sees_an_unusable_link_not_a_block_notice() {
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, None);
        f.blocks.borrow_mut().push((10, 20));
        let p = svc(f).preview("abc", Some(20)).await.unwrap().unwrap();
        assert!(!p.usable);
        // 만료된 링크를 본 것과 **구별할 수 없어야** 한다.
        let f2 = Fake::with_group(10);
        f2.invite(1, "abc", -1, None);
        let q = svc(f2).preview("abc", None).await.unwrap().unwrap();
        assert_eq!(p.usable, q.usable);
    }

    // ── 공개 채널 참여 ────────────────────────────────────────────────────

    #[tokio::test]
    async fn joining_needs_a_public_channel() {
        let f = Fake::default();
        f.conversations.borrow_mut().push((7, Kind::Channel, Visibility::Public, Some(10), None, None));
        f.conversations.borrow_mut().push((8, Kind::Channel, Visibility::Private, Some(10), None, None));
        f.conversations.borrow_mut().push((9, Kind::Group, Visibility::Public, Some(10), None, None));
        let s = svc(f);
        assert!(s.join(20, 7, None).await.unwrap().unwrap().joined);
        assert_eq!(s.join(21, 8, None).await.unwrap().unwrap_err(), ChatError::NotJoinable);
        assert_eq!(s.join(21, 9, None).await.unwrap().unwrap_err(), ChatError::NotJoinable);
    }

    /// 디렉터리 경로에는 숨길 것이 없다 — 채널이 있다는 사실은 이미 공개돼 있다.
    #[tokio::test]
    async fn a_blocked_user_is_told_plainly_they_cannot_join_a_public_channel() {
        let f = Fake::default();
        f.conversations.borrow_mut().push((7, Kind::Channel, Visibility::Public, Some(10), None, None));
        f.blocks.borrow_mut().push((10, 20));
        assert_eq!(
            svc(f).join(20, 7, None).await.unwrap().unwrap_err(),
            ChatError::BlockedFromConversation
        );
    }

    /// 두 번 눌러도 두 번 들어가지 않는다.
    #[tokio::test]
    async fn joining_twice_is_idempotent() {
        let f = Fake::default();
        f.conversations.borrow_mut().push((7, Kind::Channel, Visibility::Public, Some(10), None, None));
        let s = svc(f);
        assert!(s.join(20, 7, None).await.unwrap().unwrap().joined);
        assert!(!s.join(20, 7, None).await.unwrap().unwrap().joined);
    }

    /// 방장이 자기 채널에 참여하는 상황에서 "자기 자신을 차단했는가"를 묻지 않는다.
    #[tokio::test]
    async fn the_owner_is_never_checked_against_their_own_block_list() {
        let f = Fake::default();
        f.conversations.borrow_mut().push((7, Kind::Channel, Visibility::Public, Some(10), None, None));
        f.blocks.borrow_mut().push((10, 10));
        assert!(svc(f).join(10, 7, None).await.unwrap().is_ok());
    }

    /// 정원이 찬 방은 참여를 거부한다(§16-3-A) — 커스텀 정원을 낮게 잡아 두면 그 값을 쓴다.
    #[tokio::test]
    async fn a_full_room_rejects_new_joins() {
        let f = Fake::default();
        f.conversations.borrow_mut().push((7, Kind::Channel, Visibility::Public, Some(10), Some(2), None));
        f.members.borrow_mut().push((7, 10, Role::Owner, Kind::Channel));
        f.members.borrow_mut().push((7, 11, Role::Member, Kind::Channel));
        assert_eq!(
            svc(f).join(20, 7, None).await.unwrap().unwrap_err(),
            ChatError::TooManyParticipants
        );
    }

    /// 정원을 안 정한 방은 전역 기본(`MAX_PARTICIPANTS`)까지는 받는다 — 방금 만든 방에서
    /// 바로 막히면 안 된다.
    #[tokio::test]
    async fn a_room_without_a_custom_cap_still_uses_the_global_default() {
        let f = Fake::default();
        f.conversations.borrow_mut().push((7, Kind::Channel, Visibility::Public, Some(10), None, None));
        f.members.borrow_mut().push((7, 10, Role::Owner, Kind::Channel));
        assert!(svc(f).join(20, 7, None).await.unwrap().unwrap().joined);
    }

    /// 비밀방은 비밀번호 없이 들어갈 수 없다.
    #[tokio::test]
    async fn a_locked_room_needs_the_right_password() {
        let f = Fake::default();
        let hash = crate::pwhash::hash("open-sesame").await.unwrap();
        f.conversations.borrow_mut().push((7, Kind::Channel, Visibility::Public, Some(10), None, Some(hash)));
        let s = svc(f);
        assert_eq!(
            s.join(20, 7, None).await.unwrap().unwrap_err(),
            ChatError::PasswordRequired
        );
        assert_eq!(
            s.join(20, 7, Some("wrong")).await.unwrap().unwrap_err(),
            ChatError::WrongPassword
        );
        assert!(s.join(20, 7, Some("open-sesame")).await.unwrap().unwrap().joined);
    }

    /// 비밀번호가 없는 방은 아무거나 보내도(또는 안 보내도) 그냥 들어간다.
    #[tokio::test]
    async fn an_unlocked_room_ignores_whatever_password_is_sent() {
        let f = Fake::default();
        f.conversations.borrow_mut().push((7, Kind::Channel, Visibility::Public, Some(10), None, None));
        assert!(svc(f).join(20, 7, Some("whatever")).await.unwrap().unwrap().joined);
    }

    // ── 폐기 ──────────────────────────────────────────────────────────────

    /// 없는 코드를 폐기해도 성공이다 — 404 를 주면 화면이 "실패"를 그리고
    /// 사용자는 링크가 아직 살아 있다고 여긴다.
    #[tokio::test]
    async fn revoking_a_link_that_is_already_gone_still_succeeds() {
        let s = svc(Fake::with_group(10));
        assert!(s.revoke(10, 1, "nope").await.unwrap().is_ok());
    }

    /// 폐기된 링크는 그 뒤로 아무도 들여보내지 않는다.
    #[tokio::test]
    async fn revoking_closes_the_door_for_everyone() {
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, None);
        let s = svc(f);
        s.revoke(10, 1, "abc").await.unwrap().unwrap();
        assert_eq!(s.accept(20, "abc").await.unwrap().unwrap_err(), ChatError::InviteUnusable);
    }

    /// 코드만으로 폐기되면 남의 대화 링크를 코드 추측으로 없앨 수 있다.
    #[tokio::test]
    async fn a_link_can_only_be_revoked_from_inside_its_own_conversation() {
        let f = Fake::with_group(10);
        f.invite(1, "abc", 7, None);
        // 방장이지만 **다른 대화**의 방장이다.
        f.members.borrow_mut().push((2, 10, Role::Owner, Kind::Group));
        let s = svc(f);
        s.revoke(10, 2, "abc").await.unwrap().unwrap();
        assert!(s.repo.invites.borrow()[0].revoked_at.is_none(), "다른 대화의 링크는 그대로다");
    }
}
