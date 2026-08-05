//! 채팅 리포지토리 sqlx 구현 (D-169) — 포트 [`ChatRepository`]의 어댑터.
//!
//! 원자성 수단(트랜잭션·UNIQUE ON CONFLICT)은 여기 산다. 유스케이스는 "같은 두 사람의
//! direct 대화는 하나뿐"만 알고, 그것을 경합 속에서 지키는 방법은 이 파일만 안다.

use chrono::{DateTime, Utc};
use sqlx::PgPool;

use crate::application::chat::{
    ChatRepository, Conversation, ConversationCard, CreateOptions, CreatedConversation, Message,
    Participant,
};
use crate::domain::chat::{self as dom, Kind, Role};
use crate::error::Result;

pub struct SqlxChatRepository {
    pool: PgPool,
}

impl SqlxChatRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 메시지 하나의 첨부 — 전송 응답이 **DB 에서 다시 읽어** 실제로 붙은 것만 담게 한다.
    async fn attachments_of(&self, message_id: i64) -> Result<Vec<crate::application::chat::Attachment>> {
        let rows: Vec<AttachmentRow> = sqlx::query_as(
            "SELECT id, message_id, path, mime, size, width, height, thumb_path
               FROM chat_attachments WHERE message_id = $1 ORDER BY id",
        )
        .bind(message_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }
}

/// 대화 행 — `Conversation` 이 컬럼 구성을 따라다니지 않도록 매핑 전용 타입.
#[derive(sqlx::FromRow)]
struct ConversationRow {
    id: i64,
    kind: String,
    title: String,
    avatar: String,
    created_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    history_visibility: String,
    read_only: bool,
    visibility: String,
    slug: Option<String>,
    // 컬럼은 INT(i32) — 도메인 층은 i64(다른 상한 값들과 맞춤)라 여기서 폭을 넓힌다.
    max_members: Option<i32>,
    password_hash: Option<String>,
}

impl From<ConversationRow> for Conversation {
    fn from(r: ConversationRow) -> Self {
        Conversation {
            id: r.id,
            kind: r.kind,
            title: r.title,
            avatar: r.avatar,
            created_by: r.created_by,
            created_at: r.created_at,
            updated_at: r.updated_at,
            history_visibility: r.history_visibility,
            read_only: r.read_only,
            visibility: r.visibility,
            slug: r.slug,
            max_members: r.max_members.map(i64::from),
            // 해시 자체는 응용/응답까지 들고 가지 않는다 — 잠겼는지 여부만.
            locked: r.password_hash.is_some(),
        }
    }
}

#[derive(sqlx::FromRow)]
struct MessageRow {
    id: i64,
    conversation_id: i64,
    sender_id: Option<i64>,
    sender_name: Option<String>,
    sender_avatar: Option<String>,
    content: String,
    created_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
    deleted_by: Option<i64>,
    client_message_id: Option<uuid::Uuid>,
}

impl From<MessageRow> for Message {
    fn from(r: MessageRow) -> Self {
        // **삭제된 메시지의 본문은 여기서 비운다.** 한 곳에서 비워야 어떤 조회 경로로 와도
        // 본문이 새지 않는다 — 핸들러마다 지우면 언젠가 한 경로가 빠진다.
        let deleted = r.deleted_at.is_some();
        Message {
            id: r.id,
            conversation_id: r.conversation_id,
            sender_id: r.sender_id,
            sender_name: r.sender_name.unwrap_or_default(),
            sender_avatar: r.sender_avatar.unwrap_or_default(),
            content: if deleted { String::new() } else { r.content },
            created_at: r.created_at,
            deleted_at: r.deleted_at,
            deleted_by: r.deleted_by,
            attachments: Vec::new(),
            client_message_id: r.client_message_id,
        }
    }
}

/// 내 대화 설정 한 줄 — `(i64, Option<..>, Option<..>, Option<..>)` 튜플은 읽히지 않는다.
type SettingsRow = (i64, Option<DateTime<Utc>>, Option<DateTime<Utc>>, Option<DateTime<Utc>>);

/// 설정 세 값만 (대화 id 없이) — `my_settings`·`update_my_settings` 의 반환 행.
type SettingsTriple = (Option<DateTime<Utc>>, Option<DateTime<Utc>>, Option<DateTime<Utc>>);

/// 검색 결과 행 — 메시지 컬럼 + 대화 제목. `(MessageRow, String)` 튜플로는 매핑되지 않아
/// (sqlx 는 중첩 구조체를 모른다) 평평하게 둔다.
#[derive(sqlx::FromRow)]
struct SearchRow {
    id: i64,
    conversation_id: i64,
    sender_id: Option<i64>,
    sender_name: Option<String>,
    sender_avatar: Option<String>,
    content: String,
    created_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
    deleted_by: Option<i64>,
    client_message_id: Option<uuid::Uuid>,
    conversation_title: String,
}

impl SearchRow {
    /// 같은 변환을 두 번 쓰지 않도록 `MessageRow` 를 거쳐 간다 —
    /// 삭제 본문 비우기가 그 한 곳에 있다.
    fn into_message(self) -> Message {
        MessageRow {
            id: self.id,
            conversation_id: self.conversation_id,
            sender_id: self.sender_id,
            sender_name: self.sender_name,
            sender_avatar: self.sender_avatar,
            content: self.content,
            created_at: self.created_at,
            deleted_at: self.deleted_at,
            deleted_by: self.deleted_by,
            client_message_id: self.client_message_id,
        }
        .into()
    }
}

/// 첨부 행 — 메시지에 붙기 전(`message_id` NULL)에도 존재한다.
#[derive(sqlx::FromRow)]
struct AttachmentRow {
    id: i64,
    message_id: Option<i64>,
    path: String,
    mime: String,
    size: i64,
    width: Option<i32>,
    height: Option<i32>,
    thumb_path: Option<String>,
}

impl From<AttachmentRow> for crate::application::chat::Attachment {
    fn from(r: AttachmentRow) -> Self {
        Self {
            id: r.id,
            message_id: r.message_id,
            path: r.path,
            mime: r.mime,
            size: r.size,
            width: r.width,
            height: r.height,
            thumb_path: r.thumb_path,
        }
    }
}

#[derive(sqlx::FromRow)]
struct ParticipantRow {
    conversation_id: i64,
    user_id: i64,
    name: String,
    role: String,
    joined_at: DateTime<Utc>,
}

/// 안읽음 SQL — `domain::chat::is_unread` 를 그대로 옮긴 조건이다. 한쪽만 고치면 화면과
/// 배지가 갈라지므로 **둘은 같이 움직여야 한다**.
const UNREAD_PREDICATE: &str = "m.id > COALESCE(p.last_read_message_id, 0) \
     AND (m.sender_id IS NULL OR m.sender_id <> p.user_id)";

impl ChatRepository for SqlxChatRepository {
    async fn membership(&self, conversation_id: i64, user_id: i64) -> Result<Option<(Role, Kind)>> {
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT p.role, c.kind FROM chat_participants p
             JOIN chat_conversations c ON c.id = p.conversation_id
             WHERE p.conversation_id = $1 AND p.user_id = $2",
        )
        .bind(conversation_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(role, kind)| {
            (Role::parse(&role), Kind::parse(&kind).unwrap_or(Kind::Group))
        }))
    }

    async fn find(&self, conversation_id: i64) -> Result<Option<Conversation>> {
        let row: Option<ConversationRow> = sqlx::query_as(
            "SELECT id, kind, title, avatar, created_by, created_at,
                    COALESCE(last_message_at, created_at) AS updated_at, history_visibility,
                    read_only, visibility, slug, max_members, password_hash
             FROM chat_conversations WHERE id = $1",
        )
        .bind(conversation_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(Into::into))
    }

    async fn list_for_user(
        &self,
        user_id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<ConversationCard>> {
        let rows: Vec<ConversationRow> = sqlx::query_as(
            // 정렬은 **고정 먼저, 그다음 최근 활동순** — 앱 `rules.ts::sortConversations` 와
            // 같은 순서여야 한다(어긋나면 새로고침마다 목록 순서가 바뀐다).
            //
            // 숨김(2-6)은 **여기서 제외한다**: 숨긴 뒤로 새 메시지가 없는 대화만 빠지고,
            // 새 메시지가 오면 조건이 저절로 풀려 목록에 돌아온다(값을 비우지 않는 이유).
            "SELECT c.id, c.kind, c.title, c.avatar, c.created_by, c.created_at,
                    COALESCE(c.last_message_at, c.created_at) AS updated_at, c.history_visibility,
                    c.read_only, c.visibility, c.slug, c.max_members, c.password_hash
             FROM chat_conversations c
             JOIN chat_participants p ON p.conversation_id = c.id AND p.user_id = $1
             WHERE p.hidden_at IS NULL
                OR COALESCE(c.last_message_at, c.created_at) > p.hidden_at
             ORDER BY (p.pinned_at IS NOT NULL) DESC, p.pinned_at DESC,
                      COALESCE(c.last_message_at, c.created_at) DESC, c.id DESC
             LIMIT $2 OFFSET $3",
        )
        .bind(user_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();

        // 내 설정도 묶음으로 — 대화마다 조회하면 목록 하나가 N+1 쿼리가 된다.
        let settings_rows: Vec<SettingsRow> = sqlx::query_as(
                "SELECT conversation_id, muted_until, pinned_at, hidden_at
                   FROM chat_participants WHERE user_id = $1 AND conversation_id = ANY($2)",
            )
            .bind(user_id)
            .bind(&ids)
            .fetch_all(&self.pool)
            .await?;
        let settings_map: Vec<(i64, dom::MySettings)> = settings_rows
            .into_iter()
            .map(|(cid, m, pin, h)| {
                (
                    cid,
                    dom::MySettings {
                        muted_until: m.map(|t| t.timestamp()),
                        pinned_at: pin.map(|t| t.timestamp()),
                        hidden_at: h.map(|t| t.timestamp()),
                    },
                )
            })
            .collect();

        // 참여자·마지막 메시지·안읽음을 대화별 N+1 로 돌지 않고 **묶음 3회**로 가져온다.
        let participants: Vec<ParticipantRow> = sqlx::query_as(
            "SELECT p.conversation_id, p.user_id,
                    COALESCE(NULLIF(u.nickname, ''), u.username) AS name,
                    p.role, p.joined_at
             FROM chat_participants p
             JOIN users u ON u.id = p.user_id
             WHERE p.conversation_id = ANY($1)
             ORDER BY p.conversation_id, p.joined_at, p.user_id",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await?;

        let last_messages: Vec<MessageRow> = sqlx::query_as(
            "SELECT DISTINCT ON (m.conversation_id)
                    m.id, m.conversation_id, m.sender_id,
                    COALESCE(NULLIF(u.nickname, ''), u.username) AS sender_name,
                    u.avatar AS sender_avatar,
                    m.content, m.created_at, m.deleted_at, m.deleted_by, m.client_message_id
             FROM chat_messages m
             LEFT JOIN users u ON u.id = m.sender_id
             WHERE m.conversation_id = ANY($1)
             ORDER BY m.conversation_id, m.id DESC",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await?;

        let unread: Vec<(i64, i64)> = sqlx::query_as(&format!(
            "SELECT p.conversation_id, COUNT(m.id)
             FROM chat_participants p
             LEFT JOIN chat_messages m ON m.conversation_id = p.conversation_id AND {UNREAD_PREDICATE}
             WHERE p.user_id = $1 AND p.conversation_id = ANY($2)
             GROUP BY p.conversation_id"
        ))
        .bind(user_id)
        .bind(&ids)
        .fetch_all(&self.pool)
        .await?;

        let mut cards: Vec<ConversationCard> = Vec::with_capacity(rows.len());
        for row in rows {
            let id = row.id;
            let my_role = participants
                .iter()
                .find(|p| p.conversation_id == id && p.user_id == user_id)
                .map(|p| p.role.clone())
                .unwrap_or_else(|| Role::Member.as_str().to_string());
            let my_settings = settings_map
                .iter()
                .find(|(cid, _)| *cid == id)
                .map(|(_, s)| *s)
                .unwrap_or_default();
            cards.push(ConversationCard {
                my_settings,
                conversation: row.into(),
                participants: participants
                    .iter()
                    .filter(|p| p.conversation_id == id)
                    .map(|p| Participant {
                        user_id: p.user_id,
                        name: p.name.clone(),
                        role: p.role.clone(),
                        joined_at: p.joined_at,
                    })
                    .collect(),
                last_message: last_messages
                    .iter()
                    .find(|m| m.conversation_id == id)
                    .map(|m| Message {
                        id: m.id,
                        conversation_id: m.conversation_id,
                        sender_id: m.sender_id,
                        sender_name: m.sender_name.clone().unwrap_or_default(),
                        sender_avatar: m.sender_avatar.clone().unwrap_or_default(),
                        // 목록 미리보기도 삭제된 메시지의 본문을 보여주지 않는다.
                        content: if m.deleted_at.is_some() { String::new() } else { m.content.clone() },
                        created_at: m.created_at,
                        deleted_at: m.deleted_at,
                        deleted_by: m.deleted_by,
                        attachments: Vec::new(),
                        client_message_id: m.client_message_id,
                    }),
                unread: unread.iter().find(|(c, _)| *c == id).map(|(_, n)| *n).unwrap_or(0),
                my_role,
            });
        }
        Ok(cards)
    }

    async fn count_for_user(&self, user_id: i64) -> Result<i64> {
        let (n,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM chat_participants WHERE user_id = $1")
                .bind(user_id)
                .fetch_one(&self.pool)
                .await?;
        Ok(n)
    }

    async fn participants(&self, conversation_id: i64) -> Result<Vec<Participant>> {
        let rows: Vec<ParticipantRow> = sqlx::query_as(
            "SELECT p.conversation_id, p.user_id,
                    COALESCE(NULLIF(u.nickname, ''), u.username) AS name,
                    p.role, p.joined_at
             FROM chat_participants p
             JOIN users u ON u.id = p.user_id
             WHERE p.conversation_id = $1
             ORDER BY p.joined_at, p.user_id",
        )
        .bind(conversation_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|p| Participant {
                user_id: p.user_id,
                name: p.name,
                role: p.role,
                joined_at: p.joined_at,
            })
            .collect())
    }

    async fn existing_users(&self, ids: &[i64]) -> Result<Vec<i64>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // 탈퇴(deleted_at)·차단 회원은 대화 상대가 될 수 없다.
        let rows: Vec<(i64,)> = sqlx::query_as(
            "SELECT id FROM users WHERE id = ANY($1) AND deleted_at IS NULL AND NOT is_blocked",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    async fn channel_creation_gate(&self, user_id: i64) -> Result<(i64, i64)> {
        let actor_level: Option<(i64,)> = sqlx::query_as("SELECT level FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        // 회원이 아니면(있을 수 없는 호출이지만) 가장 낮은 레벨로 — 열어 주는 쪽 아니다.
        let actor_level = actor_level.map(|(l,)| l).unwrap_or(0);
        let min_level: Option<(String,)> =
            sqlx::query_as("SELECT value FROM site_settings WHERE key = 'chat_channel_min_level'")
                .fetch_optional(&self.pool)
                .await?;
        // 설정이 없으면 문턱 없음(1) — 지금까지의 "누구나 채널을 만들 수 있다"와 같은 동작.
        let min_level = min_level.and_then(|(v,)| v.parse::<i64>().ok()).unwrap_or(1);
        Ok((actor_level, min_level))
    }

    async fn slug_taken(&self, slug: &str) -> Result<bool> {
        let row: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM chat_conversations WHERE slug = $1")
                .bind(slug)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.is_some())
    }

    async fn create(
        &self,
        kind: Kind,
        title: &str,
        creator: i64,
        participants: &[i64],
        direct_key: Option<&str>,
        options: &CreateOptions,
    ) -> Result<CreatedConversation> {
        let mut tx = self.pool.begin().await?;
        // direct 는 UNIQUE(direct_key) 가 중복을 막는다 — 두 사람이 동시에 "대화 시작"을
        // 눌러도 대화는 하나다. 충돌하면 만들지 않고 **있던 것을 돌려준다**.
        let inserted: Option<(i64,)> = sqlx::query_as(
            "INSERT INTO chat_conversations(kind, title, created_by, direct_key,
                                            visibility, slug, read_only, history_visibility,
                                            max_members, password_hash)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
             ON CONFLICT (direct_key) DO NOTHING
             RETURNING id",
        )
        .bind(kind.as_str())
        .bind(title)
        .bind(creator)
        .bind(direct_key)
        .bind(options.visibility.as_str())
        .bind(options.slug.as_deref())
        .bind(options.read_only)
        .bind(options.history_visibility.as_str())
        .bind(options.max_members.map(|v| v as i32))
        .bind(options.password_hash.as_deref())
        .fetch_optional(&mut *tx)
        .await?;

        if let Some((id,)) = inserted {
            for uid in participants {
                let role = if *uid == creator { Role::Owner } else { Role::Member };
                sqlx::query(
                    "INSERT INTO chat_participants(conversation_id, user_id, role)
                     VALUES($1,$2,$3) ON CONFLICT DO NOTHING",
                )
                .bind(id)
                .bind(uid)
                .bind(role.as_str())
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await?;
            return Ok(CreatedConversation { id, created: true });
        }

        // 충돌 = 이미 있는 direct 대화. 그 id 를 찾아 재사용한다.
        let existing: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM chat_conversations WHERE direct_key = $1")
                .bind(direct_key)
                .fetch_optional(&mut *tx)
                .await?;
        tx.commit().await?;
        match existing {
            Some((id,)) => Ok(CreatedConversation { id, created: false }),
            // direct_key 가 없는데 INSERT 가 아무것도 반환하지 않는 경우는 없다 —
            // 여기 오면 스키마 가정이 깨진 것이므로 조용히 넘기지 않고 500 으로 드러낸다 (D-086).
            None => Err(anyhow::anyhow!(
                "chat: direct_key 충돌인데 기존 대화를 찾지 못함 (key={direct_key:?})"
            )
            .into()),
        }
    }

    async fn messages(
        &self,
        conversation_id: i64,
        before: Option<i64>,
        limit: i64,
    ) -> Result<Vec<Message>> {
        let rows: Vec<MessageRow> = sqlx::query_as(
            "SELECT m.id, m.conversation_id, m.sender_id,
                    COALESCE(NULLIF(u.nickname, ''), u.username) AS sender_name,
                    u.avatar AS sender_avatar,
                    m.content, m.created_at, m.deleted_at, m.deleted_by, m.client_message_id
             FROM chat_messages m
             LEFT JOIN users u ON u.id = m.sender_id
             WHERE m.conversation_id = $1 AND ($2::BIGINT IS NULL OR m.id < $2)
             ORDER BY m.id DESC
             LIMIT $3",
        )
        .bind(conversation_id)
        .bind(before)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn latest_message_id(&self, conversation_id: i64) -> Result<Option<i64>> {
        let row: Option<(i64,)> =
            sqlx::query_as("SELECT MAX(id) FROM chat_messages WHERE conversation_id = $1")
                .bind(conversation_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|(id,)| id))
    }

    async fn insert_message(
        &self,
        conversation_id: i64,
        sender_id: i64,
        content: &str,
        client_message_id: Option<uuid::Uuid>,
        attachment_ids: &[i64],
    ) -> Result<(Message, bool)> {
        // 저장·정렬 기준·첨부 연결은 **한 트랜잭션**이어야 한다.
        // 갈라지면 방금 온 메시지가 목록 맨 아래에 처박히거나, 첨부 없는 빈 메시지가 남는다.
        let mut tx = self.pool.begin().await?;

        // **멱등키 선점** (D-148): 나중에 확인하는 방식으로는 막히지 않는다 — 두 요청이
        // 동시에 오면 둘 다 "없다"를 보고 둘 다 쓴다. `ON CONFLICT DO NOTHING` 이
        // 그 경쟁을 한 문장으로 끝낸다.
        let inserted: Option<(i64, DateTime<Utc>)> = sqlx::query_as(
            "INSERT INTO chat_messages(conversation_id, sender_id, content, client_message_id)
             VALUES($1,$2,$3,$4)
             ON CONFLICT (conversation_id, client_message_id) WHERE client_message_id IS NOT NULL
             DO NOTHING
             RETURNING id, created_at",
        )
        .bind(conversation_id)
        .bind(sender_id)
        .bind(content)
        .bind(client_message_id)
        .fetch_optional(&mut *tx)
        .await?;

        let (id, created_at, created) = match inserted {
            Some((id, at)) => (id, at, true),
            // 이미 있다 — 재시도다. **기존 메시지를 그대로 돌려준다**: 오류를 주면 앱이
            // 다시 재시도하고, 새로 만들면 같은 말이 두 번 남는다.
            None => {
                let existing: (i64, DateTime<Utc>) = sqlx::query_as(
                    "SELECT id, created_at FROM chat_messages
                      WHERE conversation_id = $1 AND client_message_id = $2",
                )
                .bind(conversation_id)
                .bind(client_message_id)
                .fetch_one(&mut *tx)
                .await?;
                (existing.0, existing.1, false)
            }
        };

        if created {
            sqlx::query("UPDATE chat_conversations SET last_message_at = $2 WHERE id = $1")
                .bind(conversation_id)
                .bind(created_at)
                .execute(&mut *tx)
                .await?;
            if !attachment_ids.is_empty() {
                // **조건을 좁혀서** 붙인다: 내가 올렸고 아직 어디에도 붙지 않은 것만.
                // 조건이 없으면 남의 업로드나 이미 보낸 첨부를 내 메시지에 붙일 수 있다.
                sqlx::query(
                    "UPDATE chat_attachments SET message_id = $1
                      WHERE id = ANY($2) AND uploader_id = $3 AND message_id IS NULL",
                )
                .bind(id)
                .bind(attachment_ids)
                .bind(sender_id)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;

        let who: Option<(String, String)> = sqlx::query_as(
            "SELECT COALESCE(NULLIF(nickname, ''), username), avatar FROM users WHERE id = $1",
        )
        .bind(sender_id)
        .fetch_optional(&self.pool)
        .await?;
        let (name, avatar) = who.unwrap_or_default();

        // 응답의 첨부는 **DB 에서 다시 읽는다** — 요청이 보낸 id 를 그대로 되돌려주면
        // 위 조건에 걸러진 것(남의 업로드)까지 붙은 것처럼 보인다.
        let attachments = self.attachments_of(id).await?;
        Ok((
            Message {
                id,
                conversation_id,
                sender_id: Some(sender_id),
                sender_name: name,
                sender_avatar: avatar,
                content: content.to_string(),
                created_at,
                deleted_at: None,
                deleted_by: None,
                attachments,
                client_message_id,
            },
            created,
        ))
    }

    async fn set_title(&self, conversation_id: i64, title: &str) -> Result<()> {
        sqlx::query("UPDATE chat_conversations SET title = $2 WHERE id = $1")
            .bind(conversation_id)
            .bind(title)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn set_avatar(&self, conversation_id: i64, avatar: &str) -> Result<()> {
        sqlx::query("UPDATE chat_conversations SET avatar = $2 WHERE id = $1")
            .bind(conversation_id)
            .bind(avatar)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn set_capacity(&self, conversation_id: i64, max_members: Option<i64>) -> Result<()> {
        sqlx::query("UPDATE chat_conversations SET max_members = $2 WHERE id = $1")
            .bind(conversation_id)
            .bind(max_members.map(|v| v as i32))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn set_password_hash(&self, conversation_id: i64, password_hash: Option<String>) -> Result<()> {
        sqlx::query("UPDATE chat_conversations SET password_hash = $2 WHERE id = $1")
            .bind(conversation_id)
            .bind(password_hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn my_settings(&self, conversation_id: i64, user_id: i64) -> Result<dom::MySettings> {
        let row: Option<SettingsTriple> = sqlx::query_as(
                "SELECT muted_until, pinned_at, hidden_at FROM chat_participants
                  WHERE conversation_id = $1 AND user_id = $2",
            )
            .bind(conversation_id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row
            .map(|(m, p, h)| dom::MySettings {
                muted_until: m.map(|t| t.timestamp()),
                pinned_at: p.map(|t| t.timestamp()),
                hidden_at: h.map(|t| t.timestamp()),
            })
            .unwrap_or_default())
    }

    async fn update_my_settings(
        &self,
        conversation_id: i64,
        user_id: i64,
        patch: crate::application::chat::SettingsPatch,
    ) -> Result<dom::MySettings> {
        // **보낸 필드만 바꾼다.** `COALESCE` 로는 안 된다 — 그러면 "비우기"를 표현할 수 없다
        // (NULL 을 보내면 기존 값이 유지된다). 그래서 "바꿀 것인가"를 별 인자로 함께 넘기고
        // `CASE` 로 가른다.
        let row: SettingsTriple = sqlx::query_as(
                "UPDATE chat_participants SET
                    muted_until = CASE WHEN $3 THEN to_timestamp($4::double precision) ELSE muted_until END,
                    pinned_at   = CASE WHEN $5 THEN to_timestamp($6::double precision) ELSE pinned_at END,
                    hidden_at   = CASE WHEN $7 THEN to_timestamp($8::double precision) ELSE hidden_at END
                  WHERE conversation_id = $1 AND user_id = $2
                RETURNING muted_until, pinned_at, hidden_at",
            )
            .bind(conversation_id)
            .bind(user_id)
            .bind(patch.muted_until.is_some())
            .bind(patch.muted_until.flatten().map(|v| v as f64))
            .bind(patch.pinned_at.is_some())
            .bind(patch.pinned_at.flatten().map(|v| v as f64))
            .bind(patch.hidden_at.is_some())
            .bind(patch.hidden_at.flatten().map(|v| v as f64))
            .fetch_one(&self.pool)
            .await?;
        Ok(dom::MySettings {
            muted_until: row.0.map(|t| t.timestamp()),
            pinned_at: row.1.map(|t| t.timestamp()),
            hidden_at: row.2.map(|t| t.timestamp()),
        })
    }

    async fn search_messages(
        &self,
        user_id: i64,
        q: &str,
        conversation_id: Option<i64>,
        limit: i64,
    ) -> Result<Vec<crate::application::chat::MessageSearchHit>> {
        // 세 겹으로 좁힌다:
        // ① `chat_participants` 조인 — **내가 참여한 대화만**. 없으면 남의 대화가 검색된다.
        // ② `deleted_at IS NULL` — 삭제된 메시지는 검색에 나오지 않는다(삭제의 뜻이 사라진다).
        // ③ 열람 범위(2-11) — `since_join` 이면 내가 들어오기 전 메시지를 제외한다.
        //    목록 조회는 도메인이 자르지만 검색은 **SQL 이 자른다**: 페이지 안에서 거르는 것과
        //    달리 검색은 전체를 훑으므로, 나중에 걸러내면 상한이 무의미해진다.
        let rows: Vec<SearchRow> = sqlx::query_as(
            "SELECT m.id, m.conversation_id, m.sender_id,
                    COALESCE(NULLIF(u.nickname, ''), u.username) AS sender_name,
                    u.avatar AS sender_avatar,
                    m.content, m.created_at, m.deleted_at, m.deleted_by, m.client_message_id,
                    c.title AS conversation_title
               FROM chat_messages m
               JOIN chat_participants p
                 ON p.conversation_id = m.conversation_id AND p.user_id = $1
               JOIN chat_conversations c ON c.id = m.conversation_id
               LEFT JOIN users u ON u.id = m.sender_id
              WHERE m.deleted_at IS NULL
                AND m.content ILIKE '%' || $2 || '%'
                AND ($3::BIGINT IS NULL OR m.conversation_id = $3)
                AND (c.history_visibility = 'all' OR m.created_at >= p.joined_at)
              ORDER BY m.id DESC
              LIMIT $4",
        )
        .bind(user_id)
        .bind(q)
        .bind(conversation_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| crate::application::chat::MessageSearchHit {
                conversation_id: r.conversation_id,
                conversation_title: r.conversation_title.clone(),
                message: r.into_message(),
            })
            .collect())
    }

    /// 메시지 하나의 소프트 삭제 (2-2) — 이미 지워진 것은 건드리지 않는다.
    ///
    /// `WHERE deleted_at IS NULL` 이 조건이자 경합 방어다: 두 사람이 동시에 지워도
    /// `deleted_by` 는 먼저 도달한 쪽으로 남고, 나중 요청은 "이미 지워졌다"를 받는다.
    async fn soft_delete_message(&self, message_id: i64, by: i64) -> Result<bool> {
        let res = sqlx::query(
            "UPDATE chat_messages SET deleted_at = now(), deleted_by = $2
              WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(message_id)
        .bind(by)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    /// 삭제 권한 판정의 입력 — (대화 id, 작성자, 이미 지워졌는가).
    async fn message_facts(&self, message_id: i64) -> Result<Option<(i64, Option<i64>, bool)>> {
        let row: Option<(i64, Option<i64>, Option<DateTime<Utc>>)> = sqlx::query_as(
            "SELECT conversation_id, sender_id, deleted_at FROM chat_messages WHERE id = $1",
        )
        .bind(message_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(c, s, d)| (c, s, d.is_some())))
    }

    /// 최근 N초 안에 이 사람이 보낸 메시지 수 (2-4 레이트리밋).
    ///
    /// **별도 카운터를 두지 않는다** — 메시지가 이미 테이블에 있으므로 이 조회가 정확한
    /// 카운터이고, 인스턴스가 늘어도 답이 갈리지 않는다(D-179 의 함정을 만들지 않는다).
    async fn recent_message_count(&self, sender_id: i64, seconds: i64) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM chat_messages
              WHERE sender_id = $1 AND created_at > now() - make_interval(secs => $2::double precision)",
        )
        .bind(sender_id)
        .bind(seconds as f64)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    /// 업로드 하나 등록 — 아직 메시지에 붙지 않은 상태(2단계 업로드의 1단계).
    async fn insert_attachment(
        &self,
        uploader_id: i64,
        path: &str,
        mime: &str,
        size: i64,
        width: Option<i32>,
        height: Option<i32>,
    ) -> Result<crate::application::chat::Attachment> {
        let row: AttachmentRow = sqlx::query_as(
            "INSERT INTO chat_attachments(uploader_id, path, mime, size, width, height)
             VALUES($1,$2,$3,$4,$5,$6)
             RETURNING id, message_id, path, mime, size, width, height, thumb_path",
        )
        .bind(uploader_id)
        .bind(path)
        .bind(mime)
        .bind(size)
        .bind(width)
        .bind(height)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.into())
    }

    async fn attachments_for(
        &self,
        message_ids: &[i64],
    ) -> Result<Vec<crate::application::chat::Attachment>> {
        if message_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<AttachmentRow> = sqlx::query_as(
            "SELECT id, message_id, path, mime, size, width, height, thumb_path
               FROM chat_attachments WHERE message_id = ANY($1) ORDER BY id",
        )
        .bind(message_ids)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// 내가 이 대화에 들어온 시각 — `since_join` 판정의 기준점 (2-11).
    async fn joined_at(&self, conversation_id: i64, user_id: i64) -> Result<Option<DateTime<Utc>>> {
        let row: Option<(DateTime<Utc>,)> = sqlx::query_as(
            "SELECT joined_at FROM chat_participants WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(t,)| t))
    }

    async fn read_cursor(&self, conversation_id: i64, user_id: i64) -> Result<Option<i64>> {
        let row: Option<(Option<i64>,)> = sqlx::query_as(
            "SELECT last_read_message_id FROM chat_participants
             WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.and_then(|(v,)| v))
    }

    async fn set_read_cursor(&self, conversation_id: i64, user_id: i64, up_to: i64) -> Result<()> {
        // 커서 후퇴 금지는 도메인 규칙이지만, 동시 요청이 순서를 뒤집을 수 있으므로
        // **쓰기 조건에도 같은 규칙**을 건다(검사와 쓰기를 한 문장으로 — D-152).
        sqlx::query(
            "UPDATE chat_participants
             SET last_read_message_id = GREATEST(COALESCE(last_read_message_id, 0), $3)
             WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(user_id)
        .bind(up_to)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn add_participants(&self, conversation_id: i64, user_ids: &[i64]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        for uid in user_ids {
            sqlx::query(
                "INSERT INTO chat_participants(conversation_id, user_id, role)
                 VALUES($1,$2,'member') ON CONFLICT DO NOTHING",
            )
            .bind(conversation_id)
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn remove_participant(&self, conversation_id: i64, user_id: i64) -> Result<()> {
        sqlx::query("DELETE FROM chat_participants WHERE conversation_id = $1 AND user_id = $2")
            .bind(conversation_id)
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn remaining_participants(&self, conversation_id: i64) -> Result<Vec<(i64, i64)>> {
        // 가입 순번 = joined_at 오름차순 순위. 도메인은 시각이 아니라 **순서**만 알면 된다.
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT user_id, ROW_NUMBER() OVER (ORDER BY joined_at, user_id) AS seq
             FROM chat_participants WHERE conversation_id = $1",
        )
        .bind(conversation_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    async fn set_role(&self, conversation_id: i64, user_id: i64, role: Role) -> Result<()> {
        sqlx::query(
            "UPDATE chat_participants SET role = $3 WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(user_id)
        .bind(role.as_str())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn delete_conversation(&self, conversation_id: i64) -> Result<()> {
        // 참여자·메시지는 FK CASCADE 로 함께 정리된다 (D-005).
        sqlx::query("DELETE FROM chat_conversations WHERE id = $1")
            .bind(conversation_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn unread_total(&self, user_id: i64) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as(&format!(
            "SELECT COUNT(m.id)
             FROM chat_participants p
             JOIN chat_messages m ON m.conversation_id = p.conversation_id AND {UNREAD_PREDICATE}
             WHERE p.user_id = $1"
        ))
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    async fn unread_in(&self, conversation_id: i64, user_id: i64) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as(&format!(
            "SELECT COUNT(m.id)
             FROM chat_participants p
             JOIN chat_messages m ON m.conversation_id = p.conversation_id AND {UNREAD_PREDICATE}
             WHERE p.user_id = $1 AND p.conversation_id = $2"
        ))
        .bind(user_id)
        .bind(conversation_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    async fn search_users(&self, q: &str, limit: i64) -> Result<Vec<(i64, String)>> {
        let pattern = format!("%{}%", q.replace('%', "\\%").replace('_', "\\_"));
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, COALESCE(NULLIF(nickname, ''), username) AS name
             FROM users
             WHERE deleted_at IS NULL AND NOT is_blocked
               AND (nickname ILIKE $1 OR username ILIKE $1)
             ORDER BY id
             LIMIT $2",
        )
        .bind(pattern)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    async fn upsert_push_token(&self, user_id: i64, token: &str, platform: &str) -> Result<()> {
        // 기기를 넘겨받은 경우(같은 토큰, 다른 계정)도 있으므로 소유자까지 갱신한다 —
        // 안 그러면 이전 사용자에게 알림이 계속 간다.
        sqlx::query(
            "INSERT INTO chat_push_tokens(user_id, token, platform)
             VALUES($1,$2,$3)
             ON CONFLICT (token) DO UPDATE
               SET user_id = EXCLUDED.user_id,
                   platform = EXCLUDED.platform,
                   last_seen_at = now()",
        )
        .bind(user_id)
        .bind(token)
        .bind(platform)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
