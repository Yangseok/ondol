//! 접근 권한 도메인 (D-048) — 통합 그룹 권한 모델의 순수 판정 로직.
//!
//! 권한은 두 면으로 나뉜다:
//! - **순위(rank)**: 콘텐츠 접근용(게시판 읽기/쓰기·위키 편집). "이 순위 이상"의 계단식 — 침범이 문제되지 않는 영역.
//! - **권한(Capability)**: 관리 행위용. 평면적·배타적이라 "상점만 보는 직원"에게 위키가 딸려가는 침범이 없다.
//!
//! 회원의 실효 권한 = 가진 그룹들의 rank 최댓값 + capability 합집합. DB/HTTP 무의존(TDD).

use std::collections::HashSet;

/// 관리 권한 단위 — 관심사별로 배타적. `SuperAdmin`은 전체를 함의한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    SuperAdmin,
    Members,
    Boards,
    Shop,
    Wiki,
    Pages,
    Promo,
    Polls,
    Faqs,
    Inquiries,
    Reports,
    Mail,
    Stats,
    Waf,
    Settings,
    Roles,
    Api,
    /// AI 장편 저작 스튜디오 (D-070). 관리자 자동 보유, RBAC로 '작가 그룹' 부여 확장.
    Studio,
    /// 예약·예매 관리 (D-104) — 회차/좌석/대기열 운영.
    Reservations,
}

impl Capability {
    /// DB 저장/전송용 문자열 키
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::SuperAdmin => "superadmin",
            Capability::Members => "members",
            Capability::Boards => "boards",
            Capability::Shop => "shop",
            Capability::Wiki => "wiki",
            Capability::Pages => "pages",
            Capability::Promo => "promo",
            Capability::Polls => "polls",
            Capability::Faqs => "faqs",
            Capability::Inquiries => "inquiries",
            Capability::Reports => "reports",
            Capability::Mail => "mail",
            Capability::Stats => "stats",
            Capability::Waf => "waf",
            Capability::Settings => "settings",
            Capability::Roles => "roles",
            Capability::Api => "api",
            Capability::Studio => "studio",
            Capability::Reservations => "reservations",
        }
    }


    /// 관리 화면 표시용 한글 라벨
    pub fn label(self) -> &'static str {
        match self {
            Capability::SuperAdmin => "전체 관리(슈퍼관리자)",
            Capability::Members => "회원 관리",
            Capability::Boards => "게시판 관리",
            Capability::Shop => "상점 관리",
            Capability::Wiki => "위키 관리",
            Capability::Pages => "페이지 관리",
            Capability::Promo => "팝업/배너 관리",
            Capability::Polls => "설문 관리",
            Capability::Faqs => "FAQ 관리",
            Capability::Inquiries => "문의 관리",
            Capability::Reports => "신고 관리",
            Capability::Mail => "메일 발송",
            Capability::Stats => "접속 통계",
            Capability::Waf => "WAF 관리",
            Capability::Settings => "환경설정",
            Capability::Roles => "그룹/권한 관리",
            Capability::Api => "API 연동 관리",
            Capability::Studio => "AI 저작 스튜디오",
            Capability::Reservations => "예약/예매 관리",
        }
    }
}

/// 전체 권한 목록 (UI 체크박스·파싱에 사용)
pub const ALL: [Capability; 19] = [
    Capability::SuperAdmin,
    Capability::Members,
    Capability::Boards,
    Capability::Shop,
    Capability::Wiki,
    Capability::Pages,
    Capability::Promo,
    Capability::Polls,
    Capability::Faqs,
    Capability::Inquiries,
    Capability::Reports,
    Capability::Mail,
    Capability::Stats,
    Capability::Waf,
    Capability::Settings,
    Capability::Roles,
    Capability::Api,
    Capability::Studio,
    Capability::Reservations,
];

/// 회원의 실효 권한 — 그룹들의 합집합으로 만든 값 객체.
#[derive(Debug, Clone, Default)]
pub struct Access {
    caps: HashSet<Capability>,
    /// 콘텐츠 접근용 순위 (그룹 rank 최댓값). 비로그인/미배정은 1(누구나).
    pub rank: i64,
}

impl Access {
    /// is_admin(슈퍼관리자 단축) + 그룹 권한 문자열 + 순위로 구성.
    /// 알 수 없는 권한 문자열은 무시한다.
    pub fn build<I, S>(is_admin: bool, cap_strs: I, rank: i64) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut caps: HashSet<Capability> =
            cap_strs.into_iter().filter_map(|s| s.as_ref().parse::<Capability>().ok()).collect();
        if is_admin {
            caps.insert(Capability::SuperAdmin);
        }
        Access { caps, rank: rank.max(if is_admin { 10 } else { 1 }) }
    }

    /// 특정 관리 권한 보유 여부 — SuperAdmin은 전부 허용.
    pub fn has(&self, cap: Capability) -> bool {
        self.caps.contains(&Capability::SuperAdmin) || self.caps.contains(&cap)
    }

    /// 관리 영역(권한 하나라도 보유)에 들어갈 수 있는가 — 관리 네비 노출 판단용.
    pub fn is_staff(&self) -> bool {
        !self.caps.is_empty()
    }

    /// 콘텐츠 접근: 요구 순위 이상인가.
    pub fn rank_at_least(&self, required: i64) -> bool {
        self.rank >= required
    }

    /// 보유 권한 목록(정렬은 ALL 순서) — 표시용.
    pub fn capabilities(&self) -> Vec<Capability> {
        ALL.iter().copied().filter(|c| self.caps.contains(c)).collect()
    }
}

/// 문자열 → Capability (DB의 capability 문자열 파싱). 표준 트레이트라 `s.parse()`로 쓴다.
impl std::str::FromStr for Capability {
    type Err = ();
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        ALL.iter().copied().find(|c| c.as_str() == s).ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(caps: &[&str], rank: i64, admin: bool) -> Access {
        Access::build(admin, caps.iter().map(|s| s.to_string()), rank)
    }

    #[test]
    fn superadmin_implies_all() {
        let a = access(&[], 10, true);
        assert!(a.has(Capability::Shop));
        assert!(a.has(Capability::Settings));
        assert!(a.has(Capability::Roles));
    }

    #[test]
    fn scoped_staff_has_only_its_capability() {
        let shop = access(&["shop"], 8, false);
        assert!(shop.has(Capability::Shop));
        assert!(!shop.has(Capability::Wiki), "상점 직원에게 위키 권한 침범 없음");
        assert!(!shop.has(Capability::Members));
        assert!(shop.is_staff());
    }

    #[test]
    fn plain_member_is_not_staff() {
        let m = access(&[], 2, false);
        assert!(!m.is_staff());
        assert!(!m.has(Capability::Shop));
    }

    #[test]
    fn rank_threshold_for_content() {
        let m = access(&[], 2, false);
        assert!(m.rank_at_least(2));
        assert!(!m.rank_at_least(5));
        // 순위는 최소 1(누구나)로 보정
        assert_eq!(access(&[], 0, false).rank, 1);
        // 관리자는 최소 10
        assert_eq!(access(&[], 2, true).rank, 10);
    }

    #[test]
    fn capability_str_roundtrip() {
        for c in ALL {
            assert_eq!(c.as_str().parse::<Capability>(), Ok(c));
        }
        assert!("nonsense".parse::<Capability>().is_err());
    }
}
