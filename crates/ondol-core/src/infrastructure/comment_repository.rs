//! 댓글 리포지토리 SeaORM 구현 (D-036) — [`CommentRepository`] 포트 어댑터.
//! 기존 comment::create 핸들러의 저장/포인트/알림 SQL이 이리로 모였다.

use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::application::write_comment::{CommentRepository, Notification};
use crate::domain::comment::{CommentAuthor, NewComment, ParentComment};
use crate::entities::{comments, notifications, users};

pub struct SeaOrmCommentRepository {
    db: DatabaseConnection,
}

impl SeaOrmCommentRepository {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

impl CommentRepository for SeaOrmCommentRepository {
    async fn find_parent(
        &self,
        post_id: i64,
        parent_id_raw: &str,
    ) -> anyhow::Result<Option<ParentComment>> {
        let Ok(pid) = parent_id_raw.parse::<i64>() else {
            return Ok(None);
        };
        // 부모는 반드시 같은 글의 댓글이어야 한다
        let parent = comments::Entity::find_by_id(pid)
            .one(&self.db)
            .await?
            .filter(|p| p.post_id == post_id)
            .map(|p| ParentComment { id: p.id, depth: p.depth, author: p.user_id });
        Ok(parent)
    }

    async fn admin_ids(&self) -> anyhow::Result<Vec<i64>> {
        let admins = users::Entity::find()
            .filter(users::Column::IsAdmin.eq(true))
            .all(&self.db)
            .await?;
        Ok(admins.into_iter().map(|a| a.id).collect())
    }

    async fn save(
        &self,
        new: &NewComment,
        point_comment: i64,
        notif: &Notification,
    ) -> anyhow::Result<i64> {
        let (user_id, guest_name, guest_password) = match &new.author {
            CommentAuthor::Member { id } => (Some(*id), String::new(), String::new()),
            CommentAuthor::Guest { name, password_hash } => {
                (None, name.clone(), password_hash.clone())
            }
        };
        let created = comments::ActiveModel {
            post_id: Set(new.post_id),
            user_id: Set(user_id),
            guest_name: Set(guest_name),
            guest_password: Set(guest_password),
            content: Set(new.content.as_str().to_string()),
            parent_id: Set(new.parent_id),
            depth: Set(new.depth),
            is_secret: Set(new.is_secret),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;

        // 회원 작성이면 게시판별 댓글 포인트 적립 (D-012/D-019)
        if let Some(uid) = new.author.member_id() {
            crate::points::give(&self.db, uid, point_comment, "pt.comment_write")
                .await
                .map_err(|e| anyhow::anyhow!("포인트 적립 실패: {}", e.message))?;
            // 실제 지급액을 댓글에 스냅샷 (D-152) — 삭제 회수는 설정이 바뀌어도 이 값 기준.
            comments::ActiveModel {
                id: Set(created.id),
                points_earned: Set(point_comment),
                ..Default::default()
            }
            .update(&self.db)
            .await?;
        }

        // 알림 발송 (D-011)
        for &uid in &notif.recipients {
            notifications::ActiveModel {
                user_id: Set(uid),
                message: Set(notif.message.clone()),
                post_id: Set(Some(notif.post_id)),
                ..Default::default()
            }
            .insert(&self.db)
            .await?;
        }

        Ok(created.id)
    }
}
