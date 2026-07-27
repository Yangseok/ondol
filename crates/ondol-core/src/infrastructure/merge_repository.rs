//! 계정 병합 리포지토리 sqlx 구현 (D-159) — 포트 [`MergeRepository`]의 어댑터.
//!
//! **이관 대상 테이블 목록이 여기 있다는 게 핵심**이다. 이건 도메인 규칙이 아니라
//! 스키마의 사실(REFERENCES users 전수, D-088)이라, 새 테이블이 생기면 여기만 본다.

use sqlx::PgPool;

use crate::application::merge_member::{MergeRepository, SourceAccount, SourceSnapshot};

pub struct SqlxMergeRepository {
    pool: PgPool,
}

impl SqlxMergeRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl MergeRepository for SqlxMergeRepository {
    async fn load_source(&self, user_id: i64) -> anyhow::Result<Option<SourceSnapshot>> {
        let row: Option<(String, i64, bool)> =
            sqlx::query_as("SELECT username, point, is_admin FROM users WHERE id = $1")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await?;
        let Some((username, point, is_admin)) = row else {
            return Ok(None);
        };
        // 스태프 판정: 슈퍼관리자 플래그 또는 관리 권한(capability)을 하나라도 가진 그룹 소속
        let (has_admin_caps,): (bool,) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM user_groups ug JOIN member_group_caps c ON c.group_id = ug.group_id
                           WHERE ug.user_id = $1)",
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(Some(SourceSnapshot {
            username,
            point,
            account: SourceAccount { is_admin, has_admin_caps },
        }))
    }

    async fn user_exists(&self, user_id: i64) -> anyhow::Result<bool> {
        let row: Option<(i64,)> = sqlx::query_as("SELECT id FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some())
    }

    async fn transfer_and_delete(
        &self,
        source_id: i64,
        target_id: i64,
        source_point: i64,
        source_username: &str,
    ) -> anyhow::Result<(u64, u64)> {
        let mut tx = self.pool.begin().await?;

        // ── 1) 단순 소유 이전 (user_id류 컬럼 UPDATE) — 스키마의 REFERENCES users 전수 (D-088) ──
        let posts_moved = sqlx::query("UPDATE posts SET user_id = $1 WHERE user_id = $2")
            .bind(target_id)
            .bind(source_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        let comments_moved = sqlx::query("UPDATE comments SET user_id = $1 WHERE user_id = $2")
            .bind(target_id)
            .bind(source_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        for stmt in [
            "UPDATE notifications SET user_id = $1 WHERE user_id = $2",
            // 포인트 이력은 감사 추적을 위해 이관(합산 조정 행은 아래에서 별도 기록)
            "UPDATE point_history SET user_id = $1 WHERE user_id = $2",
            "UPDATE messages SET sender_id = $1 WHERE sender_id = $2",
            "UPDATE messages SET receiver_id = $1 WHERE receiver_id = $2",
            "UPDATE reports SET reporter_id = $1 WHERE reporter_id = $2",
            "UPDATE inquiries SET user_id = $1 WHERE user_id = $2",
            "UPDATE editor_images SET user_id = $1 WHERE user_id = $2",
            "UPDATE shop_orders SET user_id = $1 WHERE user_id = $2",
            "UPDATE wiki_revisions SET editor_id = $1 WHERE editor_id = $2",
            "UPDATE promotion_history SET user_id = $1 WHERE user_id = $2",
            "UPDATE book_projects SET created_by = $1 WHERE created_by = $2",
            "UPDATE boards SET manager_id = $1 WHERE manager_id = $2",
            "UPDATE api_clients SET owner_user_id = $1 WHERE owner_user_id = $2",
            "UPDATE api_clients SET service_user_id = $1 WHERE service_user_id = $2",
            "UPDATE api_tokens SET user_id = $1 WHERE user_id = $2",
            "UPDATE api_request_log SET user_id = $1 WHERE user_id = $2",
            "UPDATE api_auth_codes SET user_id = $1 WHERE user_id = $2",
            "UPDATE user_identities SET user_id = $1 WHERE user_id = $2",
        ] {
            sqlx::query(stmt).bind(target_id).bind(source_id).execute(&mut *tx).await?;
        }

        // ── 2) (대상, 회원) 유일 제약이 있는 테이블 — 양쪽 다 있으면 source 쪽을 버리고 이전 ──
        for (table, key) in [
            ("post_votes", "post_id"),
            ("scraps", "post_id"),
            ("comment_votes", "comment_id"),
            ("poll_votes", "poll_id"),
            ("shop_reviews", "product_id"),
            ("user_groups", "group_id"),
            ("board_managers", "board_id"),
        ] {
            sqlx::query(&format!(
                "DELETE FROM {table} WHERE user_id = $2
                 AND {key} IN (SELECT {key} FROM {table} WHERE user_id = $1)"
            ))
            .bind(target_id)
            .bind(source_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(&format!("UPDATE {table} SET user_id = $1 WHERE user_id = $2"))
                .bind(target_id)
                .bind(source_id)
                .execute(&mut *tx)
                .await?;
        }

        // ── 3) 이관하지 않는 것 — 장바구니(일시 데이터)는 비우고, 토큰류(password_resets/
        //       email_tokens)는 계정 귀속이라 source 삭제 시 CASCADE로 함께 정리된다 ──
        sqlx::query("DELETE FROM shop_cart WHERE owner_key = $1")
            .bind(format!("u:{source_id}"))
            .execute(&mut *tx)
            .await?;

        // ── 4) 포인트 합산 + 조정 이력 — points::give(D-012)는 별도 커넥션(SeaORM)이라
        //       병합 트랜잭션에 참여할 수 없어, 같은 의미의 SQL을 트랜잭션 안에서 직접 기록한다 ──
        if source_point != 0 {
            sqlx::query("UPDATE users SET point = point + $2 WHERE id = $1")
                .bind(target_id)
                .bind(source_point)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO point_history (user_id, amount, reason) VALUES ($1, $2, $3)")
                .bind(target_id)
                .bind(source_point)
                .bind(format!("pt.merge\u{1f}{source_username}"))
                .execute(&mut *tx)
                .await?;
        }

        // ── 5) source 삭제 — 남은 잔여물(토큰류)은 FK CASCADE가 정리 (D-005) ──
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(source_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        Ok((posts_moved, comments_moved))
    }
}
