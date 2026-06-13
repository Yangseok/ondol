//! 회원 리포지토리 SeaORM 구현 (D-036) — [`MemberRepository`] 포트 어댑터.
//! 비밀번호 해시(bcrypt)와 가입 포인트 적립이 여기에 캡슐화된다.

use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::application::register_member::MemberRepository;
use crate::domain::member::NewMember;
use crate::entities::users;

pub struct SeaOrmMemberRepository {
    db: DatabaseConnection,
}

impl SeaOrmMemberRepository {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

impl MemberRepository for SeaOrmMemberRepository {
    async fn exists(&self, username: &str, nickname: &str) -> anyhow::Result<bool> {
        let found = users::Entity::find()
            .filter(
                users::Column::Username
                    .eq(username)
                    .or(users::Column::Nickname.eq(nickname)),
            )
            .one(&self.db)
            .await?;
        Ok(found.is_some())
    }

    async fn create(
        &self,
        new: &NewMember,
        email: &str,
        email_verified: bool,
    ) -> anyhow::Result<i64> {
        let created = users::ActiveModel {
            username: Set(new.username.as_str().to_string()),
            password_hash: Set(bcrypt::hash(new.password(), bcrypt::DEFAULT_COST)?),
            nickname: Set(new.nickname.as_str().to_string()),
            email: Set(email.to_string()),
            is_admin: Set(false),
            point: Set(0),
            email_verified: Set(email_verified),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;

        // 가입 축하 포인트 (D-012)
        crate::points::give(&self.db, created.id, crate::points::SIGNUP, "회원가입 축하 포인트")
            .await
            .map_err(|e| anyhow::anyhow!("가입 포인트 적립 실패: {}", e.message))?;

        Ok(created.id)
    }
}
