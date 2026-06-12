use sea_orm::{DatabaseConnection, EntityTrait};
use serde::Serialize;
use tower_sessions::Session;

use crate::entities::{boards, users};
use crate::error::Result;

#[derive(Debug, Clone, Serialize)]
pub struct CurrentUser {
    pub id: i64,
    pub username: String,
    pub nickname: String,
    pub is_admin: bool,
    /// 실효 레벨 (D-019): 관리자는 항상 10, 일반 회원은 users.level (1~10)
    pub level: i64,
}

pub async fn current_user(db: &DatabaseConnection, session: &Session) -> Result<Option<CurrentUser>> {
    let Some(user_id) = session.get::<i64>("user_id").await? else {
        return Ok(None);
    };
    let user = users::Entity::find_by_id(user_id).one(db).await?;
    // 차단된 회원은 세션이 있어도 비로그인으로 취급 (D-021)
    Ok(user.filter(|u| !u.is_blocked && u.deleted_at.is_none()).map(|u| CurrentUser {
        id: u.id,
        username: u.username,
        nickname: u.nickname,
        is_admin: u.is_admin,
        level: if u.is_admin { 10 } else { u.level.clamp(1, 10) },
    }))
}

/// 권한 비교용 레벨: 비로그인은 1
pub fn level_of(user: &Option<CurrentUser>) -> i64 {
    user.as_ref().map(|u| u.level).unwrap_or(1)
}

/// 해당 게시판의 관리 권한 (D-019): 전체 관리자 또는 게시판 부관리자
pub fn is_board_admin(user: &Option<CurrentUser>, board: &boards::Model) -> bool {
    match user {
        Some(u) => u.is_admin || board.manager_id == Some(u.id),
        None => false,
    }
}
