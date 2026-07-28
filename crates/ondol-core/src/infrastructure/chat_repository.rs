//! 채팅 리포지토리 sqlx 구현 (D-169) — 포트 [`ChatRepository`]의 어댑터.
//!
//! 원자성 수단(트랜잭션·UNIQUE ON CONFLICT)은 여기 산다. 유스케이스는 "같은 두 사람의
//! direct 대화는 하나뿐"만 알고, 그것을 경합 속에서 지키는 방법은 이 파일만 안다.

use chrono::{DateTime, Utc};
use sqlx::PgPool;

use crate::application::chat::{
    ChatRepository, Conversation, ConversationCard, CreatedConversation, Message, Participant,
};
use crate::domain::chat::{Kind, Role};
use crate::error::Result;

pub struct SqlxChatRepository {
    pool: PgPool,
}

impl SqlxChatRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// 대화 행 — `Conversation` 이 컬럼 구성을 따라다니지 않도록 매핑 전용 타입.
#[derive(sqlx::FromRow)]
struct ConversationRow {
    id: i64,
    kind: String,
    title: String,
    created_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<ConversationRow> for Conversation {
    fn from(r: ConversationRow) -> Self {
        Conversation {
            id: r.id,
            kind: r.kind,
            title: r.title,
            created_by: r.created_by,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

#[derive(sqlx::FromRow)]
struct MessageRow {
    id: i64,
    conversation_id: i64,
    sender_id: Option<i64>,
    sender_name: Option<String>,
    content: String,
    created_at: DateTime<Utc>,
}

impl From<MessageRow> for Message {
    fn from(r: MessageRow) -> Self {
        Message {
            id: r.id,
            conversation_id: r.conversation_id,
            sender_id: r.sender_id,
            sender_name: r.sender_name.unwrap_or_default(),
            content: r.content,
            created_at: r.created_at,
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
            "SELECT id, kind, title, created_by, created_at,
                    COALESCE(last_message_at, created_at) AS updated_at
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
            "SELECT c.id, c.kind, c.title, c.created_by, c.created_at,
                    COALESCE(c.last_message_at, c.created_at) AS updated_at
             FROM chat_conversations c
             JOIN chat_participants p ON p.conversation_id = c.id AND p.user_id = $1
             ORDER BY COALESCE(c.last_message_at, c.created_at) DESC, c.id DESC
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
                    m.content, m.created_at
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
            cards.push(ConversationCard {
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
                        content: m.content.clone(),
                        created_at: m.created_at,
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

    async fn create(
        &self,
        kind: Kind,
        title: &str,
        creator: i64,
        participants: &[i64],
        direct_key: Option<&str>,
    ) -> Result<CreatedConversation> {
        let mut tx = self.pool.begin().await?;
        // direct 는 UNIQUE(direct_key) 가 중복을 막는다 — 두 사람이 동시에 "대화 시작"을
        // 눌러도 대화는 하나다. 충돌하면 만들지 않고 **있던 것을 돌려준다**.
        let inserted: Option<(i64,)> = sqlx::query_as(
            "INSERT INTO chat_conversations(kind, title, created_by, direct_key)
             VALUES($1,$2,$3,$4)
             ON CONFLICT (direct_key) DO NOTHING
             RETURNING id",
        )
        .bind(kind.as_str())
        .bind(title)
        .bind(creator)
        .bind(direct_key)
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
                    m.content, m.created_at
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
    ) -> Result<Message> {
        // 저장과 목록 정렬 기준(last_message_at)은 **한 트랜잭션**이어야 한다 —
        // 갈라지면 방금 온 메시지가 목록 맨 아래에 처박힌다.
        let mut tx = self.pool.begin().await?;
        let (id, created_at): (i64, DateTime<Utc>) = sqlx::query_as(
            "INSERT INTO chat_messages(conversation_id, sender_id, content)
             VALUES($1,$2,$3) RETURNING id, created_at",
        )
        .bind(conversation_id)
        .bind(sender_id)
        .bind(content)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE chat_conversations SET last_message_at = $2 WHERE id = $1")
            .bind(conversation_id)
            .bind(created_at)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        let name: Option<(String,)> = sqlx::query_as(
            "SELECT COALESCE(NULLIF(nickname, ''), username) FROM users WHERE id = $1",
        )
        .bind(sender_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(Message {
            id,
            conversation_id,
            sender_id: Some(sender_id),
            sender_name: name.map(|(n,)| n).unwrap_or_default(),
            content: content.to_string(),
            created_at,
        })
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
