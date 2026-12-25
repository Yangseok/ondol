//! 발행용 컴파일 (D-070 §8) — 완성 원고를 마크다운·게시판 요약 HTML·장별 HTML로 변환.
//!
//! DB 조회(async)와 순수 렌더(render_*)를 분리 — 렌더 규칙은 DB 없이 단위 테스트한다 (D-103).

use crate::domain::text::normalize_newlines;

/// DB에서 읽은 노드 한 행: (kind, title, content|summary).
type Node = (String, String, String);

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 본문 → 안전한 문단 HTML(escape + 빈 줄=문단, 줄바꿈=<br>). 장 렌더·리더(D-108) 공용.
pub fn content_html(content: &str) -> String {
    let mut html = String::new();
    // 저장할 때 LF 로 맞추기 전의 본문에는 CRLF 가 남아 있다.
    for para in normalize_newlines(content).split("\n\n") {
        let p = para.trim();
        if !p.is_empty() {
            html.push_str(&format!("<p>{}</p>\n", esc(p).replace('\n', "<br>")));
        }
    }
    html
}

/// 책 전문을 마크다운으로 컴파일 → (제목, 마크다운). 발행/다운로드용.
pub async fn compile_markdown(
    pool: &sqlx::PgPool,
    project_id: i64,
) -> Result<(String, String), sqlx::Error> {
    let (title, logline): (String, String) =
        sqlx::query_as("SELECT title, logline FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_one(pool)
            .await?;
    let nodes: Vec<Node> = sqlx::query_as(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let md = render_markdown(&title, &logline, &nodes);
    Ok((title, md))
}

/// 장 하나만 마크다운으로 → (장 제목, md). 장이 아니거나 없으면 None.
/// 챗봇 검토·백업 등 외부 활용을 위한 장 단위 내보내기(D-107).
pub async fn compile_chapter_markdown(
    pool: &sqlx::PgPool,
    project_id: i64,
    chapter_id: i64,
) -> Result<Option<(String, String)>, sqlx::Error> {
    let chapter: Option<(String,)> = sqlx::query_as(
        "SELECT title FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='chapter'",
    )
    .bind(chapter_id)
    .bind(project_id)
    .fetch_optional(pool)
    .await?;
    let Some((ctitle,)) = chapter else { return Ok(None) };
    let sections: Vec<(String, String)> = sqlx::query_as(
        "SELECT title, content FROM book_nodes WHERE parent_id=$1 ORDER BY order_index",
    )
    .bind(chapter_id)
    .fetch_all(pool)
    .await?;
    let mut md = format!("# {}\n\n", ctitle.trim());
    for (t, content) in &sections {
        md.push_str(&format!("## {}\n\n{}\n\n", t.trim(), content.trim()));
    }
    Ok(Some((ctitle, md)))
}

/// 순수 렌더: 제목·로그라인·노드 목록 → 마크다운 전문.
fn render_markdown(title: &str, logline: &str, nodes: &[Node]) -> String {
    let mut md = format!("# {}\n\n", title.trim());
    if !logline.trim().is_empty() {
        md.push_str(&format!("> {}\n\n", logline.trim()));
    }
    for (kind, t, content) in nodes {
        if kind == "part" {
            // 권 구분자(D-108) — 본문 없음, 헤딩만.
            md.push_str(&format!("\n# {}\n\n", t.trim()));
        } else if kind == "chapter" {
            md.push_str(&format!("\n## {}\n\n", t.trim()));
        } else {
            md.push_str(&format!("### {}\n\n{}\n\n", t.trim(), content.trim()));
        }
    }
    md
}

/// 게시판 발행용 **요약본 HTML** → (제목, HTML). 본문 전체 대신 표지·목차·장별 요약(가벼움).
/// 전문은 첨부로 올린다(게시글에 10만 자를 직접 넣으면 렌더가 무거워 UX 불리, D-070 §8).
pub async fn compile_board_html(
    pool: &sqlx::PgPool,
    project_id: i64,
) -> Result<(String, String), sqlx::Error> {
    let (title, logline, synopsis): (String, String, String) =
        sqlx::query_as("SELECT title, logline, synopsis FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_one(pool)
            .await?;
    // 요약이 빈 절(사람이 고친 절)은 집필 문맥과 같은 발췌로 대신한다 (D-310).
    let nodes: Vec<Node> = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT kind, title, summary, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(kind, title, summary, content)| (kind, title, super::summary_or_excerpt(&summary, &content)))
    .collect();
    let h = render_board_html(&logline, &synopsis, &nodes);
    Ok((title, h))
}

/// 순수 렌더: 로그라인·시놉시스·노드(요약) 목록 → 게시판 요약본 HTML. 사용자 입력은 전부 esc.
fn render_board_html(logline: &str, synopsis: &str, nodes: &[Node]) -> String {
    let mut h = String::new();
    if !logline.trim().is_empty() {
        h.push_str(&format!("<p><em>{}</em></p>\n", esc(logline.trim())));
    }
    if !synopsis.trim().is_empty() {
        h.push_str(&format!("<h2>시놉시스</h2>\n<p>{}</p>\n", esc(synopsis.trim()).replace('\n', "<br>")));
    }
    h.push_str("<h2>목차</h2>\n<ul>\n");
    for (kind, t, _) in nodes {
        if kind == "part" {
            h.push_str(&format!("<li><strong>\u{1f4da} {}</strong></li>\n", esc(t.trim())));
        } else if kind == "chapter" {
            h.push_str(&format!("<li><strong>{}</strong></li>\n", esc(t.trim())));
        } else {
            h.push_str(&format!("<li style=\"margin-left:1em\">{}</li>\n", esc(t.trim())));
        }
    }
    h.push_str("</ul>\n<h2>줄거리 요약</h2>\n");
    for (kind, t, summary) in nodes {
        if kind == "part" {
            h.push_str(&format!("<h3>\u{1f4da} {}</h3>\n", esc(t.trim())));
        } else if kind == "chapter" {
            h.push_str(&format!("<h3>{}</h3>\n", esc(t.trim())));
        } else if !summary.trim().is_empty() {
            h.push_str(&format!("<p><strong>{}</strong> — {}</p>\n", esc(t.trim()), esc(summary.trim())));
        }
    }
    h.push_str("<p><em>※ 전문은 첨부 파일을 내려받으세요.</em></p>\n");
    h
}

/// 책을 (책제목, [(장 제목, 장 본문 HTML)]) 로 컴파일 — 장별 연재 발행·위키 발행 공용.
pub async fn compile_chapters(
    pool: &sqlx::PgPool,
    project_id: i64,
) -> Result<(String, Vec<(String, String)>), sqlx::Error> {
    let (title,): (String,) = sqlx::query_as("SELECT title FROM book_projects WHERE id=$1")
        .bind(project_id)
        .fetch_one(pool)
        .await?;
    let nodes: Vec<Node> = sqlx::query_as(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok((title, render_chapters(&nodes)))
}

/// 순수 렌더: 노드 목록을 장(chapter) 단위로 묶는다. 첫 장 이전의 씬은 소속이 없어 버려진다.
fn render_chapters(nodes: &[Node]) -> Vec<(String, String)> {
    let mut chapters: Vec<(String, String)> = Vec::new();
    let mut cur: Option<(String, String)> = None;
    for (kind, t, content) in nodes {
        if kind == "part" {
            // 권 구분자(D-108)는 장 묶음에 영향 없음 — 위키/연재 발행은 장 단위 유지.
            continue;
        }
        if kind == "chapter" {
            if let Some(c) = cur.take() {
                chapters.push(c);
            }
            cur = Some((t.trim().to_string(), String::new()));
        } else if let Some((_, html)) = cur.as_mut() {
            html.push_str(&format!("<h3>{}</h3>\n", esc(t.trim())));
            html.push_str(&content_html(content));
        }
    }
    if let Some(c) = cur.take() {
        chapters.push(c);
    }
    chapters
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind: &str, title: &str, content: &str) -> Node {
        (kind.to_string(), title.to_string(), content.to_string())
    }

    #[test]
    fn markdown_has_title_logline_and_chapter_hierarchy() {
        let nodes = vec![
            node("chapter", "1장", ""),
            node("scene", "씬1", "본문입니다."),
        ];
        let md = render_markdown(" 책제목 ", "한 줄 소개", &nodes);
        assert!(md.starts_with("# 책제목\n\n> 한 줄 소개\n\n"));
        assert!(md.contains("\n## 1장\n"));
        assert!(md.contains("### 씬1\n\n본문입니다.\n"));
        // 로그라인이 비면 인용 블록 자체가 없다
        assert!(!render_markdown("t", "  ", &[]).contains('>'));
    }

    #[test]
    fn content_html_splits_paragraphs_whatever_the_newline_style() {
        let lf = content_html("가\n나\n\n다");
        assert_eq!(lf, "<p>가<br>나</p>\n<p>다</p>\n");
        assert_eq!(content_html("가\r\n나\r\n\r\n다"), lf);
        assert_eq!(content_html("가\r나\r\r다"), lf);
    }

    #[test]
    fn board_html_escapes_user_input() {
        let nodes = vec![node("scene", "<script>", "x")];
        let h = render_board_html("a<b", "s&t", &nodes);
        assert!(h.contains("a&lt;b"));
        assert!(h.contains("s&amp;t"));
        assert!(h.contains("&lt;script&gt;"));
        assert!(!h.contains("<script>"), "이스케이프 없이 노출되면 XSS");
    }

    #[test]
    fn board_html_summary_section_skips_empty_summaries() {
        let nodes = vec![
            node("chapter", "1장", ""),
            node("scene", "씬1", "요약 있음"),
            node("scene", "씬2", "  "),
        ];
        let h = render_board_html("", "", &nodes);
        assert!(h.contains("<strong>씬1</strong> — 요약 있음"));
        assert!(!h.contains("씬2</strong> —"), "빈 요약 씬은 요약 섹션에서 제외");
    }

    #[test]
    fn chapters_group_scenes_and_split_paragraphs() {
        let nodes = vec![
            node("scene", "떠돌이 씬", "장 없는 씬은 버려진다"),
            node("chapter", "1장", ""),
            node("scene", "씬1", "첫 문단\n둘째 줄\n\n둘째 문단"),
            node("chapter", "2장", ""),
        ];
        let ch = render_chapters(&nodes);
        assert_eq!(ch.len(), 2);
        assert_eq!(ch[0].0, "1장");
        assert!(ch[0].1.contains("<h3>씬1</h3>"));
        assert!(ch[0].1.contains("<p>첫 문단<br>둘째 줄</p>"));
        assert!(ch[0].1.contains("<p>둘째 문단</p>"));
        assert_eq!(ch[1].1, "", "빈 장은 빈 본문");
        assert!(!ch.iter().any(|(_, html)| html.contains("떠돌이")), "첫 장 이전 씬은 미포함");
    }
}
