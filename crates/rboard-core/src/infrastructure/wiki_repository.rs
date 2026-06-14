//! 위키 리포지토리 sqlx 구현 (D-038) — [`WikiRepository`] 포트 어댑터.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use sqlx::PgPool;

use crate::application::wiki::{WikiPage, WikiRepository};

pub struct SqlxWikiRepository {
    pool: PgPool,
}

impl SqlxWikiRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct PageRow {
    id: i64,
    title: String,
    content: String,
    updated_at: DateTime<Utc>,
    is_locked: bool,
}

impl WikiRepository for SqlxWikiRepository {
    async fn get(&self, title: &str) -> anyhow::Result<Option<WikiPage>> {
        let row: Option<PageRow> = sqlx::query_as(
            "SELECT id, title, content, updated_at, is_locked FROM wiki_pages WHERE title = $1",
        )
        .bind(title)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| WikiPage {
            id: r.id,
            title: r.title,
            content: r.content,
            updated_at: r.updated_at,
            is_locked: r.is_locked,
        }))
    }

    async fn existing_titles(&self, titles: &[String]) -> anyhow::Result<HashSet<String>> {
        if titles.is_empty() {
            return Ok(HashSet::new());
        }
        let found: Vec<String> =
            sqlx::query_scalar("SELECT title FROM wiki_pages WHERE title = ANY($1)")
                .bind(titles)
                .fetch_all(&self.pool)
                .await?;
        Ok(found.into_iter().collect())
    }

    async fn save(
        &self,
        title: &str,
        content: &str,
        editor_id: Option<i64>,
        editor_name: &str,
        comment: &str,
    ) -> anyhow::Result<i64> {
        // 문서 upsert (제목이 식별자) — 최신 본문/시각 갱신
        let (page_id,): (i64,) = sqlx::query_as(
            r#"INSERT INTO wiki_pages (title, content, updated_at) VALUES ($1, $2, now())
               ON CONFLICT (title) DO UPDATE SET content = EXCLUDED.content, updated_at = now()
               RETURNING id"#,
        )
        .bind(title)
        .bind(content)
        .fetch_one(&self.pool)
        .await?;

        // 편집 이력(리비전) 기록
        sqlx::query(
            r#"INSERT INTO wiki_revisions (page_id, content, editor_id, editor_name, comment)
               VALUES ($1, $2, $3, $4, $5)"#,
        )
        .bind(page_id)
        .bind(content)
        .bind(editor_id)
        .bind(editor_name)
        .bind(comment)
        .execute(&self.pool)
        .await?;
        Ok(page_id)
    }
}
