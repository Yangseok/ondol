//! 공개 회원 프로필 도메인 규칙 (D-133) — "이 회원의 글 중 무엇을 방문자에게 보일까"의
//! 순수 판정(DB/HTTP 무의존). 게시판 목록의 노출 규칙(D-019)과 같은 기준을 프로필에도 적용한다.

/// 프로필에 나열할 후보 글의 노출 판정에 필요한 최소 정보.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfilePost {
    /// 글이 속한 게시판의 목록 열람 요구 등급 (boards.list_level)
    pub board_list_level: i64,
    pub is_secret: bool,
    pub is_draft: bool,
}

/// 방문자(viewer_level) 기준으로 이 글이 공개 프로필에 보이는가.
/// - 임시저장(draft)·비밀글(secret)은 프로필에서 항상 제외(작성자 본인 프로필이라도 목록엔 비노출)
/// - 게시판 목록 등급이 방문자 등급보다 높으면 제외(목록 접근 권한과 동일 기준, D-019)
pub fn is_public_post(viewer_level: i64, p: ProfilePost) -> bool {
    !p.is_draft && !p.is_secret && viewer_level >= p.board_list_level
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(level: i64, secret: bool, draft: bool) -> ProfilePost {
        ProfilePost { board_list_level: level, is_secret: secret, is_draft: draft }
    }

    #[test]
    fn 공개게시판_일반글은_비로그인_방문자에게_보인다() {
        // 비로그인 방문자 등급 = 1 (코어 규약)
        assert!(is_public_post(1, post(1, false, false)));
    }

    #[test]
    fn 임시저장은_항상_제외된다() {
        assert!(!is_public_post(10, post(1, false, true)));
    }

    #[test]
    fn 비밀글은_항상_제외된다() {
        assert!(!is_public_post(10, post(1, true, false)));
    }

    #[test]
    fn 방문자_등급이_게시판_목록등급보다_낮으면_제외된다() {
        // 목록 등급 5 게시판의 글은 등급 2 방문자에게 안 보인다
        assert!(!is_public_post(2, post(5, false, false)));
    }

    #[test]
    fn 방문자_등급이_게시판_목록등급_이상이면_보인다() {
        assert!(is_public_post(5, post(5, false, false)));
        assert!(is_public_post(10, post(5, false, false)));
    }
}
