//! 스튜디오 절 리포지토리 sqlx 구현 (D-263) — [`SectionRepository`] 포트 어댑터.
//!
//! 트랜잭션 경계와 "진행 중" 판정 SQL 이 여기 산다. 유스케이스는 "워커가 쓰는 중이면
//! 손대지 않는다"만 알고, 그것을 어떤 상태값으로 아는지는 모른다.

use sqlx::PgPool;

use crate::application::studio_draft::{AutosaveRequest, DraftFacts, DraftRepository};
use crate::application::studio_section::{ApplyResult, ContentChange, RevisionText, SectionFacts, SectionRepository};
use crate::book::{PP_QUOTA, PP_RETRY, SUMMARY_OWED_SQL};
use crate::domain::text::text_counts;

pub struct SqlxSectionRepository {
    pool: PgPool,
}

impl SqlxSectionRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// 이 책에서 AI 가 쓰는 중이거나 쓸 차례를 기다리는가. 일시정지·종료한 책은 아니다 — 워커가 잡을 집지 않는다.
/// 트랜잭션 안에서 다시 볼 수 있게 커넥션을 받는다.
pub(crate) async fn project_busy(conn: &mut sqlx::PgConnection, project_id: i64) -> Result<bool, sqlx::Error> {
    let busy: Option<bool> = sqlx::query_scalar(
        "SELECT NOT p.paused
                AND (EXISTS (SELECT 1 FROM book_jobs WHERE project_id=$1 AND status IN ('pending','running'))
                     OR EXISTS (SELECT 1 FROM book_nodes WHERE project_id=$1 AND status IN ('generating','reviewing')))
           FROM book_projects p WHERE p.id=$1",
    )
    .bind(project_id)
    .fetch_optional(conn)
    .await?;
    Ok(busy.unwrap_or(false))
}

/// 절마다 남기는 충돌 버전 수.
const MAX_CONFLICT_REVISIONS: i64 = 50;
/// 두 글이 같은지 볼 때 떼어 내는 앞뒤 공백 — `str::trim` 이 떼는 것 가운데 원고에 나올 만한 것.
const BLANKS: &str = " \t\n\u{a0}\u{3000}";

/// 확정하지 않은 초안을 지우고 그 글이 있는 버전의 번호를 돌려준다. 같은 글이 이미 이력에 있으면 새로
/// 남기지 않는다. 충돌 버전은 오래되면 지워지므로 "이미 있는 글"로 치지 않는다. 지우면서 읽으므로 막 저장된 초안도 놓치지 않는다.
async fn move_draft_to_history(tx: &mut sqlx::PgConnection, node_id: i64) -> anyhow::Result<Option<i64>> {
    let draft: Option<String> = sqlx::query_scalar("DELETE FROM book_node_drafts WHERE node_id=$1 RETURNING content")
        .bind(node_id)
        .fetch_optional(&mut *tx)
        .await?;
    let Some(draft) = draft else { return Ok(None) };
    Ok(Some(
        sqlx::query_scalar(
            "WITH found AS (
                 SELECT max(id) AS id FROM book_node_revisions
                  WHERE node_id=$1 AND reason <> 'st.rev.conflict' AND btrim(content, $3) = btrim($2, $3)),
             added AS (
                 INSERT INTO book_node_revisions (node_id, content, source, reason)
                 SELECT $1, $2, 'human', 'st.rev.draft' FROM found WHERE id IS NULL RETURNING id)
             SELECT COALESCE((SELECT id FROM found), (SELECT id FROM added))",
        )
        .bind(node_id)
        .bind(draft)
        .bind(BLANKS)
        .fetch_one(tx)
        .await?,
    ))
}

/// 뒤 회차를 목차 순서로 잠근 다음 표시한다 — 두 절을 함께 확정해도 서로를 기다리며 멈추지 않는다.
/// 요약만 빚진 절도 표시한다: 옛 앞 절 위에 쓴 글이라 요약만 하고 "완료"가 되면 안 된다 (D-327). 지금 요약하는
/// 중이어도 바꾼다 — 워커의 저장은 상태가 달라져 물러나고, 도는 잡이 있는 동안 편집은 그대로 막힌다.
async fn mark_stale_after(
    db: impl sqlx::PgExecutor<'_>,
    project_id: i64,
    order_index: i64,
) -> anyhow::Result<()> {
    sqlx::query(&format!(
        "WITH later AS MATERIALIZED (
             SELECT n.id FROM book_nodes n
              WHERE n.project_id=$1 AND n.kind='section' AND n.order_index > $2 AND (n.status = ANY($3) OR {SUMMARY_OWED_SQL})
              ORDER BY n.order_index, n.id FOR NO KEY UPDATE)
         UPDATE book_nodes n SET status='stale' FROM later WHERE n.id = later.id",
    ))
    .bind(project_id)
    .bind(order_index)
    .bind(crate::book::COMPLETE_STATUSES)
    .execute(db)
    .await?;
    Ok(())
}

impl SectionRepository for SqlxSectionRepository {
    /// 프로젝트 단위 `project_busy` 는 다른 절을 쓰는 중에도 참이라 편집을 과하게 막는다.
    /// 여기서 막아야 하는 것은 "지금 이 절을 쓰고 있는 중"뿐이다.
    async fn node_busy(&self, project_id: i64, node_id: i64) -> anyhow::Result<bool> {
        let (busy,): (bool,) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM book_nodes
                           WHERE id=$2 AND project_id=$1 AND status IN ('generating','reviewing'))
                 OR EXISTS(SELECT 1 FROM book_jobs WHERE node_id=$2 AND status='running')",
        )
        .bind(project_id)
        .bind(node_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(busy)
    }

    /// 일시정지/종료된 프로젝트는 워커가 잡을 집지 않으므로(진행 중 아님) 조작을 허용한다
    /// — 종료 후에도 잔여 상태 때문에 영영 못 지우던 교착을 푼다.
    async fn project_busy(&self, project_id: i64) -> anyhow::Result<bool> {
        Ok(project_busy(&mut *self.pool.acquire().await?, project_id).await?)
    }

    async fn section(
        &self,
        project_id: i64,
        node_id: i64,
    ) -> anyhow::Result<Option<SectionFacts>> {
        let row: Option<(i64, String, String, i64)> = sqlx::query_as(
            "SELECT order_index, content, summary, content_version FROM book_nodes
              WHERE id=$1 AND project_id=$2 AND kind='section'",
        )
        .bind(node_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(order_index, content, summary, content_version)| SectionFacts {
            order_index,
            content,
            summary,
            content_version,
        }))
    }

    async fn revision(
        &self,
        node_id: i64,
        revision_id: i64,
    ) -> anyhow::Result<Option<RevisionText>> {
        Ok(sqlx::query_as(
            "SELECT content, summary, reason FROM book_node_revisions WHERE id=$1 AND node_id=$2",
        )
        .bind(revision_id)
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    async fn apply_change(&self, c: &ContentChange<'_>) -> anyhow::Result<ApplyResult> {
        let mut tx = self.pool.begin().await?;
        let version: Option<i64> = sqlx::query_scalar(
            // 사람이 손댔으면 검토 필요 사유는 해소된 것으로 본다(`review_reason` 비움).
            "UPDATE book_nodes
                SET content=$3, summary=$4, char_count=$5, status=$6,
                    review_reason='', updated_at=now()
              WHERE id=$2 AND project_id=$1 AND kind='section' AND content_version=$7
                AND status NOT IN ('generating','reviewing')
                AND NOT EXISTS (SELECT 1 FROM book_jobs WHERE node_id=$2 AND status='running')
              RETURNING content_version",
        )
        .bind(c.project_id)
        .bind(c.node_id)
        .bind(c.content)
        .bind(c.summary)
        .bind(text_counts(c.content).with_spaces)
        .bind(c.status)
        .bind(c.expected_version)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(version) = version else {
            let current: Option<i64> = sqlx::query_scalar(
                "SELECT content_version FROM book_nodes WHERE id=$2 AND project_id=$1 AND kind='section'",
            )
            .bind(c.project_id)
            .bind(c.node_id)
            .fetch_optional(&mut *tx)
            .await?;
            return Ok(match current {
                None => ApplyResult::Gone,
                Some(v) if v != c.expected_version => ApplyResult::VersionMismatch { current_version: v },
                Some(_) => ApplyResult::Busy,
            });
        };
        let kept_draft = if c.keep_draft { move_draft_to_history(&mut tx, c.node_id).await? } else { None };
        sqlx::query(
            "INSERT INTO book_node_revisions (node_id, content, summary, source, reason)
             VALUES ($1, $2, $3, 'human', $4)",
        )
        .bind(c.node_id)
        .bind(c.archive_content)
        .bind(c.archive_summary)
        .bind(c.reason)
        .execute(&mut *tx)
        .await?;
        // 화면이 번호를 받기 전에 저장된 초안도 확정한 글과 같으면 남길 이유가 없다.
        sqlx::query(
            "DELETE FROM book_node_drafts
              WHERE node_id=$1 AND (draft_version=$2 OR btrim(content, $4) = btrim($3, $4))",
        )
        .bind(c.node_id)
        .bind(c.draft_version)
        .bind(c.content)
        .bind(BLANKS)
        .execute(&mut *tx)
        .await?;
        if let Some(order_index) = c.stale_after {
            mark_stale_after(&mut *tx, c.project_id, order_index).await?;
        }
        tx.commit().await?;

        if c.drop_embeddings {
            // pgvector 미설치 환경엔 테이블이 없으므로 best-effort + 로그(D-101).
            // 본문 갱신을 되돌릴 이유는 아니라 트랜잭션 밖이다.
            if let Err(e) = sqlx::query("DELETE FROM book_embeddings WHERE node_id=$1")
                .bind(c.node_id)
                .execute(&self.pool)
                .await
            {
                tracing::warn!("[book] 본문 비우기 임베딩 정리 실패(node {}): {e}", c.node_id);
            }
        }
        Ok(ApplyResult::Applied { version, kept_draft })
    }

    async fn archive_conflict(&self, node_id: i64, content: &str) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            // 그사이 지워진 절이면 넣지 않는다 — 호출부가 "절이 없다"로 답한다.
            "INSERT INTO book_node_revisions (node_id, content, source, reason)
             SELECT n.id, $2, 'human', 'st.rev.conflict' FROM book_nodes n WHERE n.id=$1 AND NOT EXISTS
             (SELECT 1 FROM book_node_revisions WHERE node_id=$1 AND content=$2) FOR KEY SHARE OF n",
        )
        .bind(node_id)
        .bind(content)
        .execute(&mut *tx)
        .await?;
        // 멈추지 않는 탭이 저장할 때마다 전문을 한 벌씩 쌓지 못하게 오래된 충돌부터 지운다.
        sqlx::query(
            "DELETE FROM book_node_revisions WHERE id IN
             (SELECT id FROM book_node_revisions WHERE node_id=$1 AND reason='st.rev.conflict'
               ORDER BY id DESC OFFSET $2)",
        )
        .bind(node_id)
        .bind(MAX_CONFLICT_REVISIONS)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn discard_draft(&self, node_id: i64, draft_version: i64) -> anyhow::Result<bool> {
        let deleted = sqlx::query("DELETE FROM book_node_drafts WHERE node_id=$1 AND draft_version=$2")
            .bind(node_id)
            .bind(draft_version)
            .execute(&self.pool)
            .await?;
        Ok(deleted.rows_affected() > 0)
    }

    async fn mark_downstream_stale(
        &self,
        project_id: i64,
        order_index: i64,
    ) -> anyhow::Result<()> {
        mark_stale_after(&self.pool, project_id, order_index).await
    }

    async fn clear_downstream_stale(
        &self,
        project_id: i64,
        order_index: i64,
    ) -> anyhow::Result<()> {
        sqlx::query(
            // 요약만 빚졌던 절은 다시 빚진 절로 — 요약 없이 완료가 되면 안 된다 (D-327).
            // 지금 본문이 퇴고본이면 퇴고 완료로 — 초고로 돌리면 "전체 퇴고"가 다시 돈을 들인다.
            "UPDATE book_nodes n
                SET status = CASE WHEN n.review_reason = ANY($3) THEN 'needs_review' WHEN (
                        SELECT r.source FROM book_node_revisions r
                         WHERE r.node_id = n.id AND r.content = n.content AND r.reason NOT IN ('st.rev.late','st.rev.conflict','st.rev.draft')
                         ORDER BY r.id DESC LIMIT 1) = 'ai_review'
                    THEN 'reviewed' ELSE 'drafted' END
              WHERE n.id IN (SELECT id FROM book_nodes
                              WHERE project_id=$1 AND kind='section' AND order_index > $2 AND status='stale'
                              ORDER BY order_index, id FOR NO KEY UPDATE)",
        )
        .bind(project_id)
        .bind(order_index)
        .bind([PP_QUOTA, PP_RETRY])
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn set_status(
        &self,
        project_id: i64,
        node_id: i64,
        status: &str,
    ) -> anyhow::Result<()> {
        // 승인·재생성 모두 "사람이 봤다"는 뜻이라 검토 사유를 함께 비운다.
        sqlx::query(
            "UPDATE book_nodes SET status=$3, review_reason='' WHERE id=$1 AND project_id=$2",
        )
        .bind(node_id)
        .bind(project_id)
        .bind(status)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn enqueue_section_job(&self, project_id: i64, node_id: i64) -> anyhow::Result<bool> {
        // 잡 → 절 순서로 잠근다 — 워커의 선점과 순서가 다르면 서로 기다린다.
        let mut tx = self.pool.begin().await?;
        // 새로 쓰라는 지시가 대기 중인 잡(퇴고·집필)을 대신한다 — 퇴고를 남기면 아래 중복 방지에 걸려
        // 집필 지시가 사라지고, 집필을 남기면 워커가 막 건너뛰려던 잡을 대기 중으로 잘못 본다.
        // 지우면서 잡 행을 잠그므로 워커의 선점과 순서가 정해진다.
        sqlx::query("DELETE FROM book_jobs WHERE node_id=$1 AND status='pending'")
            .bind(node_id)
            .execute(&mut *tx)
            .await?;
        // 워커가 쥔 절을 pending 으로 바꾸면 결과는 버려지고 잡은 안 들어가, 잡 없는 pending 이 남는다.
        let node = sqlx::query(
            "UPDATE book_nodes SET status='pending', review_reason=''
              WHERE id=$2 AND project_id=$1 AND status NOT IN ('generating','reviewing')",
        )
        .bind(project_id)
        .bind(node_id)
        .execute(&mut *tx)
        .await?;
        let running: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM book_jobs WHERE node_id=$1 AND status='running')",
        )
        .bind(node_id)
        .fetch_one(&mut *tx)
        .await?;
        if node.rows_affected() == 0 || running {
            return Ok(false); // 커밋하지 않았으므로 되돌아간다.
        }
        // 중복 잡 방지 — 이미 대기 중이면 넣지 않는다.
        sqlx::query(
            "INSERT INTO book_jobs (project_id, node_id, kind)
             SELECT $1, $2, 'section' WHERE NOT EXISTS
             (SELECT 1 FROM book_jobs WHERE node_id=$2 AND status='pending')",
        )
        .bind(project_id)
        .bind(node_id)
        .execute(&mut *tx)
        .await?;
        // 절 집필 지시는 재개 의사 — 검토 정지(pause_on_review) 상태에서도 바로 처리되게.
        sqlx::query("UPDATE book_projects SET paused=false WHERE id=$1")
            .bind(project_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }
}

impl DraftRepository for SqlxSectionRepository {
    async fn archive_draft(&self, node_id: i64, content: &str) -> anyhow::Result<()> {
        // 충돌 버전은 오래되면 지워지므로 "이미 있는 글"로 치지 않는다.
        sqlx::query(
            "INSERT INTO book_node_revisions (node_id, content, source, reason)
             SELECT n.id, $2, 'human', 'st.rev.draft' FROM book_nodes n WHERE n.id=$1 AND NOT EXISTS
             (SELECT 1 FROM book_node_revisions
               WHERE node_id=$1 AND reason <> 'st.rev.conflict' AND btrim(content, $3) = btrim($2, $3)) FOR KEY SHARE OF n",
        )
        .bind(node_id)
        .bind(content)
        .bind(BLANKS)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn draft_facts(&self, project_id: i64, node_id: i64) -> anyhow::Result<Option<DraftFacts>> {
        Ok(sqlx::query_as(
            "SELECT n.content_version, COALESCE(d.draft_version, 0) AS draft_version
               FROM book_nodes n LEFT JOIN book_node_drafts d ON d.node_id = n.id
              WHERE n.id=$1 AND n.project_id=$2 AND n.kind='section'",
        )
        .bind(node_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    async fn draft_content(&self, node_id: i64, draft_version: i64) -> anyhow::Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT content FROM book_node_drafts WHERE node_id=$1 AND draft_version=$2")
            .bind(node_id)
            .bind(draft_version)
            .fetch_optional(&self.pool)
            .await?)
    }

    async fn save_draft(
        &self,
        node_id: i64,
        user_id: i64,
        r: &AutosaveRequest<'_>,
    ) -> anyhow::Result<Option<i64>> {
        let sql = if r.draft_version == 0 {
            // 확정이 커밋되기를 기다린다 — 잠그지 않으면 옛 판을 읽고 확정 뒤에 낡은 초안을 만든다.
            "INSERT INTO book_node_drafts (node_id, content, base_version, updated_by)
             SELECT id, $2, $3, $4 FROM book_nodes WHERE id=$1 AND content_version=$3 FOR SHARE
             ON CONFLICT (node_id) DO NOTHING RETURNING draft_version"
        } else {
            "UPDATE book_node_drafts
                SET content=$2, base_version=$3, updated_by=$4, updated_at=now(), draft_version=DEFAULT
              WHERE node_id=$1 AND draft_version=$5
                AND EXISTS (SELECT 1 FROM book_nodes WHERE id=$1 AND content_version=$3)
              RETURNING draft_version"
        };
        let mut query = sqlx::query_scalar(sql).bind(node_id).bind(r.content).bind(r.base_version).bind(user_id);
        if r.draft_version != 0 {
            query = query.bind(r.draft_version);
        }
        Ok(query.fetch_optional(&self.pool).await?)
    }
}
