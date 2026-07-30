//! 채팅 신고·차단 리포지토리 sqlx 구현 (§11-3) — 포트 [`ChatModerationRepository`] 의 어댑터.
//!
//! ## 스냅샷 창을 뽑는 것이 이 파일의 핵심이다
//!
//! "대상 메시지 ± 앞뒤 N건"은 한 문장으로 표현하기 까다롭다: 대상보다 **작은 id 에서 N건**과
//! **큰 id 에서 N건**을 각각 최근순으로 골라 합쳐야 한다. `BETWEEN id-N AND id+N` 으로는 안 된다 —
//! id 는 연속이 아니고(다른 대화의 메시지가 사이에 있다) 삭제된 행도 있다.
//!
//! **삭제된 메시지도 스냅샷에 담는다.** 지우고 도망가는 것을 막는 것이 스냅샷의 목적이므로,
//! 신고 시점에 이미 지워진 앞뒤 메시지도 맥락으로서 값을 가진다.

use chrono::{DateTime, Utc};
use sqlx::PgPool;

use crate::application::moderation_chat::{
    BlockedUser, ChatModerationRepository, ReportReceipt, SnapshotMessage,
};
use crate::domain::chat::{pair_key, ReportReason};
use crate::error::Result;

pub struct SqlxChatModerationRepository {
    pool: PgPool,
}

impl SqlxChatModerationRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct SnapRow {
    id: i64,
    sender_id: Option<i64>,
    sender_name: Option<String>,
    content: String,
    created_at: DateTime<Utc>,
}

impl ChatModerationRepository for SqlxChatModerationRepository {
    async fn snapshot_around(
        &self,
        conversation_id: i64,
        message_id: Option<i64>,
        context: i64,
    ) -> Result<Vec<SnapshotMessage>> {
        // 대상이 없는(대화 전체) 신고는 **가장 최근 N건**을 맥락으로 담는다 —
        // 무엇을 신고했는지 지목하지 않았으므로 최근 대화가 판단 근거다.
        let rows: Vec<SnapRow> = match message_id {
            None => {
                sqlx::query_as(
                    "SELECT m.id, m.sender_id, u.nickname AS sender_name, m.content, m.created_at
                       FROM chat_messages m LEFT JOIN users u ON u.id = m.sender_id
                      WHERE m.conversation_id = $1
                      ORDER BY m.id DESC LIMIT $2",
                )
                .bind(conversation_id)
                .bind(context * 2 + 1)
                .fetch_all(&self.pool)
                .await?
            }
            // 대상 기준 앞뒤 — `BETWEEN id±N` 으로는 안 된다(id 는 연속이 아니다).
            // 두 방향을 각각 뽑아 합친다.
            Some(mid) => {
                sqlx::query_as(
                    "WITH before AS (
                        SELECT id FROM chat_messages
                         WHERE conversation_id = $1 AND id < $2
                         ORDER BY id DESC LIMIT $3
                     ), after AS (
                        SELECT id FROM chat_messages
                         WHERE conversation_id = $1 AND id > $2
                         ORDER BY id ASC LIMIT $3
                     )
                     SELECT m.id, m.sender_id, u.nickname AS sender_name, m.content, m.created_at
                       FROM chat_messages m LEFT JOIN users u ON u.id = m.sender_id
                      WHERE m.conversation_id = $1
                        AND (m.id = $2 OR m.id IN (SELECT id FROM before)
                                       OR m.id IN (SELECT id FROM after))
                      ORDER BY m.id ASC",
                )
                .bind(conversation_id)
                .bind(mid)
                .bind(context)
                .fetch_all(&self.pool)
                .await?
            }
        };

        let target = message_id;
        let mut out: Vec<SnapshotMessage> = rows
            .into_iter()
            .map(|r| SnapshotMessage {
                target: Some(r.id) == target,
                id: r.id,
                sender_id: r.sender_id,
                // 탈퇴 회원은 이름이 없다 — 스냅샷은 **그 시점의 사실**이므로 빈 이름도 사실이다.
                sender_name: r.sender_name.unwrap_or_default(),
                content: r.content,
                created_at: r.created_at.to_rfc3339(),
            })
            .collect();
        // 대상 없는 신고는 DESC 로 뽑았으므로 되돌린다 — 관리자 화면이 시간순으로 읽는다.
        if target.is_none() {
            out.reverse();
        }
        Ok(out)
    }

    async fn message_owner(&self, message_id: i64) -> Result<Option<(i64, Option<i64>)>> {
        let row: Option<(i64, Option<i64>)> =
            sqlx::query_as("SELECT conversation_id, sender_id FROM chat_messages WHERE id = $1")
                .bind(message_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row)
    }

    async fn is_participant(&self, conversation_id: i64, user_id: i64) -> Result<bool> {
        // `SELECT 1` 은 PG 에서 int4 라 i64 로 받으면 타입 불일치다 — 실제 컬럼을 고른다.
        let row: Option<(i64,)> = sqlx::query_as(
            "SELECT user_id FROM chat_participants WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.is_some())
    }

    async fn insert_report(
        &self,
        reporter: i64,
        reported_user: Option<i64>,
        conversation_id: Option<i64>,
        message_id: Option<i64>,
        reason: ReportReason,
        detail: &str,
        snapshot: &[SnapshotMessage],
    ) -> Result<Option<ReportReceipt>> {
        // 스냅샷은 JSONB 로 **값째** 저장한다 — 참조로 두면 원본이 지워질 때 함께 빈다.
        let snapshot_json = serde_json::to_value(snapshot).unwrap_or(serde_json::json!([]));
        // 중복은 부분 UNIQUE 인덱스가 막는다(`message_id IS NOT NULL` 일 때만).
        // `ON CONFLICT DO NOTHING` + `RETURNING` 이면 중복 시 행이 없어 `None` 이 된다.
        let row: Option<(i64, DateTime<Utc>)> = sqlx::query_as(
            "INSERT INTO chat_reports
                (reporter_id, reported_user_id, conversation_id, message_id, reason, detail, snapshot)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (reporter_id, message_id) WHERE message_id IS NOT NULL DO NOTHING
             RETURNING id, created_at",
        )
        .bind(reporter)
        .bind(reported_user)
        .bind(conversation_id)
        .bind(message_id)
        .bind(reason.as_str())
        .bind(detail)
        .bind(snapshot_json)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(id, created_at)| ReportReceipt { id, created_at }))
    }

    async fn insert_block(&self, me: i64, target: i64) -> Result<()> {
        // 같은 사람을 두 번 차단하는 것은 성공으로 본다 — 이미 원하는 상태다.
        sqlx::query(
            "INSERT INTO chat_blocks (blocker_id, blocked_id) VALUES ($1, $2)
             ON CONFLICT (blocker_id, blocked_id) DO NOTHING",
        )
        .bind(me)
        .bind(target)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn delete_block(&self, me: i64, target: i64) -> Result<()> {
        sqlx::query("DELETE FROM chat_blocks WHERE blocker_id = $1 AND blocked_id = $2")
            .bind(me)
            .bind(target)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn list_blocks(&self, me: i64) -> Result<Vec<BlockedUser>> {
        let rows: Vec<(i64, String, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT u.id, u.nickname, u.avatar, b.created_at
               FROM chat_blocks b JOIN users u ON u.id = b.blocked_id
              WHERE b.blocker_id = $1 AND u.deleted_at IS NULL
              ORDER BY b.created_at DESC",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(user_id, name, avatar, created_at)| BlockedUser {
                user_id,
                name,
                avatar,
                created_at,
            })
            .collect())
    }

    async fn blocked_ids(&self, me: i64) -> Result<Vec<i64>> {
        // **내가 차단한 사람만**이다. 나를 차단한 사람의 메시지는 접지 않는다 —
        // 접으면 상대가 나를 차단했다는 사실이 내 화면에 드러난다.
        let rows: Vec<(i64,)> =
            sqlx::query_as("SELECT blocked_id FROM chat_blocks WHERE blocker_id = $1")
                .bind(me)
                .fetch_all(&self.pool)
                .await?;
        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    async fn are_friends(&self, a: i64, b: i64) -> Result<bool> {
        let row: Option<(i64,)> = sqlx::query_as(
            "SELECT id FROM chat_friends WHERE pair_key = $1 AND status = 'accepted'",
        )
        .bind(pair_key(a, b))
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.is_some())
    }

    async fn unfriend(&self, a: i64, b: i64) -> Result<()> {
        // 친구 끊기와 **같은 동작**이다(행을 지운다) — 차단이 특별한 상태를 만들지 않는다.
        sqlx::query("DELETE FROM chat_friends WHERE pair_key = $1")
            .bind(pair_key(a, b))
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

/// 이 포트의 표준 구현을 얻는다 (DI 배선 지점, D-161).
pub fn chat_moderation_repository(pool: PgPool) -> impl ChatModerationRepository {
    SqlxChatModerationRepository::new(pool)
}
