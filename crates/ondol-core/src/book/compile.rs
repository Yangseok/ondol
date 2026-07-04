//! 발행용 컴파일 (D-070 §8) — 완성 원고를 마크다운·게시판 요약 HTML·장별 HTML로 변환.

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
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
    let nodes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let mut md = format!("# {}\n\n", title.trim());
    if !logline.trim().is_empty() {
        md.push_str(&format!("> {}\n\n", logline.trim()));
    }
    for (kind, t, content) in &nodes {
        if kind == "chapter" {
            md.push_str(&format!("\n## {}\n\n", t.trim()));
        } else {
            md.push_str(&format!("### {}\n\n{}\n\n", t.trim(), content.trim()));
        }
    }
    Ok((title, md))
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
    let nodes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT kind, title, summary FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let mut h = String::new();
    if !logline.trim().is_empty() {
        h.push_str(&format!("<p><em>{}</em></p>\n", esc(logline.trim())));
    }
    if !synopsis.trim().is_empty() {
        h.push_str(&format!("<h2>시놉시스</h2>\n<p>{}</p>\n", esc(synopsis.trim()).replace('\n', "<br>")));
    }
    h.push_str("<h2>목차</h2>\n<ul>\n");
    for (kind, t, _) in &nodes {
        if kind == "chapter" {
            h.push_str(&format!("<li><strong>{}</strong></li>\n", esc(t.trim())));
        } else {
            h.push_str(&format!("<li style=\"margin-left:1em\">{}</li>\n", esc(t.trim())));
        }
    }
    h.push_str("</ul>\n<h2>줄거리 요약</h2>\n");
    for (kind, t, summary) in &nodes {
        if kind == "chapter" {
            h.push_str(&format!("<h3>{}</h3>\n", esc(t.trim())));
        } else if !summary.trim().is_empty() {
            h.push_str(&format!("<p><strong>{}</strong> — {}</p>\n", esc(t.trim()), esc(summary.trim())));
        }
    }
    h.push_str("<p><em>※ 전문은 첨부 파일을 내려받으세요.</em></p>\n");
    Ok((title, h))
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
    let nodes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let mut chapters: Vec<(String, String)> = Vec::new();
    let mut cur: Option<(String, String)> = None;
    for (kind, t, content) in &nodes {
        if kind == "chapter" {
            if let Some(c) = cur.take() {
                chapters.push(c);
            }
            cur = Some((t.trim().to_string(), String::new()));
        } else if let Some((_, html)) = cur.as_mut() {
            html.push_str(&format!("<h3>{}</h3>\n", esc(t.trim())));
            for para in content.split("\n\n") {
                let p = para.trim();
                if !p.is_empty() {
                    html.push_str(&format!("<p>{}</p>\n", esc(p).replace('\n', "<br>")));
                }
            }
        }
    }
    if let Some(c) = cur.take() {
        chapters.push(c);
    }
    Ok((title, chapters))
}

