//! 친구·차단 리포지토리 sqlx 구현 (§11-2/§11-3) — 포트 [`FriendRepository`] 의 어댑터.
//!
//! ## 이 파일의 핵심은 **방향 해석**이다
//!
//! 관계는 행 하나이고 방향은 `requester_id` 가 갖는다(D-171). 그래서 모든 조회가
//! "내가 requester 인가 addressee 인가"를 따져 `outgoing` 을 계산한다 —
//! 그 계산이 한 곳에만 있어야 목록·요청함·판정이 같은 답을 낸다.
//!
//! 원자성 수단(UNIQUE 충돌 흡수)도 여기 산다. 유스케이스는 "같은 두 사람 사이에 관계는
//! 하나뿐"만 알고, 그것을 경합 속에서 지키는 방법은 이 파일만 안다.

use chrono::{DateTime, Utc};
use sqlx::PgPool;

use crate::application::friends::{FriendFilter, FriendRepository, FriendRow};
use crate::domain::chat::{FriendRelation, FriendStatus};
use crate::error::Result;

pub struct SqlxFriendRepository {
    pool: PgPool,
}

impl SqlxFriendRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// 목록 한 줄의 원시 형태 — `outgoing` 은 SQL 이 계산해 준다.
#[derive(sqlx::FromRow)]
struct RowRaw {
    user_id: i64,
    name: String,
    avatar: String,
    status: String,
    outgoing: bool,
    created_at: DateTime<Utc>,
    responded_at: Option<DateTime<Utc>>,
}

impl FriendRepository for SqlxFriendRepository {
    async fn relation(&self, me: i64, other: i64) -> Result<Option<FriendRelation>> {
        // 방향 무관하게 한 행을 찾고, **내 기준**으로 outgoing 을 계산한다.
        let row: Option<(String, bool, Option<DateTime<Utc>>, i16)> = sqlx::query_as(
            "SELECT status, requester_id = $1 AS outgoing, responded_at, reject_streak
               FROM chat_friends
              WHERE (requester_id = $1 AND addressee_id = $2)
                 OR (requester_id = $2 AND addressee_id = $1)",
        )
        .bind(me)
        .bind(other)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.and_then(|(status, outgoing, responded_at, reject_streak)| {
            // 모르는 상태 값은 **관계가 없는 것으로 본다**. CHECK 제약이 막고 있으므로 여기
            // 도달하면 데이터가 깨진 것이고, 그때 임의로 해석하면 판정이 엉뚱해진다.
            FriendStatus::parse(&status).map(|status| FriendRelation {
                status,
                outgoing,
                responded_at: responded_at.map(|t| t.timestamp()),
                reject_streak: reject_streak as i32,
            })
        }))
    }

    async fn is_blocked_either_way(&self, a: i64, b: i64) -> Result<bool> {
        // **어느 방향이든** 차단으로 본다 — 차단한 쪽만 막으면 차단당한 쪽이 계속 말을 걸 수 있다.
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM chat_blocks
              WHERE (blocker_id = $1 AND blocked_id = $2)
                 OR (blocker_id = $2 AND blocked_id = $1)",
        )
        .bind(a)
        .bind(b)
        .fetch_one(&self.pool)
        .await?;
        Ok(n > 0)
    }

    async fn accepted_count(&self, me: i64) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM chat_friends
              WHERE status = 'accepted' AND (requester_id = $1 OR addressee_id = $1)",
        )
        .bind(me)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    async fn insert_request(&self, requester: i64, addressee: i64, pair_key: &str) -> Result<bool> {
        // `ON CONFLICT DO NOTHING` 이 경합을 흡수한다 — 교차 요청은 두 사람이 같은 순간에
        // 누르는 흐름이라 경합이 이론이 아니라 일상이다. 삽입되지 않았으면 `false` 를 주고,
        // 유스케이스가 다시 판정한다(그래야 교차 성립이 pending 두 개로 끝나지 않는다).
        let res = sqlx::query(
            "INSERT INTO chat_friends (requester_id, addressee_id, pair_key)
             VALUES ($1, $2, $3) ON CONFLICT (pair_key) DO NOTHING",
        )
        .bind(requester)
        .bind(addressee)
        .bind(pair_key)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    async fn set_status(&self, pair_key: &str, status: FriendStatus) -> Result<()> {
        // `responded_at` 은 상태와 **한 문장 안에서** 함께 바뀐다 — 나눠 쓰면 거절 유예의
        // 기준 시각이 비어 있는 순간이 생기고, 그 순간에 재요청이 통과한다.
        //
        // pending 으로 되돌릴 때(유예 지난 재요청)는 `responded_at` 을 비운다:
        // 그 값이 남아 있으면 새 요청이 옛 응답 시각을 기준으로 판정된다.
        //
        // `reject_streak`(D-226)도 같은 문장에서 함께 바뀐다: 거절이면 +1, 수락이면 0으로
        // 리셋, pending 복귀(재요청 허용)는 건드리지 않는다 — 지금까지 몇 번 거절당했는지의
        // 기억은 유예 재계산(연속 3번부터)에만 쓰이므로 되살리기 자체는 그 기억을 지우지 않는다.
        sqlx::query(
            "UPDATE chat_friends
                SET status = $2,
                    responded_at = CASE WHEN $2 = 'pending' THEN NULL ELSE now() END,
                    reject_streak = CASE
                        WHEN $2 = 'rejected' THEN reject_streak + 1
                        WHEN $2 = 'accepted' THEN 0
                        ELSE reject_streak
                    END
              WHERE pair_key = $1",
        )
        .bind(pair_key)
        .bind(status.as_str())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn delete_relation(&self, pair_key: &str) -> Result<()> {
        sqlx::query("DELETE FROM chat_friends WHERE pair_key = $1")
            .bind(pair_key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn list(&self, me: i64, filter: FriendFilter, limit: i64) -> Result<Vec<FriendRow>> {
        // 세 필터가 **같은 쿼리 모양**을 쓴다: 조건만 다르고 상대를 고르는 방식은 하나다.
        // 쿼리를 세 벌로 쓰면 `outgoing` 계산이나 조인이 한 곳에서만 고쳐지는 사고가 난다.
        let (cond, want_outgoing): (&str, Option<bool>) = match filter {
            FriendFilter::Accepted => ("f.status = 'accepted'", None),
            // 받은 요청 = 상대가 requester
            FriendFilter::Incoming => ("f.status = 'pending'", Some(false)),
            FriendFilter::Outgoing => ("f.status = 'pending'", Some(true)),
        };
        let direction = match want_outgoing {
            Some(true) => " AND f.requester_id = $1",
            Some(false) => " AND f.addressee_id = $1",
            None => "",
        };
        let sql = format!(
            "SELECT u.id AS user_id, u.nickname AS name, u.avatar,
                    f.status, f.requester_id = $1 AS outgoing, f.created_at, f.responded_at
               FROM chat_friends f
               JOIN users u
                 ON u.id = CASE WHEN f.requester_id = $1 THEN f.addressee_id ELSE f.requester_id END
              WHERE (f.requester_id = $1 OR f.addressee_id = $1)
                AND {cond}{direction}
                -- 탈퇴한 회원은 목록에서 뺀다 — 이름 없는 줄은 누구인지 알 수 없다.
                AND u.deleted_at IS NULL
              ORDER BY f.created_at DESC
              LIMIT $2"
        );
        let rows: Vec<RowRaw> = sqlx::query_as(&sql)
            .bind(me)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                Some(FriendRow {
                    user_id: r.user_id,
                    name: r.name,
                    avatar: r.avatar,
                    status: FriendStatus::parse(&r.status)?,
                    outgoing: r.outgoing,
                    created_at: r.created_at,
                    responded_at: r.responded_at,
                })
            })
            .collect())
    }

    async fn incoming_count(&self, me: i64) -> Result<i64> {
        // 배지 숫자 — 목록과 **같은 조건**이어야 한다. 어긋나면 배지에 1이 있는데 요청함이 비는
        // (또는 그 반대) 일이 생기고, 사용자는 앱이 고장났다고 여긴다.
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM chat_friends f JOIN users u ON u.id = f.requester_id
              WHERE f.addressee_id = $1 AND f.status = 'pending' AND u.deleted_at IS NULL",
        )
        .bind(me)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    async fn user_exists(&self, id: i64) -> Result<bool> {
        let row: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM users WHERE id = $1 AND deleted_at IS NULL")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.is_some())
    }

    async fn nickname(&self, id: i64) -> Result<String> {
        let row: Option<(String,)> = sqlx::query_as("SELECT nickname FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|(n,)| n).unwrap_or_default())
    }
}

/// 이 포트의 표준 구현을 얻는다 (DI 배선 지점).
///
/// 구체 타입을 공개하지 않는다(D-161) — 파생 사이트와 테스트가 필요한 것은 **포트를 만족하는
/// 무언가**이지 그 이름이 아니다.
pub fn friend_repository(pool: PgPool) -> impl FriendRepository {
    SqlxFriendRepository::new(pool)
}
