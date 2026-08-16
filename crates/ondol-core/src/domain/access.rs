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
    /// SNS 마케팅 발행 승인자 (D-258, Phase 2.5). `Promo`(작성)와 갈라 둔다 — 승인 게이트가
    /// 없으면 승인이 아니라 대필이 되고(§4-4), 이 분리가 없으면 실무에서 벌어지는 일이
    /// 정해져 있다: 승인 권한이 곧 작성 권한이라 아무나 자기 글을 자기가 승인한다.
    /// `Capability::Site` 가 아니라 고정 변수로 둔 이유: `Site` 는 D-164 주석에 "코어를
    /// 수정하지 않고" 확장하는 파생 사이트용 통로라고 명시돼 있는데, SNS 마케팅은 코어
    /// 기능이고 `Promo`·`Settings`·`Studio`·`Reservations` 가 전부 이렇게 고정 변수로
    /// 늘어난 전례가 있다(D-256).
    SocialApprove,
    /// **파생 사이트가 정의한 권한** (D-164) — 코어를 수정하지 않고 관리 권한을 늘리는 통로.
    ///
    /// 사이트는 `SiteHooks::extra_capabilities()` 로 키를 선언하고, 표시명은 i18n 오버레이
    /// (`SITE_I18N_DIR`, D-146)에 `cap.<키>` 로 넣는다. 코어는 그 키를 **문자열로만** 알고
    /// 의미는 사이트가 갖는다 — 그래서 열거형에 팔을 늘리지 않고도 확장이 성립한다.
    Site(&'static str),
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
            Capability::SocialApprove => "social_approve",
            Capability::Site(key) => key,
        }
    }

    /// 표시명 i18n 키 (D-093/D-164) — 카탈로그 `cap.<id>`.
    ///
    /// 예전에는 `label()` 이 **도메인 층에 한국어 19개**를 들고 있었다(D-093 사각지대).
    /// 화면은 이미 `cap.<id>` 카탈로그를 쓰고 있었으므로 그쪽이 정본이고, 이건 잔재였다.
    /// 사이트 권한은 자기 i18n 오버레이(D-146)에 `cap.<키>` 를 넣으면 같은 방식으로 표시된다.
    pub fn i18n_key(self) -> String {
        format!("cap.{}", self.as_str())
    }
}

/// 코어가 정의하는 권한 (D-164). 파생 사이트분은 [`all`] 로 합친다.
pub const CORE: [Capability; 20] = [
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
    Capability::SocialApprove,
];

/// 회원의 실효 권한 — 그룹들의 합집합으로 만든 값 객체.
#[derive(Debug, Clone, Default)]
pub struct Access {
    /// 보유 권한 **키 문자열** (D-164).
    ///
    /// 예전에는 `HashSet<Capability>` 였는데, 사이트 정의 권한(`Capability::Site`)이 생기면서
    /// DB 의 `String` 을 `&'static str` 로 되돌릴 수 없어 파싱이 성립하지 않았다.
    /// 판정은 어차피 키 비교라, **키를 그대로 담는 편이 맞다** — 코어가 모르는 권한도
    /// 그대로 보존되고, `has()` 는 `Capability` 를 받아 타입 안전을 유지한다.
    caps: HashSet<String>,
    /// 콘텐츠 접근용 순위 (그룹 rank 최댓값). 비로그인/미배정은 1(누구나).
    pub rank: i64,
}

impl Access {
    /// is_admin(슈퍼관리자 단축) + 그룹 권한 문자열 + 순위로 구성.
    /// **모르는 키도 버리지 않는다** — 사이트 정의 권한(D-164)이 코어에는 미지의 문자열이고,
    /// 버리면 그 사이트의 가드가 통째로 무력화된다.
    pub fn build<I, S>(is_admin: bool, cap_strs: I, rank: i64) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut caps: HashSet<String> =
            cap_strs.into_iter().map(|s| s.as_ref().to_string()).collect();
        if is_admin {
            caps.insert(Capability::SuperAdmin.as_str().to_string());
        }
        Access { caps, rank: rank.max(if is_admin { 10 } else { 1 }) }
    }

    /// 특정 관리 권한 보유 여부 — SuperAdmin은 전부 허용.
    pub fn has(&self, cap: Capability) -> bool {
        self.has_key(cap.as_str())
    }

    /// 권한 **키 문자열**로의 판정 — DB에 문자열로 저장된 요구 권한(게시판 `staff_cap` 등)용.
    /// `Capability::Site` 가 `&'static str` 이라 DB 문자열을 열거형으로 되돌릴 수 없으므로
    /// (D-164와 같은 이유) 키 비교가 정본이다. SuperAdmin은 전부 허용.
    pub fn has_key(&self, key: &str) -> bool {
        self.caps.contains(Capability::SuperAdmin.as_str()) || self.caps.contains(key)
    }

    /// 관리 영역(권한 하나라도 보유)에 들어갈 수 있는가 — 관리 네비 노출 판단용.
    pub fn is_staff(&self) -> bool {
        !self.caps.is_empty()
    }

    /// 콘텐츠 접근: 요구 순위 이상인가.
    pub fn rank_at_least(&self, required: i64) -> bool {
        self.rank >= required
    }

    /// 보유 권한 목록(정렬은 CORE 순서) — 표시용. 사이트 권한은 뒤에 붙는다.
    pub fn capabilities(&self) -> Vec<Capability> {
        CORE.iter().copied().filter(|c| self.caps.contains(c.as_str())).collect()
    }
}

/// 코어 + 사이트 권한 전체 목록 (D-164) — 관리 화면 체크박스와 파싱의 기준.
pub fn all(extra: &[&'static str]) -> Vec<Capability> {
    let mut v: Vec<Capability> = CORE.to_vec();
    v.extend(extra.iter().copied().map(Capability::Site));
    v
}

/// 문자열 → Capability. **알려진 목록을 넘겨야 한다** (D-164).
///
/// 예전에는 `FromStr` 이었는데, 사이트 권한이 생기면서 "코어가 아는 것"만으로는 파싱이
/// 불완전해졌다. 표준 트레이트로 두면 호출부가 목록을 안 넘기고도 컴파일돼 **사이트 권한이
/// 조용히 무시**된다 — 그래서 일부러 명시적 함수로 바꿨다.
pub fn parse(known: &[Capability], s: &str) -> Option<Capability> {
    known.iter().copied().find(|c| c.as_str() == s)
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
        let known = all(&[]);
        for c in CORE {
            assert_eq!(parse(&known, c.as_str()), Some(c));
        }
        assert_eq!(parse(&known, "nonsense"), None);
    }

    /// 사이트 정의 권한 (D-164) — 코어를 고치지 않고 관리 권한을 늘리는 통로.
    #[test]
    fn site_capabilities_join_the_core_list() {
        let known = all(&["newsletter", "crm"]);
        assert_eq!(known.len(), CORE.len() + 2);
        // 문자열 왕복이 코어 것과 동일하게 성립한다
        assert_eq!(parse(&known, "newsletter"), Some(Capability::Site("newsletter")));
        // 선언하지 않은 키는 여전히 미지 — 오타가 조용히 통과하지 않는다
        assert_eq!(parse(&known, "newsleter"), None);
        // 표시명은 사이트가 i18n 오버레이에 `cap.newsletter` 로 넣는다
        assert_eq!(Capability::Site("newsletter").i18n_key(), "cap.newsletter");
    }

    /// **코어가 모르는 권한도 버리지 않는다** — 버리면 그 사이트의 가드가 무력화된다.
    #[test]
    fn unknown_capability_keys_are_preserved_not_dropped() {
        let a = Access::build(false, ["newsletter", "boards"], 3);
        assert!(a.has(Capability::Site("newsletter")), "사이트 권한 판정이 성립해야 한다");
        assert!(a.has(Capability::Boards));
        assert!(!a.has(Capability::Shop));
        // 표시용 목록은 코어분만 — 사이트 권한 표시는 사이트 화면의 몫이다
        assert_eq!(a.capabilities(), vec![Capability::Boards]);
    }

    /// 슈퍼관리자는 사이트 정의 권한까지 함의한다.
    #[test]
    fn superadmin_implies_site_capabilities_too() {
        let a = Access::build(true, Vec::<String>::new(), 1);
        assert!(a.has(Capability::Site("anything")));
    }
}
