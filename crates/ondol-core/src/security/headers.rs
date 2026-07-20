//! 보안 응답 헤더 미들웨어 (프로덕션 하드닝).
//!
//! 모든 응답에 안전 헤더를 부착한다(최외곽 레이어 → WAF 차단·정적·에러 응답 포함).
//! - `X-Content-Type-Options: nosniff` — MIME 스니핑 방지
//! - `X-Frame-Options: SAMEORIGIN` — 외부 프레이밍(클릭재킹) 차단
//! - `Referrer-Policy: strict-origin-when-cross-origin` — 리퍼러 유출 축소
//! - `Strict-Transport-Security` — **HTTPS(`SESSION_SECURE=1`)일 때만** (HTTP에선 무의미·역효과)
//! - `Content-Security-Policy` — **`SECURITY_CSP` 설정 시에만 그 값 그대로**.
//!   기본 미설정: 결제 페이지가 외부 PG SDK(토스/포트원, D-117)를 로드하는 등 사이트마다
//!   허용 출처가 달라 강제하면 깨지기 때문. 운영자가 자기 임베드에 맞춰 지정한다(DEPLOY.md 참고).

use crate::AppState;
use axum::extract::{Request, State};
use axum::http::header::{
    HeaderValue, CONTENT_SECURITY_POLICY, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::middleware::Next;
use axum::response::Response;

pub async fn security_headers(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    h.insert(
        REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    if state.config.session_secure {
        h.insert(
            STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    if let Some(csp) = state.config.security_csp.as_deref() {
        if let Ok(v) = HeaderValue::from_str(csp) {
            h.insert(CONTENT_SECURITY_POLICY, v);
        }
    }
    resp
}
