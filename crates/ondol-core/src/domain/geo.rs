//! GEO(생성형 엔진 최적화) 도메인 (D-110) — 순수, DB/프레임워크 무의존.
//!
//! AI 크롤러를 목적별로 분류한 **카탈로그는 코드 상수**(파생 사이트가 그대로 물려받고,
//! 새 봇은 코어 업데이트로 전파 — D-026), 봇별 **차단 정책만 DB**(site_settings)에 둔다.
//! robots.txt 렌더·llms.txt 조립·WAF 강제 목록 산출을 전부 순수 함수로 두어 TDD로 검증한다.

use std::collections::BTreeSet;

/// AI 봇의 수집 목적 — 운영자가 목적별로 다른 정책을 원한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotCategory {
    /// 모델 학습용 수집. 차단해도 유입 손실 없음(트래픽 효과 없음).
    Training,
    /// AI 검색의 색인·인용. 허용하면 AI 답변에 출처 링크로 노출 = GEO 유입 경로.
    Search,
    /// 사용자가 "이 페이지 읽어줘"라고 시킬 때의 실시간 fetch(방문자에 준함).
    UserAgent,
}

impl BotCategory {
    /// 템플릿·i18n 키에 쓰는 안정적 slug.
    pub fn as_str(self) -> &'static str {
        match self {
            BotCategory::Training => "training",
            BotCategory::Search => "search",
            BotCategory::UserAgent => "user",
        }
    }
}

/// 알려진 AI 봇 한 건.
#[derive(Debug, Clone, Copy)]
pub struct KnownBot {
    /// robots.txt의 `User-agent:` 토큰(정책 저장 키이자 식별자).
    pub name: &'static str,
    /// 운영사 표시명.
    pub operator: &'static str,
    /// 수집 목적 분류.
    pub category: BotCategory,
    /// 실제 요청 UA 헤더에서 찾을 부분 문자열(소문자 비교). robots 토큰 전용
    /// (Google-Extended·Applebot-Extended처럼 실제 UA가 따로인 지시자)는 `None`.
    pub ua_match: Option<&'static str>,
}

/// AI 봇 카탈로그 (운영사 공식 문서 기준). 새 봇은 여기에 원소를 추가한다.
/// robots.txt 블록은 이 순서대로 출력된다(학습 → 검색/인용 → 사용자대행).
pub const CATALOG: &[KnownBot] = &[
    // ── 학습(training) ──
    KnownBot { name: "GPTBot", operator: "OpenAI", category: BotCategory::Training, ua_match: Some("gptbot") },
    KnownBot { name: "ClaudeBot", operator: "Anthropic", category: BotCategory::Training, ua_match: Some("claudebot") },
    KnownBot { name: "Google-Extended", operator: "Google", category: BotCategory::Training, ua_match: None },
    KnownBot { name: "CCBot", operator: "Common Crawl", category: BotCategory::Training, ua_match: Some("ccbot") },
    KnownBot { name: "Applebot-Extended", operator: "Apple", category: BotCategory::Training, ua_match: None },
    KnownBot { name: "Bytespider", operator: "ByteDance", category: BotCategory::Training, ua_match: Some("bytespider") },
    KnownBot { name: "meta-externalagent", operator: "Meta", category: BotCategory::Training, ua_match: Some("meta-externalagent") },
    KnownBot { name: "Amazonbot", operator: "Amazon", category: BotCategory::Training, ua_match: Some("amazonbot") },
    // ── 검색/인용(search) ──
    KnownBot { name: "OAI-SearchBot", operator: "OpenAI", category: BotCategory::Search, ua_match: Some("oai-searchbot") },
    KnownBot { name: "Claude-SearchBot", operator: "Anthropic", category: BotCategory::Search, ua_match: Some("claude-searchbot") },
    KnownBot { name: "PerplexityBot", operator: "Perplexity", category: BotCategory::Search, ua_match: Some("perplexitybot") },
    KnownBot { name: "DuckAssistBot", operator: "DuckDuckGo", category: BotCategory::Search, ua_match: Some("duckassistbot") },
    // ── 사용자 대행(user) ──
    KnownBot { name: "ChatGPT-User", operator: "OpenAI", category: BotCategory::UserAgent, ua_match: Some("chatgpt-user") },
    KnownBot { name: "Claude-User", operator: "Anthropic", category: BotCategory::UserAgent, ua_match: Some("claude-user") },
    KnownBot { name: "Perplexity-User", operator: "Perplexity", category: BotCategory::UserAgent, ua_match: Some("perplexity-user") },
    KnownBot { name: "meta-externalfetcher", operator: "Meta", category: BotCategory::UserAgent, ua_match: Some("meta-externalfetcher") },
    KnownBot { name: "MistralAI-User", operator: "Mistral", category: BotCategory::UserAgent, ua_match: Some("mistralai-user") },
];

/// 카탈로그에 있는 봇 이름인지 — 임의 문자열이 robots.txt에 주입되는 것을 막는다.
pub fn is_known(name: &str) -> bool {
    CATALOG.iter().any(|b| b.name == name)
}

/// robots.txt 기본 Disallow 경로 (사적/기능성 — 현행 `feed.rs` 목록을 상수로 승격).
/// 순서·값이 바뀌면 robots.txt 출력이 바뀌므로 테스트가 현행 동일성을 지킨다.
pub const DEFAULT_DISALLOW: &[&str] = &[
    "/admin",
    "/profile",
    "/messages",
    "/notifications",
    "/search",
    "/shop/cart",
    "/shop/checkout",
    "/shop/orders",
    "/drafts",
    "/scraps",
];

/// AI 봇 차단 정책 — 차단할 봇 이름의 집합(기본 공집합 = 전부 허용, 뼈대 중립 D-026).
#[derive(Debug, Clone, Default)]
pub struct BotPolicy {
    blocked: BTreeSet<String>,
}

impl BotPolicy {
    /// site_settings에 저장된 JSON 배열(`["GPTBot","CCBot"]`)에서 복원.
    /// 파싱 실패·빈 값은 빈 정책. 카탈로그에 없는 이름은 무시(오염 방지).
    pub fn from_json(raw: &str) -> Self {
        let names: Vec<String> = serde_json::from_str(raw.trim()).unwrap_or_default();
        BotPolicy {
            blocked: names.into_iter().filter(|n| is_known(n)).collect(),
        }
    }

    /// 카탈로그에 있는 이름만 받아 정책을 만든다(관리자 폼 저장 경로).
    pub fn from_names<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        BotPolicy {
            blocked: names
                .into_iter()
                .map(|s| s.as_ref().to_string())
                .filter(|n| is_known(n))
                .collect(),
        }
    }

    /// site_settings에 저장할 정규 JSON 배열(정렬됨 — BTreeSet).
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.blocked.iter().collect::<Vec<_>>()).unwrap_or_else(|_| "[]".into())
    }

    pub fn is_blocked(&self, name: &str) -> bool {
        self.blocked.contains(name)
    }

    pub fn is_empty(&self) -> bool {
        self.blocked.is_empty()
    }
}

/// robots.txt 본문 생성. 차단 봇마다 개별 `User-agent`/`Disallow: /` 블록을 카탈로그
/// 순서로 먼저 내보내고, 이어서 `User-agent: *` + 사적 경로 Disallow + Sitemap 줄.
///
/// **현행 동일성**: 정책이 비면 D-041의 하드코딩 robots.txt와 바이트 단위로 같다(회귀 방지).
pub fn render_robots(policy: &BotPolicy, disallow: &[&str], site_url: &str) -> String {
    let mut out = String::new();
    for bot in CATALOG.iter().filter(|b| policy.is_blocked(b.name)) {
        out.push_str("User-agent: ");
        out.push_str(bot.name);
        out.push_str("\nDisallow: /\n\n");
    }
    out.push_str("User-agent: *\nAllow: /\n");
    for path in disallow {
        out.push_str("Disallow: ");
        out.push_str(path);
        out.push('\n');
    }
    out.push_str("\nSitemap: ");
    out.push_str(site_url);
    out.push_str("/sitemap.xml\n");
    out
}

/// 차단된 봇 중 **실제 UA로 강제 차단 가능한** 봇의 UA 부분 문자열 목록(소문자).
/// robots.txt를 무시하는 봇을 WAF UA 규칙(D-040)으로도 막을 때 쓴다. robots 토큰 전용
/// (`ua_match == None`)은 실제 UA가 없어 제외한다.
pub fn enforced_ua_blocks(policy: &BotPolicy) -> Vec<String> {
    CATALOG
        .iter()
        .filter(|b| policy.is_blocked(b.name))
        .filter_map(|b| b.ua_match.map(str::to_string))
        .collect()
}

/// UA 문자열에서 알려진 AI 봇을 식별한다(부분 문자열, 대소문자 무시) — 접속자 통계의
/// AI 크롤링 세그먼트(D-110 P3)용. robots 토큰 전용(`ua_match=None`)은 실 UA가 없어 제외.
/// 일반 브라우저·비 AI 봇 UA는 None.
pub fn classify_ai_agent(ua: &str) -> Option<&'static KnownBot> {
    if ua.is_empty() {
        return None;
    }
    let lower = ua.to_lowercase();
    CATALOG.iter().find(|b| b.ua_match.is_some_and(|m| lower.contains(m)))
}

/// referrer 문자열에서 소문자화·포트 제거된 호스트만 뽑는다. `ai_referrer`/`social_referrer`가
/// 공유하는 파싱이라 — 호스트 추출 로직이 두 곳에 따로 있으면 한쪽만 고치는 실수가 난다.
fn referrer_host(referrer: &str) -> Option<String> {
    let host = referrer
        .trim()
        .strip_prefix("https://")
        .or_else(|| referrer.trim().strip_prefix("http://"))?
        .split(['/', '?', '#'])
        .next()?
        .to_lowercase();
    Some(host.split(':').next().unwrap_or(&host).to_string()) // 포트 제거
}

/// (표시명, 호스트) 목록에서 접미 일치로 찾는다. `www.` 등 서브도메인을 포함하고,
/// 경로에 같은 문자열이 있어도 오탐하지 않는다.
fn match_host_suffix<'a>(referrer: &str, services: &[(&'a str, &str)]) -> Option<&'a str> {
    let host = referrer_host(referrer)?;
    services
        .iter()
        .find(|(_, h)| host == *h || host.ends_with(&format!(".{h}")))
        .map(|(name, _)| *name)
}

/// referrer 호스트에서 유입원 AI 서비스를 판별한다 — AI 답변의 출처 링크를 타고 온
/// 방문(= GEO 성과)을 접속자 통계에서 분리 집계(D-110 P3)한다.
pub fn ai_referrer(referrer: &str) -> Option<&'static str> {
    // (표시명, 호스트 접미) — 새 서비스는 여기에 원소 추가.
    const SERVICES: &[(&str, &str)] = &[
        ("ChatGPT", "chatgpt.com"),
        ("ChatGPT", "chat.openai.com"),
        ("Perplexity", "perplexity.ai"),
        ("Gemini", "gemini.google.com"),
        ("Claude", "claude.ai"),
        ("Copilot", "copilot.microsoft.com"),
    ];
    match_host_suffix(referrer, SERVICES)
}

/// referrer 호스트에서 유입 SNS 채널을 판별한다(D-256 §9-2, `ai_referrer`와 동일 구조).
/// 채널 API 없이 `visitor_log.referer`만으로 "어디서 왔나"를 재는 이 기능의 핵심 함수.
/// 슬랙·인스타그램·스레드는 D-259에서 채널 어댑터와 함께 추가(D-256이 경고한 "실채널
/// 없이 미리 채우면 죽은 항목" 함정을 여기서 피함 — 이제 세 채널 다 실제로 발행된다).
pub fn social_referrer(referrer: &str) -> Option<&'static str> {
    const SERVICES: &[(&str, &str)] = &[
        ("Telegram", "t.me"),
        ("Discord", "discord.com"),
        ("Discord", "discordapp.com"),
        ("Slack", "slack.com"),
        // 인스타그램은 아웃바운드 링크를 리다이렉터(l.instagram.com)로 감싼다.
        // 인앱 브라우저는 리퍼러 자체를 안 보내는 경우가 많아 완벽히 잡히진 않는다.
        ("Instagram", "l.instagram.com"),
        ("Instagram", "instagram.com"),
        ("Threads", "threads.net"),
        ("Threads", "threads.com"),
    ];
    match_host_suffix(referrer, SERVICES)
}

/// llms.txt의 한 섹션 — 제목과 (표시명, 절대 URL) 링크 목록.
pub struct LlmsSection<'a> {
    pub heading: &'a str,
    pub links: Vec<(String, String)>,
}

/// llms.txt 본문 조립(마크다운). H1은 정확히 1개(사이트명), 그 아래 인용문(소개),
/// 섹션별 `## 제목` + 링크 목록, 마지막에 관리자 추가 마크다운.
/// `intro`가 비면 `description`을 소개로 쓴다. 링크 없는 섹션은 건너뛴다.
pub fn compose_llms_txt(
    site_name: &str,
    description: &str,
    intro: &str,
    sections: &[LlmsSection],
    extra: &str,
) -> String {
    let mut out = format!("# {}\n", site_name.trim());
    let lead = if intro.trim().is_empty() { description.trim() } else { intro.trim() };
    if !lead.is_empty() {
        out.push_str(&format!("\n> {}\n", lead.replace('\n', " ")));
    }
    for sec in sections {
        if sec.links.is_empty() {
            continue;
        }
        out.push_str(&format!("\n## {}\n\n", sec.heading));
        for (label, url) in &sec.links {
            out.push_str(&format!("- [{}]({})\n", label.replace(['[', ']'], " ").trim(), url));
        }
    }
    let extra = extra.trim();
    if !extra.is_empty() {
        out.push_str(&format!("\n{}\n", extra));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 현행 robots.txt(D-041 하드코딩)와 바이트 동일 — 빈 정책은 회귀가 없어야 한다.
    #[test]
    fn empty_policy_renders_current_robots_byte_for_byte() {
        let expected = "User-agent: *\n\
             Allow: /\n\
             Disallow: /admin\n\
             Disallow: /profile\n\
             Disallow: /messages\n\
             Disallow: /notifications\n\
             Disallow: /search\n\
             Disallow: /shop/cart\n\
             Disallow: /shop/checkout\n\
             Disallow: /shop/orders\n\
             Disallow: /drafts\n\
             Disallow: /scraps\n\
             \n\
             Sitemap: https://ex.com/sitemap.xml\n";
        let got = render_robots(&BotPolicy::default(), DEFAULT_DISALLOW, "https://ex.com");
        assert_eq!(got, expected);
    }

    #[test]
    fn blocked_bots_get_explicit_disallow_blocks_in_catalog_order() {
        let policy = BotPolicy::from_names(["CCBot", "GPTBot"]);
        let out = render_robots(&policy, DEFAULT_DISALLOW, "https://ex.com");
        // 카탈로그 순서(GPTBot이 CCBot보다 먼저)를 따른다 — 입력 순서 무관.
        let gpt = out.find("User-agent: GPTBot").unwrap();
        let cc = out.find("User-agent: CCBot").unwrap();
        let star = out.find("User-agent: *").unwrap();
        assert!(gpt < cc && cc < star, "차단 블록이 카탈로그 순서로, 와일드카드보다 앞");
        assert!(out.contains("User-agent: GPTBot\nDisallow: /\n"));
    }

    #[test]
    fn unknown_bot_names_are_ignored() {
        let policy = BotPolicy::from_json(r#"["GPTBot","Evil</script>Bot","",42]"#);
        // 잘못된 JSON 원소 타입이 섞이면 serde가 전체 실패 → 빈 정책. 순수 배열이면 필터.
        let clean = BotPolicy::from_json(r#"["GPTBot","EvilBot"]"#);
        assert!(policy.is_empty(), "타입 오염 배열은 빈 정책");
        assert!(clean.is_blocked("GPTBot"));
        assert!(!clean.is_blocked("EvilBot"), "카탈로그 밖 이름은 무시");
        let out = render_robots(&clean, DEFAULT_DISALLOW, "https://ex.com");
        assert!(!out.contains("EvilBot"), "미지의 이름은 robots.txt에 새지 않음");
    }

    #[test]
    fn policy_json_roundtrips_sorted() {
        let p = BotPolicy::from_names(["PerplexityBot", "GPTBot"]);
        assert_eq!(p.to_json(), r#"["GPTBot","PerplexityBot"]"#, "정렬된 정규형");
        let back = BotPolicy::from_json(&p.to_json());
        assert!(back.is_blocked("GPTBot") && back.is_blocked("PerplexityBot"));
    }

    #[test]
    fn enforced_ua_blocks_skips_robots_only_tokens() {
        // Google-Extended는 ua_match=None → 강제 차단 목록에서 제외, GPTBot은 포함.
        let policy = BotPolicy::from_names(["Google-Extended", "GPTBot"]);
        let ua = enforced_ua_blocks(&policy);
        assert_eq!(ua, vec!["gptbot".to_string()]);
    }

    #[test]
    fn compose_llms_txt_has_single_h1_and_links() {
        let sections = [
            LlmsSection { heading: "게시판", links: vec![("공지".into(), "https://ex.com/board/notice".into())] },
            LlmsSection { heading: "빈섹션", links: vec![] },
        ];
        let out = compose_llms_txt("내 사이트", "설명문", "", &sections, "## 라이선스\nMIT");
        assert_eq!(out.matches("\n# ").count() + out.starts_with("# ") as usize, 1, "H1은 1개");
        assert!(out.starts_with("# 내 사이트\n"));
        assert!(out.contains("> 설명문"), "intro 비면 description 사용");
        assert!(out.contains("- [공지](https://ex.com/board/notice)"));
        assert!(!out.contains("## 빈섹션"), "링크 없는 섹션은 생략");
        assert!(out.contains("## 라이선스"), "추가 마크다운 반영");
    }

    #[test]
    fn compose_llms_txt_prefers_intro_over_description() {
        let out = compose_llms_txt("S", "desc", "직접 쓴 소개", &[], "");
        assert!(out.contains("> 직접 쓴 소개"));
        assert!(!out.contains("desc"));
    }

    #[test]
    fn classify_ai_agent_matches_known_bots_case_insensitive() {
        let bot = classify_ai_agent("Mozilla/5.0 (compatible; GPTBot/1.1; +https://openai.com/gptbot)");
        assert_eq!(bot.map(|b| b.name), Some("GPTBot"));
        let bot = classify_ai_agent("mozilla/5.0 perplexitybot/1.0");
        assert_eq!(bot.map(|b| b.name), Some("PerplexityBot"));
        assert_eq!(bot.map(|b| b.category.as_str()), Some("search"));
    }

    #[test]
    fn classify_ai_agent_ignores_browsers_and_empty() {
        assert!(classify_ai_agent("Mozilla/5.0 (Macintosh) AppleWebKit/537.36 Chrome/126").is_none());
        assert!(classify_ai_agent("").is_none());
        // Googlebot(일반 검색)은 AI 봇 아님 — Google-Extended는 robots 토큰 전용이라 미분류
        assert!(classify_ai_agent("Googlebot/2.1").is_none());
    }

    #[test]
    fn ai_referrer_matches_hosts_with_subdomains_and_ports() {
        assert_eq!(ai_referrer("https://chatgpt.com/c/abc123"), Some("ChatGPT"));
        assert_eq!(ai_referrer("https://www.perplexity.ai/search?q=x"), Some("Perplexity"));
        assert_eq!(ai_referrer("http://gemini.google.com:443/app"), Some("Gemini"));
        assert_eq!(ai_referrer("https://claude.ai/chat/x"), Some("Claude"));
    }

    #[test]
    fn ai_referrer_rejects_lookalikes_and_plain_traffic() {
        assert!(ai_referrer("https://google.com/search?q=chatgpt.com").is_none(), "경로 문자열 오탐 방지");
        assert!(ai_referrer("https://notchatgpt.com/").is_none(), "접미 유사 도메인 거부");
        assert!(ai_referrer("https://example.com/").is_none());
        assert!(ai_referrer("").is_none());
    }

    #[test]
    fn social_referrer_matches_hosts_with_subdomains_and_ports() {
        assert_eq!(social_referrer("https://t.me/ourchannel/123"), Some("Telegram"));
        assert_eq!(social_referrer("https://discord.com/channels/1/2"), Some("Discord"));
        assert_eq!(social_referrer("http://discordapp.com:443/x"), Some("Discord"), "구 도메인도 인식");
    }

    #[test]
    fn social_referrer_matches_the_expanded_channels() {
        assert_eq!(social_referrer("https://hooks.slack.com/x"), Some("Slack"));
        assert_eq!(social_referrer("https://l.instagram.com/?u=https://ex.com"), Some("Instagram"));
        assert_eq!(social_referrer("https://www.threads.net/@x/post/1"), Some("Threads"));
    }

    #[test]
    fn social_referrer_rejects_lookalikes_and_plain_traffic() {
        assert!(social_referrer("https://google.com/search?q=t.me").is_none(), "경로 문자열 오탐 방지");
        assert!(social_referrer("https://nott.me/").is_none(), "접미 유사 도메인 거부");
        assert!(social_referrer("https://example.com/").is_none());
        assert!(social_referrer("").is_none());
    }
}
