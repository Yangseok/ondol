use sea_orm::{DatabaseConnection, EntityTrait};
use serde::Serialize;
use tower_sessions::Session;

use crate::domain::access::{Access, Capability};
use crate::entities::{boards, users};
use crate::error::Result;

#[derive(Debug, Clone, Serialize)]
pub struct CurrentUser {
    pub id: i64,
    pub username: String,
    pub nickname: String,
    pub is_admin: bool,
    /// 실효 순위 (콘텐츠 접근, D-019/D-048): 관리자 10, 그 외 max(users.level, 그룹 rank)
    pub level: i64,
    /// 보유 관리 권한 키 목록 (그룹 합집합, D-048) — 템플릿 네비 노출에도 사용
    pub caps: Vec<String>,
}

impl CurrentUser {
    /// 실효 접근 권한 값 객체 (D-048)
    pub fn access(&self) -> Access {
        Access::build(self.is_admin, self.caps.iter(), self.level)
    }
    pub fn has(&self, cap: Capability) -> bool {
        self.access().has(cap)
    }
}

pub async fn current_user(db: &DatabaseConnection, session: &Session) -> Result<Option<CurrentUser>> {
    let Some(user_id) = session.get::<i64>("user_id").await? else {
        return Ok(None);
    };
    let user = users::Entity::find_by_id(user_id).one(db).await?;
    // 차단/탈퇴 회원은 세션이 있어도 비로그인으로 취급 (D-021)
    let Some(u) = user.filter(|u| !u.is_blocked && u.deleted_at.is_none()) else {
        return Ok(None);
    };

    // 그룹 권한·순위 적재 (D-048) — 동일 풀에서 sqlx로 조회
    let pool = db.get_postgres_connection_pool();
    let caps: Vec<String> = sqlx::query_scalar(
        r#"SELECT DISTINCT c.capability
           FROM user_groups ug JOIN member_group_caps c ON c.group_id = ug.group_id
           WHERE ug.user_id = $1"#,
    )
    .bind(u.id)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let group_rank: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(g.rank), 0) FROM user_groups ug JOIN member_groups g ON g.id = ug.group_id WHERE ug.user_id = $1",
    )
    .bind(u.id)
    .fetch_one(pool)
    .await
    .unwrap_or(0);

    let level = if u.is_admin { 10 } else { u.level.clamp(1, 10).max(group_rank) };
    Ok(Some(CurrentUser {
        id: u.id,
        username: u.username,
        nickname: u.nickname,
        is_admin: u.is_admin,
        level,
        caps,
    }))
}

/// 권한 비교용 순위: 비로그인은 1
pub fn level_of(user: &Option<CurrentUser>) -> i64 {
    user.as_ref().map(|u| u.level).unwrap_or(1)
}

/// 관리 권한 보유 여부 (D-048) — 비로그인은 false. 슈퍼관리자/is_admin은 전부 허용.
pub fn has_cap(user: &Option<CurrentUser>, cap: Capability) -> bool {
    user.as_ref().map(|u| u.has(cap)).unwrap_or(false)
}

/// 해당 게시판의 관리 권한: 슈퍼관리자/게시판관리 권한 보유 또는 게시판 부관리자
pub fn is_board_admin(user: &Option<CurrentUser>, board: &boards::Model) -> bool {
    match user {
        Some(u) => u.has(Capability::Boards) || board.manager_id == Some(u.id),
        None => false,
    }
}
