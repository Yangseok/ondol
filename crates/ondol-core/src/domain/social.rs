//! SNS 마케팅 발행 도메인 (D-253) — 순수 판정 로직(DB/HTTP 무의존, TDD).
//!
//! 여기서는 "이 문구가 이 채널에 어떤 모습으로 나가는가 / 이 실패를 다시 시도해야 하는가 /
//! 발행 전에 무엇을 짚어줘야 하는가"만 계산한다. 실제 전송·큐·화면은 바깥 층이 한다.
//!
//! 설계 근거는 `docs/SOCIAL-PUBLISHING.md` — 특히 다음 셋이 이 파일의 존재 이유다:
//!
//! 1. **채널별 문구는 발행 시점이 아니라 큐 적재 시점에 확정한다**(§7-2). 발행 때 잘라내면
//!    무엇이 나갔는지 아무도 모른다. 그래서 [`render`]는 화면 미리보기와 큐 적재가 **같은 함수**를
//!    쓴다 — 미리보기와 실제 발행이 갈라지면 미리보기는 거짓말이 된다.
//! 2. **재시도 판단은 어댑터가 아니라 오류 분류가 한다**(§7-1). SNS API는 재시도하면 안 되는
//!    실패(토큰 만료·본문 초과)가 흔하고, 그걸 계속 재시도하면 계정이 잠긴다.
//! 3. **발행 전 점검은 막지 않고 확인만 요청한다**(§11-3 A). 의도적 예외는 항상 있고,
//!    막히면 사용자는 시스템 밖에서 일하기 시작한다.

// ── 채널 ──

pub const TELEGRAM: &str = "telegram";
pub const DISCORD: &str = "discord";
pub const SLACK: &str = "slack";
pub const INSTAGRAM: &str = "instagram";
pub const THREADS: &str = "threads";

/// 지원 채널. Phase 1(§6 Tier A, 심사 없이 토큰/URL 하나로 붙는 것들)의 텔레그램·디스코드에
/// Phase 2.5(D-259)에서 슬랙·인스타그램·스레드를 더했다.
pub const KINDS: [&str; 5] = [TELEGRAM, DISCORD, SLACK, INSTAGRAM, THREADS];

/// 채널이 강제하는 물리적 한계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// 본문 최대 길이(문자). 링크가 뒤에 붙는 몫은 [`render`]가 따로 뺀다.
    pub body_max: usize,
}

/// 채널별 한계. **모르는 채널은 가장 좁은 값**을 준다 — 넉넉하게 줬다가
/// 초과로 실패하는 것보다 미리 잘리는 편이 낫다(알 수 없음 = 보수적으로).
pub fn limits(kind: &str) -> Limits {
    match kind {
        TELEGRAM => Limits { body_max: 4096 },
        DISCORD => Limits { body_max: 2000 },
        SLACK => Limits { body_max: 4000 }, // 슬랙 메시지 한 통 한계(40000)보다 훨씬 넉넉히 잡음
        THREADS => Limits { body_max: 500 },
        INSTAGRAM => Limits { body_max: 2200 }, // 캡션 한계
        _ => Limits { body_max: 500 },
    }
}

// ── Tier D(§6-3, D-260) — 공식 발행 API가 없는 채널의 반자동 브리지 ──

pub const NAVER_BLOG: &str = "naver_blog";
pub const NAVER_CAFE: &str = "naver_cafe";

/// **발행 API가 없는** 채널. `KINDS`(어댑터가 있는 채널)와 겹치지 않는다 —
/// `socialpub::adapter()`가 이 키들에 `None`을 주는 게 정상이고,
/// `every_known_kind_has_an_adapter` 테스트가 이 둘을 안 섞는 것으로 그걸 지킨다.
/// `social_accounts.credential`은 이 채널에서는 자격증명이 아니라 **글쓰기 페이지 URL**이다
/// (§6-3 — 사람이 붙여넣기 → 발행 클릭만 한다).
pub const MANUAL_KINDS: [&str; 2] = [NAVER_BLOG, NAVER_CAFE];

/// `social_deliveries.status`에 쓰는 값 — 문구·이미지·UTM은 준비됐고 사람의 마지막
/// 클릭만 남았다는 뜻(§6-3). `pending`(자동 발행 대기)과 구분해야 워커가 API 없는
/// 채널로 HTTP를 쏘려다 실패로 확정하는 사고를 안 낸다.
pub const MANUAL_PENDING: &str = "manual_pending";

/// 채널 키가 우리가 아는 것인가(자동 발행 채널 + 반자동 브리지 채널). 계정 등록 시 검증에 쓴다.
pub fn is_known_kind(kind: &str) -> bool {
    let k = kind.trim();
    KINDS.contains(&k) || MANUAL_KINDS.contains(&k)
}

/// 이 채널이 API 없이 사람이 마지막 한 걸음을 하는 반자동 브리지 채널인가.
pub fn is_manual_kind(kind: &str) -> bool {
    MANUAL_KINDS.contains(&kind.trim())
}

// ── UTM ──

/// 링크에 UTM을 붙인다 (§9-2).
///
/// **마케터가 UTM을 손으로 만들지 않는다** — 손으로 만들면 오타가 나고, 오타 난 UTM은
/// 집계에서 조용히 누락된다. 이미 `utm_source`가 있으면 손대지 않는다(운영자가 의도적으로
/// 지정한 값을 시스템이 덮어쓰면 안 된다).
pub fn append_utm(link: &str, source: &str, campaign: &str) -> String {
    let link = link.trim();
    if link.is_empty() || link.contains("utm_source=") {
        return link.to_string();
    }
    let sep = if link.contains('?') { '&' } else { '?' };
    let mut out = format!("{link}{sep}utm_source={}&utm_medium=social", enc(source));
    if !campaign.trim().is_empty() {
        out.push_str(&format!("&utm_campaign={}", enc(campaign.trim())));
    }
    out
}

/// UTM 값에 쓸 최소 인코딩. 값은 우리가 만드는 슬러그라서 전체 퍼센트 인코딩까지는
/// 필요 없지만, 공백과 `&`/`=`/`#`가 섞이면 파라미터가 깨진다.
fn enc(s: &str) -> String {
    s.trim()
        .chars()
        .map(|c| match c {
            ' ' => '-',
            '&' | '=' | '#' | '?' | '/' => '-',
            c => c,
        })
        .collect()
}

// ── 렌더 ──

/// 한 채널에 실제로 나갈 문구.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub body: String,
    /// 본문이 한계를 넘어 잘렸는가 — 화면이 "잘립니다"를 보여주는 근거.
    pub truncated: bool,
}

/// 말줄임에 쓰는 표시. 잘렸다는 사실을 사람이 눈으로 알 수 있어야 한다.
const ELLIPSIS: &str = "…";

/// 본문 + 링크를 채널 한계에 맞춰 조립한다.
///
/// 링크는 **절대 자르지 않는다** — 잘린 링크는 죽은 링크이고, 홍보 글에서 링크가 죽으면
/// 그 발행은 통째로 무의미하다. 그래서 링크 몫을 먼저 확보하고 남는 만큼만 본문에 준다.
pub fn render(body: &str, link: &str, kind: &str) -> Rendered {
    let max = limits(kind).body_max;
    let body = body.trim();
    let link = link.trim();

    // 링크가 차지하는 몫: 빈 줄 2칸 + 링크 길이
    let link_cost = if link.is_empty() { 0 } else { link.chars().count() + 2 };

    // 링크만으로 한계를 넘으면 본문 없이 링크만 — 링크를 살리는 쪽을 택한다.
    if link_cost >= max {
        return Rendered { body: link.to_string(), truncated: !body.is_empty() };
    }

    let room = max - link_cost;
    let (kept, truncated) = if body.chars().count() <= room {
        (body.to_string(), false)
    } else {
        // 말줄임표 한 글자 몫을 빼고 자른다.
        let take = room.saturating_sub(ELLIPSIS.chars().count());
        let mut s: String = body.chars().take(take).collect();
        s.push_str(ELLIPSIS);
        (s, true)
    };

    let out = if link.is_empty() {
        kept
    } else if kept.is_empty() {
        link.to_string()
    } else {
        format!("{kept}\n\n{link}")
    };
    Rendered { body: out, truncated }
}

// ── 실패 분류 ──

/// 전송 실패의 성격 (§7-1). **이 분류가 재시도 여부를 결정한다.**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// 네트워크·5xx·429 — 시간이 지나면 풀린다. 재시도한다.
    Transient,
    /// 401·403 — 토큰이 죽었다. 재시도는 무의미하고, 계정을 '재인증 필요'로 표시해야 한다.
    Auth,
    /// 400·404·413 등 — 요청 자체가 잘못됐다. 사람이 고치기 전에는 몇 번을 보내도 같다.
    Invalid,
}

impl Failure {
    /// 다음 틱이 이 건을 다시 집어야 하는가.
    pub fn is_retryable(self) -> bool {
        matches!(self, Failure::Transient)
    }

    /// DB `social_deliveries.status`에 적을 값.
    pub fn as_str(self) -> &'static str {
        match self {
            Failure::Transient => "transient",
            Failure::Auth => "auth",
            Failure::Invalid => "invalid",
        }
    }
}

/// HTTP 상태코드 → 실패 분류.
///
/// 429(Too Many Requests)를 **Transient로 두는 것이 중요하다** — 한도 초과는 잘못이 아니라
/// 타이밍 문제이고, 실패로 확정하면 그 홍보는 그냥 사라진다(§10-5 #1과 같은 원칙:
/// 한도에 걸린 건 버리지 않고 미룬다).
pub fn classify(status: u16) -> Failure {
    match status {
        401 | 403 => Failure::Auth,
        429 => Failure::Transient,
        s if s >= 500 => Failure::Transient,
        s if s >= 400 => Failure::Invalid,
        // 2xx/3xx가 여기 올 일은 없지만, 온다면 원인을 모르는 것이므로 재시도로 둔다.
        _ => Failure::Transient,
    }
}

/// 재시도 간격(초) — 지수 백오프. 웹훅 전송과 같은 사고방식이다.
///
/// 상한을 두는 이유: 무한히 벌어지면 "언젠가 나가긴 하는데 언제인지 모르는" 상태가 되고,
/// 그건 운영자에게 실패보다 나쁘다.
pub fn backoff_secs(attempts: i32) -> i64 {
    match attempts {
        i32::MIN..=0 => 30,
        1 => 60,
        2 => 300,
        3 => 900,
        _ => 3600,
    }
}

/// 이 횟수를 채우면 재시도를 멈춘다.
pub const MAX_ATTEMPTS: i32 = 5;

/// 운영자가 예약을 취소했을 때 `social_deliveries.failure_kind` 에 남기는 값.
///
/// [`Failure`] 열거에 넣지 않는 이유: 취소는 **전송 실패가 아니라 사람의 결정**이다.
/// 분류에 섞으면 "재시도해야 하는가"라는 질문에 답할 수 없는 값이 하나 끼어든다.
/// 다만 문자열이 코드 여기저기 흩어지면 오타가 조용히 통과하므로 상수로 고정한다.
pub const CANCELED: &str = "canceled";

/// 더 시도할 수 있는가 — 분류와 시도 횟수를 함께 본다.
pub fn should_retry(failure: Failure, attempts: i32) -> bool {
    failure.is_retryable() && attempts < MAX_ATTEMPTS
}

// ── 발행 전 점검 (§11-3 A) ──

/// 점검 한 줄. 문구는 i18n 카탈로그 키로만 나른다 (D-093) — 도메인이 한국어를 알면 안 된다.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Check {
    /// "ok" | "warn"
    pub level: &'static str,
    /// i18n 키
    pub key: &'static str,
    /// 보간용 숫자(`{n}`). 필요 없으면 0.
    pub n: i64,
}

impl Check {
    fn ok(key: &'static str) -> Self {
        Check { level: "ok", key, n: 0 }
    }
    fn warn(key: &'static str, n: i64) -> Self {
        Check { level: "warn", key, n }
    }
}

/// 첫 줄이 이보다 길면 목록 미리보기에서 잘린다 — 채널 공통의 경험칙.
const FIRST_LINE_SOFT_MAX: usize = 40;

/// 해시태그가 이보다 많으면 과다로 보인다.
const HASHTAG_SOFT_MAX: usize = 8;

/// 발행 전 점검 (§11-3 A).
///
/// **막지 않고 확인만 요청한다.** 그래서 반환은 "차단 여부"가 아니라 사람이 읽을 목록이다.
/// 유일한 예외는 빈 본문 — 보낼 것이 없는 발행은 점검이 아니라 오류다(호출부가 막는다).
pub fn checks(body: &str, link: &str, has_image: bool, kinds: &[String]) -> Vec<Check> {
    let mut out = Vec::new();
    let body = body.trim();

    // 첫 줄 길이
    let first = body.lines().next().unwrap_or("").chars().count();
    if first > FIRST_LINE_SOFT_MAX {
        out.push(Check::warn("social.check.first_line_long", first as i64));
    }

    // 링크
    if link.trim().is_empty() {
        out.push(Check::warn("social.check.no_link", 0));
    } else {
        out.push(Check::ok("social.check.link_utm"));
    }

    // 이미지
    if has_image {
        out.push(Check::ok("social.check.has_image"));
    } else {
        out.push(Check::warn("social.check.no_image", 0));
    }

    // 해시태그 과다
    let tags = body.split_whitespace().filter(|w| w.starts_with('#') && w.chars().count() > 1).count();
    if tags > HASHTAG_SOFT_MAX {
        out.push(Check::warn("social.check.too_many_hashtags", tags as i64));
    }

    // 채널별 초과 — 실제로 잘리는 것만 말한다(한계에 여유가 있으면 침묵).
    for kind in kinds {
        if render(body, link, kind).truncated {
            out.push(Check::warn("social.check.truncated", limits(kind).body_max as i64));
        }
    }

    out
}

// ── AI 초안 검증 (§12-2) ──

/// 문자열에서 숫자 토큰을 뽑는다. 자릿수 구분 쉼표(`10,000`)는 하나로 본다.
fn numbers_in(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            cur.push(ch);
        } else if ch == ',' && !cur.is_empty() {
            // 10,000 처럼 숫자 사이의 쉼표는 이어 붙인다. 뒤에 숫자가 없으면 아래에서 끊긴다.
            continue;
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// **AI가 지어낸 숫자**를 찾는다 (§12-2).
///
/// SNS 문구는 짧아서 환각이 치명적이다 — "30% 할인"이 "50% 할인"이 되면 그건 사고다.
/// 다행히 우리는 원본을 쥐고 있으므로(제목·가격·마감일), 생성 결과의 숫자가 근거에
/// 없으면 짚어 줄 수 있다. **막지는 않는다** — 사람이 확인할 대상을 좁혀 줄 뿐이다.
///
/// 근거에 있는 숫자를 다시 쓰는 것은 정상이므로 통과시킨다.
pub fn invented_numbers(generated: &str, facts: &str) -> Vec<String> {
    let known: std::collections::HashSet<String> = numbers_in(facts).into_iter().collect();
    let mut seen = std::collections::HashSet::new();
    numbers_in(generated)
        .into_iter()
        .filter(|n| !known.contains(n) && seen.insert(n.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── 한계 ──

    #[test]
    fn unknown_channel_gets_the_tightest_limit() {
        // 모르는 채널에 넉넉한 한계를 주면 "될 줄 알았는데 초과로 실패"가 된다.
        assert!(limits("no-such-channel").body_max <= limits(DISCORD).body_max);
        assert!(is_known_kind(TELEGRAM) && is_known_kind(" discord "));
        assert!(is_known_kind(THREADS) && is_known_kind(SLACK) && is_known_kind(INSTAGRAM));
        assert!(!is_known_kind("mastodon"));
    }

    #[test]
    fn manual_kinds_are_known_but_not_in_the_auto_publish_list() {
        // 계정 등록은 통과해야 하지만(is_known_kind), 워커의 어댑터 디스패치 대상(KINDS)에는
        // 없어야 한다 — 섞이면 워커가 API 없는 채널로 HTTP를 쏘려다 실패로 확정한다.
        assert!(is_known_kind(NAVER_BLOG) && is_known_kind(NAVER_CAFE));
        assert!(!KINDS.contains(&NAVER_BLOG) && !KINDS.contains(&NAVER_CAFE));
        assert!(is_manual_kind(NAVER_BLOG) && is_manual_kind(" naver_cafe "));
        assert!(!is_manual_kind(TELEGRAM));
    }

    // ── UTM ──

    #[test]
    fn utm_is_appended_with_the_right_separator() {
        assert_eq!(
            append_utm("https://e.com/p/1", "telegram", ""),
            "https://e.com/p/1?utm_source=telegram&utm_medium=social"
        );
        assert_eq!(
            append_utm("https://e.com/p?a=1", "discord", "summer sale"),
            "https://e.com/p?a=1&utm_source=discord&utm_medium=social&utm_campaign=summer-sale"
        );
    }

    #[test]
    fn utm_never_overwrites_one_the_operator_set() {
        let hand = "https://e.com/?utm_source=newsletter";
        assert_eq!(append_utm(hand, "telegram", "x"), hand);
    }

    #[test]
    fn empty_link_stays_empty() {
        assert_eq!(append_utm("   ", "telegram", "c"), "");
    }

    // ── 렌더 ──

    #[test]
    fn short_body_passes_through_with_the_link_appended() {
        let r = render("안녕하세요", "https://e.com", TELEGRAM);
        assert_eq!(r.body, "안녕하세요\n\nhttps://e.com");
        assert!(!r.truncated);
    }

    #[test]
    fn long_body_is_cut_and_reports_it() {
        let body = "가".repeat(3000);
        let r = render(&body, "https://e.com", DISCORD); // 2000자 한계
        assert!(r.truncated);
        assert!(r.body.chars().count() <= limits(DISCORD).body_max);
        assert!(r.body.contains(ELLIPSIS), "잘렸다는 표시가 있어야 사람이 안다");
        assert!(r.body.ends_with("https://e.com"), "링크는 살아남아야 한다");
    }

    #[test]
    fn the_link_is_never_truncated_even_when_it_alone_exceeds_the_limit() {
        // 링크가 잘리면 죽은 링크가 되고, 그 발행은 통째로 무의미해진다.
        let long_link = format!("https://e.com/{}", "a".repeat(600));
        let r = render("본문", &long_link, "unknown"); // 500자 한계
        assert_eq!(r.body, long_link);
        assert!(r.truncated, "본문이 사라졌다는 사실은 알려야 한다");
    }

    #[test]
    fn body_only_post_has_no_trailing_blank_lines() {
        let r = render("  본문만 있음  ", "", TELEGRAM);
        assert_eq!(r.body, "본문만 있음");
        assert!(!r.truncated);
    }

    #[test]
    fn preview_and_queue_get_identical_output() {
        // 미리보기와 실제 발행이 갈라지면 미리보기는 거짓말이 된다(§7-2).
        let a = render("같은 입력", "https://e.com", TELEGRAM);
        let b = render("같은 입력", "https://e.com", TELEGRAM);
        assert_eq!(a, b);
    }

    // ── 실패 분류 ──

    #[test]
    fn auth_failures_are_never_retried() {
        for s in [401, 403] {
            assert_eq!(classify(s), Failure::Auth);
            assert!(!classify(s).is_retryable(), "죽은 토큰으로 재시도하면 계정이 잠긴다");
        }
    }

    #[test]
    fn rate_limit_is_transient_not_a_failure() {
        // 한도 초과는 잘못이 아니라 타이밍이다. 실패로 확정하면 그 홍보는 사라진다.
        assert_eq!(classify(429), Failure::Transient);
        assert!(classify(429).is_retryable());
    }

    #[test]
    fn server_errors_retry_and_client_errors_do_not() {
        assert_eq!(classify(500), Failure::Transient);
        assert_eq!(classify(503), Failure::Transient);
        assert_eq!(classify(400), Failure::Invalid);
        assert_eq!(classify(404), Failure::Invalid);
        assert!(!classify(400).is_retryable());
    }

    #[test]
    fn backoff_grows_then_caps() {
        let seq: Vec<i64> = (0..7).map(backoff_secs).collect();
        assert!(seq.windows(2).all(|w| w[1] >= w[0]), "간격은 줄지 않는다");
        assert_eq!(*seq.last().unwrap(), 3600, "무한히 벌어지지 않는다");
    }

    #[test]
    fn retry_stops_at_the_attempt_cap() {
        assert!(should_retry(Failure::Transient, MAX_ATTEMPTS - 1));
        assert!(!should_retry(Failure::Transient, MAX_ATTEMPTS));
        assert!(!should_retry(Failure::Auth, 0), "분류가 먼저다");
    }

    // ── 발행 전 점검 ──

    // ── AI 초안 검증 ──

    #[test]
    fn numbers_taken_from_the_source_are_not_flagged() {
        let facts = "제목: 여름 세일 마지막 3일 / 할인 30% / 마감 8월 16일";
        let ok = "여름 세일 마지막 3일! 30% 할인, 8월 16일까지";
        assert!(invented_numbers(ok, facts).is_empty(), "근거에 있는 숫자는 통과해야 한다");
    }

    #[test]
    fn a_number_the_model_made_up_is_flagged() {
        // "30% 할인"이 "50% 할인"이 되면 그건 오탈자가 아니라 사고다.
        let facts = "할인 30% / 마감 8월 16일";
        let bad = "지금 50% 할인 중입니다, 8월 16일까지";
        assert_eq!(invented_numbers(bad, facts), vec!["50".to_string()]);
    }

    #[test]
    fn thousands_separators_do_not_split_into_two_numbers() {
        let facts = "가격 10,000원";
        assert!(invented_numbers("단돈 10,000원", facts).is_empty());
        assert!(invented_numbers("단돈 10000원", facts).is_empty(), "쉼표 유무는 같은 수다");
    }

    #[test]
    fn each_invented_number_is_reported_once() {
        let out = invented_numbers("99개 남았습니다. 99개!", "재고 있음");
        assert_eq!(out, vec!["99".to_string()], "같은 숫자를 여러 번 세면 경고가 소음이 된다");
    }

    #[test]
    fn no_facts_means_everything_is_unverifiable() {
        // 운영자 메모만으로 만든 문구는 대조할 근거가 없다 — 화면이 그 사실을 알려야 한다.
        assert_eq!(invented_numbers("7일 남음", ""), vec!["7".to_string()]);
    }

    #[test]
    fn a_clean_post_raises_no_warnings() {
        let c = checks("짧은 첫 줄", "https://e.com", true, &[TELEGRAM.to_string()]);
        assert!(c.iter().all(|x| x.level == "ok"), "{c:?}");
    }

    #[test]
    fn long_first_line_is_flagged_with_its_length() {
        let body = "가".repeat(52);
        let c = checks(&body, "https://e.com", true, &[]);
        let w = c.iter().find(|x| x.key == "social.check.first_line_long").expect("경고 있어야");
        assert_eq!(w.n, 52, "숫자를 함께 줘야 사용자가 얼마나 줄일지 안다");
    }

    #[test]
    fn truncation_is_flagged_per_channel() {
        let body = "가".repeat(2500);
        // 텔레그램(4096)은 통과, 디스코드(2000)만 걸린다.
        let c = checks(&body, "https://e.com", true, &[TELEGRAM.to_string(), DISCORD.to_string()]);
        let cuts: Vec<_> = c.iter().filter(|x| x.key == "social.check.truncated").collect();
        assert_eq!(cuts.len(), 1, "여유 있는 채널까지 경고하면 경고가 소음이 된다");
        assert_eq!(cuts[0].n, limits(DISCORD).body_max as i64);
    }

    #[test]
    fn missing_link_and_image_are_warnings_not_errors() {
        let c = checks("본문", "", false, &[]);
        assert!(c.iter().any(|x| x.key == "social.check.no_link" && x.level == "warn"));
        assert!(c.iter().any(|x| x.key == "social.check.no_image" && x.level == "warn"));
        // 막지 않는다 — 반환에 "차단" 개념 자체가 없다(§11-4).
    }

    #[test]
    fn hashtag_flood_is_flagged_with_the_count() {
        let body = format!("본문 {}", "#태그 ".repeat(11));
        let c = checks(&body, "https://e.com", true, &[]);
        let w = c.iter().find(|x| x.key == "social.check.too_many_hashtags").expect("경고 있어야");
        assert_eq!(w.n, 11);
    }

    #[test]
    fn a_lone_hash_is_not_a_hashtag() {
        let c = checks("# 제목처럼 쓴 샵 # # # # # # # # #", "https://e.com", true, &[]);
        assert!(!c.iter().any(|x| x.key == "social.check.too_many_hashtags"));
    }
}
