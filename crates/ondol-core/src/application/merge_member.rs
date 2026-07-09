//! 유스케이스: 계정 병합 (D-088) — **관리자 도구** (Discourse "Transfer & Delete" 대응).
//!
//! 소셜 로그인 등으로 생긴 중복 계정(source)의 콘텐츠·포인트·연결을 존속 계정(target)으로
//! 이관하고 source를 삭제한다. 업계 관행대로 셀프서비스가 아니라 관리자 권한 작업이다
//! (실수·악용 시 되돌릴 수 없어서). 전 과정이 한 트랜잭션 — 중간 실패 시 아무 일도 없다.
//!
//! 안전 규칙: ①source=target 금지 ②source가 스태프(관리자/관리 권한 보유)면 거부 —
//! 권한 흡수·관리 계정 증발 방지. target이 스태프인 것은 허용(관리자 본인 계정으로 흡수).

use crate::error::Result;
use crate::AppState;

#[derive(Debug, PartialEq, Eq)]
pub enum MergeError {
    SameAccount,
    NotFound,
    /// 스태프(관리자·관리 권한 보유) 계정은 병합(삭제) 대상이 될 수 없다
    SourceIsStaff,
}

/// 관리자 안내용 이관 요약.
#[derive(Debug, serde::Serialize)]
pub struct MergeSummary {
    pub posts: u64,
    pub comments: u64,
    pub points: i64,
    pub source_username: String,
}

/// source의 모든 소유물을 target으로 이관하고 source를 삭제한다.
/// 인프라 오류는 `Err`(→500), 도메인 거부는 `Ok(Err(MergeError))`.
pub async fn merge(
    state: &AppState,
    source_id: i64,
    target_id: i64,
) -> Result<std::result::Result<MergeSummary, MergeError>> {
    if source_id == target_id {
        return Ok(Err(MergeError::SameAccount));
    }
    let src: Option<(String, i64, bool)> =
        sqlx::query_as("SELECT username, point, is_admin FROM users WHERE id = $1")
            .bind(source_id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((source_username, source_point, src_is_admin)) = src else {
        return Ok(Err(MergeError::NotFound));
    };
    let target_exists: Option<(i64,)> = sqlx::query_as("SELECT id FROM users WHERE id = $1")
        .bind(target_id)
        .fetch_optional(&state.pool)
        .await?;
    if target_exists.is_none() {
        return Ok(Err(MergeError::NotFound));
    }
    // 스태프 판정: 슈퍼관리자 플래그 또는 관리 권한(capability)을 하나라도 가진 그룹 소속
    let (src_has_caps,): (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM user_groups ug JOIN member_group_caps c ON c.group_id = ug.group_id
                       WHERE ug.user_id = $1)",
    )
    .bind(source_id)
    .fetch_one(&state.pool)
    .await?;
    if src_is_admin || src_has_caps {
        return Ok(Err(MergeError::SourceIsStaff));
    }

    let mut tx = state.pool.begin().await?;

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
    sqlx::query("DELETE FROM users WHERE id = $1").bind(source_id).execute(&mut *tx).await?;
    tx.commit().await?;

    Ok(Ok(MergeSummary {
        posts: posts_moved,
        comments: comments_moved,
        points: source_point,
        source_username,
    }))
}
