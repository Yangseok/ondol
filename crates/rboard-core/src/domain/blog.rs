//! 블로그 스킨 도메인 (D-037) — 대표 이미지/요약/태그 파생 규칙(순수).
//! 게시판 'blog' 스킨에서 글 본문(HTML)으로부터 발췌·대표이미지를 뽑고 태그를 정규화한다.

/// 본문 HTML에서 태그를 제거하고 공백을 정리한 발췌문(최대 max_chars, 넘으면 … 추가)
pub fn excerpt(html: &str, max_chars: usize) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    let mut last_was_space = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if in_tag => {}
            c if c.is_whitespace() => {
                if !last_was_space && !text.is_empty() {
                    text.push(' ');
                    last_was_space = true;
                }
            }
            c => {
                text.push(c);
                last_was_space = false;
            }
        }
    }
    let trimmed = text.trim_end();
    let count = trimmed.chars().count();
    if count <= max_chars {
        trimmed.to_string()
    } else {
        let cut: String = trimmed.chars().take(max_chars).collect();
        format!("{}…", cut.trim_end())
    }
}

/// 본문 HTML에서 첫 번째 이미지 src를 찾는다 (대표 이미지 후보)
pub fn first_image(html: &str) -> Option<String> {
    let lower = html.to_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("<img") {
        let tag_start = from + rel;
        // 이 <img> 태그의 끝(>)까지 범위
        let tag_end = lower[tag_start..].find('>').map(|e| tag_start + e).unwrap_or(html.len());
        let tag = &lower[tag_start..tag_end];
        if let Some(src_rel) = tag.find("src=") {
            let after = &tag[src_rel + 4..];
            let quote = after.chars().next();
            if let Some(q) = quote {
                if q == '"' || q == '\'' {
                    if let Some(end) = after[1..].find(q) {
                        // 원본(대소문자 보존) HTML에서 같은 구간을 잘라낸다
                        let abs_start = tag_start + src_rel + 4 + 1;
                        let abs_end = abs_start + end;
                        return Some(html[abs_start..abs_end].to_string());
                    }
                }
            }
        }
        from = tag_end.max(tag_start + 4);
    }
    None
}

/// 쉼표로 구분된 태그 문자열을 정규화: 트림·빈값 제거·중복 제거(순서 유지)·개수/길이 제한
pub fn parse_tags(raw: &str) -> Vec<String> {
    const MAX_TAGS: usize = 10;
    const MAX_LEN: usize = 30;
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(',') {
        let tag: String = part.trim().chars().take(MAX_LEN).collect();
        let tag = tag.trim().to_string();
        if tag.is_empty() {
            continue;
        }
        if !out.iter().any(|t| t == &tag) {
            out.push(tag);
        }
        if out.len() >= MAX_TAGS {
            break;
        }
    }
    out
}

/// 파생된 블로그 필드 (저장용)
pub struct BlogFields {
    pub summary: String,
    pub cover_image: String,
    pub tags: Vec<String>,
}

/// 입력값이 비어있으면 본문에서 자동 파생한다 (요약=발췌, 대표이미지=첫 이미지).
pub fn derive_fields(
    summary_raw: &str,
    cover_raw: &str,
    tags_raw: &str,
    content_html: &str,
) -> BlogFields {
    let summary = if summary_raw.trim().is_empty() {
        excerpt(content_html, 200)
    } else {
        summary_raw.trim().to_string()
    };
    let cover_image = if cover_raw.trim().is_empty() {
        first_image(content_html).unwrap_or_default()
    } else {
        cover_raw.trim().to_string()
    };
    BlogFields { summary, cover_image, tags: parse_tags(tags_raw) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_strips_tags_and_collapses_whitespace() {
        let html = "<p>안녕하세요.</p>\n<p>  반갑습니다  </p>";
        assert_eq!(excerpt(html, 100), "안녕하세요. 반갑습니다");
    }

    #[test]
    fn excerpt_truncates_with_ellipsis() {
        let html = "<p>abcdefghij</p>";
        assert_eq!(excerpt(html, 5), "abcde…");
    }

    #[test]
    fn first_image_finds_src() {
        let html = r#"<p>텍스트</p><img src="/uploads/editor/a.png" alt="x"><img src="/b.jpg">"#;
        assert_eq!(first_image(html), Some("/uploads/editor/a.png".to_string()));
    }

    #[test]
    fn first_image_none_when_absent() {
        assert_eq!(first_image("<p>no image here</p>"), None);
    }

    #[test]
    fn parse_tags_trims_dedupes_and_limits() {
        assert_eq!(parse_tags("rust, 웹, rust ,, 백엔드"), vec!["rust", "웹", "백엔드"]);
        assert_eq!(parse_tags("   "), Vec::<String>::new());
        // 11개 → 10개로 제한
        let many = (0..11).map(|i| format!("t{i}")).collect::<Vec<_>>().join(",");
        assert_eq!(parse_tags(&many).len(), 10);
    }

    #[test]
    fn derive_uses_explicit_then_falls_back_to_body() {
        let body = r#"<p>본문 요약용 텍스트</p><img src="/uploads/c.png">"#;
        let d = derive_fields("", "", "태그1,태그2", body);
        assert_eq!(d.summary, "본문 요약용 텍스트");
        assert_eq!(d.cover_image, "/uploads/c.png");
        assert_eq!(d.tags, vec!["태그1", "태그2"]);

        let d2 = derive_fields("직접 요약", "/custom.png", "", body);
        assert_eq!(d2.summary, "직접 요약");
        assert_eq!(d2.cover_image, "/custom.png");
        assert!(d2.tags.is_empty());
    }
}
