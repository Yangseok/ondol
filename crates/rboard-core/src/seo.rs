//! SEO 유틸 (D-041) — JSON-LD 구조화 데이터 직렬화 + 절대 URL 보정.
//!
//! 검색 리치결과(Article/Product/BreadcrumbList)와 SNS 공유(OpenGraph/Twitter)에 쓰는
//! 메타는 사용자 입력(제목·요약 등)을 포함하므로, `<script type="application/ld+json">`에
//! 넣을 때 `</script>` 주입을 막아야 한다.

use serde_json::Value;

/// serde_json 값을 `<script type="application/ld+json">` 안에 안전하게 넣을 문자열로 직렬화.
/// JSON은 `<`,`>`,`&`를 이스케이프하지 않으므로 유니코드 이스케이프로 치환해
/// 태그 탈출(XSS)을 방지한다. 템플릿에서는 `{{ jsonld | safe }}`로 출력한다.
pub fn ld_json(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "{}".to_string())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

/// 절대 URL 보정: 빈 값은 그대로, 이미 절대(`scheme://`)면 그대로, 상대경로면 `site_url` 접두.
/// OG/Twitter/JSON-LD 이미지에 절대 URL이 필요한 SNS·검색엔진 대응.
pub fn abs_url(site_url: &str, path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else if path.contains("://") {
        path.to_string()
    } else {
        format!("{site_url}{path}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ld_json_escapes_script_breakout() {
        let v = json!({"name": "</script><script>alert(1)</script>"});
        let out = ld_json(&v);
        assert!(!out.contains("</script>"), "스크립트 태그 탈출 방지");
        assert!(out.contains("\\u003c"), "< 는 유니코드 이스케이프");
    }

    #[test]
    fn abs_url_rules() {
        assert_eq!(abs_url("https://s.com", ""), "");
        assert_eq!(abs_url("https://s.com", "https://cdn/x.png"), "https://cdn/x.png");
        assert_eq!(abs_url("https://s.com", "/uploads/x.png"), "https://s.com/uploads/x.png");
    }
}
