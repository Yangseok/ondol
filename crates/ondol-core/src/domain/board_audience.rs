//! 게시판 공개 대상 (D-246) — "사이트 공개" 게시판과 "관리자 전용(내부)" 게시판의 판정.
//!
//! 게시판 접근은 원래 숫자 등급(`list_level` 등) 하나로만 갈렸다(D-019). 그런데 등급은
//! **계단식**이라 "rank 10 인 VIP 회원"과 "관리 권한을 위임받은 스태프"를 구분하지 못한다.
//! 내부 업무 게시판(인수인계·정산 메모)에 필요한 것은 계단이 아니라 **관리 권한(Capability)**
//! 이므로, 등급 축과 직교하는 축을 하나 더 둔다 — 그것이 `audience` 다.
//!
//! - `site`  : 지금까지와 동일. 등급 규칙이 그대로 접근을 결정하고, 홈·검색·RSS·공개 API에 노출된다.
//! - `staff` : 관리 화면 안에서만 열리는 내부 게시판. 등급과 무관하게 **관리 권한 보유자**만 들어간다.
//!             `staff_cap` 이 비어 있으면 스태프 전원, 채워져 있으면 그 권한 보유자만(예: `inquiries`).
//!
//! 판정은 DB/HTTP 무의존 순수 함수다(D-035).

use super::access::Access;

/// 사이트 공개 게시판의 `audience` 값.
pub const SITE: &str = "site";
/// 관리자 전용(내부) 게시판의 `audience` 값.
pub const STAFF: &str = "staff";

/// 게시판 공개 대상.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// 사이트 공개 — 등급 규칙(D-019)과 공개 노출이 지금까지와 동일.
    Site,
    /// 관리자 전용 — 관리 화면 안에서만, 관리 권한 보유자만.
    Staff,
}

impl Audience {
    /// DB/폼 문자열 → 값 객체.
    ///
    /// **`site` 가 아닌 모든 값은 `Staff`(닫힘)로 본다.** 오탈자나 미래의 새 값이
    /// "공개"로 열리는 쪽이 사고가 크기 때문이다 — 닫히면 관리자가 알아채고 고칠 수 있지만,
    /// 열리면 내부 글이 홈·검색에 뜬 뒤에야 알게 된다.
    pub fn parse(raw: &str) -> Self {
        if raw.trim() == SITE {
            Audience::Site
        } else {
            Audience::Staff
        }
    }

    /// 저장용 문자열.
    pub fn as_str(self) -> &'static str {
        match self {
            Audience::Site => SITE,
            Audience::Staff => STAFF,
        }
    }

    pub fn is_staff(self) -> bool {
        self == Audience::Staff
    }
}

/// 이 게시판에 **들어갈 수 있는가** (등급 판정 이전의 관문).
///
/// 사이트 공개 게시판은 항상 통과시킨다 — 그 뒤의 `list_level`/`read_level` 판정이 원래 하던 일을
/// 그대로 한다. 관리자 전용 게시판만 여기서 잘린다.
///
/// `access` 가 `None` 이면 비로그인.
pub fn can_enter(audience: &str, staff_cap: &str, access: Option<&Access>) -> bool {
    match Audience::parse(audience) {
        Audience::Site => true,
        Audience::Staff => match access {
            None => false,
            Some(a) => {
                let cap = staff_cap.trim();
                if cap.is_empty() {
                    a.is_staff()
                } else {
                    a.has_key(cap)
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::access::Capability;

    fn access(caps: &[&str], rank: i64, admin: bool) -> Access {
        Access::build(admin, caps.iter().map(|s| s.to_string()), rank)
    }

    #[test]
    fn site_board_is_open_to_everyone_including_anonymous() {
        // 등급 판정은 이 관문 다음이다 — 여기서 막으면 공개 게시판이 통째로 닫힌다.
        assert!(can_enter(SITE, "", None));
        assert!(can_enter(SITE, "", Some(&access(&[], 1, false))));
        // 공개 게시판에 실수로 staff_cap 이 남아 있어도 공개는 공개다.
        assert!(can_enter(SITE, "inquiries", None));
    }

    #[test]
    fn staff_board_rejects_anonymous_and_plain_members() {
        assert!(!can_enter(STAFF, "", None));
        // rank 10 짜리 VIP 회원 — 등급만 보면 관리자와 동급이지만 관리 권한은 없다.
        // 이 구분이 audience 축을 만든 이유다.
        assert!(!can_enter(STAFF, "", Some(&access(&[], 10, false))));
    }

    #[test]
    fn staff_board_without_required_cap_admits_any_staff() {
        assert!(can_enter(STAFF, "", Some(&access(&["faqs"], 1, false))));
        assert!(can_enter(STAFF, "   ", Some(&access(&["shop"], 1, false))));
    }

    #[test]
    fn staff_board_with_required_cap_admits_only_that_cap() {
        let inquiry_staff = access(&[Capability::Inquiries.as_str()], 1, false);
        let shop_staff = access(&[Capability::Shop.as_str()], 1, false);
        assert!(can_enter(STAFF, "inquiries", Some(&inquiry_staff)));
        assert!(!can_enter(STAFF, "inquiries", Some(&shop_staff)));
    }

    #[test]
    fn superadmin_enters_any_staff_board() {
        let su = access(&[], 10, true);
        assert!(can_enter(STAFF, "", Some(&su)));
        assert!(can_enter(STAFF, "inquiries", Some(&su)));
        // 코어가 모르는 사이트 정의 권한(D-164)을 요구해도 슈퍼관리자는 통과해야 한다 —
        // 아니면 파생 사이트에서 아무도 못 여는 게시판이 만들어진다.
        assert!(can_enter(STAFF, "site_custom", Some(&su)));
    }

    #[test]
    fn site_defined_cap_is_matched_by_key() {
        // 사이트 권한은 문자열로만 존재한다 — 키 비교가 정본 (D-164).
        let editor = access(&["site_editor"], 1, false);
        assert!(can_enter(STAFF, "site_editor", Some(&editor)));
        assert!(!can_enter(STAFF, "site_auditor", Some(&editor)));
    }

    #[test]
    fn unknown_audience_value_closes_rather_than_opens() {
        assert_eq!(Audience::parse("staff"), Audience::Staff);
        assert_eq!(Audience::parse("site"), Audience::Site);
        assert_eq!(Audience::parse(""), Audience::Staff);
        assert_eq!(Audience::parse("SITE"), Audience::Staff);
        assert!(!can_enter("internal-only", "", Some(&access(&[], 10, false))));
    }

    #[test]
    fn round_trips_through_string() {
        for a in [Audience::Site, Audience::Staff] {
            assert_eq!(Audience::parse(a.as_str()), a);
        }
    }
}
