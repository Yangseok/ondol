//! 위키 도메인 (D-038) — 제목 정규화·검증과 `[[위키링크]]` 파싱/렌더(순수).
//! 본문은 HTML(에디터 출력, ammonia 정화됨). 링크 렌더 결과는 안전하도록 직접 이스케이프한다.

use std::collections::HashSet;

use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WikiError {
    EmptyTitle,
    EmptyContent,
}

/// 문서 제목 정규화 — 앞뒤 공백 제거 + 내부 연속 공백을 하나로 (제목이 곧 식별자)
pub fn normalize_title(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn validate(title: &str, content: &str) -> Result<(), WikiError> {
    if normalize_title(title).is_empty() {
        return Err(WikiError::EmptyTitle);
    }
    if content.trim().is_empty() {
        return Err(WikiError::EmptyContent);
    }
    Ok(())
}

/// 본문에서 참조하는 `[[제목]]` / `[[제목|표시]]`의 대상 제목들(정규화, 중복 제거).
pub fn extract_links(content: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else { break };
        let inner = &after[..end];
        let target_raw = inner.split('|').next().unwrap_or("");
        let target = normalize_title(target_raw);
        if !target.is_empty() && !out.contains(&target) {
            out.push(target);
        }
        rest = &after[end + 2..];
    }
    out
}

/// `[[..]]`를 앵커로 치환한다. 존재하지 않는 문서는 `class="wiki-link new"`(빨간 링크).
/// href는 퍼센트 인코딩, 표시 텍스트는 HTML 이스케이프해 XSS를 막는다.
pub fn render_links(content: &str, existing: &HashSet<String>) -> String {
    let mut out = String::with_capacity(content.len() + 32);
    let mut rest = content;
    loop {
        let Some(start) = rest.find("[[") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else {
            // 닫는 괄호가 없으면 나머지를 그대로 둔다
            out.push_str("[[");
            out.push_str(after);
            break;
        };
        let inner = &after[..end];
        let (target_raw, label_raw) = match inner.split_once('|') {
            Some((t, l)) => (t, l),
            None => (inner, inner),
        };
        let target = normalize_title(target_raw);
        if target.is_empty() {
            // 빈 링크는 원문 그대로
            out.push_str("[[");
            out.push_str(inner);
            out.push_str("]]");
        } else {
            let href: String = utf8_percent_encode(&target, NON_ALPHANUMERIC).to_string();
            let label = html_escape(label_raw.trim());
            let class = if existing.contains(&target) {
                "wiki-link"
            } else {
                "wiki-link new"
            };
            out.push_str(&format!(r#"<a href="/wiki/{href}" class="{class}">{label}</a>"#));
        }
        rest = &after[end + 2..];
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn normalize_collapses_whitespace() {
        assert_eq!(normalize_title("  Rust   언어 "), "Rust 언어");
        assert_eq!(normalize_title("   "), "");
    }

    #[test]
    fn validate_requires_title_and_content() {
        assert_eq!(validate("  ", "x").unwrap_err(), WikiError::EmptyTitle);
        assert_eq!(validate("제목", "  ").unwrap_err(), WikiError::EmptyContent);
        assert!(validate("제목", "내용").is_ok());
    }

    #[test]
    fn extract_collects_unique_targets() {
        let c = "<p>[[Rust]] 와 [[Rust|러스트]] 그리고 [[Axum]]</p>";
        assert_eq!(extract_links(c), vec!["Rust", "Axum"]);
    }

    #[test]
    fn render_marks_missing_pages_red() {
        let existing = set(&["Rust"]);
        let html = render_links("[[Rust]] [[Axum]]", &existing);
        assert!(html.contains(r#"<a href="/wiki/Rust" class="wiki-link">Rust</a>"#));
        assert!(html.contains(r#"class="wiki-link new">Axum</a>"#), "없는 문서는 new 클래스");
    }

    #[test]
    fn render_supports_custom_label_and_escapes() {
        let html = render_links("[[Rust|러스트 언어]]", &set(&["Rust"]));
        assert!(html.contains(">러스트 언어</a>"));
        // 라벨의 위험 문자는 이스케이프
        let evil = render_links("[[Rust|<script>]]", &set(&["Rust"]));
        assert!(evil.contains("&lt;script&gt;"));
        assert!(!evil.contains("<script>"));
    }

    #[test]
    fn render_encodes_href() {
        let html = render_links("[[제목 둘]]", &HashSet::new());
        // 공백/한글은 퍼센트 인코딩
        assert!(html.contains("/wiki/%"));
        assert!(html.contains("class=\"wiki-link new\""));
    }

    #[test]
    fn render_leaves_unclosed_and_empty_links_literal() {
        assert_eq!(render_links("열린 [[링크", &HashSet::new()), "열린 [[링크");
        assert_eq!(render_links("[[]] 빈", &HashSet::new()), "[[]] 빈");
    }
}
