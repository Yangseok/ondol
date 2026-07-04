//! 클라이언트 IP 복원(D-025, TRUSTED_PROXIES 기반 XFF)과 IP 차단/관리자 IP 제한(D-021).

use super::*;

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
