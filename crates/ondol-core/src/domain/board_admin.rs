//! 게시판 운영 판정 (D-287) — "누가 어느 게시판의 글을 운영할 수 있는가"와 일괄 처리 대상 선별.
//!
//! 운영 화면(`/admin/posts`)은 전역 `boards` 권한자만의 것이 아니다. `board_managers` 로 위임된
//! 담당자(D-049)도 자기 게시판을 운영한다. 그래서 게이트가 `RequireCap<Boards>` 하나로 끝나지 않고
//! **게시판 단위 판정**이 된다:
//!
//! ```text
//! 운영 가능 = 게시판 관리자(boards 권한 또는 담당자, D-049) ∧ 들어갈 수 있음(audience, D-246)
//! ```
//!
//! 둘째 항이 있는 이유: 담당자로 지정돼 있어도 내부 게시판의 `staff_cap` 을 못 가지면 그 게시판은
//! **존재하지 않는 것**이다(`post::load_board` 가 None). 운영 화면이 그보다 넓으면 공개 화면이 막아 둔
//! 글이 여기로 샌다.
//!
//! 판정은 DB/HTTP 무의존 순수 함수다(D-035).

use super::access::{Access, Capability};
use super::board_audience::can_enter;

/// 판정에 필요한 게시판 사실.
#[derive(Debug, Clone, Copy)]
pub struct BoardGate<'a> {
    pub id: i64,
    pub audience: &'a str,
    pub staff_cap: &'a str,
}

/// 게시판을 운영하려는 사람.
pub struct BoardActor<'a> {
    pub access: Access,
    /// 담당 게시판 id (`CurrentUser.managed_boards`)
    pub managed: &'a [i64],
}

impl BoardActor<'_> {
    /// 게시판 관리자인가 (D-049) — 전역 `boards` 권한 또는 이 게시판의 담당자.
    pub fn is_board_admin(&self, board_id: i64) -> bool {
        self.access.has(Capability::Boards) || self.managed.contains(&board_id)
    }

    /// 이 게시판의 글을 운영할 수 있는가 — 목록·일괄 처리·이동/복사 대상 모두 이 판정 하나를 쓴다.
    pub fn can_manage(&self, board: &BoardGate<'_>) -> bool {
        self.is_board_admin(board.id) && can_enter(board.audience, board.staff_cap, Some(&self.access))
    }

    /// `/admin/posts` 에 들어올 수 있는가. 전역 권한자는 게시판이 하나도 없어도 화면이 열린다.
    /// `boards` 는 담당 게시판의 사실이면 충분하다.
    pub fn can_open_desk(&self, boards: &[BoardGate<'_>]) -> bool {
        self.access.has(Capability::Boards) || boards.iter().any(|b| self.can_manage(b))
    }
}

/// 일괄 처리 종류. 폼의 `action` 이 없거나 모르는 값이면 **아무 일도 하지 않는다** — 기본값이
/// 삭제이면 필드 하나 빠진 제출이 글을 지운다(D-246 "명시적 지정이 없으면 아무 일도 없다").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulkAction {
    Delete,
    Move { target: i64 },
    Copy { target: i64 },
    Notice { on: bool },
}

/// 일괄 처리를 시작하지 못한 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulkError {
    UnknownAction,
    /// 대상 게시판이 없거나 운영 권한 밖이다.
    TargetDenied,
}

impl BulkAction {
    pub fn parse(action: &str, target: Option<i64>) -> Result<Self, BulkError> {
        match action {
            "delete" => Ok(BulkAction::Delete),
            "notice_on" => Ok(BulkAction::Notice { on: true }),
            "notice_off" => Ok(BulkAction::Notice { on: false }),
            "move" => target.map(|target| BulkAction::Move { target }).ok_or(BulkError::TargetDenied),
            "copy" => target.map(|target| BulkAction::Copy { target }).ok_or(BulkError::TargetDenied),
            _ => Err(BulkError::UnknownAction),
        }
    }

    /// 대상 게시판이 있는 처리의 대상 id.
    pub fn target(self) -> Option<i64> {
        match self {
            BulkAction::Move { target } | BulkAction::Copy { target } => Some(target),
            BulkAction::Delete | BulkAction::Notice { .. } => None,
        }
    }
}

/// 일괄 처리 판정에 필요한 글의 사실.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostFacts {
    pub id: i64,
    pub board_id: i64,
    pub reply_root: Option<i64>,
    pub is_draft: bool,
}

/// 운영 가능한 게시판의 글만 남긴다. 요청 ids 는 폼 값이라 믿지 않는다.
pub fn in_scope(mut posts: Vec<PostFacts>, manageable: &[i64]) -> Vec<PostFacts> {
    posts.retain(|p| manageable.contains(&p.board_id));
    posts
}

/// 이동할 글 — 이미 대상 게시판에 있는 글은 손대지 않는다(카테고리도 그대로, D-022).
pub fn movable(posts: &[PostFacts], target: i64) -> Vec<PostFacts> {
    posts.iter().filter(|p| p.board_id != target).copied().collect()
}

/// 이동은 **스레드 단위**다(D-022) — 답변글을 골라도 원글부터 통째로 옮긴다.
/// 같은 스레드의 글을 여럿 골라도 원글은 한 번만 나온다.
pub fn thread_roots(posts: &[PostFacts]) -> Vec<i64> {
    let mut roots: Vec<i64> = posts.iter().map(|p| p.reply_root.unwrap_or(p.id)).collect();
    roots.sort_unstable();
    roots.dedup();
    roots
}

/// 복사할 글(id 오름차순 — 사본의 순서가 원본의 순서를 따른다).
///
/// 임시저장 글은 뺀다. 사본은 발행 상태로 생기므로, 체크박스 한 번에 남의 초안이 공개된다.
pub fn copyable(posts: &[PostFacts]) -> Vec<i64> {
    let mut ids: Vec<i64> = posts.iter().filter(|p| !p.is_draft).map(|p| p.id).collect();
    ids.sort_unstable();
    ids
}

/// 공지로 바꿀 글. 지정은 발행된 원글만(답변글 불가, D-020), 해제는 조건 없이.
pub fn notice_targets(posts: &[PostFacts], on: bool) -> Vec<i64> {
    posts
        .iter()
        .filter(|p| !on || (p.reply_root.is_none() && !p.is_draft))
        .map(|p| p.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::board_audience::{SITE, STAFF};

    fn actor<'a>(caps: &[&str], managed: &'a [i64]) -> BoardActor<'a> {
        BoardActor { access: Access::build(false, caps.iter().map(|s| s.to_string()), 2), managed }
    }
    fn site(id: i64) -> BoardGate<'static> {
        BoardGate { id, audience: SITE, staff_cap: "" }
    }
    fn post(id: i64, board_id: i64) -> PostFacts {
        PostFacts { id, board_id, reply_root: None, is_draft: false }
    }
    fn reply(id: i64, board_id: i64, root: i64) -> PostFacts {
        PostFacts { id, board_id, reply_root: Some(root), is_draft: false }
    }

    #[test]
    fn delegate_manages_only_assigned_boards() {
        let a = actor(&[], &[7]);
        assert!(a.can_manage(&site(7)));
        assert!(!a.can_manage(&site(8)));
    }

    #[test]
    fn boards_capability_manages_every_site_board() {
        let a = actor(&["boards"], &[]);
        assert!(a.can_manage(&site(7)));
        assert!(a.can_manage(&site(8)));
    }

    #[test]
    fn unrelated_staff_manages_nothing() {
        // 상점 직원은 스태프이지만 게시판 운영자는 아니다 — is_staff 로 게이트하면 뚫린다.
        let a = actor(&["shop"], &[]);
        assert!(!a.can_manage(&site(7)));
        assert!(!a.can_open_desk(&[]));
    }

    #[test]
    fn delegate_of_internal_board_without_entry_cap_is_shut_out() {
        // 담당자 지정은 audience 를 넘지 못한다 (D-246): 공개 화면에서 못 여는 글을 운영 화면이 열면 안 된다.
        let a = actor(&[], &[7]);
        let internal = BoardGate { id: 7, audience: STAFF, staff_cap: "" };
        assert!(a.is_board_admin(7));
        assert!(!a.can_manage(&internal));
        assert!(!a.can_open_desk(&[internal]), "운영할 게시판이 없으면 화면도 없다 (D-048)");
    }

    #[test]
    fn boards_capability_does_not_cross_a_required_staff_cap() {
        let a = actor(&["boards"], &[]);
        assert!(a.can_manage(&BoardGate { id: 7, audience: STAFF, staff_cap: "" }));
        assert!(!a.can_manage(&BoardGate { id: 7, audience: STAFF, staff_cap: "inquiries" }));
        let both = actor(&["boards", "inquiries"], &[]);
        assert!(both.can_manage(&BoardGate { id: 7, audience: STAFF, staff_cap: "inquiries" }));
    }

    #[test]
    fn desk_opens_for_global_holder_even_with_no_boards_and_for_delegates_with_one() {
        assert!(actor(&["boards"], &[]).can_open_desk(&[]));
        assert!(actor(&[], &[7]).can_open_desk(&[site(7)]));
        assert!(!actor(&[], &[]).can_open_desk(&[]));
        // 담당이 삭제된 게시판뿐이면 사실이 비어 온다.
        assert!(!actor(&[], &[7]).can_open_desk(&[]));
    }

    #[test]
    fn parse_requires_an_explicit_known_action() {
        assert_eq!(BulkAction::parse("delete", None), Ok(BulkAction::Delete));
        assert_eq!(BulkAction::parse("notice_on", None), Ok(BulkAction::Notice { on: true }));
        assert_eq!(BulkAction::parse("notice_off", None), Ok(BulkAction::Notice { on: false }));
        assert_eq!(BulkAction::parse("move", Some(3)), Ok(BulkAction::Move { target: 3 }));
        assert_eq!(BulkAction::parse("copy", Some(3)), Ok(BulkAction::Copy { target: 3 }));
        assert_eq!(BulkAction::parse("", None), Err(BulkError::UnknownAction), "빠진 action 이 삭제로 읽히면 안 된다");
        assert_eq!(BulkAction::parse("purge", Some(3)), Err(BulkError::UnknownAction));
    }

    #[test]
    fn move_and_copy_need_a_target() {
        assert_eq!(BulkAction::parse("move", None), Err(BulkError::TargetDenied));
        assert_eq!(BulkAction::parse("copy", None), Err(BulkError::TargetDenied));
    }

    #[test]
    fn in_scope_drops_posts_of_other_boards() {
        let kept = in_scope(vec![post(1, 7), post(2, 8), post(3, 9)], &[7, 9]);
        assert_eq!(kept.iter().map(|p| p.id).collect::<Vec<_>>(), vec![1, 3]);
    }

    #[test]
    fn movable_leaves_posts_already_on_the_target() {
        let m = movable(&[post(1, 7), post(2, 8)], 7);
        assert_eq!(m, vec![post(2, 8)]);
    }

    #[test]
    fn a_selected_reply_moves_its_whole_thread_once() {
        assert_eq!(thread_roots(&[reply(11, 7, 10)]), vec![10]);
        assert_eq!(thread_roots(&[post(10, 7), reply(11, 7, 10), reply(12, 7, 10), post(20, 7)]), vec![10, 20]);
    }

    #[test]
    fn copy_skips_drafts_and_follows_id_order() {
        let draft = PostFacts { is_draft: true, ..post(2, 7) };
        assert_eq!(copyable(&[post(3, 7), draft, post(1, 7)]), vec![1, 3]);
    }

    #[test]
    fn a_reply_can_be_copied_on_its_own() {
        assert_eq!(copyable(&[reply(11, 7, 10)]), vec![11]);
    }

    #[test]
    fn notice_is_for_published_root_posts_only_but_clearing_is_unconditional() {
        let draft = PostFacts { is_draft: true, ..post(2, 7) };
        let posts = [post(1, 7), draft, reply(3, 7, 1)];
        assert_eq!(notice_targets(&posts, true), vec![1]);
        assert_eq!(notice_targets(&posts, false), vec![1, 2, 3]);
    }
}
