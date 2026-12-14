//! 회원 리포지토리 SeaORM 구현 (D-036) — [`MemberRepository`] 포트 어댑터.
//! 비밀번호 해시(bcrypt)와 가입 포인트 적립이 여기에 캡슐화된다.

use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::application::login_member::{MemberAuthRecord, MemberAuthRepository};
use crate::application::manage_member::{MemberAccountRepository, ReauthState};
use crate::application::register_member::MemberRepository;
use crate::domain::member::{MemberAuthState, NewMember, ReauthMethods};
use crate::entities::{notifications, users};

pub struct SeaOrmMemberRepository {
    db: DatabaseConnection,
}

impl SeaOrmMemberRepository {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

impl MemberRepository for SeaOrmMemberRepository {
    /// 이 이메일로 가입된 계정이 있는가 (D-147). 대소문자 무시 — 사용자는 같은 주소로 인식한다.
    async fn email_taken(&self, email: &str) -> anyhow::Result<bool> {
        let found: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM users WHERE lower(email) = lower($1) LIMIT 1")
                .bind(email)
                .fetch_optional(self.db.get_postgres_connection_pool())
                .await?;
        Ok(found.is_some())
    }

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
        let password_hash = crate::pwhash::hash(new.password()).await?;
        let created = users::ActiveModel {
            username: Set(new.username.as_str().to_string()),
            password_hash: Set(password_hash),
            // 공개 가입은 사용자가 고른 비밀번호다. 소셜 가입은 같은 유스케이스를 지나되
            // 무작위 비밀번호이므로 생성 직후 이 값을 NULL 로 되돌린다 (handlers/social/, D-175).
            password_set_at: Set(Some(chrono::Utc::now().fixed_offset())),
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
        crate::points::give(&self.db, created.id, crate::points::SIGNUP, "pt.signup")
            .await
            .map_err(|e| anyhow::anyhow!("가입 포인트 적립 실패: {}", e.message))?;

        // 기본 '회원' 그룹 자동 배정 (D-048) — 그룹 관리 화면이 실제 회원을 반영하도록.
        // 배정 실패로 가입 자체를 되돌리진 않지만(베스트에포트), 조용히 삼키면 그룹 없는
        // 회원이 관찰 불가로 생기므로 경고는 남긴다 (D-086).
        if let Err(e) = sqlx::query(
            "INSERT INTO user_groups (user_id, group_id)
             SELECT $1, id FROM member_groups WHERE name = '회원' ON CONFLICT DO NOTHING",
        )
        .bind(created.id)
        .execute(self.db.get_postgres_connection_pool())
        .await
        {
            tracing::warn!("[가입] 기본 '회원' 그룹 배정 실패(user {}): {e}", created.id);
        }

        Ok(created.id)
    }
}

impl MemberAuthRepository for SeaOrmMemberRepository {
    async fn find_auth(&self, username: &str) -> anyhow::Result<Option<MemberAuthRecord>> {
        let found = users::Entity::find()
            .filter(users::Column::Username.eq(username.trim()))
            .one(&self.db)
            .await?;
        Ok(found.map(|u| MemberAuthRecord {
            id: u.id,
            password_hash: u.password_hash,
            state: MemberAuthState {
                is_blocked: u.is_blocked,
                email_verified: u.email_verified,
                is_dormant: u.is_dormant,
                is_withdrawing: u.deleted_at.is_some(),
            },
        }))
    }

    async fn find_state(&self, user_id: i64) -> anyhow::Result<Option<MemberAuthState>> {
        let found = users::Entity::find_by_id(user_id).one(&self.db).await?;
        Ok(found.map(|u| MemberAuthState {
            is_blocked: u.is_blocked,
            email_verified: u.email_verified,
            is_dormant: u.is_dormant,
            is_withdrawing: u.deleted_at.is_some(),
        }))
    }

    async fn verify_password(&self, password: &str, hash: &str) -> bool {
        crate::pwhash::verify(password, hash).await
    }

    async fn record_login(
        &self,
        user_id: i64,
        ip: &str,
        reactivated_message: Option<&str>,
    ) -> anyhow::Result<()> {
        // 마지막 로그인 기록 + 휴면/탈퇴 복원 (D-023/D-028)
        let Some(u) = users::Entity::find_by_id(user_id).one(&self.db).await? else {
            return Ok(());
        };
        let mut am: users::ActiveModel = u.into();
        am.last_login_at = Set(Some(chrono::Utc::now().fixed_offset()));
        am.last_login_ip = Set(ip.to_string());
        am.is_dormant = Set(false);
        // **탈퇴(deleted_at)는 여기서 되돌리지 않는다** (D-175). 예전에는 로그인 기록을 남기는
        // 김에 함께 지워서, 로그인 한 번이 곧 탈퇴 철회였다 — 사용자가 누른 "삭제"가 삭제로
        // 남으려면 되돌리는 것도 명시적이어야 한다(`restore_withdrawal`).
        am.update(&self.db).await?;

        if let Some(msg) = reactivated_message {
            notifications::ActiveModel {
                user_id: Set(user_id),
                message: Set(msg.to_string()),
                post_id: Set(None),
                ..Default::default()
            }
            .insert(&self.db)
            .await?;
        }
        Ok(())
    }
}

impl MemberAccountRepository for SeaOrmMemberRepository {
    async fn password_hash(&self, user_id: i64) -> anyhow::Result<Option<String>> {
        Ok(users::Entity::find_by_id(user_id)
            .one(&self.db)
            .await?
            .map(|u| u.password_hash))
    }

    async fn verify_password(&self, password: &str, hash: &str) -> bool {
        crate::pwhash::verify(password, hash).await
    }

    async fn nickname_taken(&self, nickname: &str, exclude_id: i64) -> anyhow::Result<bool> {
        let found = users::Entity::find()
            .filter(users::Column::Nickname.eq(nickname))
            .filter(users::Column::Id.ne(exclude_id))
            .one(&self.db)
            .await?;
        Ok(found.is_some())
    }

    async fn current_email(&self, user_id: i64) -> anyhow::Result<String> {
        Ok(users::Entity::find_by_id(user_id).one(&self.db).await?.map(|u| u.email).unwrap_or_default())
    }

    async fn email_taken_by_other(&self, email: &str, exclude_id: i64) -> anyhow::Result<bool> {
        // DB 부분 유니크 인덱스(uq_users_email_ci)와 같은 기준 — 대소문자 무시, 빈 값 제외.
        let row: Option<(i64,)> = sqlx::query_as(
            "SELECT id FROM users WHERE lower(email) = lower($1) AND email <> '' AND id <> $2 LIMIT 1",
        )
        .bind(email)
        .bind(exclude_id)
        .fetch_optional(self.db.get_postgres_connection_pool())
        .await?;
        Ok(row.is_some())
    }

    async fn update_profile(
        &self,
        user_id: i64,
        nickname: &str,
        email: Option<&str>,
        new_password: Option<&str>,
    ) -> anyhow::Result<()> {
        let Some(u) = users::Entity::find_by_id(user_id).one(&self.db).await? else {
            return Ok(());
        };
        let mut am: users::ActiveModel = u.into();
        am.nickname = Set(nickname.to_string());
        if let Some(email) = email {
            am.email = Set(email.to_string());
        }
        if let Some(pw) = new_password {
            am.password_hash = Set(crate::pwhash::hash(pw).await?);
            // 이제 이 계정은 로컬 비밀번호를 가진다 (D-175) — 소셜 전용이었어도 여기서 바뀐다.
            am.password_set_at = Set(Some(chrono::Utc::now().fixed_offset()));
        }
        am.update(&self.db).await?;
        Ok(())
    }

    async fn soft_delete(&self, user_id: i64) -> anyhow::Result<()> {
        let Some(u) = users::Entity::find_by_id(user_id).one(&self.db).await? else {
            return Ok(());
        };
        let mut am: users::ActiveModel = u.into();
        am.deleted_at = Set(Some(chrono::Utc::now().fixed_offset()));
        am.update(&self.db).await?;
        Ok(())
    }

    async fn hard_delete(&self, user_id: i64) -> anyhow::Result<()> {
        // 글/댓글/알림/포인트 내역은 FK ON DELETE CASCADE로 함께 삭제 (D-005)
        users::Entity::delete_by_id(user_id).exec(&self.db).await?;
        Ok(())
    }

    async fn reauth_methods(&self, user_id: i64) -> anyhow::Result<ReauthMethods> {
        // `password_set_at`(D-175)이 로컬 비밀번호 보유의 유일한 근거다 — 해시는 소셜 가입에도
        // 있으므로(무작위) 존재만으로는 구분이 되지 않는다.
        let row: Option<(Option<chrono::DateTime<chrono::FixedOffset>>,)> =
            sqlx::query_as("SELECT password_set_at FROM users WHERE id = $1")
                .bind(user_id)
                .fetch_optional(self.db.get_postgres_connection_pool())
                .await?;
        let has_local_password = row.map(|(v,)| v.is_some()).unwrap_or(false);
        let (linked,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM user_identities WHERE user_id = $1")
                .bind(user_id)
                .fetch_one(self.db.get_postgres_connection_pool())
                .await?;
        Ok(ReauthMethods { has_local_password, has_linked_social: linked > 0 })
    }

    async fn reauth_state(
        &self,
        user_id: i64,
        provider: &str,
        provider_uid: &str,
    ) -> anyhow::Result<ReauthState> {
        let pool = self.db.get_postgres_connection_pool();
        // **그 연결 자체**를 찾는다 — provider 만으로 찾으면 같은 제공자의 다른 계정으로
        // 갈아끼운 뒤에도 옛 표식이 통과한다 (D-177).
        let (linked,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM user_identities
              WHERE user_id = $1 AND provider = $2 AND provider_uid = $3",
        )
        .bind(user_id)
        .bind(provider)
        .bind(provider_uid)
        .fetch_one(pool)
        .await?;
        let password_changed_at: Option<chrono::DateTime<chrono::FixedOffset>> =
            sqlx::query_scalar("SELECT password_set_at FROM users WHERE id = $1")
                .bind(user_id)
                .fetch_optional(pool)
                .await?
                .flatten();
        Ok(ReauthState {
            identity_still_linked: linked > 0,
            password_changed_at: password_changed_at.map(|t| t.timestamp()),
        })
    }

    async fn restore_withdrawal(&self, user_id: i64) -> anyhow::Result<()> {
        let Some(u) = users::Entity::find_by_id(user_id).one(&self.db).await? else {
            return Ok(());
        };
        let mut am: users::ActiveModel = u.into();
        am.deleted_at = Set(None);
        am.is_dormant = Set(false);
        am.update(&self.db).await?;
        notifications::ActiveModel {
            user_id: Set(user_id),
            message: Set(crate::domain::member::WITHDRAW_REACTIVATED.to_string()),
            post_id: Set(None),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;
        Ok(())
    }
}
