//! SNS 발행 리포지토리 sqlx 구현 (D-263) — [`SocialRepository`] 포트 어댑터.
//!
//! 트랜잭션 경계가 여기 산다. 유스케이스는 "글과 전달은 함께 생긴다"만 알고,
//! 그것을 지키는 방법(BEGIN/COMMIT)은 이 파일만 안다.

use sqlx::PgPool;

use crate::application::social_publish::{
    AccountRef, Approval, CampaignUtm, NewPostRow, RenderedDelivery, ReviewTarget, SocialRepository,
};
use crate::domain::social;

pub struct SqlxSocialRepository {
    pool: PgPool,
}

impl SqlxSocialRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct AccountDbRow {
    id: i64,
    kind: String,
    label: String,
    target: String,
    is_active: bool,
    needs_reauth: bool,
    last_error: String,
}

impl From<AccountDbRow> for AccountRef {
    fn from(r: AccountDbRow) -> Self {
        AccountRef {
            id: r.id,
            kind: r.kind,
            label: r.label,
            target: r.target,
            is_active: r.is_active,
            needs_reauth: r.needs_reauth,
            last_error: r.last_error,
        }
    }
}

#[derive(sqlx::FromRow)]
struct ReviewDbRow {
    body: String,
    link_url: String,
    utm_campaign: String,
    scheduled_at: Option<chrono::DateTime<chrono::Utc>>,
    pending_account_ids: String,
    author_id: Option<i64>,
    campaign_id: Option<i64>,
}

impl From<ReviewDbRow> for ReviewTarget {
    fn from(r: ReviewDbRow) -> Self {
        ReviewTarget {
            body: r.body,
            link_url: r.link_url,
            utm_campaign: r.utm_campaign,
            scheduled_at: r.scheduled_at,
            pending_account_ids: r.pending_account_ids,
            author_id: r.author_id,
            campaign_id: r.campaign_id,
        }
    }
}

/// 계정 조회 SQL — 목록/작성/승인이 같은 컬럼 집합을 본다.
const ACCOUNT_COLUMNS: &str =
    "id, kind, label, target, is_active, needs_reauth, last_error FROM social_accounts";

impl SocialRepository for SqlxSocialRepository {
    async fn active_accounts(&self) -> anyhow::Result<Vec<AccountRef>> {
        let rows: Vec<AccountDbRow> =
            sqlx::query_as(&format!("SELECT {ACCOUNT_COLUMNS} WHERE is_active ORDER BY id"))
                .fetch_all(&self.pool)
                .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn active_accounts_by_ids(&self, ids: &[i64]) -> anyhow::Result<Vec<AccountRef>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<AccountDbRow> = sqlx::query_as(&format!(
            "SELECT {ACCOUNT_COLUMNS} WHERE id = ANY($1) AND is_active ORDER BY id"
        ))
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn campaign_utm(&self, campaign_id: i64) -> anyhow::Result<CampaignUtm> {
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT utm_source, utm_campaign FROM social_campaigns
              WHERE id = $1 AND NOT is_archived",
        )
        .bind(campaign_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(source, campaign)| CampaignUtm { source, campaign }).unwrap_or_default())
    }

    async fn insert_post(
        &self,
        post: &NewPostRow<'_>,
        deliveries: &[RenderedDelivery],
    ) -> anyhow::Result<i64> {
        let mut tx = self.pool.begin().await?;
        let (post_id,): (i64,) = sqlx::query_as(
            "INSERT INTO social_posts (author_id, body, link_url, image_path, utm_campaign,
                                       origin, status, scheduled_at, campaign_id, pending_account_ids)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
        )
        .bind(post.author_id)
        .bind(post.body)
        .bind(post.link_url)
        .bind(post.image_path)
        .bind(post.utm_campaign)
        .bind(post.origin)
        .bind(post.status)
        .bind(Some(post.scheduled_at))
        .bind(post.campaign_id)
        .bind(post.pending_account_ids)
        .fetch_one(&mut *tx)
        .await?;

        for d in deliveries {
            sqlx::query(
                "INSERT INTO social_deliveries (post_id, account_id, rendered_body, next_attempt_at)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(post_id)
            .bind(d.account_id)
            .bind(&d.body)
            .bind(post.scheduled_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(post_id)
    }

    async fn review_target(&self, post_id: i64) -> anyhow::Result<Option<ReviewTarget>> {
        let row: Option<ReviewDbRow> = sqlx::query_as(
            "SELECT body, link_url, utm_campaign, scheduled_at, pending_account_ids,
                    author_id, campaign_id
               FROM social_posts WHERE id = $1 AND status = 'review'",
        )
        .bind(post_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(Into::into))
    }

    async fn commit_approval(&self, approval: &Approval<'_>) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        if let Some(reason) = approval.revision_reason {
            // 이력 — wiki_revisions 와 같은 모양. 승인자가 자기가 고친 것도 남긴다.
            sqlx::query(
                "INSERT INTO social_post_revisions (post_id, body, editor_id, editor_name, reason)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(approval.post_id)
            .bind(approval.body)
            .bind(approval.approver_id)
            .bind(approval.approver_name)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE social_posts SET body = $2, status = 'scheduled', approved_by = $3 WHERE id = $1",
        )
        .bind(approval.post_id)
        .bind(approval.body)
        .bind(approval.approver_id)
        .execute(&mut *tx)
        .await?;
        for d in approval.deliveries {
            sqlx::query(
                "INSERT INTO social_deliveries (post_id, account_id, rendered_body, next_attempt_at)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(approval.post_id)
            .bind(d.account_id)
            .bind(&d.body)
            .bind(approval.scheduled_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn reject_post(&self, post_id: i64, reason: &str) -> anyhow::Result<bool> {
        let done = sqlx::query(
            "UPDATE social_posts SET status = 'draft', reject_reason = $2
              WHERE id = $1 AND status = 'review'",
        )
        .bind(post_id)
        .bind(reason)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn revive_for_retry(&self, post_id: i64) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE social_deliveries
                SET status = 'pending', attempts = 0, next_attempt_at = now(), claimed_at = NULL
              WHERE post_id = $1 AND status = 'failed'",
        )
        .bind(post_id)
        .execute(&self.pool)
        .await?;
        // `failed` 뿐 아니라 `draft` 도 되살린다 — 취소(cancel)가 글을 `draft` 로 되돌리므로,
        // `failed` 만 보면 "취소한 글을 재시도"가 전달만 pending 으로 바꾸고 글은 draft 에 남아
        // 영원히 발행되지 않는다(워커는 `publishing` 인 글만 집는다).
        sqlx::query(
            "UPDATE social_posts SET status = 'publishing'
              WHERE id = $1 AND status IN ('failed', 'draft')",
        )
        .bind(post_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn cancel_post(&self, post_id: i64) -> anyhow::Result<()> {
        sqlx::query(
            // 취소는 **운영자가 의도한 행동**이지 오류가 아니다. `invalid` 로 두면 화면에
            // "요청 오류 — 내용을 고쳐야 합니다"가 떠서, 고칠 것도 없는데 고치라고 한다.
            "UPDATE social_deliveries SET status = 'failed', failure_kind = $2,
                    last_error = '', claimed_at = NULL
              WHERE post_id = $1 AND status IN ('pending', 'sending')",
        )
        .bind(post_id)
        .bind(social::CANCELED)
        .execute(&self.pool)
        .await?;
        sqlx::query("UPDATE social_posts SET status = 'draft' WHERE id = $1 AND status <> 'done'")
            .bind(post_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn delete_post(&self, post_id: i64) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM social_posts WHERE id = $1")
            .bind(post_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// `SocialApprove` 보유자 전원 — SuperAdmin 도 그룹 없이 전 권한을 자동 보유하므로
    /// `is_admin` 을 함께 본다.
    ///
    /// **`$1::text` 캐스팅과 SELECT 목록의 두 번째 열이 이 쿼리의 전부다** — 예전 판은
    /// `INSERT ... (user_id, message) SELECT DISTINCT u.id ...` 로 열 수가 맞지 않아
    /// **항상 실패**했고, 호출부가 `Err`를 로그로만 삼켜서 "승인 요청 알림이 아무에게도
    /// 가지 않는다"가 조용히 성립해 있었다 (D-263에서 발견).
    async fn notify_approvers(&self, message: &str) {
        if let Err(e) = sqlx::query(
            "INSERT INTO notifications (user_id, message)
               SELECT DISTINCT u.id, $1::text FROM users u
                LEFT JOIN user_groups ug ON ug.user_id = u.id
                LEFT JOIN member_group_caps c ON c.group_id = ug.group_id
                                             AND c.capability = 'social_approve'
              WHERE u.is_admin OR c.capability IS NOT NULL",
        )
        .bind(message)
        .execute(&self.pool)
        .await
        {
            tracing::warn!(target: "ondol_core::social", "승인자 알림 실패: {e}");
        }
    }

    async fn notify_user(&self, user_id: i64, message: &str) {
        if let Err(e) = sqlx::query("INSERT INTO notifications (user_id, message) VALUES ($1, $2)")
            .bind(user_id)
            .bind(message)
            .execute(&self.pool)
            .await
        {
            tracing::warn!(target: "ondol_core::social", "작성자 알림 실패: {e}");
        }
    }
}
