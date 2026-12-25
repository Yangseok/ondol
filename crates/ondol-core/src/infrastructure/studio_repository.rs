//! 스튜디오 절 리포지토리 sqlx 구현 (D-263) — [`SectionRepository`] 포트 어댑터.
//!
//! 트랜잭션 경계와 "진행 중" 판정 SQL 이 여기 산다. 유스케이스는 "워커가 쓰는 중이면
//! 손대지 않는다"만 알고, 그것을 어떤 상태값으로 아는지는 모른다.

use sqlx::PgPool;

use crate::application::studio_section::{ContentChange, SectionFacts, SectionRepository};

pub struct SqlxSectionRepository {
    pool: PgPool,
}

impl SqlxSectionRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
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
        let paused: bool = sqlx::query_scalar("SELECT paused FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await?
            .unwrap_or(false);
        if paused {
            return Ok(false);
        }
        let (n,): (i64,) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM book_jobs
                      WHERE project_id=$1 AND status IN ('pending','running'))
                  + (SELECT COUNT(*) FROM book_nodes
                      WHERE project_id=$1 AND status IN ('generating','reviewing'))",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(n > 0)
    }

    async fn section(
        &self,
        project_id: i64,
        node_id: i64,
    ) -> anyhow::Result<Option<SectionFacts>> {
        let row: Option<(i64, String, String)> = sqlx::query_as(
            "SELECT order_index, content, summary FROM book_nodes
              WHERE id=$1 AND project_id=$2",
        )
        .bind(node_id)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(order_index, content, summary)| SectionFacts { order_index, content, summary }))
    }

    async fn revision(
        &self,
        node_id: i64,
        revision_id: i64,
    ) -> anyhow::Result<Option<(String, String)>> {
        Ok(sqlx::query_as(
            "SELECT content, summary FROM book_node_revisions WHERE id=$1 AND node_id=$2",
        )
        .bind(revision_id)
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    async fn apply_change(&self, c: &ContentChange<'_>) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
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
        sqlx::query(
            // 사람이 손댔으면 검토 필요 사유는 해소된 것으로 본다(`review_reason` 비움).
            "UPDATE book_nodes
                SET content=$3, summary=$4, char_count=$5, status=$6,
                    review_reason='', updated_at=now()
              WHERE id=$2 AND project_id=$1",
        )
        .bind(c.project_id)
        .bind(c.node_id)
        .bind(c.content)
        .bind(c.summary)
        .bind(c.content.chars().count() as i64)
        .bind(c.status)
        .execute(&mut *tx)
        .await?;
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
        Ok(())
    }

    async fn mark_downstream_stale(
        &self,
        project_id: i64,
        order_index: i64,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE book_nodes SET status='stale'
              WHERE project_id=$1 AND kind='section' AND order_index > $2
                AND status = ANY($3)",
        )
        .bind(project_id)
        .bind(order_index)
        .bind(crate::book::COMPLETE_STATUSES)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn clear_downstream_stale(
        &self,
        project_id: i64,
        order_index: i64,
    ) -> anyhow::Result<()> {
        sqlx::query(
            // 지금 본문이 퇴고본이면 퇴고 완료로 — 초고로 돌리면 "전체 퇴고"가 다시 돈을 들인다.
            "UPDATE book_nodes n
                SET status = CASE WHEN (
                        SELECT r.source FROM book_node_revisions r
                         WHERE r.node_id = n.id AND r.content = n.content AND r.reason <> 'st.rev.late'
                         ORDER BY r.id DESC LIMIT 1) = 'ai_review'
                    THEN 'reviewed' ELSE 'drafted' END
              WHERE n.project_id=$1 AND n.kind='section' AND n.order_index > $2 AND n.status='stale'",
        )
        .bind(project_id)
        .bind(order_index)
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
        // 새로 쓰라는 지시가 대기 중인 퇴고를 대신한다 — 남겨 두면 아래 중복 방지에 걸려
        // 집필 지시가 조용히 사라진다.
        sqlx::query("DELETE FROM book_jobs WHERE node_id=$1 AND kind='review' AND status='pending'")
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
