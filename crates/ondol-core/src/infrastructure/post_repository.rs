//! 글 리포지토리 SeaORM 구현 (D-036) — [`PostRepository`] 포트 어댑터.
//! 기존 post::write 핸들러의 글 저장/포인트/답변알림 SQL이 이리로 모였다(첨부 저장은 컨트롤러).

use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait};

use crate::application::edit_post::PostEditRepository;
use crate::application::write_post::PostRepository;
use crate::domain::post::{EditedPost, NewPost, PostAuthor, ReplyNotify, ReplyTarget};
use crate::entities::{notifications, posts};

pub struct SeaOrmPostRepository {
    db: DatabaseConnection,
}

/// 글의 태그를 새 목록으로 교체한다 (post_tags, D-037)
async fn replace_tags(db: &DatabaseConnection, post_id: i64, tags: &[String]) -> anyhow::Result<()> {
    let pool = db.get_postgres_connection_pool();
    sqlx::query("DELETE FROM post_tags WHERE post_id = $1")
        .bind(post_id)
        .execute(pool)
        .await?;
    for tag in tags {
        sqlx::query("INSERT INTO post_tags (post_id, tag) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(post_id)
            .bind(tag)
            .execute(pool)
            .await?;
    }
    Ok(())
}

impl SeaOrmPostRepository {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

impl PostRepository for SeaOrmPostRepository {
    async fn find_parent(
        &self,
        board_id: i64,
        reply_to_raw: &str,
    ) -> anyhow::Result<Option<ReplyTarget>> {
        let Ok(rid) = reply_to_raw.parse::<i64>() else {
            return Ok(None);
        };
        let parent = posts::Entity::find_by_id(rid)
            .one(&self.db)
            .await?
            .filter(|p| p.board_id == board_id)
            .map(|p| ReplyTarget {
                parent_id: p.id,
                parent_root: p.reply_root,
                parent_depth: p.reply_depth,
                parent_author: p.user_id,
                parent_title: p.title,
            });
        Ok(parent)
    }

    async fn create(&self, new: &NewPost, point_write: i64) -> anyhow::Result<i64> {
        let (user_id, guest_name, guest_password) = match &new.author {
            PostAuthor::Member { id } => (Some(*id), String::new(), String::new()),
            PostAuthor::Guest { name, password_hash } => {
                (None, name.clone(), password_hash.clone())
            }
        };
        let created = posts::ActiveModel {
            board_id: Set(new.board_id),
            user_id: Set(user_id),
            guest_name: Set(guest_name),
            guest_password: Set(guest_password),
            title: Set(new.title.as_str().to_string()),
            content: Set(new.content.as_str().to_string()),
            category: Set(new.category.clone()),
            is_notice: Set(new.is_notice),
            is_secret: Set(new.is_secret),
            reply_root: Set(new.reply_root),
            reply_depth: Set(new.reply_depth),
            is_draft: Set(new.is_draft),
            summary: Set(new.summary.clone()),
            cover_image: Set(new.cover_image.clone()),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;

        // 태그 저장 (D-037)
        replace_tags(&self.db, created.id, &new.tags).await?;

        if new.awards_points() {
            if let Some(uid) = new.author.member_id() {
                crate::points::give(&self.db, uid, point_write, "pt.post_write")
                    .await
                    .map_err(|e| anyhow::anyhow!("포인트 적립 실패: {}", e.message))?;
                // 실제 지급액을 글에 스냅샷 (D-152) — 삭제 회수는 설정이 바뀌어도 이 값 기준.
                snapshot_points(&self.db, created.id, point_write).await?;
            }
        }
        Ok(created.id)
    }

    async fn notify_reply(&self, notif: &ReplyNotify) -> anyhow::Result<()> {
        notifications::ActiveModel {
            user_id: Set(notif.recipient),
            message: Set(notif.message.clone()),
            post_id: Set(Some(notif.post_id)),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;
        Ok(())
    }
}

impl PostEditRepository for SeaOrmPostRepository {
    async fn update_post(
        &self,
        post_id: i64,
        edit: &EditedPost,
        award_to: Option<i64>,
        point_write: i64,
    ) -> anyhow::Result<()> {
        let now = chrono::Utc::now().fixed_offset();
        let mut am = posts::ActiveModel {
            id: Set(post_id),
            title: Set(edit.title.as_str().to_string()),
            content: Set(edit.content.as_str().to_string()),
            category: Set(edit.category.clone()),
            is_notice: Set(edit.is_notice),
            is_secret: Set(edit.is_secret),
            is_draft: Set(edit.keep_draft),
            summary: Set(edit.summary.clone()),
            cover_image: Set(edit.cover_image.clone()),
            updated_at: Set(Some(now)),
            ..Default::default()
        };
        // 초안 발행 시 작성 시각 갱신 (목록 정렬용)
        if edit.publishing {
            am.created_at = Set(now);
        }
        am.update(&self.db).await?;

        // 태그 갱신 (D-037): 기존 태그를 새 태그로 교체
        replace_tags(&self.db, post_id, &edit.tags).await?;

        // 발행 전환이면 원작성자에게 글 포인트 적립 (D-023)
        if let Some(uid) = award_to {
            crate::points::give(&self.db, uid, point_write, "pt.post_write")
                .await
                .map_err(|e| anyhow::anyhow!("포인트 적립 실패: {}", e.message))?;
            snapshot_points(&self.db, post_id, point_write).await?; // D-152
        }
        Ok(())
    }

    async fn delete_post(&self, post_id: i64, refund_to: Option<i64>) -> anyhow::Result<()> {
        // 회수액은 **그때 준 만큼**(스냅샷) — 현재 게시판 설정으로 회수하면 관리자가 요율을
        // 바꾼 뒤 예전 글을 지울 때 준 적 없는 포인트가 빠져나간다 (D-152, D-140과 같은 원칙).
        let earned: i64 = posts::Entity::find_by_id(post_id)
            .one(&self.db)
            .await?
            .map(|p| p.points_earned)
            .unwrap_or(0);
        // 첨부/댓글 등은 FK ON DELETE CASCADE로 함께 삭제 (D-005)
        posts::Entity::delete_by_id(post_id).exec(&self.db).await?;
        if let Some(uid) = refund_to {
            crate::points::give(&self.db, uid, -earned, "pt.post_delete")
                .await
                .map_err(|e| anyhow::anyhow!("포인트 회수 실패: {}", e.message))?;
        }
        Ok(())
    }
}

/// 글에 적립 스냅샷을 기록한다 (D-152).
async fn snapshot_points(db: &DatabaseConnection, post_id: i64, amount: i64) -> anyhow::Result<()> {
    posts::ActiveModel { id: Set(post_id), points_earned: Set(amount), ..Default::default() }
        .update(db)
        .await?;
    Ok(())
}
