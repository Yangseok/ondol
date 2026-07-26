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

/// CSV 차단/허용 목록(콤마 구분, 공백 허용)에 IP가 **정확히 일치**하는 항목이 있는가.
/// 부분 일치를 허용하면 "1.2.3.4"가 "1.2.3.45"까지 잡으므로 완전 일치만 인정한다.
fn ip_in_csv(csv: &str, ip: &str) -> bool {
    csv.split(',').map(str::trim).filter(|s| !s.is_empty()).any(|entry| entry == ip)
}

pub async fn ip_guard(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    // LB 헬스체크·모니터링 스크레이프는 차단 목록과 무관하게 항상 응답해야 한다
    let p = request.uri().path();
    if p == "/health" || p == "/metrics" {
        return next.run(request).await;
    }
    let ip = client_ip(&state.config, addr.ip(), request.headers()).to_string();
    let snap = state.rules_cache.get(&state.pool).await;
    let in_list = |csv: &str| ip_in_csv(csv, &ip);

    // 차단 안내도 표시 언어로 (D-138) — 미들웨어라 세션 대신 요청 헤더를 본다
    let lang = crate::i18n::lang_from_headers(request.headers(), &state.config.default_lang);
    if in_list(&snap.1.banned_ips) {
        return (StatusCode::FORBIDDEN, crate::i18n::translate(&lang, "err.ip_blocked")).into_response();
    }
    if request.uri().path().starts_with("/admin") {
        let admin_ips = &snap.1.admin_ips;
        if !admin_ips.trim().is_empty() && !in_list(admin_ips) {
            return (StatusCode::FORBIDDEN, crate::i18n::translate(&lang, "err.ip_admin_denied")).into_response();
        }
    }
    next.run(request).await
}

// ----- 경량 인프로세스 WAF (D-040, 모델 B) -----

#[cfg(test)]
mod tests {
    use super::ip_in_csv;

    #[test]
    fn matches_exact_entry_with_whitespace_tolerance() {
        assert!(ip_in_csv("1.2.3.4", "1.2.3.4"));
        assert!(ip_in_csv(" 5.6.7.8 , 1.2.3.4 ", "1.2.3.4"));
    }

    #[test]
    fn rejects_partial_match_and_empty_list() {
        assert!(!ip_in_csv("1.2.3.45", "1.2.3.4"), "부분 일치 금지");
        assert!(!ip_in_csv("1.2.3.4", "1.2.3.45"));
        assert!(!ip_in_csv("", "1.2.3.4"));
        assert!(!ip_in_csv(" , ,", "1.2.3.4"), "빈 항목만 있는 목록은 아무도 차단하지 않는다");
    }
}
