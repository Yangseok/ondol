//! CSRF 방어 (D-016): 세션에 저장된 토큰과 폼의 csrf_token 값을 비교하는 미들웨어.
//! - 일반 폼(urlencoded): 본문을 버퍼링해 csrf_token 필드 검사 후 본문 복원
//! - 멀티파트 폼(파일 업로드): 본문이 크므로 쿼리 스트링의 csrf_token 검사
//! 토큰 발급은 handlers::page_context()에서 수행한다.

use axum::body::{to_bytes, Body};
use axum::extract::Request;
use axum::http::{header::CONTENT_TYPE, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tower_sessions::Session;

pub const CSRF_KEY: &str = "csrf_token";

/// urlencoded 본문 버퍼링 상한 (파일 업로드는 multipart라 여기 걸리지 않음)
const FORM_BODY_LIMIT: usize = 1024 * 1024;

fn forbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        "잘못된 요청입니다 (보안 토큰 불일치). 이전 페이지를 새로고침한 뒤 다시 시도해 주세요.",
    )
        .into_response()
}

fn contains_token(encoded: &[u8], expected: &str) -> bool {
    form_urlencoded::parse(encoded).any(|(k, v)| k == CSRF_KEY && v == expected)
}

pub async fn csrf_protect(session: Session, request: Request, next: Next) -> Response {
    // 외부 연동 API는 토큰 인증이라 CSRF 무관 (D-057)
    if request.uri().path().starts_with("/api/") {
        return next.run(request).await;
    }
    if request.method() != Method::POST {
        return next.run(request).await;
    }
    // 토큰이 발급된 적 없는 세션의 POST는 거부 (폼 페이지를 먼저 봐야 함)
    let expected = match session.get::<String>(CSRF_KEY).await {
        Ok(Some(t)) => t,
        _ => return forbidden(),
    };

    let is_multipart = request
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.starts_with("multipart/form-data"))
        .unwrap_or(false);

    if is_multipart {
        let query = request.uri().query().unwrap_or("");
        if contains_token(query.as_bytes(), &expected) {
            next.run(request).await
        } else {
            forbidden()
        }
    } else {
        let (parts, body) = request.into_parts();
        let Ok(bytes) = to_bytes(body, FORM_BODY_LIMIT).await else {
            return forbidden();
        };
        if contains_token(&bytes, &expected) {
            next.run(Request::from_parts(parts, Body::from(bytes))).await
        } else {
            forbidden()
        }
    }
}

// ----- 산술 캡차 (D-021): 회원가입/비회원 글·댓글에 사용 -----
// 단순 봇 차단용. 정교한 봇 대응이 필요하면 이미지 캡차/Turnstile로 교체 (ROADMAP 참고)

pub const CAPTCHA_KEY: &str = "captcha_answer";

fn rand_1to9() -> i64 {
    (uuid::Uuid::new_v4().as_bytes()[0] % 9 + 1) as i64
}

/// 새 캡차 문제를 만들어 세션에 정답을 저장하고 문제 문자열을 돌려준다
pub async fn new_captcha(session: &Session) -> crate::error::Result<String> {
    let a = rand_1to9();
    let b = rand_1to9();
    session.insert(CAPTCHA_KEY, a + b).await?;
    Ok(format!("{} + {}", a, b))
}

/// 1회용 검증: 성공/실패와 무관하게 정답을 세션에서 제거한다
pub async fn verify_captcha(session: &Session, input: &str) -> crate::error::Result<bool> {
    let expected: Option<i64> = session.get(CAPTCHA_KEY).await?;
    let _: Option<i64> = session.remove(CAPTCHA_KEY).await?;
    Ok(expected.is_some() && input.trim().parse::<i64>().ok() == expected)
}

// ----- IP 차단 / 관리자 IP 제한 (D-021) -----

use axum::extract::{ConnectInfo, State};
use std::net::{IpAddr, SocketAddr};

use crate::AppState;

/// 실제 클라이언트 IP 결정 (D-025, CIDR 지원은 D-027).
/// 접속 IP가 TRUSTED_PROXIES(단일 IP/CIDR)에 속할 때만 X-Forwarded-For를 믿는다 —
/// 직접 접속한 클라이언트가 XFF 헤더로 IP를 위조하는 것을 막기 위함.
/// XFF는 "client, proxy1, proxy2" 형태이므로 오른쪽부터 신뢰 프록시를 걷어내고
/// 처음 만나는 비신뢰 IP를 클라이언트로 본다.
pub fn client_ip(config: &crate::config::Config, peer: IpAddr, headers: &axum::http::HeaderMap) -> IpAddr {
    let trusted = |ip: &IpAddr| config.trusted_proxies.iter().any(|net| net.contains(ip));
    if config.trusted_proxies.is_empty() || !trusted(&peer) {
        return peer;
    }
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        for part in xff.split(',').rev() {
            if let Ok(ip) = part.trim().parse::<IpAddr>() {
                if !trusted(&ip) {
                    return ip;
                }
            }
        }
    }
    peer
}

pub async fn ip_guard(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    // LB 헬스체크는 차단 목록과 무관하게 항상 응답해야 한다
    if request.uri().path() == "/health" {
        return next.run(request).await;
    }
    let ip = client_ip(&state.config, addr.ip(), request.headers()).to_string();
    let snap = state.rules_cache.get(&state.pool).await;
    let in_list = |csv: &str| {
        csv.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .any(|entry| entry == ip)
    };

    if in_list(&snap.1.banned_ips) {
        return (StatusCode::FORBIDDEN, "접근이 차단된 IP입니다.").into_response();
    }
    if request.uri().path().starts_with("/admin") {
        let admin_ips = &snap.1.admin_ips;
        if !admin_ips.trim().is_empty() && !in_list(admin_ips) {
            return (StatusCode::FORBIDDEN, "관리자 페이지 접근이 허용되지 않은 IP입니다.").into_response();
        }
    }
    next.run(request).await
}

// ----- 경량 인프로세스 WAF (D-040, 모델 B) -----

use crate::domain::waf;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// IP별 고정 1분 윈도 요청 카운터. 단일 서버 전제(인메모리) — 다중 인스턴스로 가면
/// 공유 저장소로 교체(Phase 6). 차단 판정은 요청마다, 만료 청소는 워커가 주기 호출.
#[derive(Default)]
pub struct RateLimiter {
    inner: Mutex<HashMap<String, (Instant, u32)>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 이번 요청을 포함한 현재 윈도의 카운트를 반환(윈도가 지났으면 리셋).
    pub fn hit(&self, ip: &str) -> u32 {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        let e = map.entry(ip.to_string()).or_insert((now, 0));
        if now.duration_since(e.0) >= Duration::from_secs(60) {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1
    }

    /// 1분 지난 항목 제거(메모리 누수 방지) — 정리 워커가 호출
    pub fn cleanup(&self) {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        map.retain(|_, (start, _)| now.duration_since(*start) < Duration::from_secs(60));
    }
}

/// 로그인 무차별 대입(brute-force) 완화 (보안 D-059). (IP, 아이디) 쌍별로 실패를 세고,
/// 임계치(5회)를 넘기면 잠금 창(15분) 동안 시도를 거부한다. 단일 서버 전제(인메모리).
/// 키를 (IP, username)으로 좁혀 한 계정 전체가 잠기는 DoS를 피한다. 성공 시 즉시 해제.
#[derive(Default)]
pub struct LoginThrottle {
    inner: Mutex<HashMap<String, (Instant, u32)>>,
}

impl LoginThrottle {
    const MAX_FAILS: u32 = 5;
    const WINDOW: Duration = Duration::from_secs(15 * 60);

    pub fn new() -> Self {
        Self::default()
    }

    /// 현재 잠금 상태인가(시도 거부 대상).
    pub fn is_locked(&self, key: &str) -> bool {
        let now = Instant::now();
        let map = self.inner.lock().unwrap();
        matches!(map.get(key), Some((start, count))
            if *count >= Self::MAX_FAILS && now.duration_since(*start) < Self::WINDOW)
    }

    /// 실패 1회 기록. 임계 도달 시 그 시점부터 잠금 창을 시작한다.
    pub fn note_failure(&self, key: &str) {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        let e = map.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(e.0) >= Self::WINDOW {
            *e = (now, 0); // 창 만료 → 리셋
        }
        e.1 += 1;
        if e.1 == Self::MAX_FAILS {
            e.0 = now; // 임계 도달 시점부터 15분 잠금
        }
    }

    /// 로그인 성공 시 해당 키 해제.
    pub fn reset(&self, key: &str) {
        self.inner.lock().unwrap().remove(key);
    }

    /// 잠금 창 지난 항목 제거 — 정리 워커가 호출
    pub fn cleanup(&self) {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        map.retain(|_, (start, _)| now.duration_since(*start) < Self::WINDOW);
    }
}

// ----- 보안 규칙 캐시 (D-085) -----

/// 미들웨어가 요청마다 참조하는 보안 규칙 스냅샷(WAF 3키 + IP 차단/허용 2키).
pub struct SecurityRules {
    pub waf: waf::Rules,
    pub banned_ips: String,
    pub admin_ips: String,
}

/// 보안 규칙 인프로세스 캐시 — waf_guard/ip_guard가 **요청마다 DB를 치지 않게** 한다
/// (D-074 실측 후속: 최외곽 두 미들웨어가 전 요청에서 site_settings를 2회 조회하던 것 제거).
/// 갱신: ①관리자 저장(설정/WAF) 시 `invalidate()` 즉시 반영 ②TTL 60초 — 다중 인스턴스(D-025)나
/// 직접 SQL 변경도 1분 내 수렴. 조회 실패 시 이전 스냅샷 유지(없으면 빈 규칙 fail-open).
pub struct RuleCache {
    slot: arc_swap::ArcSwapOption<(Instant, SecurityRules)>,
}

impl Default for RuleCache {
    fn default() -> Self {
        Self::new()
    }
}

impl RuleCache {
    pub fn new() -> Self {
        Self { slot: arc_swap::ArcSwapOption::const_empty() }
    }

    /// 다음 get()이 DB에서 다시 읽게 한다 — 규칙을 저장하는 관리자 핸들러가 호출.
    pub fn invalidate(&self) {
        self.slot.store(None);
    }

    pub async fn get(&self, pool: &sqlx::PgPool) -> std::sync::Arc<(Instant, SecurityRules)> {
        let stale = self.slot.load_full();
        if let Some(cur) = &stale {
            if cur.0.elapsed() < Duration::from_secs(60) {
                return cur.clone();
            }
        }
        let rows: Result<Vec<(String, String)>, _> = sqlx::query_as(
            "SELECT key, value FROM site_settings
             WHERE key IN ('waf_ua_block','waf_honeypots','waf_rate_limit','banned_ips','admin_ips')",
        )
        .fetch_all(pool)
        .await;
        let rows = match rows {
            Ok(r) => r,
            // 조회 실패: 이전 스냅샷이 있으면 그대로(재시도는 다음 요청), 없으면 빈 규칙(fail-open)
            Err(_) => match stale {
                Some(cur) => return cur,
                None => Vec::new(),
            },
        };
        let get = |k: &str| {
            rows.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("")
        };
        let fresh = std::sync::Arc::new((
            Instant::now(),
            SecurityRules {
                waf: waf::Rules::parse(get("waf_ua_block"), get("waf_honeypots"), get("waf_rate_limit")),
                banned_ips: get("banned_ips").to_string(),
                admin_ips: get("admin_ips").to_string(),
            },
        ));
        self.slot.store(Some(fresh.clone()));
        fresh
    }
}

async fn log_waf_event(state: &AppState, ip: &str, ua: &str, path: &str, block: waf::Block) {
    let ua: String = ua.chars().take(300).collect();
    let _ = sqlx::query(
        "INSERT INTO waf_events (ip, user_agent, path, rule, action) VALUES ($1, $2, $3, $4, 'block')",
    )
    .bind(ip)
    .bind(&ua)
    .bind(path)
    .bind(block.rule())
    .execute(&state.pool)
    .await;
}

/// 최외곽 보안 미들웨어(D-040): nginx 뒤에서 봇/스캐너를 앱 단에서 차단한다.
/// 외부 WAF(모델 A)가 있으면 보통 통과만 시키고, 없으면 이 계층이 기본 방어선이 된다.
pub async fn waf_guard(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_string();
    if waf::is_exempt(&path) {
        return next.run(request).await;
    }
    let snap = state.rules_cache.get(&state.pool).await;
    let rules = &snap.1.waf;
    if rules.is_empty() {
        return next.run(request).await;
    }

    let ua = request
        .headers()
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let ip = client_ip(&state.config, addr.ip(), request.headers()).to_string();

    // 정적 규칙(허니팟/UA) 먼저, 그다음 상태가 필요한 레이트리밋
    let mut block = waf::check(&path, &ua, rules);
    if block.is_none() && rules.rate_limit > 0 {
        let count = state.waf_rate.hit(&ip);
        if waf::rate_exceeded(count, rules.rate_limit) {
            block = Some(waf::Block::RateLimit);
        }
    }

    if let Some(b) = block {
        log_waf_event(&state, &ip, &ua, &path, b).await;
        let status = StatusCode::from_u16(b.status()).unwrap_or(StatusCode::FORBIDDEN);
        let mut resp = (status, "접근이 차단되었습니다.").into_response();
        if b == waf::Block::RateLimit {
            resp.headers_mut()
                .insert("retry-after", axum::http::HeaderValue::from_static("60"));
        }
        return resp;
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::{client_ip, LoginThrottle};
    use crate::config::Config;
    use std::net::IpAddr;

    #[test]
    fn login_throttle_locks_after_threshold_and_resets() {
        let t = LoginThrottle::new();
        let key = "1.2.3.4|alice";
        assert!(!t.is_locked(key));
        for _ in 0..4 {
            t.note_failure(key);
        }
        assert!(!t.is_locked(key), "4회까지는 허용");
        t.note_failure(key); // 5회째 = 임계
        assert!(t.is_locked(key), "5회 도달 시 잠금");
        // 성공 시 해제
        t.reset(key);
        assert!(!t.is_locked(key));
        // 다른 키는 독립적
        for _ in 0..5 {
            t.note_failure("1.2.3.4|bob");
        }
        assert!(t.is_locked("1.2.3.4|bob"));
        assert!(!t.is_locked("9.9.9.9|bob"), "IP가 다르면 별개");
    }

    fn cfg_with_proxies(list: &str) -> Config {
        let trusted_proxies = list
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter_map(|s| {
                s.parse::<ipnet::IpNet>()
                    .ok()
                    .or_else(|| s.parse::<IpAddr>().ok().map(ipnet::IpNet::from))
            })
            .collect();
        Config {
            database_url: String::new(),
            bind_addr: String::new(),
            max_upload_mb: 20,
            upload_dir: String::new(),
            site_url: String::new(),
            trusted_proxies,
            db_max_connections: 10,
            session_secure: false,
            template_dir: String::new(),
            site_template_dir: None,
            static_dir: String::new(),
            themes_dir: String::new(),
            skins_dir: String::new(),
            app_secret: String::new(),
            default_lang: "ko".to_string(),
        }
    }

    fn xff(value: &str) -> axum::http::HeaderMap {
        let mut h = axum::http::HeaderMap::new();
        h.insert("x-forwarded-for", value.parse().unwrap());
        h
    }

    #[test]
    fn no_trusted_proxies_ignores_xff() {
        // 프록시 미설정 시 소켓 IP를 그대로 쓰고 XFF는 완전히 무시한다 (위조 불가)
        let c = cfg_with_proxies("");
        let peer: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(client_ip(&c, peer, &xff("1.2.3.4")), peer);
    }

    #[test]
    fn untrusted_peer_cannot_spoof_via_xff() {
        // 신뢰 목록에 없는 직접 접속 클라이언트가 XFF로 IP를 위조해도 무시된다
        let c = cfg_with_proxies("10.0.0.0/24");
        let peer: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(client_ip(&c, peer, &xff("1.2.3.4")), peer);
    }

    #[test]
    fn trusted_proxy_restores_real_client_from_xff() {
        // 신뢰 프록시를 경유하면 XFF 오른쪽부터 신뢰 IP를 걷어내고 실제 클라이언트를 채택
        let c = cfg_with_proxies("10.0.0.1");
        let peer: IpAddr = "10.0.0.1".parse().unwrap();
        let client: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(client_ip(&c, peer, &xff("203.0.113.9, 10.0.0.1")), client);
    }

    #[test]
    fn rate_limiter_counts_per_ip_within_window() {
        let rl = super::RateLimiter::new();
        assert_eq!(rl.hit("1.1.1.1"), 1);
        assert_eq!(rl.hit("1.1.1.1"), 2);
        assert_eq!(rl.hit("1.1.1.1"), 3);
        // 다른 IP는 독립 카운트
        assert_eq!(rl.hit("2.2.2.2"), 1);
    }
}
