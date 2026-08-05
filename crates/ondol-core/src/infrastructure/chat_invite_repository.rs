//! 초대 링크·공개 채널 리포지토리 sqlx 구현 (§11-5) — 포트 [`InviteRepository`] 의 어댑터.
//!
//! ## 이 파일의 핵심은 [`consume_and_join`](SqlxInviteRepository::consume_and_join) 하나다
//!
//! 만료·폐기·상한을 판정하는 곳이 **여기 하나**다. 응용 층에는 같은 판정이 없다 — 한때
//! 있었지만 지웠다: 답을 내는 것은 언제나 이쪽이라 앞의 검사는 시험되지 않은 채 남았고,
//! 사보타주에서 아래 `used_count < max_uses` 를 지워도 통합 테스트가 전부 통과했다.
//!
//! 남은 자리가 1일 때 두 사람이 동시에 수락해도, `UPDATE ... WHERE used_count < max_uses` 는
//! 하나만 성공시킨다 — **검사와 쓰기가 한 문장**이기 때문이다. 읽고 나서 쓰는 방식으로는
//! 절대 막히지 않는다 (D-148 과 같은 함정).
//!
//! 응용 층이 보는 것은 **차단 하나뿐**이다. 그것은 SQL 이 볼 수 없는 사실이라 여기 둘 수 없다.

use chrono::{DateTime, Utc};
use sqlx::PgPool;

use crate::application::chat_invites::{
    AcceptOutcome, ChannelCard, ChannelSort, Invite, InviteRepository, InviteTarget, RoomFacts,
};
use crate::domain::chat::{Kind, Role, Visibility};
use crate::error::Result;

pub struct SqlxInviteRepository {
    pool: PgPool,
}

impl SqlxInviteRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// 합성 지점에서 쓰는 생성자 — 핸들러가 구체 타입을 몰라도 되도록.
pub fn invite_repository(pool: PgPool) -> impl InviteRepository {
    SqlxInviteRepository::new(pool)
}

#[derive(sqlx::FromRow)]
struct InviteRow {
    id: i64,
    code: String,
    conversation_id: i64,
    expires_at: DateTime<Utc>,
    max_uses: Option<i32>,
    used_count: i32,
    revoked_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl From<InviteRow> for Invite {
    fn from(r: InviteRow) -> Self {
        Invite {
            id: r.id,
            code: r.code,
            conversation_id: r.conversation_id,
            expires_at: r.expires_at,
            max_uses: r.max_uses,
            used_count: r.used_count,
            revoked_at: r.revoked_at,
            created_at: r.created_at,
        }
    }
}

const INVITE_COLS: &str =
    "id, code, conversation_id, expires_at, max_uses, used_count, revoked_at, created_at";

/// 링크 + 대화 사실을 한 번에 — `(InviteRow, ..)` 튜플은 `FromRow` 가 되지 않으므로
/// 납작한 행을 두고 [`InviteRow`] 를 거쳐 변환한다(매핑 규칙이 한 곳에 남는다).
#[derive(sqlx::FromRow)]
struct TargetRow {
    id: i64,
    code: String,
    conversation_id: i64,
    expires_at: DateTime<Utc>,
    max_uses: Option<i32>,
    used_count: i32,
    revoked_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    title: String,
    kind: String,
    participant_count: i64,
    owner_id: Option<i64>,
}

impl From<TargetRow> for InviteTarget {
    fn from(r: TargetRow) -> Self {
        InviteTarget {
            invite: InviteRow {
                id: r.id,
                code: r.code,
                conversation_id: r.conversation_id,
                expires_at: r.expires_at,
                max_uses: r.max_uses,
                used_count: r.used_count,
                revoked_at: r.revoked_at,
                created_at: r.created_at,
            }
            .into(),
            title: r.title,
            kind: r.kind,
            participant_count: r.participant_count,
            owner_id: r.owner_id,
        }
    }
}

impl InviteRepository for SqlxInviteRepository {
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
            // 모르는 종류를 그룹으로 읽으면 채널 규칙(상한 없음·공개 참여)이 조용히 사라진다.
            // 여기서는 **가장 닫힌 쪽**인 그룹으로 본다 — 열리는 쪽으로 틀리면 안 된다.
            (Role::parse(&role), Kind::parse(&kind).unwrap_or(Kind::Group))
        }))
    }

    async fn insert_invite(
        &self,
        conversation_id: i64,
        created_by: i64,
        code: &str,
        expires_at: DateTime<Utc>,
        max_uses: Option<i32>,
    ) -> Result<Invite> {
        let row: InviteRow = sqlx::query_as(&format!(
            "INSERT INTO chat_invites(conversation_id, created_by, code, expires_at, max_uses)
             VALUES($1,$2,$3,$4,$5) RETURNING {INVITE_COLS}"
        ))
        .bind(conversation_id)
        .bind(created_by)
        .bind(code)
        .bind(expires_at)
        .bind(max_uses)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.into())
    }

    async fn list_invites(&self, conversation_id: i64) -> Result<Vec<Invite>> {
        let rows: Vec<InviteRow> = sqlx::query_as(&format!(
            "SELECT {INVITE_COLS} FROM chat_invites
             WHERE conversation_id = $1 ORDER BY created_at DESC, id DESC"
        ))
        .bind(conversation_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn revoke_invite(&self, conversation_id: i64, code: &str) -> Result<bool> {
        // **이미 폐기된 것은 시각을 덮지 않는다**(`revoked_at IS NULL`) — 언제 닫혔는지가
        // 두 번째 요청 때문에 바뀌면, 그 사이에 들어온 사람을 설명할 수 없게 된다.
        let n = sqlx::query(
            "UPDATE chat_invites SET revoked_at = now()
             WHERE conversation_id = $1 AND code = $2 AND revoked_at IS NULL",
        )
        .bind(conversation_id)
        .bind(code)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(n > 0)
    }

    async fn find_by_code(&self, code: &str) -> Result<Option<InviteTarget>> {
        let row: Option<TargetRow> = sqlx::query_as(
            "SELECT i.id, i.code, i.conversation_id, i.expires_at, i.max_uses,
                    i.used_count, i.revoked_at, i.created_at,
                    c.title, c.kind,
                    (SELECT count(*) FROM chat_participants WHERE conversation_id = c.id)
                        AS participant_count,
                    (SELECT user_id FROM chat_participants
                      WHERE conversation_id = c.id AND role = 'owner'
                      ORDER BY joined_at, user_id LIMIT 1) AS owner_id
             FROM chat_invites i
             JOIN chat_conversations c ON c.id = i.conversation_id
             WHERE i.code = $1",
        )
        .bind(code)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(Into::into))
    }

    async fn consume_and_join(
        &self,
        invite_id: i64,
        conversation_id: i64,
        user_id: i64,
    ) -> Result<Option<AcceptOutcome>> {
        let mut tx = self.pool.begin().await?;

        // 1) 자리를 **선점한다** — 검사와 증가가 한 문장이라 동시 수락 둘이 같은 자리를
        //    먹을 수 없다. 조건은 `domain::chat::invite_usable` 을 그대로 옮긴 형태다.
        let claimed: Option<(i64,)> = sqlx::query_as(
            "UPDATE chat_invites SET used_count = used_count + 1
             WHERE id = $1
               AND revoked_at IS NULL
               AND expires_at > now()
               AND (max_uses IS NULL OR used_count < max_uses)
             RETURNING id",
        )
        .bind(invite_id)
        .fetch_optional(&mut *tx)
        .await?;
        if claimed.is_none() {
            // 롤백은 drop 이 알아서 한다. 자리를 못 잡았으므로 아무것도 바꾸지 않는다.
            return Ok(None);
        }

        // 2) 누가 어느 링크로 들어왔는지 남긴다. 같은 사람이 같은 링크를 다시 쓰는 경우는
        //    응용 층이 이미 걸러 오지만(참여자면 소비하지 않는다), 나갔다 링크로 돌아오는
        //    경우가 있어 `DO NOTHING` 이 필요하다 — 기록은 첫 번째 것이 맞다.
        sqlx::query(
            "INSERT INTO chat_invite_uses(invite_id, user_id) VALUES($1,$2)
             ON CONFLICT DO NOTHING",
        )
        .bind(invite_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;

        // 3) 참여. 링크로 들어온 사람은 언제나 멤버다 — 방장은 만든 사람뿐이다.
        sqlx::query(
            "INSERT INTO chat_participants(conversation_id, user_id, role)
             VALUES($1,$2,'member') ON CONFLICT DO NOTHING",
        )
        .bind(conversation_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(Some(AcceptOutcome { conversation_id, joined: true }))
    }

    async fn is_blocked(&self, blocker: i64, target: i64) -> Result<bool> {
        let row: Option<(i64,)> = sqlx::query_as(
            "SELECT blocker_id FROM chat_blocks WHERE blocker_id = $1 AND blocked_id = $2",
        )
        .bind(blocker)
        .bind(target)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.is_some())
    }

    async fn channels(
        &self,
        q: &str,
        me: i64,
        sort: ChannelSort,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<ChannelCard>> {
        // `participant_count` 는 SELECT 목록의 별칭이지만 ORDER BY 에서 그대로 참조할 수 있다
        // (Postgres 는 SELECT 목록을 먼저 평가한 뒤 정렬한다) — 서브쿼리를 또 안 써도 된다.
        let order = match sort {
            ChannelSort::Popular => "participant_count DESC, c.created_at DESC, c.id DESC",
            ChannelSort::Recent => "c.created_at DESC, c.id DESC",
        };
        let sql = format!(
            // 검색은 제목과 주소 둘 다 — 사용자는 둘 중 기억나는 쪽으로 찾는다.
            "SELECT c.id, c.slug, c.title,
                    (SELECT count(*) FROM chat_participants WHERE conversation_id = c.id) AS participant_count,
                    c.read_only,
                    EXISTS(SELECT 1 FROM chat_participants
                            WHERE conversation_id = c.id AND user_id = $2) AS joined,
                    c.max_members, (c.password_hash IS NOT NULL) AS locked,
                    c.created_at
             FROM chat_conversations c
             WHERE c.visibility = 'public' AND c.kind = 'channel'
               AND ($1 = '' OR c.title ILIKE '%' || $1 || '%' OR c.slug ILIKE '%' || $1 || '%')
             ORDER BY {order}
             LIMIT $3 OFFSET $4"
        );
        #[allow(clippy::type_complexity)]
        let rows: Vec<(i64, Option<String>, String, i64, bool, bool, Option<i32>, bool, DateTime<Utc>)> =
            sqlx::query_as(&sql)
                .bind(q)
                .bind(me)
                .bind(limit)
                .bind(offset)
                .fetch_all(&self.pool)
                .await?;
        Ok(rows
            .into_iter()
            .map(
                |(id, slug, title, participant_count, read_only, joined, max_members, locked, created_at)| ChannelCard {
                    id,
                    // 공개 채널은 주소가 있어야 목록에 뜬다(생성 시 강제). 결손은 빈 문자열로.
                    slug: slug.unwrap_or_default(),
                    title,
                    participant_count,
                    read_only,
                    joined,
                    max_members: max_members.map(i64::from),
                    locked,
                    created_at,
                },
            )
            .collect())
    }

    async fn count_channels(&self, q: &str) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT count(*) FROM chat_conversations c
             WHERE c.visibility = 'public' AND c.kind = 'channel'
               AND ($1 = '' OR c.title ILIKE '%' || $1 || '%' OR c.slug ILIKE '%' || $1 || '%')",
        )
        .bind(q)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    async fn conversation_facts(&self, conversation_id: i64) -> Result<Option<RoomFacts>> {
        #[allow(clippy::type_complexity)]
        let row: Option<(String, String, Option<i64>, Option<i32>, Option<String>)> = sqlx::query_as(
            "SELECT c.kind, c.visibility,
                    (SELECT user_id FROM chat_participants
                      WHERE conversation_id = c.id AND role = 'owner'
                      ORDER BY joined_at, user_id LIMIT 1),
                    c.max_members, c.password_hash
             FROM chat_conversations c WHERE c.id = $1",
        )
        .bind(conversation_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(kind, visibility, owner_id, max_members, password_hash)| RoomFacts {
            kind: Kind::parse(&kind).unwrap_or(Kind::Group),
            visibility: Visibility::parse(&visibility),
            owner_id,
            max_members: max_members.map(i64::from),
            password_hash,
        }))
    }

    async fn join(&self, conversation_id: i64, user_id: i64, capacity: i64) -> Result<bool> {
        // 정원 판정과 삽입을 한 트랜잭션에서 — 대화 행을 `FOR UPDATE` 로 잠가 동시 입장
        // 둘이 같은 마지막 자리를 먹지 않게 한다(§16-3-A, D-152 의 "판정과 증가를 한
        // 문장으로" 원칙을 카운터 컬럼 대신 행 잠금으로 구현한 버전).
        let mut tx = self.pool.begin().await?;
        let locked: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM chat_conversations WHERE id = $1 FOR UPDATE")
                .bind(conversation_id)
                .fetch_optional(&mut *tx)
                .await?;
        if locked.is_none() {
            return Ok(false);
        }
        let (count,): (i64,) =
            sqlx::query_as("SELECT count(*) FROM chat_participants WHERE conversation_id = $1")
                .bind(conversation_id)
                .fetch_one(&mut *tx)
                .await?;
        if count >= capacity {
            return Ok(false);
        }
        // 두 번 눌러도 두 번 들어가지 않는다 — 확인 후 쓰기가 아니라 **선점**이다 (D-148).
        let n = sqlx::query(
            "INSERT INTO chat_participants(conversation_id, user_id, role)
             VALUES($1,$2,'member') ON CONFLICT DO NOTHING",
        )
        .bind(conversation_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(n > 0)
    }
}
