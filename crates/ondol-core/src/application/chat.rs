//! 유스케이스: 채팅 (D-169) — 대화 생성·조회·전송·읽음·참여자 관리의 조율.
//!
//! 판정은 [`crate::domain::chat`], 영속화는 [`ChatRepository`] 포트가 맡는다.
//! 여기는 그 둘을 잇기만 한다 — **sqlx 도 AppState 도 모른다** (D-159).
//! 인프라 오류는 `Err`(→500), 도메인 거부는 `Ok(Err(..))`.

use std::future::Future;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::domain::chat as dom;
use crate::domain::chat::{ChatError, Kind, Removal, Role};
use crate::error::Result;

/// 대화 한 건의 기본 정보 — 목록·상세 공통.
#[derive(Debug, Clone, Serialize)]
pub struct Conversation {
    pub id: i64,
    /// 'direct' | 'group'
    pub kind: String,
    pub title: String,
    pub created_by: Option<i64>,
    pub created_at: DateTime<Utc>,
    /// 마지막 메시지 시각(없으면 생성 시각) — 목록 정렬 기준.
    pub updated_at: DateTime<Utc>,
}

impl Conversation {
    pub fn kind_enum(&self) -> Kind {
        dom::Kind::parse(&self.kind).unwrap_or(Kind::Group)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Participant {
    pub user_id: i64,
    pub name: String,
    /// 'owner' | 'member'
    pub role: String,
    pub joined_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub id: i64,
    pub conversation_id: i64,
    /// 탈퇴 회원의 메시지는 작성자가 비어 있다(본문은 남는다).
    pub sender_id: Option<i64>,
    pub sender_name: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

/// 목록 한 줄 — 대화 + 참여자 미리보기 + 마지막 메시지 + 내 안읽음 수.
#[derive(Debug, Clone, Serialize)]
pub struct ConversationCard {
    #[serde(flatten)]
    pub conversation: Conversation,
    pub participants: Vec<Participant>,
    pub last_message: Option<Message>,
    pub unread: i64,
    /// 이 대화에서의 내 역할.
    pub my_role: String,
}

/// 상세 — 참여자 전원 + 내 역할.
#[derive(Debug, Clone, Serialize)]
pub struct ConversationDetail {
    #[serde(flatten)]
    pub conversation: Conversation,
    pub participants: Vec<Participant>,
    pub my_role: String,
    pub unread: i64,
}

/// 대화 생성 결과 — direct 는 기존 대화를 그대로 돌려줄 수 있다(중복 생성 금지).
#[derive(Debug, Clone, Copy)]
pub struct CreatedConversation {
    pub id: i64,
    /// false = 이미 있던 direct 대화를 재사용했다.
    pub created: bool,
}

/// 참여자 제거 결과 — 방장 승계·빈 대화 정리까지 포함한 실제 결말.
#[derive(Debug, Clone, Copy)]
pub struct RemovalOutcome {
    pub removal: Removal,
    /// 방장이 나가 자리를 물려받은 사람(있다면).
    pub new_owner: Option<i64>,
    /// 마지막 참여자가 나가 대화까지 정리됐는가.
    pub conversation_deleted: bool,
}

/// 채팅 영속화 포트 — 어댑터는 `infrastructure::chat_repository`.
///
/// 트랜잭션·UNIQUE 충돌 흡수 같은 **원자성 수단은 어댑터의 몫**이다. 유스케이스는
/// "같은 두 사람의 direct 는 하나뿐"만 알고, 그걸 지키는 방법(UNIQUE + ON CONFLICT)은 모른다.
pub trait ChatRepository: Send + Sync {
    /// 내 역할과 대화 종류를 한 번에 — 모든 권한 판정의 입구다.
    fn membership(
        &self,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<Option<(Role, Kind)>>> + Send;

    fn find(&self, conversation_id: i64) -> impl Future<Output = Result<Option<Conversation>>> + Send;

    fn list_for_user(
        &self,
        user_id: i64,
        limit: i64,
        offset: i64,
    ) -> impl Future<Output = Result<Vec<ConversationCard>>> + Send;

    fn count_for_user(&self, user_id: i64) -> impl Future<Output = Result<i64>> + Send;

    fn participants(
        &self,
        conversation_id: i64,
    ) -> impl Future<Output = Result<Vec<Participant>>> + Send;

    /// 실존 회원 id 만 골라 돌려준다 — 없는 회원을 참여자로 넣으면 FK 로 터진다.
    fn existing_users(&self, ids: &[i64]) -> impl Future<Output = Result<Vec<i64>>> + Send;

    /// 대화 생성. `direct_key` 가 있으면 **이미 있는 대화를 원자적으로 재사용**한다.
    fn create(
        &self,
        kind: Kind,
        title: &str,
        creator: i64,
        participants: &[i64],
        direct_key: Option<&str>,
    ) -> impl Future<Output = Result<CreatedConversation>> + Send;

    /// 커서 페이지네이션 — `before` 보다 작은 id 를 최신순 `limit` 건.
    fn messages(
        &self,
        conversation_id: i64,
        before: Option<i64>,
        limit: i64,
    ) -> impl Future<Output = Result<Vec<Message>>> + Send;

    fn latest_message_id(
        &self,
        conversation_id: i64,
    ) -> impl Future<Output = Result<Option<i64>>> + Send;

    /// 메시지 저장 + 대화의 `last_message_at` 갱신(한 트랜잭션).
    fn insert_message(
        &self,
        conversation_id: i64,
        sender_id: i64,
        content: &str,
    ) -> impl Future<Output = Result<Message>> + Send;

    fn read_cursor(
        &self,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<Option<i64>>> + Send;

    fn set_read_cursor(
        &self,
        conversation_id: i64,
        user_id: i64,
        up_to: i64,
    ) -> impl Future<Output = Result<()>> + Send;

    fn add_participants(
        &self,
        conversation_id: i64,
        user_ids: &[i64],
    ) -> impl Future<Output = Result<()>> + Send;

    fn remove_participant(
        &self,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<()>> + Send;

    /// 남은 참여자 `(user_id, 가입 순번)` — 방장 승계 판정용.
    fn remaining_participants(
        &self,
        conversation_id: i64,
    ) -> impl Future<Output = Result<Vec<(i64, i64)>>> + Send;

    fn set_role(
        &self,
        conversation_id: i64,
        user_id: i64,
        role: Role,
    ) -> impl Future<Output = Result<()>> + Send;

    fn delete_conversation(&self, conversation_id: i64) -> impl Future<Output = Result<()>> + Send;

    /// 전체 안읽음 배지 — 모든 대화 합.
    fn unread_total(&self, user_id: i64) -> impl Future<Output = Result<i64>> + Send;

    fn unread_in(
        &self,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<i64>> + Send;

    /// 회원 검색(닉네임/아이디 부분일치) — 상대 찾기.
    fn search_users(
        &self,
        q: &str,
        limit: i64,
    ) -> impl Future<Output = Result<Vec<(i64, String)>>> + Send;

    /// 푸시 토큰 등록(같은 토큰은 소유자·최종확인 시각만 갱신).
    fn upsert_push_token(
        &self,
        user_id: i64,
        token: &str,
        platform: &str,
    ) -> impl Future<Output = Result<()>> + Send;
}

pub struct ChatService<R: ChatRepository> {
    repo: R,
}

impl<R: ChatRepository> ChatService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub fn repo(&self) -> &R {
        &self.repo
    }

    pub async fn list(&self, user_id: i64, limit: i64, offset: i64) -> Result<Vec<ConversationCard>> {
        self.repo.list_for_user(user_id, limit, offset).await
    }

    pub async fn count(&self, user_id: i64) -> Result<i64> {
        self.repo.count_for_user(user_id).await
    }

    pub async fn unread_total(&self, user_id: i64) -> Result<i64> {
        self.repo.unread_total(user_id).await
    }

    pub async fn search_users(&self, q: &str, limit: i64) -> Result<Vec<(i64, String)>> {
        let q = q.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        self.repo.search_users(q, limit).await
    }

    pub async fn register_push_token(
        &self,
        user_id: i64,
        token: &str,
        platform: &str,
    ) -> Result<bool> {
        let token = token.trim();
        if token.is_empty() {
            return Ok(false);
        }
        self.repo.upsert_push_token(user_id, token, platform).await?;
        Ok(true)
    }

    /// 대화 생성 — direct 는 같은 두 사람의 기존 대화를 재사용한다.
    pub async fn create(
        &self,
        creator: i64,
        kind: Kind,
        title: &str,
        participant_ids: &[i64],
    ) -> Result<std::result::Result<CreatedConversation, ChatError>> {
        let all = match dom::normalize_participants(kind, creator, participant_ids) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let title = match dom::normalize_title(kind, title) {
            Ok(t) => t,
            Err(e) => return Ok(Err(e)),
        };
        // 실존 회원만 참여자가 될 수 있다 — 없는 id 는 FK 위반(500)이 아니라 거절(400)이어야 한다.
        let existing = self.repo.existing_users(&all).await?;
        if existing.len() != all.len() {
            return Ok(Err(ChatError::UnknownParticipant));
        }
        let key = if kind == Kind::Direct {
            let peer = all.iter().copied().find(|id| *id != creator).unwrap_or(creator);
            Some(dom::direct_key(creator, peer))
        } else {
            None
        };
        let out = self.repo.create(kind, &title, creator, &all, key.as_deref()).await?;
        Ok(Ok(out))
    }

    pub async fn detail(
        &self,
        actor: i64,
        conversation_id: i64,
    ) -> Result<std::result::Result<ConversationDetail, ChatError>> {
        let Some((role, _kind)) = self.repo.membership(conversation_id, actor).await? else {
            return Ok(Err(ChatError::NotParticipant));
        };
        let Some(conversation) = self.repo.find(conversation_id).await? else {
            return Ok(Err(ChatError::NotParticipant));
        };
        let participants = self.repo.participants(conversation_id).await?;
        let unread = self.repo.unread_in(conversation_id, actor).await?;
        Ok(Ok(ConversationDetail {
            conversation,
            participants,
            my_role: role.as_str().to_string(),
            unread,
        }))
    }

    pub async fn messages(
        &self,
        actor: i64,
        conversation_id: i64,
        before: Option<i64>,
        limit: i64,
    ) -> Result<std::result::Result<Vec<Message>, ChatError>> {
        if self.repo.membership(conversation_id, actor).await?.is_none() {
            return Ok(Err(ChatError::NotParticipant));
        }
        Ok(Ok(self.repo.messages(conversation_id, before, limit).await?))
    }

    /// 메시지 전송 — 참여자만, 본문 검증 후 저장.
    pub async fn send(
        &self,
        actor: i64,
        conversation_id: i64,
        raw: &str,
    ) -> Result<std::result::Result<Message, ChatError>> {
        if self.repo.membership(conversation_id, actor).await?.is_none() {
            return Ok(Err(ChatError::NotParticipant));
        }
        let content = match dom::Content::new(raw) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let msg = self
            .repo
            .insert_message(conversation_id, actor, content.as_str())
            .await?;
        Ok(Ok(msg))
    }

    /// 읽음 처리 — 커서는 뒤로 가지 않고, 실재하는 메시지를 넘지 않는다.
    /// 반환값은 **적용된 커서**(변화 없으면 기존 값).
    pub async fn mark_read(
        &self,
        actor: i64,
        conversation_id: i64,
        up_to: i64,
    ) -> Result<std::result::Result<Option<i64>, ChatError>> {
        if self.repo.membership(conversation_id, actor).await?.is_none() {
            return Ok(Err(ChatError::NotParticipant));
        }
        let latest = self.repo.latest_message_id(conversation_id).await?;
        let capped = dom::clamp_read(up_to, latest);
        let current = self.repo.read_cursor(conversation_id, actor).await?;
        let next = dom::advance_read(current, capped);
        if next != current {
            if let Some(v) = next {
                self.repo.set_read_cursor(conversation_id, actor, v).await?;
            }
        }
        Ok(Ok(next))
    }

    /// 초대 — 그룹 방장만. 이미 참여 중인 사람은 조용히 걸러진다(오류가 아니다).
    pub async fn invite(
        &self,
        actor: i64,
        conversation_id: i64,
        user_ids: &[i64],
    ) -> Result<std::result::Result<Vec<i64>, ChatError>> {
        let membership = self.repo.membership(conversation_id, actor).await?;
        let (role, kind) = match membership {
            Some(v) => v,
            None => return Ok(Err(ChatError::NotParticipant)),
        };
        if let Err(e) = dom::authorize_invite(kind, Some(role)) {
            return Ok(Err(e));
        }
        let current: Vec<i64> = self
            .repo
            .participants(conversation_id)
            .await?
            .into_iter()
            .map(|p| p.user_id)
            .collect();
        let add = match dom::normalize_invites(&current, user_ids) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        if add.is_empty() {
            return Ok(Ok(add));
        }
        let existing = self.repo.existing_users(&add).await?;
        if existing.len() != add.len() {
            return Ok(Err(ChatError::UnknownParticipant));
        }
        self.repo.add_participants(conversation_id, &add).await?;
        Ok(Ok(add))
    }

    /// 나가기(본인) 또는 내보내기(그룹 방장).
    ///
    /// 방장이 나가면 **가장 먼저 들어온 남은 참여자**가 자리를 잇고, 아무도 남지 않으면
    /// 대화 자체를 정리한다 — 주인 없는 방과 빈 방을 남기지 않는다.
    pub async fn remove_participant(
        &self,
        actor: i64,
        conversation_id: i64,
        target: i64,
    ) -> Result<std::result::Result<RemovalOutcome, ChatError>> {
        let membership = self.repo.membership(conversation_id, actor).await?;
        let (role, kind) = match membership {
            Some(v) => v,
            None => return Ok(Err(ChatError::NotParticipant)),
        };
        let removal = match dom::authorize_removal(kind, Some(role), actor, target) {
            Ok(r) => r,
            Err(e) => return Ok(Err(e)),
        };
        let Some((target_role, _)) = self.repo.membership(conversation_id, target).await? else {
            return Ok(Err(ChatError::NotParticipant));
        };
        self.repo.remove_participant(conversation_id, target).await?;

        let remaining = self.repo.remaining_participants(conversation_id).await?;
        if remaining.is_empty() {
            self.repo.delete_conversation(conversation_id).await?;
            return Ok(Ok(RemovalOutcome {
                removal,
                new_owner: None,
                conversation_deleted: true,
            }));
        }
        let mut new_owner = None;
        if target_role == Role::Owner {
            if let Some(next) = dom::successor_owner(&remaining) {
                self.repo.set_role(conversation_id, next, Role::Owner).await?;
                new_owner = Some(next);
            }
        }
        Ok(Ok(RemovalOutcome {
            removal,
            new_owner,
            conversation_deleted: false,
        }))
    }

    /// 참여자 id 목록 — 실시간 팬아웃·푸시 대상 산출용.
    pub async fn participant_ids(&self, conversation_id: i64) -> Result<Vec<i64>> {
        Ok(self
            .repo
            .participants(conversation_id)
            .await?
            .into_iter()
            .map(|p| p.user_id)
            .collect())
    }
}
