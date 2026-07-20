//! WAF 도메인 (D-040) — 경량 봇/스캐너 차단의 순수 판정 규칙.
//!
//! DB/HTTP/상태에 의존하지 않는다. 미들웨어(`security::waf_guard`)가 요청에서
//! 사실(경로·User-Agent·IP별 카운트)을 모아 이 함수들에 넘겨 차단 여부만 받는다.
//! 모델 B(인프로세스 WAF) — 외부 WAF(모델 A)가 없을 때의 기본 방어선.

/// 차단 사유. `rule`은 로그에, `status`는 HTTP 응답에 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// 스캐너가 흔히 찌르는 함정 경로(예: /wp-login.php)
    Honeypot,
    /// 악성/봇 User-Agent 부분일치
    BadUserAgent,
    /// IP당 분당 허용 요청수 초과
    RateLimit,
}

impl Block {
    pub fn rule(self) -> &'static str {
        match self {
            Block::Honeypot => "honeypot",
            Block::BadUserAgent => "ua_block",
            Block::RateLimit => "rate_limit",
        }
    }
    /// 차단 응답 상태코드(레이트리밋은 429, 그 외 403)
    pub fn status(self) -> u16 {
        match self {
            Block::RateLimit => 429,
            _ => 403,
        }
    }
}

/// site_settings의 CSV 설정에서 파싱한 규칙 집합.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rules {
    /// User-Agent에 부분일치(소문자)하면 차단
    pub ua_block: Vec<String>,
    /// 정확히 일치하는 경로면 차단
    pub honeypots: Vec<String>,
    /// IP당 분당 허용 요청수(0 = 비활성)
    pub rate_limit: u32,
}

impl Rules {
    pub fn parse(ua_block: &str, honeypots: &str, rate_limit: &str) -> Self {
        Rules {
            ua_block: csv(ua_block).map(|s| s.to_lowercase()).collect(),
            honeypots: csv(honeypots).map(str::to_string).collect(),
            rate_limit: rate_limit.trim().parse().unwrap_or(0),
        }
    }

    /// 규칙이 하나도 없으면 미들웨어는 일찍 통과한다(요청 비용 절감).
    pub fn is_empty(&self) -> bool {
        self.ua_block.is_empty() && self.honeypots.is_empty() && self.rate_limit == 0
    }
}

fn csv(s: &str) -> impl Iterator<Item = &str> {
    s.split(',').map(str::trim).filter(|p| !p.is_empty())
}

/// WAF가 검사하지 않는 경로(정적/헬스체크 등) — 차단·로깅·레이트 대상이 아니다.
pub fn is_exempt(path: &str) -> bool {
    const SKIP: [&str; 7] =
        ["/static", "/uploads", "/health", "/metrics", "/favicon", "/robots.txt", "/llms.txt"];
    SKIP.iter().any(|p| path.starts_with(p))
}

/// 상태가 필요 없는 정적 규칙(허니팟 경로 + 악성 UA) 검사.
/// 레이트리밋은 카운터(상태)가 필요하므로 `rate_exceeded`로 분리한다.
pub fn check(path: &str, user_agent: &str, rules: &Rules) -> Option<Block> {
    if rules.honeypots.iter().any(|h| h == path) {
        return Some(Block::Honeypot);
    }
    let ua = user_agent.to_lowercase();
    if !ua.is_empty() && rules.ua_block.iter().any(|bad| ua.contains(bad.as_str())) {
        return Some(Block::BadUserAgent);
    }
    None
}

/// 고정 윈도 카운터 판정: 이번 요청을 포함한 카운트가 한도를 초과하면 true.
/// `limit == 0`이면 항상 false(비활성).
pub fn rate_exceeded(count_including_this: u32, limit: u32) -> bool {
    limit > 0 && count_including_this > limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_trims_lowercases_and_reads_rate() {
        let r = Rules::parse(" SQLMap , Nikto ", "/wp-login.php , /.env", "120");
        assert_eq!(r.ua_block, vec!["sqlmap", "nikto"]);
        assert_eq!(r.honeypots, vec!["/wp-login.php", "/.env"]);
        assert_eq!(r.rate_limit, 120);
        assert!(!r.is_empty());
    }

    #[test]
    fn empty_rules_are_empty() {
        let r = Rules::parse("", "", "0");
        assert!(r.is_empty());
        // 빈 규칙은 어떤 요청도 막지 않는다
        assert_eq!(check("/wp-login.php", "sqlmap", &r), None);
    }

    #[test]
    fn bad_user_agent_matches_substring_case_insensitive() {
        let r = Rules::parse("sqlmap", "", "0");
        assert_eq!(check("/", "Mozilla sqlMAP/1.0", &r), Some(Block::BadUserAgent));
        assert_eq!(check("/", "Mozilla/5.0", &r), None);
    }

    #[test]
    fn empty_user_agent_is_not_blocked_by_ua_rule() {
        let r = Rules::parse("sqlmap", "", "0");
        assert_eq!(check("/", "", &r), None);
    }

    #[test]
    fn honeypot_requires_exact_path_match() {
        let r = Rules::parse("", "/wp-login.php", "0");
        assert_eq!(check("/wp-login.php", "any", &r), Some(Block::Honeypot));
        // 부분 경로(접두)는 허니팟이 아니다 — 정확 일치만
        assert_eq!(check("/wp-login.php/extra", "any", &r), None);
        assert_eq!(check("/board/free", "any", &r), None);
    }

    #[test]
    fn honeypot_takes_precedence_over_ua() {
        let r = Rules::parse("curl", "/.env", "0");
        assert_eq!(check("/.env", "curl", &r), Some(Block::Honeypot));
    }

    #[test]
    fn rate_exceeded_boundary() {
        assert!(!rate_exceeded(120, 120), "한도와 같으면 통과");
        assert!(rate_exceeded(121, 120), "한도 초과면 차단");
        assert!(!rate_exceeded(9999, 0), "limit=0은 비활성");
    }

    #[test]
    fn exempt_paths() {
        assert!(is_exempt("/static/style.css"));
        assert!(is_exempt("/uploads/x.png"));
        assert!(is_exempt("/health"));
        assert!(!is_exempt("/board/free"));
        assert!(!is_exempt("/admin/waf"));
    }

    #[test]
    fn block_rule_and_status_strings() {
        assert_eq!(Block::Honeypot.status(), 403);
        assert_eq!(Block::BadUserAgent.status(), 403);
        assert_eq!(Block::RateLimit.status(), 429);
        assert_eq!(Block::RateLimit.rule(), "rate_limit");
    }
}
