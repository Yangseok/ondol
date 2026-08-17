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
    /// 'direct' | 'group' | 'channel'
    pub kind: String,
    pub title: String,
    /// 그룹·채널 사진 경로 (D-210). 1:1 은 항상 빈 문자열 — 화면이 상대 사진으로 대신 그린다.
    pub avatar: String,
    pub created_by: Option<i64>,
    pub created_at: DateTime<Utc>,
    /// 마지막 메시지 시각(없으면 생성 시각) — 목록 정렬 기준.
    pub updated_at: DateTime<Utc>,
    /// 가입 이전 대화 열람 정책 (2-11)
    pub history_visibility: String,
    /// 공지형 — 방장만 쓴다 (§11-5).
    pub read_only: bool,
    /// 'private' | 'public' (§11-5)
    pub visibility: String,
    /// 공개 채널 주소. 그 외에는 None.
    pub slug: Option<String>,
    /// 방 정원(§16-3-A) — `None` 이면 전역 기본(`effective_capacity`)을 쓴다.
    pub max_members: Option<i64>,
    /// 비밀번호가 걸려 있는가 — 해시 자체는 **여기 담지 않는다**(응답에 그대로 실리면
    /// 클라이언트가 해시를 받게 된다, D-165 "전용 DTO"). 잠겼는지 여부만 필요하다.
    pub locked: bool,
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
    /// 프로필 이미지 (§11-4 2-9) — 없으면 빈 문자열.
    pub sender_avatar: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
    /// 소프트 삭제 (2-2) — 값이 있으면 **본문은 비워서** 내려보낸다.
    /// 자리를 남기는 것이 목적이므로 행은 지우지 않는다.
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<i64>,
    pub attachments: Vec<Attachment>,
    /// 오프라인 큐 멱등키 (2-8)
    pub client_message_id: Option<uuid::Uuid>,
}

/// 첨부 (§11-4 2-1) — 업로드가 메시지보다 먼저 존재할 수 있다(2단계 업로드).
#[derive(Debug, Clone, Serialize)]
pub struct Attachment {
    pub id: i64,
    pub message_id: Option<i64>,
    pub path: String,
    pub mime: String,
    pub size: i64,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub thumb_path: Option<String>,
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
    /// 나에게만 해당하는 설정 (2-6) — 사람마다 다르다.
    pub my_settings: dom::MySettings,
}

/// 설정 부분 갱신 (2-6) — **보낸 필드만 바뀐다**.
///
/// `Option<Option<i64>>` 인 이유: 바깥 `None` 은 "건드리지 않음", 안쪽 `None` 은 "비움"이다.
/// 한 겹으로 두면 "알림 켜기"(비움)와 "이 필드는 안 보냈다"를 구분할 수 없다.
#[derive(Debug, Clone, Copy, Default)]
pub struct SettingsPatch {
    pub muted_until: Option<Option<i64>>,
    pub pinned_at: Option<Option<i64>>,
    pub hidden_at: Option<Option<i64>>,
}

/// 검색 결과 한 줄 — 메시지 + 어느 대화의 것인지.
#[derive(Debug, Clone, Serialize)]
pub struct MessageSearchHit {
    pub message: Message,
    pub conversation_id: i64,
    pub conversation_title: String,
}

/// 상세 — 참여자 전원 + 내 역할.
#[derive(Debug, Clone, Serialize)]
pub struct ConversationDetail {
    #[serde(flatten)]
    pub conversation: Conversation,
    pub participants: Vec<Participant>,
    pub my_role: String,
    pub unread: i64,
    pub my_settings: dom::MySettings,
    /// 내가 이 대화에 들어온 시각 — `since_join` 판정의 기준점 (2-11)
    pub my_joined_at: DateTime<Utc>,
}

/// 생성 요청의 **날것** (§11-5) — 클라이언트가 보낸 그대로. 정규화 전이다.
///
/// [`CreateOptions`] 와 나누는 이유: 이쪽은 믿을 수 없는 입력이고 저쪽은 도메인이 판정을
/// 끝낸 결과다. 한 타입으로 두면 "정규화했는가"를 타입이 말해 주지 못한다.
#[derive(Debug, Clone, Default)]
pub struct CreateRequest {
    pub visibility: dom::Visibility,
    pub slug: String,
    pub read_only: bool,
    /// 방 정원(§16-3-A) — 채널이 아니면 무시한다(`read_only`와 같은 규칙).
    pub max_members: Option<i64>,
    /// 방 비밀번호(날것, 아직 해시 전) — 채널이 아니면 무시한다.
    pub password: Option<String>,
}

/// 생성 시점에만 정해지는 것들 (§11-5) — 공개 범위·주소·공지형·열람 범위·정원·비밀번호.
///
/// **기본값이 전부 닫힌 쪽**이다: 이 구조체를 `Default` 로 만들면 예전과 똑같은 비공개
/// 그룹이 나온다. 새 필드가 늘어나도 부르는 쪽이 모르는 사이에 대화가 열리지 않는다.
#[derive(Debug, Clone)]
pub struct CreateOptions {
    pub visibility: dom::Visibility,
    pub slug: Option<String>,
    pub read_only: bool,
    pub history_visibility: dom::HistoryVisibility,
    pub max_members: Option<i64>,
    /// **이미 해시된** 값 — 이 구조체에는 날것 비밀번호가 닿지 않는다(해시는 `create()`가
    /// 만들기 직전에 한다).
    pub password_hash: Option<String>,
}

impl Default for CreateOptions {
    fn default() -> Self {
        Self {
            visibility: dom::Visibility::Private,
            slug: None,
            read_only: false,
            history_visibility: dom::HistoryVisibility::All,
            max_members: None,
            password_hash: None,
        }
    }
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

    /// 이 주소가 이미 쓰이고 있는가 (§11-5).
    fn slug_taken(&self, slug: &str) -> impl Future<Output = Result<bool>> + Send;

    /// 채널 생성 문턱 — `(행위자의 현재 레벨, 설정된 최소 레벨)`. 채널이 아닌 대화를
    /// 만들 때는 부르지 않는다 — 그룹·1:1 조회마다 왕복을 늘릴 이유가 없다.
    fn channel_creation_gate(&self, user_id: i64) -> impl Future<Output = Result<(i64, i64)>> + Send;

    /// 대화 생성. `direct_key` 가 있으면 **이미 있는 대화를 원자적으로 재사용**한다.
    fn create(
        &self,
        kind: Kind,
        title: &str,
        creator: i64,
        participants: &[i64],
        direct_key: Option<&str>,
        options: &CreateOptions,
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
    /// 메시지 저장. 두 번째 값은 **새로 만들었는가** — `false` 면 멱등키 재시도라
    /// 기존 메시지를 돌려준 것이다(호출부가 201 과 200 을 가른다).
    fn insert_message(
        &self,
        conversation_id: i64,
        sender_id: i64,
        content: &str,
        client_message_id: Option<uuid::Uuid>,
        attachment_ids: &[i64],
    ) -> impl Future<Output = Result<(Message, bool)>> + Send;

    /// 소프트 삭제 (2-2) — 이미 지워졌으면 `false`.
    fn soft_delete_message(&self, message_id: i64, by: i64) -> impl Future<Output = Result<bool>> + Send;

    /// 삭제 권한 판정의 입력 — (대화 id, 작성자, 이미 지워졌는가).
    fn message_facts(
        &self,
        message_id: i64,
    ) -> impl Future<Output = Result<Option<(i64, Option<i64>, bool)>>> + Send;

    /// 최근 N초 안에 이 사람이 보낸 메시지 수 (2-4).
    fn recent_message_count(
        &self,
        sender_id: i64,
        seconds: i64,
    ) -> impl Future<Output = Result<i64>> + Send;

    /// 업로드 등록 (2-1 의 1단계)
    fn insert_attachment(
        &self,
        uploader_id: i64,
        path: &str,
        mime: &str,
        size: i64,
        width: Option<i32>,
        height: Option<i32>,
    ) -> impl Future<Output = Result<Attachment>> + Send;

    /// 여러 메시지의 첨부를 한 번에 — 목록 조회의 N+1 을 피한다.
    fn attachments_for(
        &self,
        message_ids: &[i64],
    ) -> impl Future<Output = Result<Vec<Attachment>>> + Send;

    /// 내가 이 대화에 들어온 시각 — `since_join` 판정의 기준점 (2-11).
    fn joined_at(
        &self,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<Option<DateTime<Utc>>>> + Send;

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

    /// 제목 변경 (2-3) — **API 공백이었다**(생성 시에만 지정 가능했다).
    fn set_title(
        &self,
        conversation_id: i64,
        title: &str,
    ) -> impl Future<Output = Result<()>> + Send;

    /// 아바타 변경 (2-3 뒤쪽 절반, D-210) — `set_title`과 같은 골격.
    fn set_avatar(
        &self,
        conversation_id: i64,
        avatar: &str,
    ) -> impl Future<Output = Result<()>> + Send;

    /// 정원 변경 (§16-3-A) — `None` = 해제(전역 기본으로 복귀).
    fn set_capacity(
        &self,
        conversation_id: i64,
        max_members: Option<i64>,
    ) -> impl Future<Output = Result<()>> + Send;

    /// 비밀번호 변경 (§16-3-A) — **이미 해시된 값**을 받는다. `None` = 제거(자유 입장으로).
    fn set_password_hash(
        &self,
        conversation_id: i64,
        password_hash: Option<String>,
    ) -> impl Future<Output = Result<()>> + Send;

    /// 내 대화 설정 조회 (2-6)
    fn my_settings(
        &self,
        conversation_id: i64,
        user_id: i64,
    ) -> impl Future<Output = Result<dom::MySettings>> + Send;

    /// 내 대화 설정 갱신 — `None` 인 필드는 **건드리지 않는다**(부분 갱신).
    fn update_my_settings(
        &self,
        conversation_id: i64,
        user_id: i64,
        patch: SettingsPatch,
    ) -> impl Future<Output = Result<dom::MySettings>> + Send;

    /// 메시지 검색 (2-7) — 내가 참여한 대화만, 삭제분 제외.
    fn search_messages(
        &self,
        user_id: i64,
        q: &str,
        conversation_id: Option<i64>,
        limit: i64,
    ) -> impl Future<Output = Result<Vec<MessageSearchHit>>> + Send;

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

/// 대화 정보 갱신 결과 — **정규화를 거친 최종값**과 교체 전 아바타.
///
/// 최종값을 돌려주는 이유: 요청 본문의 값이 최종값이라는 보장이 없다(제목은 도메인이
/// 정규화한다). 화면·실시간 이벤트·HTTP 응답 셋이 같은 값을 봐야 한다.
pub struct UpdatedConversation {
    pub title: String,
    pub avatar: String,
    /// 교체 전 아바타 — 새 값과 다를 때만 지울 대상이다. 아바타를 안 바꿨으면 `None`.
    pub previous_avatar: Option<String>,
}

pub struct ChatService<R: ChatRepository> {
    repo: R,
}

impl<R: ChatRepository> ChatService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 참여 여부만 묻는다 — 첨부 업로드·WS 팬아웃 필터가 "이 대화의 참여자인가"를 확인한다.
    ///
    /// **리포지토리를 직접 내보내지 않는다** (D-263): 예전에는 `repo()` 가 `&R` 을 그대로
    /// 돌려줘서 핸들러가 36개 메서드 전부에 닿을 수 있었다. 인가를 서비스가 건다는 약속이
    /// 우회 가능한 채로 남아 있으면, D-231 이 스튜디오에서 지운 것과 같은 위험이 된다 —
    /// "판정을 직접 부를 수 있으면 부르는 것을 잊을 수도 있다".
    pub async fn is_participant(&self, conversation_id: i64, user_id: i64) -> Result<bool> {
        Ok(self.repo.membership(conversation_id, user_id).await?.is_some())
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
    /// 대화 생성. 채널이면 [`CreateRequest`] 의 공개 설정이 함께 정규화된다 (§11-5).
    pub async fn create(
        &self,
        creator: i64,
        kind: Kind,
        title: &str,
        participant_ids: &[i64],
        req: &CreateRequest,
    ) -> Result<std::result::Result<CreatedConversation, ChatError>> {
        // 정원·비밀번호는 채널에서만 뜻이 있다 — `read_only` 와 같은 규칙(비채널 요청은
        // 조용히 무시한다, 사용자가 실수로 그룹에 정원을 보내도 에러가 아니라 무시로 답한다).
        let max_members = if kind == Kind::Channel {
            match dom::normalize_capacity(req.max_members) {
                Ok(c) => c,
                Err(e) => return Ok(Err(e)),
            }
        } else {
            None
        };
        let all = match dom::normalize_participants(kind, creator, participant_ids, max_members) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let title = match dom::normalize_title(kind, title) {
            Ok(t) => t,
            Err(e) => return Ok(Err(e)),
        };
        // 채널 생성 레벨 문턱 — 그룹·1:1 은 초대로만 사람이 들어와 대상이 아니다 (§16-2).
        if kind == Kind::Channel {
            let (actor_level, min_level) = self.repo.channel_creation_gate(creator).await?;
            if let Err(e) = dom::ensure_channel_level(kind, actor_level, min_level) {
                return Ok(Err(e));
            }
        }
        // 비밀번호도 채널 전용 — 형식 검증 후 여기서 해시한다(async, `CreateOptions`에는
        // 해시만 넣는다).
        let password_hash = if kind == Kind::Channel {
            match &req.password {
                Some(raw) => {
                    let normalized = match dom::normalize_room_password(raw) {
                        Ok(p) => p,
                        Err(e) => return Ok(Err(e)),
                    };
                    Some(crate::pwhash::hash(&normalized).await?)
                }
                None => None,
            }
        } else {
            None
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
        // 공개 범위와 주소는 짝이다 — 판정은 도메인이 한다(핸들러가 조합하면 두 경로가 갈린다).
        let (visibility, slug) = match dom::normalize_visibility(kind, req.visibility, &req.slug) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        if let Some(s) = &slug {
            // 주소는 UNIQUE 라 경합은 DB 가 막지만, 먼저 물어봐야 사용자가 **왜** 안 되는지 안다.
            if self.repo.slug_taken(s).await? {
                return Ok(Err(ChatError::SlugTaken));
            }
        }
        let options = CreateOptions {
            visibility,
            slug,
            // 공지형은 채널에서만 뜻이 있다 — 그룹을 공지형으로 만들면 그건 그냥 방장의 독백이다.
            read_only: req.read_only && kind == Kind::Channel,
            history_visibility: dom::HistoryVisibility::default_for(kind),
            max_members,
            password_hash,
        };
        let out = self.repo.create(kind, &title, creator, &all, key.as_deref(), &options).await?;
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
        let my_settings = self.repo.my_settings(conversation_id, actor).await?;
        let my_joined_at = self
            .repo
            .joined_at(conversation_id, actor)
            .await?
            .unwrap_or_else(chrono::Utc::now);
        Ok(Ok(ConversationDetail {
            my_settings,
            my_joined_at,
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
        let mut msgs = self.repo.messages(conversation_id, before, limit).await?;

        // 열람 범위 (2-11) — `since_join` 이면 내가 들어오기 전 메시지를 **잘라낸다**.
        //
        // 여기서 거르는 이유(SQL 이 아니라): 판정 규칙이 도메인에 있고, 조건을 SQL 에 심으면
        // 그 규칙이 두 곳에 살게 된다. 페이지 크기가 줄어드는 것은 감수한다 — 이 정책이 켜진
        // 대화는 공개 채널이고, 거기서는 가입 시점 이전이 애초에 페이지에 잡히지 않는다.
        let visibility = self
            .repo
            .find(conversation_id)
            .await?
            .map(|c| dom::HistoryVisibility::parse(&c.history_visibility))
            .unwrap_or(dom::HistoryVisibility::All);
        if visibility == dom::HistoryVisibility::SinceJoin {
            let joined = self.repo.joined_at(conversation_id, actor).await?;
            // 참여 기록이 없으면(경합으로 방금 나갔다) **아무것도 보여주지 않는다**.
            let joined_ts = joined.map(|t| t.timestamp()).unwrap_or(i64::MAX);
            msgs.retain(|m| {
                dom::is_within_history(m.created_at.timestamp(), visibility, joined_ts)
            });
        }

        // 첨부는 한 번에 읽는다 — 메시지마다 조회하면 페이지 하나가 N+1 쿼리가 된다.
        let ids: Vec<i64> = msgs.iter().map(|m| m.id).collect();
        let atts = self.repo.attachments_for(&ids).await?;
        for m in &mut msgs {
            m.attachments = atts.iter().filter(|a| a.message_id == Some(m.id)).cloned().collect();
        }
        Ok(Ok(msgs))
    }

    /// 메시지 전송 — 참여자만, 본문 검증 후 저장.
    pub async fn send(
        &self,
        actor: i64,
        conversation_id: i64,
        raw: &str,
        client_message_id: Option<uuid::Uuid>,
        attachment_ids: &[i64],
    ) -> Result<std::result::Result<(Message, bool), ChatError>> {
        let Some((role, _kind)) = self.repo.membership(conversation_id, actor).await? else {
            return Ok(Err(ChatError::NotParticipant));
        };

        // 공지 채널에서는 방장만 쓴다 (§11-5). 참여 확인 **뒤**에 본다 —
        // 앞에 두면 참여하지 않은 대화의 read_only 여부가 밖에서 읽힌다.
        let read_only = self.repo.find(conversation_id).await?.map(|c| c.read_only).unwrap_or(false);
        if !dom::can_send_in(read_only, role) {
            return Ok(Err(ChatError::ReadOnly));
        }

        // 본문·첨부 둘 다 비면 보낼 수 없다 (2-1) — 스키마로 표현할 수 없는 규칙이다.
        if !dom::is_sendable(raw, attachment_ids.len()) {
            return Ok(Err(if raw.trim().chars().count() > dom::MAX_CONTENT_LEN {
                ChatError::ContentTooLong
            } else {
                ChatError::EmptyContent
            }));
        }

        // 레이트리밋 (2-4) — **재시도는 세지 않는다**: 멱등키가 있으면 이미 보낸 것을
        // 다시 받는 것일 수 있고, 그것을 도배로 세면 재시도가 잠금을 유발한다.
        if client_message_id.is_none() {
            let burst = self
                .repo
                .recent_message_count(actor, dom::RATE_BURST.seconds)
                .await?;
            let minute = self
                .repo
                .recent_message_count(actor, dom::RATE_SUSTAINED.seconds)
                .await?;
            if dom::rate_limited(burst, minute) {
                return Ok(Err(ChatError::RateLimited));
            }
        }

        let out = self
            .repo
            .insert_message(conversation_id, actor, raw.trim(), client_message_id, attachment_ids)
            .await?;
        Ok(Ok(out))
    }

    /// 메시지 소프트 삭제 (2-2) — 본인 또는 그룹 방장.
    ///
    /// **자리를 남긴다**: 행을 지우면 대화 맥락에 구멍이 생기고, 신고 스냅샷(§11-3)이
    /// 참조하던 원본이 사라진다.
    pub async fn delete_message(
        &self,
        actor: i64,
        message_id: i64,
    ) -> Result<std::result::Result<Message, ChatError>> {
        let Some((conversation_id, sender_id, already_deleted)) =
            self.repo.message_facts(message_id).await?
        else {
            return Ok(Err(ChatError::NotFound));
        };
        // 참여자가 아니면 **없는 것으로 답한다** — 메시지 id 를 넣어 보며 남의 대화에
        // 그 메시지가 있는지 알아낼 수 없어야 한다.
        let Some((role, _kind)) = self.repo.membership(conversation_id, actor).await? else {
            return Ok(Err(ChatError::NotFound));
        };
        if !dom::can_delete_message(sender_id, already_deleted, actor, role) {
            return Ok(Err(ChatError::Forbidden));
        }
        if !self.repo.soft_delete_message(message_id, actor).await? {
            // 경합 — 그 사이에 다른 사람이 지웠다.
            return Ok(Err(ChatError::Forbidden));
        }
        // 삭제된 상태로 다시 읽어 돌려준다(본문은 비어 온다).
        let msgs = self.repo.messages(conversation_id, Some(message_id + 1), 1).await?;
        Ok(msgs.into_iter().next().map(Ok).unwrap_or(Err(ChatError::NotFound)))
    }

    /// 대화 제목·아바타 변경 (2-3) — 그룹/채널 방장만, **보낸 필드만** 바뀐다.
    /// **1:1 은 제목도 아바타도 없다**(참여자 사진이 대신 그려진다).
    ///
    /// 하나의 방장 판정 뒤에 두 필드를 함께 처리한다 — 따로 두면 "제목은 되는데 아바타는
    /// 막힌다" 같은 판정 불일치가 생길 여지가 생긴다.
    /// `max_members`/`password` 는 `Option<Option<_>>` 이다 — 바깥은 "보냈는가", 안쪽은
    /// "값이 있는가"(§16-3-A, `SettingsPatch`와 같은 규약). `Some(None)` 은 "정원 해제"/
    /// "비밀번호 제거(자유 입장으로)"를 뜻한다.
    #[allow(clippy::too_many_arguments)]
    pub async fn update(
        &self,
        actor: i64,
        conversation_id: i64,
        title: Option<&str>,
        avatar: Option<&str>,
        max_members: Option<Option<i64>>,
        password: Option<Option<&str>>,
    ) -> Result<std::result::Result<UpdatedConversation, ChatError>> {
        let Some((role, kind)) = self.repo.membership(conversation_id, actor).await? else {
            return Ok(Err(ChatError::NotFound));
        };
        if !dom::can_rename(kind, role) {
            return Ok(Err(if kind == Kind::Direct {
                ChatError::DirectHasFixedParticipants
            } else {
                ChatError::NotOwner
            }));
        }
        // 교체 **전** 아바타를 봐 둔다 — 성공한 뒤에야 옛 파일을 지워야 하고(실패하면 옛
        // 파일이 여전히 참조 중이다), 갱신 전 값을 아는 것은 여기뿐이다.
        let previous_avatar = match avatar {
            Some(_) => self.repo.find(conversation_id).await?.map(|c| c.avatar),
            None => None,
        };
        if let Some(raw_title) = title {
            // 생성과 **같은 정규화**를 쓴다 — 경로가 갈리면 만들 때는 거부되는 제목이 바꿀
            // 때는 통과한다.
            let normalized = match dom::normalize_title(kind, raw_title) {
                Ok(t) => t,
                Err(e) => return Ok(Err(e)),
            };
            self.repo.set_title(conversation_id, &normalized).await?;
        }
        if let Some(avatar) = avatar {
            self.repo.set_avatar(conversation_id, avatar).await?;
        }
        // 정원·비밀번호는 채널에서만 뜻이 있다 — 그룹·1:1 방장이 보내도 조용히 무시한다
        // (`read_only`·생성 시점과 같은 규칙).
        if kind == Kind::Channel {
            if let Some(requested) = max_members {
                let normalized = match dom::normalize_capacity(requested) {
                    Ok(c) => c,
                    Err(e) => return Ok(Err(e)),
                };
                self.repo.set_capacity(conversation_id, normalized).await?;
            }
            if let Some(requested) = password {
                let hash = match requested {
                    Some(raw) => {
                        let normalized = match dom::normalize_room_password(raw) {
                            Ok(p) => p,
                            Err(e) => return Ok(Err(e)),
                        };
                        Some(crate::pwhash::hash(&normalized).await?)
                    }
                    None => None,
                };
                self.repo.set_password_hash(conversation_id, hash).await?;
            }
        }
        // **정규화된 최종값**을 다시 읽어 돌려준다. 요청 본문의 값이 최종값이라는 보장이
        // 없기 때문이다(제목은 도메인이 정규화한다) — 예전에는 실시간 이벤트만 이 값을
        // 싣고 HTTP 응답은 요청 원문을 되돌려줘, **요청자만 다른 제목을 봤다** (D-263).
        let Some(after) = self.repo.find(conversation_id).await? else {
            // 갱신 도중 대화가 사라졌다 — 성공으로 답하면 없는 것을 바꿨다고 말하는 셈이다.
            return Ok(Err(ChatError::NotFound));
        };
        Ok(Ok(UpdatedConversation {
            title: after.title,
            avatar: after.avatar,
            previous_avatar,
        }))
    }

    /// 내 대화 설정 갱신 (2-6) — 참여자만, 보낸 필드만.
    pub async fn update_settings(
        &self,
        actor: i64,
        conversation_id: i64,
        patch: SettingsPatch,
    ) -> Result<std::result::Result<dom::MySettings, ChatError>> {
        // 참여하지 않은 대화의 설정을 바꿀 수는 없다 — 없는 것으로 답한다.
        if self.repo.membership(conversation_id, actor).await?.is_none() {
            return Ok(Err(ChatError::NotFound));
        }
        Ok(Ok(self.repo.update_my_settings(conversation_id, actor, patch).await?))
    }

    /// 메시지 검색 (2-7) — 내가 참여한 대화만.
    ///
    /// 빈 검색어는 **빈 결과**다(전체 목록이 아니다): 실수로 빈 요청을 보냈을 때 대화 전문이
    /// 흘러나오면 안 된다.
    pub async fn search_messages(
        &self,
        actor: i64,
        q: &str,
        conversation_id: Option<i64>,
        limit: i64,
    ) -> Result<Vec<MessageSearchHit>> {
        let q = q.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        self.repo.search_messages(actor, q, conversation_id, limit).await
    }

    /// 업로드 등록 (2-1 의 1단계) — 메시지보다 먼저 존재한다.
    pub async fn upload_attachment(
        &self,
        uploader: i64,
        path: &str,
        mime: &str,
        size: i64,
        width: Option<i32>,
        height: Option<i32>,
    ) -> Result<Attachment> {
        self.repo.insert_attachment(uploader, path, mime, size, width, height).await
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
        // 커스텀 정원은 direct·group 에서는 항상 None(그 둘은 정원을 안 쓴다) — `find()` 한
        // 번으로 충분하다(정원이 없는 대화가 훨씬 많아 왕복을 아낄 특수 경로를 따로 두지 않는다).
        let max_members = self.repo.find(conversation_id).await?.and_then(|c| c.max_members);
        let add = match dom::normalize_invites(&current, user_ids, max_members) {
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
