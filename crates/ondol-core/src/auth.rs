use sea_orm::{DatabaseConnection, EntityTrait};
use serde::Serialize;
use tower_sessions::Session;

use crate::domain::access::{Access, Capability};
use crate::domain::board_admin::{BoardActor, BoardGate};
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
    /// 이 회원이 관리하는 게시판 id (board_managers, D-049). is_board_admin을 동기로 유지하기 위해 미리 적재
    pub managed_boards: Vec<i64>,
}

impl CurrentUser {
    /// 실효 접근 권한 값 객체 (D-048)
    pub fn access(&self) -> Access {
        Access::build(self.is_admin, self.caps.iter(), self.level)
    }
    pub fn has(&self, cap: Capability) -> bool {
        self.access().has(cap)
    }
    /// 게시판 운영 판정의 주체 (D-287)
    pub fn board_actor(&self) -> BoardActor<'_> {
        BoardActor { access: self.access(), managed: &self.managed_boards }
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

    // 그룹 권한·순위 적재 (D-048) — 동일 풀에서 sqlx로 조회.
    // 조회 실패는 전파(500)한다 — 빈 값/0으로 뭉개면 DB 장애가 "권한 없음"으로 위장되어
    // 관리자가 조용히 일반 회원 취급된다 (D-101).
    let pool = db.get_postgres_connection_pool();
    let caps: Vec<String> = sqlx::query_scalar(
        r#"SELECT DISTINCT c.capability
           FROM user_groups ug JOIN member_group_caps c ON c.group_id = ug.group_id
           WHERE ug.user_id = $1"#,
    )
    .bind(u.id)
    .fetch_all(pool)
    .await?;
    let group_rank: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(g.rank), 0) FROM user_groups ug JOIN member_groups g ON g.id = ug.group_id WHERE ug.user_id = $1",
    )
    .bind(u.id)
    .fetch_one(pool)
    .await?;
    let managed_boards: Vec<i64> =
        sqlx::query_scalar("SELECT board_id FROM board_managers WHERE user_id = $1")
            .bind(u.id)
            .fetch_all(pool)
            .await?;

    let level = if u.is_admin { 10 } else { u.level.clamp(1, 10).max(group_rank) };
    Ok(Some(CurrentUser {
        id: u.id,
        username: u.username,
        nickname: u.nickname,
        is_admin: u.is_admin,
        level,
        caps,
        managed_boards,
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

/// 이 게시판에 들어갈 수 있는가 (D-246) — **등급 판정 이전의 관문**.
///
/// 사이트 공개 게시판(`audience = "site"`)은 항상 통과하고, 그 뒤의 `list_level`/`read_level`
/// 판정이 원래 하던 일을 그대로 한다. 관리자 전용 게시판만 여기서 잘린다 —
/// 등급이 아무리 높아도 관리 권한이 없으면 못 들어간다.
pub fn can_enter_board(user: &Option<CurrentUser>, board: &boards::Model) -> bool {
    let access = user.as_ref().map(|u| u.access());
    crate::domain::board_audience::can_enter(&board.audience, &board.staff_cap, access.as_ref())
}

/// 해당 게시판의 관리 권한: 전역 게시판관리 권한 보유 또는 이 게시판의 (다중) 관리자 (D-049)
pub fn is_board_admin(user: &Option<CurrentUser>, board: &boards::Model) -> bool {
    match user {
        Some(u) => u.board_actor().is_board_admin(board.id),
        None => false,
    }
}

/// 이 게시판의 글을 운영(`/admin/posts`)할 수 있는가 (D-287) — 게시판 관리자이면서 들어갈 수 있어야 한다.
pub fn can_manage_board(user: &CurrentUser, board: &boards::Model) -> bool {
    user.board_actor().can_manage(&BoardGate {
        id: board.id,
        audience: &board.audience,
        staff_cap: &board.staff_cap,
    })
}

/// `/admin/posts` 가 이 회원에게 열리는가 (D-287). 담당자에게만 조회가 나간다 —
/// 일반 회원 요청은 `managed_boards` 가 비어 쿼리 없이 끝난다(`page_context` 가 매 요청 부른다).
pub async fn can_open_board_desk(pool: &sqlx::PgPool, user: &CurrentUser) -> Result<bool> {
    let actor = user.board_actor();
    if user.managed_boards.is_empty() {
        return Ok(actor.can_open_desk(&[]));
    }
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id, audience, staff_cap FROM boards WHERE id = ANY($1)")
            .bind(&user.managed_boards)
            .fetch_all(pool)
            .await?;
    let gates: Vec<BoardGate<'_>> = rows
        .iter()
        .map(|(id, audience, staff_cap)| BoardGate { id: *id, audience, staff_cap })
        .collect();
    Ok(actor.can_open_desk(&gates))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실제 필드 구성이 바뀌면 컴파일 에러로 드러나도록 `..Default::default()` 를 쓰지 않는다.
    fn user(level: i64, is_admin: bool, caps: &[&str], managed: &[i64]) -> CurrentUser {
        CurrentUser {
            id: 1,
            username: "u".into(),
            nickname: "n".into(),
            is_admin,
            level,
            caps: caps.iter().map(|s| s.to_string()).collect(),
            managed_boards: managed.to_vec(),
        }
    }

    fn board(id: i64) -> boards::Model {
        boards::Model {
            id,
            slug: "free".into(),
            name: "자유".into(),
            description: String::new(),
            group_id: None,
            categories: String::new(),
            skin: "list".into(),
            skin_opts: String::new(),
            audience: crate::domain::board_audience::SITE.into(),
            staff_cap: String::new(),
            list_level: 1,
            read_level: 1,
            write_level: 2,
            comment_level: 2,
            download_level: 2,
            point_write: 0,
            point_comment: 0,
            point_download: 0,
            manager_id: None,
            created_at: chrono::Utc::now().into(),
        }
    }

    // ── level_of ──────────────────────────────────────────────────────────
    // 비로그인을 0이 아니라 1로 두는 것이 이 엔진의 규약이다 —
    // 게시판 레벨 1("누구나")과 직접 비교되므로 0이면 공개 게시판이 닫힌다.

    #[test]
    fn anonymous_level_is_one_not_zero() {
        assert_eq!(level_of(&None), 1);
    }

    #[test]
    fn logged_in_level_is_the_effective_rank() {
        assert_eq!(level_of(&Some(user(5, false, &[], &[]))), 5);
    }

    // ── has_cap ───────────────────────────────────────────────────────────

    #[test]
    fn anonymous_has_no_capability() {
        assert!(!has_cap(&None, Capability::Boards));
        assert!(!has_cap(&None, Capability::SuperAdmin));
    }

    #[test]
    fn granted_capability_is_recognized() {
        let u = Some(user(2, false, &["boards"], &[]));
        assert!(has_cap(&u, Capability::Boards));
        assert!(!has_cap(&u, Capability::Shop), "부여하지 않은 권한은 없어야 한다");
    }

    #[test]
    fn is_admin_implies_every_capability() {
        // `is_admin` 이 모든 Capability 를 함의한다는 것이 권한 모델의 전제다 (D-048/D-138).
        // 이 전제가 깨지면 "is_admin 부여 = 슈퍼관리자 승격"이라는 방어 논리도 함께 무너진다.
        let admin = Some(user(10, true, &[], &[]));
        for cap in [
            Capability::SuperAdmin,
            Capability::Members,
            Capability::Boards,
            Capability::Shop,
            Capability::Roles,
            Capability::Settings,
        ] {
            assert!(has_cap(&admin, cap), "관리자는 {cap:?} 를 가져야 한다");
        }
    }

    #[test]
    fn superadmin_capability_implies_the_rest() {
        let su = Some(user(10, false, &["superadmin"], &[]));
        assert!(has_cap(&su, Capability::Members));
        assert!(has_cap(&su, Capability::Roles));
    }

    // ── is_board_admin ────────────────────────────────────────────────────

    #[test]
    fn anonymous_is_never_board_admin() {
        assert!(!is_board_admin(&None, &board(7)));
    }

    #[test]
    fn global_boards_capability_covers_every_board() {
        let staff = Some(user(8, false, &["boards"], &[]));
        assert!(is_board_admin(&staff, &board(7)));
        assert!(is_board_admin(&staff, &board(99)));
    }

    #[test]
    fn delegated_manager_covers_only_assigned_boards() {
        // 게시판 다중 관리자(D-049)는 **자기 게시판에만** 권한이 있다 —
        // 여기가 넓어지면 부관리자가 전 게시판을 관리하게 된다.
        let manager = Some(user(2, false, &[], &[7]));
        assert!(is_board_admin(&manager, &board(7)));
        assert!(!is_board_admin(&manager, &board(8)), "배정되지 않은 게시판은 관리 불가");
    }

    #[test]
    fn plain_member_is_not_board_admin() {
        assert!(!is_board_admin(&Some(user(2, false, &[], &[])), &board(7)));
    }
}
