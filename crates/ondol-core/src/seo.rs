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

/// 정화된 게시물 HTML → 평문 (D-110 P2, `/post/{id}.md`용).
/// 블록 태그 경계를 개행으로, 목록 항목을 `- `로 보존한 뒤 태그를 전부 제거하고
/// ammonia가 남긴 HTML 엔티티를 복원한다. 입력은 ammonia로 정화된 HTML만 온다
/// (작성 경로에서 sanitize_html 통과)는 전제라 파서 없이 치환으로 충분하다.
pub fn html_to_plain(html: &str) -> String {
    let mut s = html.to_string();
    for tag in ["</p>", "</div>", "</h1>", "</h2>", "</h3>", "</h4>", "</h5>", "</h6>",
                "</li>", "</blockquote>", "</pre>", "</tr>", "<br>", "<br/>", "<br />"] {
        s = s.replace(tag, &format!("{tag}\n"));
    }
    s = s.replace("<li>", "<li>- ");
    let text = ammonia::Builder::empty().clean(&s).to_string();
    // ammonia 출력의 엔티티 복원 — &amp;는 이중 복원을 피하려 마지막에.
    let text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&");
    // 3연속 이상 개행은 2개로 접기
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        let t = line.trim_end();
        if t.trim().is_empty() {
            blank += 1;
            if blank >= 2 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(t);
        out.push('\n');
    }
    out.trim().to_string()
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

    #[test]
    fn html_to_plain_preserves_blocks_lists_and_entities() {
        let html = "<h2>소제목</h2><p>첫 문단 A&amp;B</p><ul><li>하나</li><li>둘</li></ul><p>둘째 &lt;태그&gt;</p>";
        let out = html_to_plain(html);
        assert_eq!(out, "소제목\n첫 문단 A&B\n- 하나\n- 둘\n둘째 <태그>");
    }

    #[test]
    fn html_to_plain_folds_excess_blank_lines() {
        let out = html_to_plain("<p>a</p><p></p><p></p><p>b</p>");
        assert!(!out.contains("\n\n\n"), "3연속 개행 없음: {out:?}");
        assert!(out.starts_with('a') && out.ends_with('b'));
    }
}
