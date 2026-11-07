//! AI 묶음 작성기 (D-064 Step 1) — /admin/compose: 소스 검색·수집 → 초안 생성 → 게시.

use super::*;

#[derive(Serialize, sqlx::FromRow)]
struct BoardOpt {
    slug: String,
    name: String,
}

/// GET /admin/compose — 작성기 화면. 쓰기 가능한 게시판 목록 + AI 활성 여부.
pub async fn compose_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::SuperAdmin>,
) -> Result<Response> {
    let boards: Vec<BoardOpt> = sqlx::query_as(
        "SELECT slug, name FROM boards WHERE write_level <= $1 AND audience = 'site' ORDER BY id",
    )
    .bind(user.level)
    .fetch_all(&state.pool)
    .await?;
    // D-149: 사용량은 DB 카운터가 정본(워커·다중 인스턴스가 함께 세므로 인메모리로는 안 맞는다).
    let used = crate::ai::today_usage(&state.pool, user.id).await.unwrap_or(0);
    let limit = state.config.ai_daily_limit;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    // ai_enabled는 page_context에서 공통 주입됨 (D-064)
    ctx.insert("boards", &boards);
    ctx.insert("ai_used", &used);
    ctx.insert("ai_limit", &limit);
    Ok(render(&state, "compose.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ComposeDraftForm {
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub board: String,
    /// 대상: "board"(기본) | "wiki"
    #[serde(default)]
    pub dest: String,
    /// 사내 소스 출처(JS가 채움) — 한 줄에 "제목\tURL"
    #[serde(default)]
    pub sources: String,
    /// 출처 각주 포함 여부
    #[serde(default)]
    pub cite: Option<String>,
}

/// 출처 목록 파싱: "제목\tURL" 줄들 → (제목, URL)
fn parse_sources(raw: &str) -> Vec<(String, String)> {
    raw.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(t, u)| (t.trim().to_string(), u.trim().to_string()))
        .filter(|(_, u)| u.starts_with('/'))
        .collect()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 쿼리스트링 퍼센트 인코딩 (위키 프리필 URL용).
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 평문(빈 줄=문단, 줄바꿈=<br>)을 안전한 문단 HTML로.
fn to_paragraphs(text: &str) -> String {
    text.trim()
        .split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|p| format!("<p>{}</p>", esc(p.trim()).replace('\n', "<br>")))
        .collect()
}

/// POST /admin/compose/draft — 합성 결과를 임시저장 초안으로 만들고 편집 페이지로.
pub async fn compose_draft(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::SuperAdmin>,
    Form(form): Form<ComposeDraftForm>,
) -> Result<Redirect> {
    let title = form.title.trim();
    if title.is_empty() || form.content.trim().is_empty() {
        return Ok(Redirect::to("/admin/compose"));
    }
    // 생성 콘텐츠의 "출처" 헤딩도 현재 UI 언어로 (D-093 후속).
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let sources_heading = crate::i18n::translate(&ui, "cp.sources");
    let cite = form.cite.is_some();
    let sources = if cite { parse_sources(&form.sources) } else { Vec::new() };

    // 위키 대상: 검토 후 저장하도록 새 문서 에디터로 프리필 이동(자동 생성 X)
    if form.dest.trim() == "wiki" {
        let mut text = form.content.trim().to_string();
        if !sources.is_empty() {
            text.push_str(&format!("\n\n== {sources_heading} ==\n"));
            for (t, u) in &sources {
                text.push_str(&format!("* {t} ({}{u})\n", state.config.site_url));
            }
        }
        let url = format!(
            "/wiki/new?title={}&content={}",
            urlencode(title),
            urlencode(&text)
        );
        return Ok(Redirect::to(&url));
    }

    // 게시판 대상: 임시저장 초안 생성
    let board = form.board.trim();
    if board.is_empty() {
        return Ok(Redirect::to("/admin/compose"));
    }
    let Some((board_id, write_level)): Option<(i64, i64)> =
        sqlx::query_as("SELECT id, write_level FROM boards WHERE slug = $1 AND audience = 'site'")
            .bind(board)
            .fetch_optional(&state.pool)
            .await?
    else {
        return Ok(Redirect::to("/admin/compose"));
    };
    if user.level < write_level && !user.is_admin {
        return Ok(Redirect::to("/admin/compose"));
    }
    let mut body_html = to_paragraphs(&form.content);
    if !sources.is_empty() {
        body_html.push_str(&format!("<p><strong>{sources_heading}</strong></p><ul>"));
        for (t, u) in &sources {
            body_html.push_str(&format!("<li><a href=\"{}\">{}</a></li>", esc(u), esc(t)));
        }
        body_html.push_str("</ul>");
    }
    let body_html = crate::handlers::post::sanitize_html(&body_html);
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO posts (board_id, user_id, title, content, is_draft) VALUES ($1, $2, $3, $4, true) RETURNING id",
    )
    .bind(board_id)
    .bind(user.id)
    .bind(title)
    .bind(&body_html)
    .fetch_one(&state.pool)
    .await?;
    // 임시저장 초안 → 편집 페이지에서 검토·발행 (is_draft, D-023)
    Ok(Redirect::to(&format!("/post/{id}/edit")))
}

// ── 사내 글(공개) 소스 검색·로드 (D-064 Step 2) ──────────────
// "공개 글"만: 게시글은 read_level<=1(비로그인 읽기 가능)·비밀/임시저장 제외, 위키는 전체.

/// HTML 본문을 거친 평문으로(태그 제거 + 기본 엔티티 디코드). AI 소스용 — 정밀 파싱 불필요.
fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Deserialize)]
pub struct ComposeSearchQuery {
    #[serde(default)]
    pub q: String,
}

/// GET /admin/compose/search?q= — 공개 게시글 + 위키 문서 검색(소스 후보, JSON).
pub async fn compose_search(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(q): axum::extract::Query<ComposeSearchQuery>,
) -> Result<Response> {
    let ui = crate::handlers::ui_lang(&state, &session).await;
    match current_user(&state.db, &session).await? {
        None => return Ok(err(StatusCode::UNAUTHORIZED, &crate::i18n::translate(&ui, "common.login_required"))),
        // 리다이렉트가 아니라 조각 응답을 돌려줘야 해서 추출기를 쓰지 않는다(D-231 동형).
        // 판정 기준만은 네비·화면 핸들러와 같은 것을 쓴다 — `is_admin` 직접 비교는 세 곳이
        // 제각각 갈라지는 원인이었다 (D-048).
        Some(u) if !u.has(Capability::SuperAdmin) => {
            return Ok(err(StatusCode::FORBIDDEN, &crate::i18n::translate(&ui, "cp.err.admin_only")))
        }
        _ => {}
    }
    let kw = q.q.trim();
    if kw.len() < 2 {
        return Ok(Json(json!({ "results": [] })).into_response());
    }
    let like = format!("%{kw}%");
    #[derive(sqlx::FromRow)]
    struct PostRow {
        id: i64,
        title: String,
    }
    let posts: Vec<PostRow> = sqlx::query_as(
        "SELECT p.id, p.title FROM posts p JOIN boards b ON b.id = p.board_id
         WHERE NOT p.is_secret AND NOT p.is_draft AND b.read_level <= 1 AND b.audience = 'site'
           AND (p.title ILIKE $1 OR p.content ILIKE $1)
         ORDER BY p.id DESC LIMIT 8",
    )
    .bind(&like)
    .fetch_all(&state.pool)
    .await?;
    let wikis: Vec<(String,)> = sqlx::query_as(
        "SELECT title FROM wiki_pages WHERE title ILIKE $1 OR content ILIKE $1 ORDER BY title LIMIT 8",
    )
    .bind(&like)
    .fetch_all(&state.pool)
    .await?;
    let mut results = Vec::new();
    for p in posts {
        results.push(json!({ "type": "post", "id": p.id.to_string(), "title": p.title }));
    }
    for (t,) in wikis {
        results.push(json!({ "type": "wiki", "id": t.clone(), "title": t }));
    }
    Ok(Json(json!({ "results": results })).into_response())
}

#[derive(Deserialize)]
pub struct ComposeSourceQuery {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
}

/// GET /admin/compose/source?type=post|wiki&id= — 소스 본문(평문) + 출처 URL.
pub async fn compose_source(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(s): axum::extract::Query<ComposeSourceQuery>,
) -> Result<Response> {
    let ui = crate::handlers::ui_lang(&state, &session).await;
    match current_user(&state.db, &session).await? {
        None => return Ok(err(StatusCode::UNAUTHORIZED, &crate::i18n::translate(&ui, "common.login_required"))),
        // 리다이렉트가 아니라 조각 응답을 돌려줘야 해서 추출기를 쓰지 않는다(D-231 동형).
        // 판정 기준만은 네비·화면 핸들러와 같은 것을 쓴다 — `is_admin` 직접 비교는 세 곳이
        // 제각각 갈라지는 원인이었다 (D-048).
        Some(u) if !u.has(Capability::SuperAdmin) => {
            return Ok(err(StatusCode::FORBIDDEN, &crate::i18n::translate(&ui, "cp.err.admin_only")))
        }
        _ => {}
    }
    match s.kind.as_str() {
        "post" => {
            let Some(id) = s.id.parse::<i64>().ok() else {
                return Ok(err(StatusCode::BAD_REQUEST, &crate::i18n::translate(&ui, "cp.err.bad_request")));
            };
            let row: Option<(String, String)> = sqlx::query_as(
                "SELECT p.title, p.content FROM posts p JOIN boards b ON b.id = p.board_id
                 WHERE p.id = $1 AND NOT p.is_secret AND NOT p.is_draft AND b.read_level <= 1 AND b.audience = 'site'",
            )
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
            match row {
                Some((title, content)) => Ok(Json(json!({
                    "title": title, "text": strip_html(&content), "url": format!("/post/{id}")
                }))
                .into_response()),
                None => Ok(err(StatusCode::NOT_FOUND, &crate::i18n::translate(&ui, "cp.err.not_public"))),
            }
        }
        "wiki" => {
            let row: Option<(String, String)> =
                sqlx::query_as("SELECT title, content FROM wiki_pages WHERE title = $1")
                    .bind(&s.id)
                    .fetch_optional(&state.pool)
                    .await?;
            match row {
                Some((title, content)) => Ok(Json(json!({
                    "title": title.clone(), "text": strip_html(&content),
                    "url": format!("/wiki/{title}")
                }))
                .into_response()),
                None => Ok(err(StatusCode::NOT_FOUND, &crate::i18n::translate(&ui, "cp.err.no_doc"))),
            }
        }
        _ => Ok(err(StatusCode::BAD_REQUEST, &crate::i18n::translate(&ui, "cp.err.unknown_source"))),
    }
}

// ── 관리자 ▸ AI 모델 관리 (D-071) — 프리셋 CRUD + 용도 배정 ──────────────
