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
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT key, value FROM site_settings WHERE key IN ('banned_ips', 'admin_ips')",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let get = |k: &str| {
        rows.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let in_list = |csv: &str| {
        csv.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .any(|entry| entry == ip)
    };

    if in_list(&get("banned_ips")) {
        return (StatusCode::FORBIDDEN, "접근이 차단된 IP입니다.").into_response();
    }
    if request.uri().path().starts_with("/admin") {
        let admin_ips = get("admin_ips");
        if !admin_ips.trim().is_empty() && !in_list(&admin_ips) {
            return (StatusCode::FORBIDDEN, "관리자 페이지 접근이 허용되지 않은 IP입니다.").into_response();
        }
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::client_ip;
    use crate::config::Config;
    use std::net::IpAddr;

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
}
