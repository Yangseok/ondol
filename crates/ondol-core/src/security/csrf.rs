//! CSRF 방어 미들웨어 (D-016) — 전체 POST의 세션 토큰 검사(urlencoded 본문/멀티파트 쿼리).

use super::*;

/// 세션에 저장하는 CSRF 토큰 키.
pub const CSRF_KEY: &str = "csrf_token";

/// urlencoded 본문 버퍼링 상한 (파일 업로드는 multipart라 여기 걸리지 않음)
const FORM_BODY_LIMIT: usize = 1024 * 1024;

/// CSRF 실패 응답 (D-138) — 표시 언어를 적용한다.
/// 예전에는 한국어 문장이 박혀 있어 en/ja 사용자도 항상 한국어를 봤다.
/// 세션에 `lang_detect`가 넣어둔 언어가 있으면 그것을, 없으면 요청 헤더를 본다.
fn forbidden(lang: &str) -> Response {
    (StatusCode::FORBIDDEN, crate::i18n::translate(lang, "err.csrf")).into_response()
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
    // 응답 언어 (D-138) — 세션(lang_detect가 설정) 우선, 없으면 Accept-Language.
    let lang = match session.get::<String>(crate::handlers::UI_LANG_KEY).await {
        Ok(Some(l)) => l,
        _ => crate::i18n::lang_from_headers(request.headers(), crate::i18n::DEFAULT_LANG),
    };
    // 토큰이 발급된 적 없는 세션의 POST는 거부 (폼 페이지를 먼저 봐야 함)
    let expected = match session.get::<String>(CSRF_KEY).await {
        Ok(Some(t)) => t,
        _ => return forbidden(&lang),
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
            forbidden(&lang)
        }
    } else {
        let (parts, body) = request.into_parts();
        // 상한을 넘으면 **413 + 크기 안내**로 답한다 (D-156). 예전에는 여기서도 CSRF 실패로
        // 처리해 "보안 토큰 불일치, 새로고침하세요"가 나갔다 — 새로고침해도 같은 크기면
        // 같은 오류라 사용자가 원인을 영영 못 찾는다(한글은 URL 인코딩에서 3배가 되어
        // 체감보다 훨씬 빨리 걸린다: 1MB ≈ 한글 11만 자).
        //
        // 읽기는 **상한의 2배까지** 시도한다(업로드 가드 D-098과 같은 삼키기 창):
        // 넘친 즉시 응답하고 끊으면 클라이언트가 응답 대신 연결 리셋을 본다 — 안내가 전달되지 않는다.
        // 그 창마저 넘는 요청은 리셋을 감수한다(악용 방어).
        let bytes = match to_bytes(body, FORM_BODY_LIMIT.saturating_mul(2)).await {
            Ok(b) if b.len() <= FORM_BODY_LIMIT => b,
            _ => {
                return (
                    axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                    crate::i18n::translate(&lang, "common.err.form_too_large")
                        .replace("{mb}", &(FORM_BODY_LIMIT / (1024 * 1024)).to_string()),
                )
                    .into_response();
            }
        };
        if contains_token(&bytes, &expected) {
            next.run(Request::from_parts(parts, Body::from(bytes))).await
        } else {
            forbidden(&lang)
        }
    }
}

// ----- 산술 캡차 (D-021): 회원가입/비회원 글·댓글에 사용 -----
// 단순 봇 차단용. 정교한 봇 대응이 필요하면 이미지 캡차/Turnstile로 교체 (ROADMAP 참고)

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_token_among_urlencoded_fields() {
        assert!(contains_token(b"title=hi&csrf_token=abc123&body=x", "abc123"));
        // 멀티파트 경로가 검사하는 쿼리 스트링 형태도 동일 파서
        assert!(contains_token(b"csrf_token=abc123", "abc123"));
    }

    #[test]
    fn rejects_missing_or_mismatched_token() {
        assert!(!contains_token(b"title=hi", "abc123"));
        assert!(!contains_token(b"csrf_token=wrong", "abc123"));
        assert!(!contains_token(b"", "abc123"));
    }

    #[test]
    fn decodes_percent_encoding_and_requires_exact_key() {
        // 값은 퍼센트 인코딩을 해제해 비교한다 (%2B → '+')
        assert!(contains_token(b"csrf_token=a%2Bb", "a+b"));
        // 키 이름이 다르면(부분 포함이어도) 인정하지 않는다
        assert!(!contains_token(b"x_csrf_token=abc", "abc"));
    }
}
