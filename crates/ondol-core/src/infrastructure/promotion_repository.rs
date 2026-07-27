//! 등업 리포지토리 sqlx 구현 (D-159) — 포트 [`PromotionRepository`]의 어댑터.
//!
//! `application/promote_member.rs`의 SQL 11개와 설정·포인트 호출이 이리로 모였다.
//! SeaORM 커넥션까지 함께 드는 이유는 포인트 지급(`points::give`)이 SeaORM 트랜잭션이기
//! 때문이다 — 하나의 어댑터가 하나의 유스케이스에 필요한 바깥일 전부를 책임진다.

use sea_orm::DatabaseConnection;
use sqlx::PgPool;

use crate::application::promote_member::{PromotionRepository, RuleRow};
use crate::domain::promotion::{Rule, Stats};

pub struct SqlxPromotionRepository {
    pool: PgPool,
    db: DatabaseConnection,
}

impl SqlxPromotionRepository {
    pub fn new(pool: PgPool, db: DatabaseConnection) -> Self {
        Self { pool, db }
    }

    /// site_settings 단건 조회 — 없으면 기본값.
    async fn setting(&self, key: &str, default: &str) -> anyhow::Result<String> {
        let v: Option<String> =
            sqlx::query_scalar("SELECT value FROM site_settings WHERE key = $1")
                .bind(key)
                .fetch_optional(&self.pool)
                .await?;
        Ok(v.unwrap_or_else(|| default.to_string()))
    }
}

#[derive(sqlx::FromRow)]
struct RuleR {
    target_group_id: i64,
    target_rank: i64,
    group_name: String,
    min_points: i64,
    min_posts: i64,
    min_comments: i64,
    min_days: i64,
    auto: bool,
}

#[derive(sqlx::FromRow)]
struct Agg {
    points: i64,
    posts: i64,
    comments: i64,
    days: i64,
    current_rank: i64,
}

impl PromotionRepository for SqlxPromotionRepository {
    async fn active_rules(&self) -> anyhow::Result<Vec<RuleRow>> {
        let rows: Vec<RuleR> = sqlx::query_as(
            r#"SELECT pr.target_group_id, g.rank AS target_rank, g.name AS group_name,
                      pr.min_points, pr.min_posts, pr.min_comments, pr.min_days, pr.auto
               FROM promotion_rules pr
               JOIN member_groups g ON g.id = pr.target_group_id
               WHERE pr.is_active
               ORDER BY g.rank, pr.sort_order, pr.id"#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| RuleRow {
                rule: Rule {
                    target_group_id: r.target_group_id,
                    target_rank: r.target_rank,
                    min_points: r.min_points,
                    min_posts: r.min_posts,
                    min_comments: r.min_comments,
                    min_days: r.min_days,
                    auto: r.auto,
                },
                group_name: r.group_name,
            })
            .collect())
    }

    async fn stats(&self, user_id: i64) -> anyhow::Result<(Stats, i64)> {
        let agg: Agg = sqlx::query_as(
            r#"SELECT
                 COALESCE(u.point, 0)                                              AS points,
                 (SELECT COUNT(*) FROM posts    p WHERE p.user_id = u.id)          AS posts,
                 (SELECT COUNT(*) FROM comments c WHERE c.user_id = u.id)          AS comments,
                 GREATEST(0, EXTRACT(DAY FROM (now() - u.created_at)))::BIGINT      AS days,
                 COALESCE((SELECT MAX(g.rank) FROM user_groups ug
                           JOIN member_groups g ON g.id = ug.group_id
                           WHERE ug.user_id = u.id), 1)                            AS current_rank
               FROM users u WHERE u.id = $1"#,
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok((
            Stats { points: agg.points, posts: agg.posts, comments: agg.comments, days: agg.days },
            agg.current_rank,
        ))
    }

    async fn group_name(&self, group_id: i64) -> anyhow::Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT name FROM member_groups WHERE id = $1")
                .bind(group_id)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    async fn grant(
        &self,
        user_id: i64,
        group_id: i64,
        kind: &str,
        note: &str,
        message: &str,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(user_id)
        .bind(group_id)
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "INSERT INTO promotion_history (user_id, group_id, kind, note) VALUES ($1, $2, $3, $4)",
        )
        .bind(user_id)
        .bind(group_id)
        .bind(kind)
        .bind(note)
        .execute(&self.pool)
        .await?;
        self.notify(user_id, message).await
    }

    async fn revoke(&self, user_id: i64, group_id: i64, note: &str) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM user_groups WHERE user_id = $1 AND group_id = $2")
            .bind(user_id)
            .bind(group_id)
            .execute(&self.pool)
            .await?;
        sqlx::query(
            "INSERT INTO promotion_history (user_id, group_id, kind, note) VALUES ($1, $2, 'demote', $3)",
        )
        .bind(user_id)
        .bind(group_id)
        .bind(note)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn auto_granted_groups(&self, user_id: i64) -> anyhow::Result<Vec<i64>> {
        Ok(sqlx::query_scalar(
            r#"SELECT ug.group_id FROM user_groups ug
               WHERE ug.user_id = $1
                 AND EXISTS (SELECT 1 FROM promotion_history h
                             WHERE h.user_id = $1 AND h.group_id = ug.group_id AND h.kind = 'auto')
                 AND NOT EXISTS (SELECT 1 FROM promotion_history h
                             WHERE h.user_id = $1 AND h.group_id = ug.group_id AND h.kind = 'manual')"#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?)
    }

    async fn notify(&self, user_id: i64, message: &str) -> anyhow::Result<()> {
        sqlx::query("INSERT INTO notifications (user_id, message, post_id, is_read) VALUES ($1, $2, NULL, false)")
            .bind(user_id)
            .bind(message)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn bonus_point(&self) -> anyhow::Result<i64> {
        Ok(self.setting("promotion_bonus_point", "0").await?.parse().unwrap_or(0))
    }

    async fn demote_enabled(&self) -> anyhow::Result<bool> {
        Ok(self.setting("promotion_allow_demote", "0").await? == "1")
    }

    async fn award_points(&self, user_id: i64, amount: i64, reason: &str) -> anyhow::Result<()> {
        // `points::give`는 표현 층 오류 타입(AppError)을 쓴다 — 포트 계약(anyhow)으로 되돌린다.
        crate::points::give(&self.db, user_id, amount, reason)
            .await
            .map_err(|e| e.source.unwrap_or_else(|| anyhow::anyhow!("포인트 지급 실패")))
    }
}
