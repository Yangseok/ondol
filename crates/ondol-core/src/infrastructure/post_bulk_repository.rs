//! 글 일괄 운영 리포지토리 (D-287) — [`PostBulkRepository`] 포트 어댑터.
//! `/admin/posts` 의 삭제 SQL 과 공개 화면에 있던 이동·복사 SQL 이 이리로 모였다.
//! 첨부 파일 IO 가 함께 있는 것은 복사·삭제가 행과 파일을 같이 다루기 때문이다.

use std::sync::Arc;

use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use sqlx::PgPool;
use uuid::Uuid;

use crate::application::post_bulk::{ManagedBoard, PostBulkRepository};
use crate::domain::board_admin::PostFacts;
use crate::entities::{attachments, posts};
use crate::storage::FileStore;

pub struct SqlPostBulkRepository {
    db: DatabaseConnection,
    pool: PgPool,
    files: Arc<dyn FileStore>,
}

impl SqlPostBulkRepository {
    pub fn new(db: DatabaseConnection, pool: PgPool, files: Arc<dyn FileStore>) -> Self {
        Self { db, pool, files }
    }
}

impl PostBulkRepository for SqlPostBulkRepository {
    async fn load_posts(&self, ids: &[i64]) -> anyhow::Result<Vec<PostFacts>> {
        let rows: Vec<(i64, i64, Option<i64>, bool)> =
            sqlx::query_as("SELECT id, board_id, reply_root, is_draft FROM posts WHERE id = ANY($1)")
                .bind(ids)
                .fetch_all(&self.pool)
                .await?;
        Ok(rows
            .into_iter()
            .map(|(id, board_id, reply_root, is_draft)| PostFacts { id, board_id, reply_root, is_draft })
            .collect())
    }

    async fn delete_posts(&self, ids: &[i64], actor_id: i64) -> anyhow::Result<()> {
        // ML 라벨 보존(D-136): 삭제 직전 본문 스냅샷을 조정 이벤트로 남긴다(관리자 삭제 = 악성 라벨).
        let snaps: Vec<(i64, i64, Option<i64>, String, String, String)> = sqlx::query_as(
            "SELECT id, board_id, user_id, guest_name, title, content FROM posts WHERE id = ANY($1)",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        for (id, board_id, author_id, guest_name, title, content) in &snaps {
            crate::moderation::record(
                &self.db,
                "post",
                *id,
                crate::moderation::delete_action(false),
                Some(actor_id),
                Some(*board_id),
                *author_id,
                guest_name,
                title,
                content,
                "admin_bulk",
            )
            .await;
        }
        // 첨부파일 디스크 정리 후 글 삭제 (댓글/첨부 행은 CASCADE)
        let files: Vec<(String,)> = sqlx::query_as("SELECT stored_name FROM attachments WHERE post_id = ANY($1)")
            .bind(ids)
            .fetch_all(&self.pool)
            .await?;
        for (stored,) in &files {
            let _ = self.files.delete(stored).await;
        }
        sqlx::query("DELETE FROM posts WHERE id = ANY($1)")
            .bind(ids)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn move_threads(&self, roots: &[i64], sources: &[i64], target: i64) -> anyhow::Result<()> {
        // 스레드(원글+답변글) 전체 이동, 카테고리는 초기화 (게시판마다 다르므로, D-022).
        // `sources` 조건: 어떤 이유로든 스레드가 게시판을 넘어 갈라져 있어도 권한 밖 글은 끌려오지 않는다.
        sqlx::query(
            "UPDATE posts SET board_id = $1, category = ''
              WHERE (id = ANY($2) OR reply_root = ANY($2))
                AND board_id = ANY($3) AND board_id <> $1",
        )
        .bind(target)
        .bind(roots)
        .bind(sources)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn copy_post(&self, post_id: i64, target: &ManagedBoard) -> anyhow::Result<()> {
        let Some(post) = posts::Entity::find_by_id(post_id).one(&self.db).await? else {
            return Ok(());
        };
        let copied = posts::ActiveModel {
            board_id: Set(target.id),
            user_id: Set(post.user_id),
            guest_name: Set(post.guest_name.clone()),
            guest_password: Set(post.guest_password.clone()),
            title: Set(post.title.clone()),
            content: Set(post.content.clone()),
            category: Set(String::new()),
            is_secret: Set(post.is_secret),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;

        // 첨부파일: 물리 파일을 새 이름으로 복사 (원본/사본이 독립적으로 삭제 가능)
        let files = attachments::Entity::find()
            .filter(attachments::Column::PostId.eq(post.id))
            .all(&self.db)
            .await?;
        // 사본은 대상 게시판 폴더로 (D-065): uploads/<target.slug>/attach/.
        let attach_dir = format!("{}/attach", target.slug);
        for f in &files {
            // stored_name이 ".../uuid.ext" 형태이므로 확장자는 마지막 '.' 뒤만 취한다
            let ext = f.stored_name.rsplit('.').next().unwrap_or("");
            let new_name = if ext.is_empty() || ext.contains('/') || ext == f.stored_name {
                format!("{attach_dir}/{}", Uuid::new_v4())
            } else {
                format!("{attach_dir}/{}.{}", Uuid::new_v4(), ext)
            };
            if self.files.copy(&f.stored_name, &new_name).await.is_ok() {
                attachments::ActiveModel {
                    post_id: Set(copied.id),
                    filename: Set(f.filename.clone()),
                    stored_name: Set(new_name),
                    size: Set(f.size),
                    ..Default::default()
                }
                .insert(&self.db)
                .await?;
            }
        }
        Ok(())
    }

    async fn set_notice(&self, ids: &[i64], on: bool) -> anyhow::Result<()> {
        sqlx::query("UPDATE posts SET is_notice = $1 WHERE id = ANY($2)")
            .bind(on)
            .bind(ids)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
