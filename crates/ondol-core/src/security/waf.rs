//! 경량 인프로세스 WAF (D-040, 모델 B) — 허니팟·UA·레이트리밋으로 봇/스캐너 차단.

use super::*;
use crate::domain::waf;



async fn log_waf_event(state: &AppState, ip: &str, ua: &str, path: &str, block: waf::Block) {
    let ua: String = ua.chars().take(300).collect();
    // 기록 실패해도 차단은 이미 동작 — best-effort. 단 통계 유실을 침묵하지 않는다 (D-101 원칙)
    if let Err(e) = sqlx::query(
        "INSERT INTO waf_events (ip, user_agent, path, rule, action) VALUES ($1, $2, $3, $4, 'block')",
    )
    .bind(ip)
    .bind(&ua)
    .bind(path)
    .bind(block.rule())
    .execute(&state.pool)
    .await
    {
        tracing::error!("[waf] 이벤트 기록 실패: {e}");
    }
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
        // 차단 안내도 표시 언어로 (D-138) — 미들웨어라 세션 대신 요청 헤더를 본다
        let lang = crate::i18n::lang_from_headers(request.headers(), &state.config.default_lang);
        let mut resp = (status, crate::i18n::translate(&lang, "err.waf_blocked")).into_response();
        if b == waf::Block::RateLimit {
            resp.headers_mut()
                .insert("retry-after", axum::http::HeaderValue::from_static("60"));
        }
        return resp;
    }
    next.run(request).await
}
