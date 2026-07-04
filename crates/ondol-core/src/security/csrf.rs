//! CSRF 방어 미들웨어 (D-016) — 전체 POST의 세션 토큰 검사(urlencoded 본문/멀티파트 쿼리).

use super::*;

/// 세션에 저장하는 CSRF 토큰 키.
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
