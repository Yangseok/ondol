//! AI 글쓰기 보조 엔드포인트 (D-064 Step 0).
//!
//! `POST /ai/assist` — 로그인 회원이 task/context/instruction을 보내면 주입된
//! [`crate::ai::AiWriter`]로 텍스트를 생성해 JSON으로 돌려준다. compose 화면(Step 1)이
//! 이 엔드포인트를 호출한다. 키 미설정이면 503, 비로그인 401, 일일 한도 초과 429.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Json};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower_sessions::Session;

use super::{page_context, render};
use crate::auth::current_user;
use crate::error::Result;
use crate::AppState;

#[derive(Deserialize)]
pub struct AssistForm {
    /// prompt | summarize | synthesize | draft | expand | proofread | title
    pub task: String,
    /// 대상 텍스트(원문/요약 묶음 등)
    #[serde(default)]
    pub context: String,
    /// 추가 지시(제목/관점/말투 등)
    #[serde(default)]
    pub instruction: String,
    /// 말투 프리셋: ""(기본) | formal | friendly | concise | blog
    #[serde(default)]
    pub tone: String,
    /// 길이 프리셋: ""(기본) | short | medium | long
    #[serde(default)]
    pub length: String,
    /// 커스텀 생성 토큰 상한. 있으면 길이 프리셋보다 우선(안전 범위로 clamp).
    /// compose 작성기의 "커스텀" 길이에서 지정한다.
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

/// 말투/길이 프리셋 → 한국어 스타일 지시 문구.
fn style_hint(tone: &str, length: &str) -> String {
    let mut parts = Vec::new();
    match tone {
        "formal" => parts.push("격식 있는 공지/안내 말투로"),
        "friendly" => parts.push("친근하고 대화하듯"),
        "concise" => parts.push("군더더기 없이 간결하게"),
        "blog" => parts.push("읽기 쉬운 블로그체로"),
        _ => {}
    }
    match length {
        "short" => parts.push("짧게(2~3문장)"),
        "medium" => parts.push("적당한 분량으로"),
        "long" => parts.push("충분히 자세하게"),
        _ => {}
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" {} 작성해줘.", parts.join(", "))
    }
}

/// 길이 프리셋 → 생성 토큰 상한. 기본도 넉넉히 줘 긴 글이 중간에 잘리는 것을 막는다.
/// (이전엔 호출부에 1200으로 하드코딩돼 "길게"를 골라도 잘렸다.)
fn max_tokens_for(length: &str) -> u32 {
    match length {
        "short" => 800,
        "long" => 4096,
        _ => 2000, // ""(기본) · medium
    }
}

/// 토큰 상한 안전 범위 — 모델/비용 폭주 방지(커스텀 입력도 이 안으로 clamp).
const MIN_MAX_TOKENS: u32 = 200;
const MAX_MAX_TOKENS: u32 = 8192;

/// 이 요청의 실효 생성 토큰 상한. 커스텀 값이 있으면 안전 범위로 clamp, 없으면 길이 프리셋.
fn effective_max_tokens(form: &AssistForm) -> u32 {
    match form.max_tokens {
        Some(n) => n.clamp(MIN_MAX_TOKENS, MAX_MAX_TOKENS),
        None => max_tokens_for(&form.length),
    }
}

/// 사용자별 일일 호출 카운터 (인메모리, 단일 서버 전제 — RateLimiter/LoginThrottle와 동류).
fn quota_store() -> &'static Mutex<(String, HashMap<i64, u32>)> {
    static Q: OnceLock<Mutex<(String, HashMap<i64, u32>)>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new((String::new(), HashMap::new())))
}

fn daily_limit() -> u32 {
    std::env::var("AI_DAILY_LIMIT").ok().and_then(|s| s.parse().ok()).unwrap_or(50)
}

/// 한도 초과면 false. 통과 시 1 증가. `AI_DAILY_LIMIT`(기본 50). 날짜 변경 시 리셋.
fn quota_ok(user_id: i64) -> bool {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let mut g = quota_store().lock().unwrap();
    if g.0 != today {
        g.0 = today.clone();
        g.1.clear();
    }
    let c = g.1.entry(user_id).or_insert(0);
    if *c >= daily_limit() {
        return false;
    }
    *c += 1;
    true
}

/// 증가 없이 (오늘 사용량, 한도) 조회 — 사용량 표시용.
pub fn quota_peek(user_id: i64) -> (u32, u32) {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let g = quota_store().lock().unwrap();
    let used = if g.0 == today { *g.1.get(&user_id).unwrap_or(&0) } else { 0 };
    (used, daily_limit())
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// 작업 유형 → (시스템 지시, 사용자 프롬프트). 한국어 글쓰기 보조.
fn build_prompt(f: &AssistForm) -> (String, String) {
    let ctx = f.context.trim();
    let ins = f.instruction.trim();
    let style = style_hint(&f.tone, &f.length);
    let extra = format!(
        "{}{}",
        if ins.is_empty() { String::new() } else { format!(" 추가 지시: {ins}.") },
        style
    );
    let sys = "당신은 한국어 글쓰기를 돕는 보조자입니다. 사실에 근거해 자연스럽고 간결하게 쓰고, \
               결과 텍스트만 출력하세요(머리말/사족 금지)."
        .to_string();
    let user = match f.task.as_str() {
        // 자유 프롬프트(레이어 팝업): instruction이 사용자의 요청. context는 선택적 참고 본문.
        "prompt" => {
            if ctx.is_empty() {
                format!("{ins}{style}")
            } else {
                format!("{ins}{style}\n\n[참고할 현재 본문]\n---\n{ctx}")
            }
        }
        "summarize" => format!("다음 글을 핵심만 간결히 요약해줘.{extra}\n\n---\n{ctx}"),
        "synthesize" => format!(
            "다음은 여러 글(원문 또는 요약)이야. 핵심 내용을 빠짐없이 살려 하나의 일관된 글로 작성해줘.{extra}\n\n---\n{ctx}"
        ),
        "expand" => format!("다음 내용을 더 풍부하고 자세하게 확장해줘.{extra}\n\n---\n{ctx}"),
        "proofread" => format!("다음 글의 맞춤법과 문장을 다듬어줘(내용·의미는 보존).\n\n---\n{ctx}"),
        "title" => format!("다음 글에 어울리는 제목 후보 5개를 한 줄에 하나씩 제안해줘.\n\n---\n{ctx}"),
        // draft(기본): 주제/지시로 초안 작성
        _ => {
            let topic = if ctx.is_empty() { ins } else { ctx };
            format!("다음 주제로 글 초안을 작성해줘.{extra}\n\n주제: {topic}")
        }
    };
    (sys, user)
}

/// POST /ai/assist
pub async fn assist(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<AssistForm>,
) -> Result<Response> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(err(StatusCode::UNAUTHORIZED, "로그인이 필요합니다."));
    };
    if !user.is_admin {
        return Ok(err(StatusCode::FORBIDDEN, "AI 보조는 관리자만 사용할 수 있습니다."));
    }
    // D-071: 관리자 보조는 'admin_assist' 배정 프리셋 사용(없으면 .env 폴백 → 그래도 없으면 비활성).
    let writer = crate::ai::resolve_writer(&state.pool, &state.config.app_secret, "admin_assist")
        .await
        .ok()
        .flatten();
    let Some(writer) = writer.filter(|w| w.is_enabled()) else {
        return Ok(err(
            StatusCode::SERVICE_UNAVAILABLE,
            "AI 보조가 설정되지 않았습니다. 관리자 ▸ AI 모델 관리에서 배정하세요.",
        ));
    };
    if form.context.trim().is_empty() && form.instruction.trim().is_empty() {
        return Ok(err(StatusCode::BAD_REQUEST, "내용 또는 지시를 입력하세요."));
    }
    if !quota_ok(user.id) {
        return Ok(err(StatusCode::TOO_MANY_REQUESTS, "오늘 AI 사용 한도를 초과했습니다."));
    }
    // 묶기 입력이 한 번에 넣기엔 크면 2단계 reduce(그룹 중간합성 → 최종합성)로 토큰 한도 흡수.
    let result = if form.task == "synthesize" && form.context.chars().count() > 6000 {
        synthesize_long(&writer, &form).await
    } else {
        let (system, prompt) = build_prompt(&form);
        writer.generate(&system, &prompt, effective_max_tokens(&form)).await
    };
    match result {
        Ok(text) => Ok(Json(json!({ "text": text })).into_response()),
        Err(e) => {
            tracing::warn!("[ai] 생성 실패(user {}): {e}", user.id);
            Ok(err(StatusCode::BAD_GATEWAY, "AI 생성에 실패했습니다. 잠시 후 다시 시도하세요."))
        }
    }
}

/// 2단계 reduce: 요약 블록([1]...[2]...)을 글자수 예산으로 그룹핑 → 그룹별 중간 합성 →
/// 그 결과들을 최종 합성. 입력이 토큰 한도를 넘어도 안정적으로 묶는다(요청 1회로 과금).
async fn synthesize_long(
    writer: &std::sync::Arc<dyn crate::ai::AiWriter>,
    form: &AssistForm,
) -> anyhow::Result<String> {
    const BUDGET: usize = 5000;
    let blocks: Vec<&str> = form
        .context
        .split("\n\n")
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .collect();
    // 예산 단위로 그룹 묶기
    let mut groups: Vec<String> = Vec::new();
    let mut cur = String::new();
    for b in blocks {
        if !cur.is_empty() && cur.chars().count() + b.chars().count() > BUDGET {
            groups.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
        }
        cur.push_str(b);
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    let (system, _) = build_prompt(form);
    // 그룹별 중간 합성 — 원문이 들어올 수 있어 핵심 보존을 명시하고 토큰도 넉넉히.
    let mut partials = Vec::new();
    for g in &groups {
        let p = format!("다음 내용들을 핵심을 빠짐없이 살려 하나의 단락으로 묶어줘.\n\n---\n{g}");
        partials.push(writer.generate(&system, &p, 1500).await?);
    }
    // 최종 합성(프리셋/지시 반영) — 길이 프리셋으로 토큰 상한을 결정해 긴 글 잘림 방지.
    let joined = partials.join("\n\n");
    let final_form = AssistForm {
        task: "synthesize".into(),
        context: joined,
        instruction: form.instruction.clone(),
        tone: form.tone.clone(),
        length: form.length.clone(),
        max_tokens: form.max_tokens,
    };
    let (sys2, prompt2) = build_prompt(&final_form);
    writer.generate(&sys2, &prompt2, effective_max_tokens(form)).await
}

// ── 묶음 작성기 /admin/compose (D-064 Step 1) ──────────────────────
// 여러 소스의 원문을 그대로 묶어 합성(reduce, JS가 /ai/assist synthesize 호출, 휘발성) →
// 결과를 임시저장 초안으로 만들어 편집 페이지로 보낸다(검토 후 발행).
// 원문이 길면 소스별 요약(map)은 선택 — 요약칸을 채운 소스만 요약이 쓰인다.
// 입력이 토큰 한도를 넘으면 synthesize_long이 2단계 reduce로 흡수한다.

#[derive(Serialize, sqlx::FromRow)]
struct BoardOpt {
    slug: String,
    name: String,
}

/// GET /admin/compose — 작성기 화면. 쓰기 가능한 게시판 목록 + AI 활성 여부.
pub async fn compose_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
    if !user.is_admin {
        return Ok(Redirect::to("/").into_response());
    }
    let boards: Vec<BoardOpt> = sqlx::query_as(
        "SELECT slug, name FROM boards WHERE write_level <= $1 ORDER BY id",
    )
    .bind(user.level)
    .fetch_all(&state.pool)
    .await?;
    let (used, limit) = quota_peek(user.id);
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
    Form(form): Form<ComposeDraftForm>,
) -> Result<Redirect> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    if !user.is_admin {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    if title.is_empty() || form.content.trim().is_empty() {
        return Ok(Redirect::to("/admin/compose"));
    }
    let cite = form.cite.is_some();
    let sources = if cite { parse_sources(&form.sources) } else { Vec::new() };

    // 위키 대상: 검토 후 저장하도록 새 문서 에디터로 프리필 이동(자동 생성 X)
    if form.dest.trim() == "wiki" {
        let mut text = form.content.trim().to_string();
        if !sources.is_empty() {
            text.push_str("\n\n== 출처 ==\n");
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
        sqlx::query_as("SELECT id, write_level FROM boards WHERE slug = $1")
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
        body_html.push_str("<p><strong>출처</strong></p><ul>");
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
    match current_user(&state.db, &session).await? {
        None => return Ok(err(StatusCode::UNAUTHORIZED, "로그인이 필요합니다.")),
        Some(u) if !u.is_admin => return Ok(err(StatusCode::FORBIDDEN, "관리자만 사용할 수 있습니다.")),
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
         WHERE NOT p.is_secret AND NOT p.is_draft AND b.read_level <= 1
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
    match current_user(&state.db, &session).await? {
        None => return Ok(err(StatusCode::UNAUTHORIZED, "로그인이 필요합니다.")),
        Some(u) if !u.is_admin => return Ok(err(StatusCode::FORBIDDEN, "관리자만 사용할 수 있습니다.")),
        _ => {}
    }
    match s.kind.as_str() {
        "post" => {
            let Some(id) = s.id.parse::<i64>().ok() else {
                return Ok(err(StatusCode::BAD_REQUEST, "잘못된 요청"));
            };
            let row: Option<(String, String)> = sqlx::query_as(
                "SELECT p.title, p.content FROM posts p JOIN boards b ON b.id = p.board_id
                 WHERE p.id = $1 AND NOT p.is_secret AND NOT p.is_draft AND b.read_level <= 1",
            )
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
            match row {
                Some((title, content)) => Ok(Json(json!({
                    "title": title, "text": strip_html(&content), "url": format!("/post/{id}")
                }))
                .into_response()),
                None => Ok(err(StatusCode::NOT_FOUND, "공개 글이 아니거나 없습니다.")),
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
                None => Ok(err(StatusCode::NOT_FOUND, "문서가 없습니다.")),
            }
        }
        _ => Ok(err(StatusCode::BAD_REQUEST, "알 수 없는 소스 유형")),
    }
}

// ── 관리자 ▸ AI 모델 관리 (D-071) — 프리셋 CRUD + 용도 배정 ──────────────
use crate::handlers::guard::{caps, RequireCap};

/// 목록/폼 표시용 프리셋(키 자체는 노출하지 않고 설정 여부만).
#[derive(Serialize, sqlx::FromRow)]
struct AiPresetRow {
    id: i64,
    name: String,
    provider: String,
    model: String,
    base_url: String,
    context_window: i64,
    limit_output: bool,
    output_tokens: i64,
    #[sqlx(rename = "has_key")]
    has_key: bool,
}

/// 용도별 현재 배정(purpose → preset_id). 템플릿에서 셀렉트 선택 표시용.
#[derive(Serialize, sqlx::FromRow)]
struct AiAssignRow {
    purpose: String,
    preset_id: Option<i64>,
}

/// GET /admin/ai — AI 모델 관리(프리셋 + 용도 배정).
pub async fn ai_models_page(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Settings>) -> Result<Response> {
    let presets = sqlx::query_as::<_, AiPresetRow>(
        "SELECT id, name, provider, model, base_url, context_window, limit_output, output_tokens,
                (api_key_enc <> '') AS has_key
         FROM ai_presets ORDER BY name",
    )
    .fetch_all(&state.pool)
    .await?;
    let assigns = sqlx::query_as::<_, AiAssignRow>("SELECT purpose, preset_id FROM ai_assignments")
        .fetch_all(&state.pool)
        .await?;
    // purpose별 배정 preset_id를 꺼내기 쉽게 정리.
    let pick = |p: &str| assigns.iter().find(|a| a.purpose == p).and_then(|a| a.preset_id);
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("presets", &presets);
    ctx.insert("assign_studio", &pick("studio"));
    ctx.insert("assign_studio_planner", &pick("studio_planner"));
    ctx.insert("assign_studio_writer", &pick("studio_writer"));
    ctx.insert("assign_studio_summarizer", &pick("studio_summarizer"));
    ctx.insert("assign_admin_assist", &pick("admin_assist"));
    ctx.insert("assign_embedder", &pick("embedder"));
    ctx.insert("has_app_secret", &!state.config.app_secret.trim().is_empty());
    if let Some(m) = session.remove::<String>("ai_msg").await? {
        ctx.insert("message", &m);
    }
    Ok(render(&state, "admin/ai_models.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct AiPresetForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    base_url: String,
    /// 새 키(비우면: 생성 시 키 없음 / 수정 시 기존 키 유지).
    #[serde(default)]
    key: String,
    #[serde(default)]
    context_window: Option<i64>,
    /// 체크박스 — 체크 시에만 폼에 담겨 옴("on").
    #[serde(default)]
    limit_output: Option<String>,
    #[serde(default)]
    output_tokens: Option<i64>,
}

fn norm_provider(p: &str) -> &'static str {
    if p.trim() == "anthropic" { "anthropic" } else { "openai_compat" }
}

/// POST /admin/ai/preset — 새 프리셋 생성.
pub async fn ai_preset_create(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<AiPresetForm>,
) -> Result<Redirect> {
    let name = form.name.trim();
    if name.is_empty() {
        session.insert("ai_msg", "프리셋 이름을 입력하세요.").await?;
        return Ok(Redirect::to("/admin/ai"));
    }
    let key_enc = match crate::crypto::encrypt(&state.config.app_secret, form.key.trim()) {
        Ok(v) => v,
        Err(_) => {
            session.insert("ai_msg", "API 키 암호화 실패 — .env에 APP_SECRET을 설정하세요.").await?;
            return Ok(Redirect::to("/admin/ai"));
        }
    };
    let cw = form.context_window.unwrap_or(32000).clamp(1, 1_000_000);
    let ot = form.output_tokens.unwrap_or(4000).clamp(1, 1_000_000);
    let limit = form.limit_output.is_some();
    let res = sqlx::query(
        "INSERT INTO ai_presets (name, provider, model, base_url, api_key_enc, context_window, limit_output, output_tokens)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(name)
    .bind(norm_provider(&form.provider))
    .bind(form.model.trim())
    .bind(form.base_url.trim())
    .bind(&key_enc)
    .bind(cw)
    .bind(limit)
    .bind(ot)
    .execute(&state.pool)
    .await;
    match res {
        Ok(_) => session.insert("ai_msg", "프리셋을 추가했습니다.").await?,
        Err(_) => session.insert("ai_msg", "같은 이름의 프리셋이 이미 있습니다.").await?,
    }
    Ok(Redirect::to("/admin/ai"))
}

/// POST /admin/ai/preset/{id} — 프리셋 수정(키는 비우면 기존 유지).
pub async fn ai_preset_update(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
    Form(form): Form<AiPresetForm>,
) -> Result<Redirect> {
    let name = form.name.trim();
    if name.is_empty() {
        session.insert("ai_msg", "프리셋 이름을 입력하세요.").await?;
        return Ok(Redirect::to("/admin/ai"));
    }
    let cw = form.context_window.unwrap_or(32000).clamp(1, 1_000_000);
    let ot = form.output_tokens.unwrap_or(4000).clamp(1, 1_000_000);
    let limit = form.limit_output.is_some();
    // 공통 필드 업데이트.
    if let Err(_) = sqlx::query(
        "UPDATE ai_presets SET name=$2, provider=$3, model=$4, base_url=$5,
           context_window=$6, limit_output=$7, output_tokens=$8 WHERE id=$1",
    )
    .bind(id)
    .bind(name)
    .bind(norm_provider(&form.provider))
    .bind(form.model.trim())
    .bind(form.base_url.trim())
    .bind(cw)
    .bind(limit)
    .bind(ot)
    .execute(&state.pool)
    .await
    {
        session.insert("ai_msg", "이름 충돌 등으로 저장하지 못했습니다.").await?;
        return Ok(Redirect::to("/admin/ai"));
    }
    // 키는 새로 입력했을 때만 갱신(비우면 기존 유지).
    if !form.key.trim().is_empty() {
        match crate::crypto::encrypt(&state.config.app_secret, form.key.trim()) {
            Ok(enc) => {
                sqlx::query("UPDATE ai_presets SET api_key_enc=$2 WHERE id=$1")
                    .bind(id)
                    .bind(enc)
                    .execute(&state.pool)
                    .await?;
            }
            Err(_) => {
                session.insert("ai_msg", "키 암호화 실패 — .env APP_SECRET 확인. 다른 항목은 저장됨.").await?;
                return Ok(Redirect::to("/admin/ai"));
            }
        }
    }
    session.insert("ai_msg", "프리셋을 저장했습니다.").await?;
    Ok(Redirect::to("/admin/ai"))
}

/// POST /admin/ai/preset/{id}/delete — 프리셋 삭제(배정은 ON DELETE SET NULL로 해제).
pub async fn ai_preset_delete(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM ai_presets WHERE id=$1").bind(id).execute(&state.pool).await?;
    session.insert("ai_msg", "프리셋을 삭제했습니다.").await?;
    Ok(Redirect::to("/admin/ai"))
}

#[derive(Deserialize)]
pub struct AiAssignForm {
    purpose: String,
    /// 0/빈값이면 배정 해제(NULL).
    #[serde(default)]
    preset_id: Option<i64>,
}

/// POST /admin/ai/assign — 용도(studio|admin_assist|embedder)에 프리셋 배정.
pub async fn ai_assign(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<AiAssignForm>,
) -> Result<Redirect> {
    let purpose = form.purpose.trim();
    if !matches!(
        purpose,
        "studio" | "studio_planner" | "studio_writer" | "studio_summarizer" | "admin_assist" | "embedder"
    ) {
        return Ok(Redirect::to("/admin/ai"));
    }
    let pid = form.preset_id.filter(|n| *n > 0);
    sqlx::query(
        "INSERT INTO ai_assignments (purpose, preset_id) VALUES ($1,$2)
         ON CONFLICT (purpose) DO UPDATE SET preset_id = EXCLUDED.preset_id",
    )
    .bind(purpose)
    .bind(pid)
    .execute(&state.pool)
    .await?;
    session.insert("ai_msg", "배정을 저장했습니다.").await?;
    Ok(Redirect::to("/admin/ai"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(task: &str, context: &str, instruction: &str) -> AssistForm {
        AssistForm {
            task: task.into(),
            context: context.into(),
            instruction: instruction.into(),
            tone: String::new(),
            length: String::new(),
            max_tokens: None,
        }
    }

    #[test]
    fn prompt_without_context_uses_instruction_only() {
        let (sys, user) = build_prompt(&form("prompt", "", "니콘 ZR 카메라 설명 150자"));
        assert!(sys.contains("한국어 글쓰기"), "시스템 지시 유지");
        assert_eq!(user, "니콘 ZR 카메라 설명 150자", "참고 본문 없으면 지시 그대로");
        assert!(!user.contains("참고할 현재 본문"), "참고 블록 미포함");
    }

    #[test]
    fn prompt_with_context_appends_reference_block() {
        let (_, user) = build_prompt(&form("prompt", "기존 본문입니다.", "더 친근하게 고쳐줘"));
        assert!(user.starts_with("더 친근하게 고쳐줘"), "지시가 앞에");
        assert!(user.contains("[참고할 현재 본문]"), "참고 블록 헤더 포함");
        assert!(user.contains("기존 본문입니다."), "참고 본문 포함");
    }

    #[test]
    fn prompt_applies_style_hint() {
        let mut f = form("prompt", "", "공지 작성");
        f.length = "short".into();
        let (_, user) = build_prompt(&f);
        assert!(user.contains("짧게"), "길이 프리셋이 프롬프트에 반영");
    }

    #[test]
    fn max_tokens_scales_with_length() {
        // 길게 > 기본 > 짧게. 기본도 넉넉(중간 잘림 방지)해야 한다.
        assert!(max_tokens_for("long") > max_tokens_for(""));
        assert!(max_tokens_for("") > max_tokens_for("short"));
        assert!(max_tokens_for("") >= 1500, "기본 토큰 상한이 충분히 커야 함");
        assert_eq!(max_tokens_for("medium"), max_tokens_for(""), "medium은 기본과 동일");
    }

    #[test]
    fn custom_max_tokens_overrides_preset_and_clamps() {
        let mut f = form("synthesize", "x", "");
        f.length = "short".into(); // 프리셋은 800이지만
        f.max_tokens = Some(6000); // 커스텀이 우선
        assert_eq!(effective_max_tokens(&f), 6000);
        f.max_tokens = Some(999_999); // 상한 clamp
        assert_eq!(effective_max_tokens(&f), MAX_MAX_TOKENS);
        f.max_tokens = Some(1); // 하한 clamp
        assert_eq!(effective_max_tokens(&f), MIN_MAX_TOKENS);
        f.max_tokens = None; // 없으면 프리셋
        assert_eq!(effective_max_tokens(&f), max_tokens_for("short"));
    }

    #[test]
    fn synthesize_prompt_mentions_original_text() {
        // 묶기는 요약 전용이 아니라 원문도 묶을 수 있어야 한다.
        let (_, user) = build_prompt(&form("synthesize", "[1] 원문A\n\n[2] 원문B", ""));
        assert!(user.contains("원문 또는 요약"), "원문 묶기를 허용하는 문구");
        assert!(!user.contains("요약 모음"), "요약 전용 문구 제거됨");
    }
}

/// AI 글쓰기 보조(D-064) + AI 모델 관리(D-071) 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        // AI 글쓰기 보조 — 로그인 회원, CSRF·세션 계층 안
        .route("/ai/assist", post(assist))
        .route("/admin/compose", get(compose_page))
        .route("/admin/compose/draft", post(compose_draft))
        .route("/admin/compose/search", get(compose_search))
        .route("/admin/compose/source", get(compose_source))
        // AI 모델 관리 — 프리셋 CRUD + 용도 배정
        .route("/admin/ai", get(ai_models_page))
        .route("/admin/ai/preset", post(ai_preset_create))
        .route("/admin/ai/preset/{id}", post(ai_preset_update))
        .route("/admin/ai/preset/{id}/delete", post(ai_preset_delete))
        .route("/admin/ai/assign", post(ai_assign))
}
