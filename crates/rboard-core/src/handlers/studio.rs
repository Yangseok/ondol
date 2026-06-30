//! AI 장편 저작 스튜디오 (D-070) — 독립 저작 서비스.
//!
//! 게시판과 결합하지 않는다(`book_*` 도메인). 접근은 `Capability::Studio`(관리자 자동 보유 +
//! RBAC '작가 그룹' 부여). 이 모듈은 프로젝트/기획을 담당하고, 목차·집필·발행은 후속 모듈에서.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::admin::require_cap;
use super::{page_context, render};
use crate::auth::CurrentUser;
use crate::domain::access::Capability;
use crate::error::Result;
use crate::AppState;

/// 스튜디오 진입 게이트 — 권한 없으면 None(호출부에서 홈 리다이렉트).
async fn gate(state: &AppState, session: &Session) -> Result<Option<CurrentUser>> {
    require_cap(state, session, Capability::Studio).await
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ProjectFull {
    pub id: i64,
    pub title: String,
    pub kind: String,
    pub genre: String,
    pub seed: String,
    pub logline: String,
    pub synopsis: String,
    pub tone: String,
    pub audience: String,
    pub pov: String,
    pub target_chars: i64,
    pub status: String,
    pub paused: bool,
    pub created_by: Option<i64>,
}

fn can_access(created_by: Option<i64>, u: &CurrentUser) -> bool {
    u.is_admin || (created_by.is_some() && created_by == Some(u.id))
}

async fn load_project(state: &AppState, id: i64) -> Result<Option<ProjectFull>> {
    Ok(sqlx::query_as::<_, ProjectFull>(
        "SELECT id, title, kind, genre, seed, logline, synopsis, tone, audience, pov,
                target_chars, status, paused, created_by
         FROM book_projects WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?)
}

// ── /studio — 내 책 목록 ──────────────────────────────────────────
#[derive(Serialize, sqlx::FromRow)]
struct ProjectCard {
    id: i64,
    title: String,
    kind: String,
    status: String,
    target_chars: i64,
    total_sections: i64,
    done_sections: i64,
}

pub async fn home(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    // 관리자는 전체, 그 외는 본인 프로젝트만.
    let rows = sqlx::query_as::<_, ProjectCard>(
        r#"SELECT p.id, p.title, p.kind, p.status, p.target_chars,
                  (SELECT COUNT(*) FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section') AS total_sections,
                  (SELECT COUNT(*) FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section'
                      AND n.status IN ('drafted','approved')) AS done_sections
           FROM book_projects p
           WHERE ($1 OR p.created_by = $2)
           ORDER BY p.id DESC"#,
    )
    .bind(user.is_admin)
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("projects", &rows);
    ctx.insert("studio_screen", "home");
    Ok(render(&state, "studio/home.html", &ctx)?.into_response())
}

pub async fn new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("studio_screen", "new");
    Ok(render(&state, "studio/new.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct NewProject {
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub model_preset: String,
}

pub async fn create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<NewProject>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/"));
    };
    let title = form.title.trim();
    if title.is_empty() {
        return Ok(Redirect::to("/studio/new"));
    }
    let kind = if form.kind == "nonfiction" { "nonfiction" } else { "fiction" };
    // 입력한 한 줄 아이디어는 seed(씨앗)로 보관 — 기획 페이지의 '아이디어 시드'에 자동 입력되고
    // AI 초안의 입력으로 쓰인다. synopsis는 비워 두어 AI가 채우게 한다.
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO book_projects (title, kind, genre, seed, created_by)
         VALUES ($1,$2,$3,$4,$5) RETURNING id",
    )
    .bind(title)
    .bind(kind)
    .bind(form.genre.trim())
    .bind(form.topic.trim())
    .bind(user.id)
    .fetch_one(&state.pool)
    .await?;

    // 역할별 기본 모델 설정 시드(D-070 §B). 키는 env 이름 참조(평문 저장 안 함).
    // (role, provider, model, base_url, api_key_env)
    let roles = ["planner", "writer", "summarizer"];
    let cfg: Vec<(&str, String, String, String, String)> = match form.model_preset.as_str() {
        "local" => roles
            .iter()
            .map(|r| (*r, "openai_compat".into(), "qwen2.5".into(), String::new(), String::new()))
            .collect(),
        "api" => roles
            .iter()
            .map(|r| (*r, "anthropic".into(), "claude-sonnet-4-6".into(), String::new(), "AI_API_KEY".into()))
            .collect(),
        "mix" => vec![
            ("planner", "anthropic".into(), "claude-sonnet-4-6".into(), String::new(), "AI_API_KEY".into()),
            ("writer", "openai_compat".into(), "qwen2.5-14b".into(), String::new(), String::new()),
            ("summarizer", "openai_compat".into(), "qwen2.5-7b".into(), String::new(), String::new()),
        ],
        // 기본 'env': 현재 서버의 전역 AI 설정(D-064 AI_*)을 그대로 사용 — 이미 설정한 LLM 즉시 활용
        _ => {
            let provider = if std::env::var("AI_PROVIDER").unwrap_or_default().to_lowercase() == "anthropic" {
                "anthropic"
            } else {
                "openai_compat"
            };
            let base = std::env::var("AI_BASE_URL").unwrap_or_default();
            let model = std::env::var("AI_MODEL").unwrap_or_default();
            roles
                .iter()
                .map(|r| (*r, provider.into(), model.clone(), base.clone(), "AI_API_KEY".into()))
                .collect()
        }
    };
    for (role, provider, model, base_url, key_env) in &cfg {
        let _ = sqlx::query(
            "INSERT INTO book_model_config (project_id, role, provider, model, base_url, api_key_env)
             VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (project_id, role) DO NOTHING",
        )
        .bind(id)
        .bind(role)
        .bind(provider)
        .bind(model)
        .bind(base_url)
        .bind(key_env)
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/plan")))
}

// ── /studio/{id} — 대시보드 ───────────────────────────────────────
pub async fn dashboard(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    #[derive(Serialize, sqlx::FromRow)]
    struct Counts {
        total: i64,
        done: i64,
        review: i64,
        stale: i64,
        open_threads: i64,
    }
    let c = sqlx::query_as::<_, Counts>(
        r#"SELECT
             (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND kind='section') AS total,
             (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND kind='section' AND status IN ('drafted','approved','reviewed')) AS done,
             (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND status='needs_review') AS review,
             (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND status='stale') AS stale,
             (SELECT COUNT(*) FROM book_threads WHERE project_id=$1 AND status='open') AS open_threads"#,
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    let pct = if c.total > 0 { (c.done * 100 / c.total).min(100) } else { 0 };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("counts", &c);
    ctx.insert("pct", &pct);
    ctx.insert("studio_screen", "dashboard");
    Ok(render(&state, "studio/dashboard.html", &ctx)?.into_response())
}

// ── /studio/{id}/plan — 기획 ──────────────────────────────────────
pub async fn plan(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    axum::extract::Query(q): axum::extract::Query<OutlineQuery>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let err_msg = match q.err.as_deref() {
        Some("ai") => Some("AI 모델이 설정되지 않았습니다. 모델·컨텍스트 설정에서 지정하세요."),
        _ => None,
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("err_msg", &err_msg);
    ctx.insert("studio_screen", "plan");
    Ok(render(&state, "studio/plan.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct PlanForm {
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub logline: String,
    #[serde(default)]
    pub tone: String,
    #[serde(default)]
    pub audience: String,
    #[serde(default)]
    pub pov: String,
    #[serde(default)]
    pub target_chars: Option<i64>,
    #[serde(default)]
    pub synopsis: String,
    /// AI 초안용 아이디어 시드 — 새 책 생성 시 입력값이 들어오며 저장·보존된다.
    #[serde(default)]
    pub seed: String,
}

pub async fn plan_save(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<PlanForm>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio"));
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio"));
    }
    let kind = if form.kind == "nonfiction" { "nonfiction" } else { "fiction" };
    sqlx::query(
        "UPDATE book_projects SET title=$2, kind=$3, genre=$4, logline=$5, tone=$6,
                audience=$7, pov=$8, target_chars=$9, synopsis=$10, seed=$11 WHERE id=$1",
    )
    .bind(id)
    .bind(form.title.trim())
    .bind(kind)
    .bind(form.genre.trim())
    .bind(form.logline.trim())
    .bind(form.tone.trim())
    .bind(form.audience.trim())
    .bind(form.pov.trim())
    .bind(form.target_chars.unwrap_or(100_000).max(0))
    .bind(form.synopsis.trim())
    .bind(form.seed.trim())
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!("/studio/{id}/plan")))
}

// ── /studio/{id}/outline — 목차 ───────────────────────────────────
#[derive(Serialize, sqlx::FromRow, Clone)]
struct NodeRow {
    id: i64,
    parent_id: Option<i64>,
    order_index: i64,
    depth: i64,
    kind: String,
    title: String,
    brief: String,
    status: String,
    char_count: i64,
    target_chars: i64,
}

/// 목차를 "장 + 그 장의 절들"로 묶어 템플릿이 장→절목록→장푸터 순으로 그리게 한다.
#[derive(Serialize)]
struct ChapterGroup {
    chapter: Option<NodeRow>, // 장 없는(고아) 절 묶음이면 None
    sections: Vec<NodeRow>,
}

#[derive(sqlx::FromRow, Serialize)]
pub struct ModelCfg {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub api_key_env: String,
    pub context_window: i64,
    pub output_tokens: i64,
    pub summary_budget: i64,
    pub rag_k: i64,
}

/// 역할(planner|writer|summarizer)별 모델 설정. 없으면 보수적 기본값.
/// sqlx 오류 타입을 노출해 핸들러(AppError)·워커(anyhow) 양쪽에서 `?`가 통하게 한다.
pub async fn load_model_config(
    state: &AppState,
    project_id: i64,
    role: &str,
) -> std::result::Result<ModelCfg, sqlx::Error> {
    let c = sqlx::query_as::<_, ModelCfg>(
        "SELECT provider, model, base_url, api_key_env, context_window, output_tokens, summary_budget, rag_k
         FROM book_model_config WHERE project_id=$1 AND role=$2",
    )
    .bind(project_id)
    .bind(role)
    .fetch_optional(&state.pool)
    .await?;
    Ok(c.unwrap_or(ModelCfg {
        provider: "openai_compat".into(),
        model: String::new(),
        base_url: String::new(),
        api_key_env: String::new(),
        context_window: 32000,
        output_tokens: 4000,
        summary_budget: 8000,
        rag_k: 4,
    }))
}

#[derive(Deserialize)]
pub struct OutlineQuery {
    #[serde(default)]
    pub err: Option<String>,
    /// write_start 직후 안내 배너용("이 장 집필"/"이어가기"를 눌러 큐에 적재했음).
    #[serde(default)]
    pub started: Option<i64>,
}

pub async fn outline(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    axum::extract::Query(q): axum::extract::Query<OutlineQuery>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    // 목차 생성 실패 사유를 사람이 읽을 수 있는 안내로.
    let err_msg = match q.err.as_deref() {
        Some("ai") => Some("AI 모델이 설정되지 않았습니다. ⚙️ 모델·컨텍스트 설정에서 모델을 지정하세요."),
        Some("gen") => Some("AI 모델 호출에 실패했습니다(서버 연결/모델명 확인). ⚙️ 모델·컨텍스트 설정에서 제공자·모델·주소를 점검하세요. 로컬 모델이면 해당 서버(예: Ollama)가 실행 중인지 확인하세요."),
        Some("parse") => Some("AI가 올바른 형식의 목차를 내놓지 못했습니다. 다시 시도하거나 더 큰 모델을 사용하세요."),
        Some("busy") => Some("집필 또는 퇴고가 진행 중입니다. 대시보드에서 ‘종료’ 후 삭제하세요(진행 중 삭제는 안전을 위해 막혀 있습니다)."),
        _ => None,
    };
    let nodes = sqlx::query_as::<_, NodeRow>(
        "SELECT id, parent_id, order_index, depth, kind, title, brief, status, char_count, target_chars
         FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    // 장별 묶음(장 + 그 장의 절들). order_index 순서를 그대로 유지하며 그룹핑.
    let mut chapters: Vec<ChapterGroup> = Vec::new();
    for n in &nodes {
        if n.kind == "chapter" {
            chapters.push(ChapterGroup { chapter: Some(n.clone()), sections: Vec::new() });
        } else if let Some(last) = chapters.last_mut() {
            last.sections.push(n.clone());
        } else {
            // 장 앞에 온 고아 절: 별도 묶음(드묾)
            chapters.push(ChapterGroup { chapter: None, sections: vec![n.clone()] });
        }
    }
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("nodes", &nodes);
    ctx.insert("chapters", &chapters);
    ctx.insert("err_msg", &err_msg);
    ctx.insert("started", &q.started);
    ctx.insert("studio_screen", "outline");
    Ok(render(&state, "studio/outline.html", &ctx)?.into_response())
}

#[derive(sqlx::FromRow, Serialize)]
struct NodeStatus {
    id: i64,
    status: String,
    char_count: i64,
}

/// GET .../outline/status — 절별 status/char_count만 가볍게 JSON으로.
/// outline 화면이 폴링해 집필 진행(대기→생성 중→완료)을 새로고침 없이 반영한다.
pub async fn outline_status(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(axum::Json(Vec::<NodeStatus>::new()).into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(axum::Json(Vec::<NodeStatus>::new()).into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(axum::Json(Vec::<NodeStatus>::new()).into_response());
    }
    let rows = sqlx::query_as::<_, NodeStatus>(
        "SELECT id, status, char_count FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    Ok(axum::Json(rows).into_response())
}

async fn node_status_snapshot(state: &AppState, id: i64) -> Vec<NodeStatus> {
    sqlx::query_as::<_, NodeStatus>(
        "SELECT id, status, char_count FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default()
}

/// GET .../outline/ws — 집필 진행 실시간 푸시(WebSocket, D-070).
/// 연결 즉시 현재 스냅샷(배열)을 보낸 뒤, 워커가 발신하는 절 상태 변화를 객체로 스트리밍한다.
/// 폴링(`/outline/status`)은 폴백으로 유지 — WS 실패/종료 시 프런트가 자동 전환.
pub async fn outline_ws(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let rx = state.book_progress.subscribe();
    Ok(ws.on_upgrade(move |socket| outline_ws_loop(socket, state, id, rx)))
}

async fn outline_ws_loop(
    mut socket: axum::extract::ws::WebSocket,
    state: AppState,
    project_id: i64,
    mut rx: tokio::sync::broadcast::Receiver<crate::book::ProgressEvent>,
) {
    use axum::extract::ws::Message;
    // 연결 직후 현재 스냅샷(배열) — 클라이언트가 즉시 동기화.
    if let Ok(txt) = serde_json::to_string(&node_status_snapshot(&state, project_id).await) {
        if socket.send(Message::Text(txt.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) if ev.project_id == project_id => {
                    if let Ok(txt) = serde_json::to_string(&ev) {
                        if socket.send(Message::Text(txt.into())).await.is_err() { break; }
                    }
                }
                Ok(_) => {} // 다른 프로젝트 이벤트 무시
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    // 밀리면 전체 스냅샷 재전송으로 복구.
                    if let Ok(txt) = serde_json::to_string(&node_status_snapshot(&state, project_id).await) {
                        if socket.send(Message::Text(txt.into())).await.is_err() { break; }
                    }
                }
                Err(_) => break, // 채널 닫힘
            },
            // 클라이언트가 닫으면(또는 핑) 종료 처리.
            msg = socket.recv() => match msg {
                Some(Ok(_)) => {}
                _ => break,
            },
        }
    }
}

#[derive(serde::Deserialize)]
struct OutlineJson {
    #[serde(default)]
    chapters: Vec<OutlineChapter>,
}
#[derive(serde::Deserialize)]
struct OutlineChapter {
    #[serde(default)]
    title: String,
    #[serde(default)]
    sections: Vec<OutlineSection>,
}
#[derive(serde::Deserialize)]
struct OutlineSection {
    #[serde(default)]
    title: String,
    #[serde(default)]
    brief: String,
}

/// 객체에서 후보 키들 중 첫 비어있지 않은 문자열을 꺼낸다.
fn json_str(o: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = o.get(*k).and_then(|x| x.as_str()) {
            if !s.trim().is_empty() {
                return s.trim().to_string();
            }
        }
    }
    String::new()
}
/// 객체에서 후보 키들 중 첫 배열을 꺼낸다.
fn json_arr<'a>(
    o: &'a serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
) -> Option<&'a Vec<serde_json::Value>> {
    keys.iter().find_map(|k| o.get(*k).and_then(|x| x.as_array()))
}

/// 목차 응답을 관대하게 파싱한다(D-070): 추론형/타 모델이 우리 스키마를 안 지켜도 복구.
/// ① 먼저 엄격 파싱(로컬에서 잘 되던 정상 출력은 그대로 통과 — 회귀 없음).
/// ② 실패 시 변형 키(structure/parts, sections/chapters, brief/summary 등)를 매핑.
fn parse_outline(text: &str) -> Option<OutlineJson> {
    let js = extract_json(text);
    // ① 엄격 — 정상 스키마면 즉시 채택.
    if let Ok(p) = serde_json::from_str::<OutlineJson>(js) {
        if !p.chapters.is_empty() {
            return Some(p);
        }
    }
    // ② 관대 — Value로 받아 변형 스키마를 흡수.
    let v: serde_json::Value = serde_json::from_str(js).ok()?;
    // 최상위 장 배열: 객체면 후보 키, 배열이면 그대로.
    let top: Vec<serde_json::Value> = if let Some(arr) = v.as_array() {
        arr.clone()
    } else if let Some(o) = v.as_object() {
        json_arr(o, &["chapters", "structure", "parts", "outline", "toc", "목차"])?.clone()
    } else {
        return None;
    };
    let sec_keys = ["sections", "chapters", "subsections", "items", "절"];
    let title_keys = ["title", "name", "heading", "제목"];
    let brief_keys = ["brief", "summary", "description", "content", "desc", "요약"];
    let mut chapters: Vec<OutlineChapter> = Vec::new();
    let mut loose: Vec<OutlineSection> = Vec::new(); // 하위 배열 없는 잎 요소(평면 목록 대비)
    for el in &top {
        let Some(o) = el.as_object() else { continue };
        let title = json_str(o, &title_keys);
        if let Some(subs) = json_arr(o, &sec_keys) {
            let sections: Vec<OutlineSection> = subs
                .iter()
                .filter_map(|s| s.as_object())
                .map(|so| OutlineSection { title: json_str(so, &title_keys), brief: json_str(so, &brief_keys) })
                .filter(|s| !s.title.is_empty())
                .collect();
            if !sections.is_empty() {
                chapters.push(OutlineChapter { title, sections });
            }
        } else if !title.is_empty() {
            // 장 없이 절만 평면 나열된 경우 → 한 장으로 모음.
            loose.push(OutlineSection { title, brief: json_str(o, &brief_keys) });
        }
    }
    if !loose.is_empty() {
        chapters.push(OutlineChapter { title: "본문".into(), sections: loose });
    }
    if chapters.is_empty() {
        None
    } else {
        Some(OutlineJson { chapters })
    }
}

/// LLM 응답에서 코드펜스(```json …```)를 벗겨 순수 JSON만 남긴다.
fn extract_json(s: &str) -> &str {
    let t = s.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t);
    t.trim().trim_end_matches("```").trim()
}

/// 빈 문자열("")을 None으로 역직렬화. HTML number 입력을 비우면 브라우저가 `name=`(빈 값)으로
/// 보내는데, `Option<i64>`는 ""를 i64로 파싱하려다 **폼 전체가 실패**한다(장수·절수 비운 자동
/// 목차 생성이 안 되던 원인). 비었으면 None, 값이 있으면 파싱.
fn empty_string_as_none<'de, D>(d: D) -> std::result::Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt: Option<String> = serde::Deserialize::deserialize(d)?;
    Ok(opt.and_then(|s| {
        let t = s.trim();
        if t.is_empty() { None } else { t.parse().ok() }
    }))
}

#[derive(Deserialize)]
pub struct OutlineGenForm {
    /// 장 수(비우면 자동)
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub chapters: Option<i64>,
    /// 장당 절 수(비우면 자동)
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub sections_per: Option<i64>,
    /// 절당 목표 글자수(기본 2000)
    #[serde(default, deserialize_with = "empty_string_as_none")]
    pub chars_per: Option<i64>,
}

/// POST /studio/{id}/outline/generate — 기획으로 목차 트리를 AI 생성(기존 목차 교체).
/// 장수·장당 절수·절당 글자수를 지정할 수 있고, 비우면 분량 기준 자동.
pub async fn outline_generate(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<OutlineGenForm>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio"));
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio"));
    }
    let cfg = load_model_config(&state, id, "planner").await?;
    let writer = crate::ai::writer_from(&cfg.provider, &cfg.model, &cfg.base_url, &cfg.api_key_env, cfg.context_window);
    if !writer.is_enabled() {
        return Ok(Redirect::to(&format!("/studio/{id}/outline?err=ai")));
    }
    // 절당 글자수(기본 2000) → 절 수·장 수 제약 문구를 동적으로 구성.
    let chars_per = form.chars_per.filter(|n| *n > 0).unwrap_or(2000).clamp(300, 20000);
    let ch_opt = form.chapters.filter(|n| *n > 0).map(|n| n.min(100));
    let sp_opt = form.sections_per.filter(|n| *n > 0).map(|n| n.min(30));
    let constraint = match (ch_opt, sp_opt) {
        (Some(c), Some(s)) => format!("정확히 {c}개의 '장', 각 장마다 정확히 {s}개의 '절'"),
        (Some(c), None) => {
            let total = (project.target_chars / chars_per).max(c).min(300);
            format!("정확히 {c}개의 '장'(절은 적절히 배분, 총 약 {total}개 절)")
        }
        (None, Some(s)) => {
            let total = (project.target_chars / chars_per).max(s).min(300);
            let chs = (total / s).max(1);
            format!("각 장마다 정확히 {s}개의 '절'(약 {chs}개 장)")
        }
        (None, None) => {
            let total = (project.target_chars / chars_per).clamp(2, 200);
            format!("약 {total}개의 '절'")
        }
    };
    let system = "당신은 전문 편집자입니다. 주어진 기획으로 책의 목차(장/절)를 설계합니다. \
                  지정된 장·절 개수를 정확히 지키고, 반드시 JSON만 출력하세요(설명·코드펜스 금지)."
        .to_string();
    let kind_label = if project.kind == "nonfiction" { "논픽션" } else { "소설" };
    // 작품 바이블의 플롯 비트를 구조 가이드로 주입(§1).
    let beats: Vec<(String, String)> = sqlx::query_as(
        "SELECT label, description FROM book_plot_beats WHERE project_id=$1 ORDER BY order_index, id",
    ).bind(id).fetch_all(&state.pool).await?;
    let beats_block = if beats.is_empty() {
        String::new()
    } else {
        let mut s = String::from("\n[플롯 구조(이 단계 흐름을 따르도록 장을 배치)]\n");
        for (l, d) in &beats {
            s.push_str(&format!("- {}{}\n", l.trim(), if d.trim().is_empty() { String::new() } else { format!(": {}", d.trim()) }));
        }
        s
    };
    let prompt = format!(
        "[기획]\n제목: {}\n종류: {}\n장르: {}\n로그라인: {}\n톤: {}\n시놉시스:\n{}\n{}\n\
         {}로 구성된 목차를 아래 JSON 스키마로 작성:\n\
         {{\"chapters\":[{{\"title\":\"장 제목\",\"sections\":[{{\"title\":\"절 제목\",\"brief\":\"이 절에서 다룰 핵심 1~2문장\"}}]}}]}}",
        project.title, kind_label, project.genre, project.logline, project.tone, project.synopsis, beats_block, constraint
    );
    // 구조화 출력(JSON 스키마 강제) — 추론형 등 모델이 임의 스키마로 답하는 것을 막는다.
    // 백엔드가 미지원이면 ai 계층이 일반 호출로 폴백(로컬 호환 보존).
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "chapters": {"type": "array", "items": {
                "type": "object",
                "properties": {
                    "title": {"type": "string"},
                    "sections": {"type": "array", "items": {
                        "type": "object",
                        "properties": {"title": {"type": "string"}, "brief": {"type": "string"}},
                        "required": ["title", "brief"]
                    }}
                },
                "required": ["title", "sections"]
            }}
        },
        "required": ["chapters"]
    });
    let text = match writer
        .generate_json(&system, &prompt, cfg.output_tokens.clamp(500, 8192) as u32, schema)
        .await
    {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[studio] 목차 생성 실패(project {id}): {e}");
            return Ok(Redirect::to(&format!("/studio/{id}/outline?err=gen")));
        }
    };
    // 관대한 파싱(엄격 우선 → 변형 스키마 흡수) — 로컬에서 잘 되던 출력은 그대로 통과.
    let parsed: OutlineJson = match parse_outline(&text) {
        Some(p) => p,
        None => {
            eprintln!("[studio] 목차 JSON 파싱 실패(project {id}): {}", text.chars().take(200).collect::<String>());
            return Ok(Redirect::to(&format!("/studio/{id}/outline?err=parse")));
        }
    };
    // 절당 목표 글자수는 사용자가 지정한 chars_per를 그대로 사용.
    let per = chars_per;

    // 기존 목차 교체
    sqlx::query("DELETE FROM book_nodes WHERE project_id=$1").bind(id).execute(&state.pool).await?;
    let mut oi = 0i64;
    for ch in parsed.chapters {
        let chap_id: i64 = sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
             VALUES ($1, NULL, $2, 0, 'chapter', $3) RETURNING id",
        )
        .bind(id)
        .bind(oi)
        .bind(ch.title.trim())
        .fetch_one(&state.pool)
        .await?;
        oi += 1;
        for se in ch.sections {
            sqlx::query(
                "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, brief, target_chars, status)
                 VALUES ($1,$2,$3,1,'section',$4,$5,$6,'pending')",
            )
            .bind(id)
            .bind(chap_id)
            .bind(oi)
            .bind(se.title.trim())
            .bind(se.brief.trim())
            .bind(per)
            .execute(&state.pool)
            .await?;
            oi += 1;
        }
    }
    sqlx::query("UPDATE book_projects SET status='outlined' WHERE id=$1 AND status='planning'")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

#[derive(Deserialize)]
pub struct NodeEdit {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub brief: String,
}

/// POST /studio/{id}/outline/node/{nid} — 절/장 제목·brief 수정.
pub async fn node_update(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    Form(form): Form<NodeEdit>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                sqlx::query("UPDATE book_nodes SET title=$3, brief=$4 WHERE id=$2 AND project_id=$1")
                    .bind(id)
                    .bind(nid)
                    .bind(form.title.trim())
                    .bind(form.brief.trim())
                    .execute(&state.pool)
                    .await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

/// POST /studio/{id}/outline/clear — 목차(장·절·본문) 전체 삭제. 프로젝트는 유지(planning으로).
/// 집필/퇴고 진행 중인지 — 대기·실행 잡이 있거나 생성·퇴고 중인 절이 있으면 true.
/// 진행 중 삭제(절/목차/프로젝트)를 막아 워커가 사라진 노드를 처리하다 꼬이는 것을 방지.
async fn project_busy(state: &AppState, project_id: i64) -> Result<bool> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND status IN ('pending','running'))
              + (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND status IN ('generating','reviewing'))",
    )
    .bind(project_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(n > 0)
}

pub async fn outline_clear(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 안전장치: 집필/퇴고 진행 중이면 삭제 거부.
                if project_busy(&state, id).await? {
                    return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
                }
                sqlx::query("DELETE FROM book_jobs WHERE project_id=$1").bind(id).execute(&state.pool).await?;
                sqlx::query("DELETE FROM book_nodes WHERE project_id=$1").bind(id).execute(&state.pool).await?;
                sqlx::query("UPDATE book_projects SET status='planning', paused=false WHERE id=$1")
                    .bind(id)
                    .execute(&state.pool)
                    .await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

/// POST /studio/{id}/delete — 프로젝트(책) 통째 삭제(목차·본문·설정 CASCADE).
pub async fn project_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 안전장치: 집필/퇴고 진행 중이면 삭제 거부.
                if project_busy(&state, id).await? {
                    return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
                }
                sqlx::query("DELETE FROM book_projects WHERE id=$1").bind(id).execute(&state.pool).await?;
            }
        }
    }
    Ok(Redirect::to("/studio"))
}

// ── /studio/{id}/settings — 모델·컨텍스트 설정 ────────────────────
#[derive(Deserialize)]
pub struct SettingsQuery {
    #[serde(default)]
    pub ok: Option<String>,
    #[serde(default)]
    pub err: Option<String>,
}

pub async fn settings(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    axum::extract::Query(q): axum::extract::Query<SettingsQuery>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let planner = load_model_config(&state, id, "planner").await?;
    let writer = load_model_config(&state, id, "writer").await?;
    let summarizer = load_model_config(&state, id, "summarizer").await?;
    let presets = sqlx::query_as::<_, ModelPreset>(
        "SELECT id, name, provider, model, base_url, api_key_env, context_window, output_tokens
         FROM book_model_presets ORDER BY name",
    )
    .fetch_all(&state.pool)
    .await?;
    // 셀렉트 선택 시 칸을 채우기 위해 JS용 JSON으로도 전달.
    let presets_json = serde_json::to_string(&presets).unwrap_or_else(|_| "[]".into());
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("planner", &planner);
    ctx.insert("writer", &writer);
    ctx.insert("summarizer", &summarizer);
    ctx.insert("presets", &presets);
    ctx.insert("presets_json", &presets_json);
    ctx.insert("request_ok", &q.ok.unwrap_or_default());
    ctx.insert("request_err", &q.err.unwrap_or_default());
    ctx.insert("ai_enabled", &state.ai.is_enabled());
    ctx.insert("env_provider", &std::env::var("AI_PROVIDER").unwrap_or_default());
    ctx.insert("env_model", &std::env::var("AI_MODEL").unwrap_or_default());
    ctx.insert("studio_screen", "settings");
    Ok(render(&state, "studio/settings.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct SettingsForm {
    #[serde(default)]
    planner_provider: String,
    #[serde(default)]
    planner_model: String,
    #[serde(default)]
    planner_base_url: String,
    #[serde(default)]
    planner_key: String,
    #[serde(default)]
    writer_provider: String,
    #[serde(default)]
    writer_model: String,
    #[serde(default)]
    writer_base_url: String,
    #[serde(default)]
    writer_key: String,
    #[serde(default)]
    summarizer_provider: String,
    #[serde(default)]
    summarizer_model: String,
    #[serde(default)]
    summarizer_base_url: String,
    #[serde(default)]
    summarizer_key: String,
    #[serde(default)]
    context_window: Option<i64>,
    #[serde(default)]
    output_tokens: Option<i64>,
}

pub async fn settings_save(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<SettingsForm>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio"));
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio"));
    }
    let norm = |p: &str| if p == "anthropic" { "anthropic" } else { "openai_compat" }.to_string();
    let cw = form.context_window.unwrap_or(32000).clamp(2000, 200_000);
    let ot = form.output_tokens.unwrap_or(4000).clamp(500, 16000);
    // 컨텍스트 크기에 맞춰 요약예산·RAG 개수를 자동 분배해 함께 저장(§7) — 작은 모델에서 입력 폭주 방지.
    // (집필 워커는 budget_for로 런타임 재산정도 하지만, 컬럼도 정확히 맞춰 둔다.)
    let budget = crate::book::budget_for(cw);
    let sb = budget.summary_budget as i64;
    let rk = budget.rag_k as i64;
    let rows = [
        ("planner", &form.planner_provider, &form.planner_model, &form.planner_base_url, &form.planner_key),
        ("writer", &form.writer_provider, &form.writer_model, &form.writer_base_url, &form.writer_key),
        ("summarizer", &form.summarizer_provider, &form.summarizer_model, &form.summarizer_base_url, &form.summarizer_key),
    ];
    for (role, provider, model, base_url, key) in rows {
        sqlx::query(
            "INSERT INTO book_model_config (project_id, role, provider, model, base_url, api_key_env, context_window, output_tokens, summary_budget, rag_k)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
             ON CONFLICT (project_id, role) DO UPDATE SET
               provider=EXCLUDED.provider, model=EXCLUDED.model, base_url=EXCLUDED.base_url,
               api_key_env=EXCLUDED.api_key_env, context_window=EXCLUDED.context_window, output_tokens=EXCLUDED.output_tokens,
               summary_budget=EXCLUDED.summary_budget, rag_k=EXCLUDED.rag_k",
        )
        .bind(id)
        .bind(role)
        .bind(norm(provider.trim()))
        .bind(model.trim())
        .bind(base_url.trim())
        .bind(key.trim())
        .bind(cw)
        .bind(ot)
        .bind(sb)
        .bind(rk)
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/settings")))
}

// ── 모델 프리셋(전역 재사용) — 설정 화면에서 셀렉트로 불러오기 (D-070) ──────────
#[derive(Serialize, sqlx::FromRow)]
struct ModelPreset {
    id: i64,
    name: String,
    provider: String,
    model: String,
    base_url: String,
    api_key_env: String,
    context_window: i64,
    output_tokens: i64,
}

#[derive(Deserialize)]
pub struct PresetForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    context_window: Option<i64>,
    #[serde(default)]
    output_tokens: Option<i64>,
}

/// POST .../settings/preset — 현재 입력값을 이름붙인 프리셋으로 저장(같은 이름이면 덮어씀).
pub async fn preset_save(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<PresetForm>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/")); };
    let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio")); };
    if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio")); }
    let name = form.name.trim();
    if name.is_empty() {
        return Ok(Redirect::to(&format!("/studio/{id}/settings?err=preset_name")));
    }
    let provider = if form.provider.trim() == "anthropic" { "anthropic" } else { "openai_compat" };
    let cw = form.context_window.unwrap_or(32000).clamp(2000, 200_000);
    let ot = form.output_tokens.unwrap_or(4000).clamp(500, 16000);
    sqlx::query(
        "INSERT INTO book_model_presets (name, provider, model, base_url, api_key_env, context_window, output_tokens)
         VALUES ($1,$2,$3,$4,$5,$6,$7)
         ON CONFLICT (name) DO UPDATE SET
           provider=EXCLUDED.provider, model=EXCLUDED.model, base_url=EXCLUDED.base_url,
           api_key_env=EXCLUDED.api_key_env, context_window=EXCLUDED.context_window, output_tokens=EXCLUDED.output_tokens",
    )
    .bind(name)
    .bind(provider)
    .bind(form.model.trim())
    .bind(form.base_url.trim())
    .bind(form.key.trim())
    .bind(cw)
    .bind(ot)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!("/studio/{id}/settings?ok=preset")))
}

/// POST .../settings/preset/{pid}/update — 기존 프리셋 수정(이름 변경 포함, id 기준).
pub async fn preset_update(
    State(state): State<AppState>,
    session: Session,
    Path((id, pid)): Path<(i64, i64)>,
    Form(form): Form<PresetForm>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/")); };
    let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio")); };
    if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio")); }
    let name = form.name.trim();
    if name.is_empty() {
        return Ok(Redirect::to(&format!("/studio/{id}/settings?err=preset_name")));
    }
    // 다른 프리셋이 같은 이름을 쓰면(UNIQUE 충돌) 친절히 안내.
    let dup: Option<i64> =
        sqlx::query_scalar("SELECT id FROM book_model_presets WHERE name=$1 AND id<>$2")
            .bind(name)
            .bind(pid)
            .fetch_optional(&state.pool)
            .await?;
    if dup.is_some() {
        return Ok(Redirect::to(&format!("/studio/{id}/settings?err=preset_dup")));
    }
    let provider = if form.provider.trim() == "anthropic" { "anthropic" } else { "openai_compat" };
    let cw = form.context_window.unwrap_or(32000).clamp(2000, 200_000);
    let ot = form.output_tokens.unwrap_or(4000).clamp(500, 16000);
    sqlx::query(
        "UPDATE book_model_presets SET name=$2, provider=$3, model=$4, base_url=$5,
           api_key_env=$6, context_window=$7, output_tokens=$8 WHERE id=$1",
    )
    .bind(pid)
    .bind(name)
    .bind(provider)
    .bind(form.model.trim())
    .bind(form.base_url.trim())
    .bind(form.key.trim())
    .bind(cw)
    .bind(ot)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!("/studio/{id}/settings?ok=preset_updated")))
}

/// POST .../settings/preset/{pid}/delete — 프리셋 삭제(전역).
pub async fn preset_delete(
    State(state): State<AppState>,
    session: Session,
    Path((id, pid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/")); };
    let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio")); };
    if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio")); }
    sqlx::query("DELETE FROM book_model_presets WHERE id=$1").bind(pid).execute(&state.pool).await?;
    Ok(Redirect::to(&format!("/studio/{id}/settings")))
}

// ── /studio/{id}/bible — 작품 바이블(캐논·캐릭터·세계관·플롯비트) (D-070 §1) ──────────
// 여기 등록한 설정은 집필·퇴고 프롬프트에 주입돼 장편 일관성을 유지한다.
#[derive(Serialize, sqlx::FromRow)]
struct CanonRow { id: i64, statement: String }
#[derive(Serialize, sqlx::FromRow)]
struct CharacterRow {
    id: i64, name: String, role: String, appearance: String, personality: String,
    motivation: String, flaw: String, arc: String, voice: String, relationships: String,
}
#[derive(Serialize, sqlx::FromRow)]
struct LoreRow { id: i64, kind: String, key: String, value: String }
#[derive(Serialize, sqlx::FromRow)]
struct BeatRow { id: i64, label: String, description: String }

pub async fn bible_page(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let canon = sqlx::query_as::<_, CanonRow>("SELECT id, statement FROM book_canon WHERE project_id=$1 ORDER BY id").bind(id).fetch_all(&state.pool).await?;
    let characters = sqlx::query_as::<_, CharacterRow>(
        "SELECT id, name, role, appearance, personality, motivation, flaw, arc, voice, relationships FROM book_characters WHERE project_id=$1 ORDER BY order_index, id").bind(id).fetch_all(&state.pool).await?;
    let lore = sqlx::query_as::<_, LoreRow>(r#"SELECT id, kind, "key", value FROM book_lore WHERE project_id=$1 ORDER BY order_index, id"#).bind(id).fetch_all(&state.pool).await?;
    let beats = sqlx::query_as::<_, BeatRow>("SELECT id, label, description FROM book_plot_beats WHERE project_id=$1 ORDER BY order_index, id").bind(id).fetch_all(&state.pool).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("canon", &canon);
    ctx.insert("characters", &characters);
    ctx.insert("lore", &lore);
    ctx.insert("beats", &beats);
    ctx.insert("studio_screen", "bible");
    Ok(render(&state, "studio/bible.html", &ctx)?.into_response())
}

/// 바이블 항목 추가/삭제는 공통 가드 후 콜백만 다르다.
async fn bible_guard<'a>(state: &AppState, session: &Session, id: i64) -> Result<bool> {
    if let Some(user) = gate(state, session).await? {
        if let Some(project) = load_project(state, id).await? {
            return Ok(can_access(project.created_by, &user));
        }
    }
    Ok(false)
}

#[derive(Deserialize)]
pub struct CanonAddForm { pub statement: String }
pub async fn canon_add(State(state): State<AppState>, session: Session, Path(id): Path<i64>, Form(f): Form<CanonAddForm>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? && !f.statement.trim().is_empty() {
        sqlx::query("INSERT INTO book_canon (project_id, statement, source) VALUES ($1,$2,'plan')").bind(id).bind(f.statement.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

#[derive(Deserialize)]
pub struct CharacterAddForm {
    pub name: String,
    #[serde(default)] pub role: String,
    #[serde(default)] pub appearance: String,
    #[serde(default)] pub personality: String,
    #[serde(default)] pub motivation: String,
    #[serde(default)] pub flaw: String,
    #[serde(default)] pub arc: String,
    #[serde(default)] pub voice: String,
    #[serde(default)] pub relationships: String,
}
pub async fn character_add(State(state): State<AppState>, session: Session, Path(id): Path<i64>, Form(f): Form<CharacterAddForm>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? && !f.name.trim().is_empty() {
        sqlx::query("INSERT INTO book_characters (project_id, name, role, appearance, personality, motivation, flaw, arc, voice, relationships) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
            .bind(id).bind(f.name.trim()).bind(f.role.trim()).bind(f.appearance.trim()).bind(f.personality.trim())
            .bind(f.motivation.trim()).bind(f.flaw.trim()).bind(f.arc.trim()).bind(f.voice.trim()).bind(f.relationships.trim())
            .execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

#[derive(Deserialize)]
pub struct LoreAddForm { #[serde(default)] pub kind: String, pub key: String, #[serde(default)] pub value: String }
pub async fn lore_add(State(state): State<AppState>, session: Session, Path(id): Path<i64>, Form(f): Form<LoreAddForm>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? && !f.key.trim().is_empty() {
        let kind = if f.kind.trim().is_empty() { "setting" } else { f.kind.trim() };
        sqlx::query(r#"INSERT INTO book_lore (project_id, kind, "key", value) VALUES ($1,$2,$3,$4)"#).bind(id).bind(kind).bind(f.key.trim()).bind(f.value.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

#[derive(Deserialize)]
pub struct BeatAddForm { pub label: String, #[serde(default)] pub description: String }
pub async fn beat_add(State(state): State<AppState>, session: Session, Path(id): Path<i64>, Form(f): Form<BeatAddForm>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? && !f.label.trim().is_empty() {
        // 새 비트는 맨 끝 순서로
        sqlx::query("INSERT INTO book_plot_beats (project_id, label, description, order_index) VALUES ($1,$2,$3, COALESCE((SELECT MAX(order_index)+1 FROM book_plot_beats WHERE project_id=$1),0))")
            .bind(id).bind(f.label.trim()).bind(f.description.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// 바이블 항목 삭제 — 종류(table)를 경로로 받아 공통 처리.
pub async fn bible_delete(State(state): State<AppState>, session: Session, Path((id, kind, item)): Path<(i64, String, i64)>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? {
        let table = match kind.as_str() {
            "canon" => "book_canon",
            "character" => "book_characters",
            "lore" => "book_lore",
            "beat" => "book_plot_beats",
            _ => return Ok(Redirect::to(&format!("/studio/{id}/bible"))),
        };
        sqlx::query(&format!("DELETE FROM {table} WHERE id=$1 AND project_id=$2")).bind(item).bind(id).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// POST /studio/{id}/suggest — 바이블/복선 AI 제안(비파괴).
/// `target`(canon|character|lore|beat|thread)별 후보를 **JSON `{items:[...]}` 로 반환만** 한다.
/// DB에 쓰지 않으며, 사용자가 후보를 골라 기존 add 엔드포인트로 추가한다. 모델 미설정/실패는
/// 200 JSON(`{"error":…}`)으로 graceful.
#[derive(Deserialize)]
pub struct SuggestForm {
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub directive: String,
}
pub async fn bible_suggest(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<SuggestForm>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(axum::Json(serde_json::json!({"error":"auth"})).into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(axum::Json(serde_json::json!({"error":"auth"})).into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(axum::Json(serde_json::json!({"error":"auth"})).into_response());
    }
    let target = form.target.trim();
    // 카테고리별 기존 항목 한 줄 요약(중복 회피용).
    let existing: Vec<String> = match target {
        "character" => sqlx::query_scalar("SELECT name FROM book_characters WHERE project_id=$1 ORDER BY id").bind(id).fetch_all(&state.pool).await?,
        "lore" => sqlx::query_scalar(r#"SELECT "key" FROM book_lore WHERE project_id=$1 ORDER BY id"#).bind(id).fetch_all(&state.pool).await?,
        "beat" => sqlx::query_scalar("SELECT label FROM book_plot_beats WHERE project_id=$1 ORDER BY order_index, id").bind(id).fetch_all(&state.pool).await?,
        "thread" => sqlx::query_scalar("SELECT label FROM book_threads WHERE project_id=$1 ORDER BY id").bind(id).fetch_all(&state.pool).await?,
        "canon" => sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 ORDER BY id").bind(id).fetch_all(&state.pool).await?,
        _ => return Ok(axum::Json(serde_json::json!({"error":"target"})).into_response()),
    };
    let cfg = load_model_config(&state, id, "planner").await?;
    let writer = crate::ai::writer_from(&cfg.provider, &cfg.model, &cfg.base_url, &cfg.api_key_env, cfg.context_window);
    if !writer.is_enabled() {
        return Ok(axum::Json(serde_json::json!({"error":"ai"})).into_response());
    }
    let kind_label = if project.kind == "nonfiction" { "논픽션" } else { "소설" };
    let ctx = crate::book::SuggestCtx {
        kind_label,
        title: &project.title,
        genre: &project.genre,
        logline: &project.logline,
        synopsis: &project.synopsis,
        tone: &project.tone,
        seed: &project.seed,
        existing: &existing,
        directive: form.directive.trim(),
    };
    let (system, prompt) = crate::book::build_suggest_prompt(target, &ctx);
    match writer.generate(&system, &prompt, cfg.output_tokens.clamp(500, 4096) as u32).await {
        Ok(text) => {
            // 모델이 {"items":[...]} 또는 배열만 줄 수 있어 둘 다 수용.
            let v: serde_json::Value = serde_json::from_str(extract_json(&text)).unwrap_or(serde_json::Value::Null);
            let items = v.get("items").cloned().unwrap_or(v);
            if items.is_array() {
                Ok(axum::Json(serde_json::json!({"items": items})).into_response())
            } else {
                Ok(axum::Json(serde_json::json!({"error":"parse"})).into_response())
            }
        }
        Err(_) => Ok(axum::Json(serde_json::json!({"error":"fail"})).into_response()),
    }
}

// ── /studio/{id}/report — 전체 일관성 리포트 (D-070 §10) ──────────
pub async fn report_page(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/").into_response()); };
    let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio").into_response()); };
    if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio").into_response()); }
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("report", &Option::<String>::None);
    ctx.insert("report_html", &Option::<String>::None);
    ctx.insert("studio_screen", "report");
    Ok(render(&state, "studio/report.html", &ctx)?.into_response())
}

/// POST .../report/run — 캐논·캐릭터·복선·장별 요약을 LLM에 주어 일관성 점검 리포트를 생성.
pub async fn report_run(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/").into_response()); };
    let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio").into_response()); };
    if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio").into_response()); }

    let report: String = {
        let cfg = load_model_config(&state, id, "planner").await?;
        let writer = crate::ai::writer_from(&cfg.provider, &cfg.model, &cfg.base_url, &cfg.api_key_env, cfg.context_window);
        if !writer.is_enabled() {
            "⚠️ AI 모델이 설정되지 않았습니다. ⚙️ 모델·컨텍스트 설정에서 지정하세요.".to_string()
        } else {
            let canon: Vec<String> = sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 ORDER BY id").bind(id).fetch_all(&state.pool).await?;
            let chars: Vec<String> = sqlx::query_as::<_, (String, String, String, String)>(
                "SELECT name, role, personality, voice FROM book_characters WHERE project_id=$1 ORDER BY order_index, id",
            ).bind(id).fetch_all(&state.pool).await?
            .into_iter().map(|(n, r, p, v)| format!("{n}({r}) 성격:{p} 말투:{v}")).collect();
            let threads: Vec<String> = sqlx::query_scalar("SELECT label FROM book_threads WHERE project_id=$1 AND status='open' ORDER BY id").bind(id).fetch_all(&state.pool).await?;
            // 장별 요약(장 제목 + 절 요약)
            let nodes: Vec<(String, String, String)> = sqlx::query_as(
                "SELECT kind, title, summary FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
            ).bind(id).fetch_all(&state.pool).await?;
            let mut outline = String::new();
            for (kind, t, s) in &nodes {
                if kind == "chapter" {
                    outline.push_str(&format!("\n# {}\n", t.trim()));
                } else if !s.trim().is_empty() {
                    outline.push_str(&format!("- {}: {}\n", t.trim(), s.trim()));
                }
            }
            let (system, prompt) = crate::book::build_report_prompt(&canon, &chars, &threads, &outline);
            // 추론형 모델은 사고에 토큰을 먼저 쓰므로 하한을 넉넉히(2000~8192) 둔다.
            match writer.generate(&system, &prompt, cfg.output_tokens.clamp(2000, 8192) as u32).await {
                Ok(t) => t.trim().to_string(),
                Err(e) => format!("분석 실패(모델 호출 오류): {e}"),
            }
        }
    };
    // 마크다운 리포트를 안전한 HTML로 렌더(웹 표기) + 원문은 펼치기/복사용으로 함께 전달.
    let report_html = crate::book::render_report_html(&report);
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("report", &Some(report));
    ctx.insert("report_html", &Some(report_html));
    ctx.insert("studio_screen", "report");
    Ok(render(&state, "studio/report.html", &ctx)?.into_response())
}

/// POST .../plan/draft — 제목·장르·시드로 기획 칸 초안을 AI가 제안해 **JSON으로 반환**.
/// DB에 바로 쓰지 않는다(비파괴): 클라이언트가 폼의 *빈 칸만* 미리 채워 보여주고,
/// 사용자가 확인·수정한 뒤 [기획 저장]을 눌러야 반영된다. 모델 미설정/호출 실패도
/// 200 JSON(`{"error":...}`)으로 graceful 응답해 크래시 없이 안내만 띄운다.
pub async fn plan_draft(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<PlanForm>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(axum::Json(serde_json::json!({"error":"auth"})).into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(axum::Json(serde_json::json!({"error":"auth"})).into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(axum::Json(serde_json::json!({"error":"auth"})).into_response());
    }
    let cfg = load_model_config(&state, id, "planner").await?;
    let writer = crate::ai::writer_from(&cfg.provider, &cfg.model, &cfg.base_url, &cfg.api_key_env, cfg.context_window);
    if !writer.is_enabled() {
        return Ok(axum::Json(serde_json::json!({"error":"ai"})).into_response());
    }
    let kind = if form.kind == "nonfiction" { "논픽션" } else { "소설" };
    // 시드(아이디어)는 별도 입력. 비어 있으면 기존 시놉시스를 씨앗으로 사용.
    let seed = if form.seed.trim().is_empty() { form.synopsis.trim() } else { form.seed.trim() };
    let (system, prompt) =
        crate::book::build_plan_prompt(kind, form.title.trim(), form.genre.trim(), seed);
    match writer.generate(&system, &prompt, cfg.output_tokens.clamp(500, 4096) as u32).await {
        Ok(text) => {
            #[derive(Deserialize, Default, Serialize)]
            struct Draft {
                #[serde(default)] logline: String,
                #[serde(default)] synopsis: String,
                #[serde(default)] tone: String,
                #[serde(default)] pov: String,
                #[serde(default)] audience: String,
                #[serde(default)] genre: String,
                #[serde(default)] target_chars: Option<i64>,
            }
            let d: Draft = serde_json::from_str(extract_json(&text)).unwrap_or_default();
            Ok(axum::Json(d).into_response())
        }
        Err(_) => Ok(axum::Json(serde_json::json!({"error":"fail"})).into_response()),
    }
}

// ── /studio/{id}/threads — 복선(떡밥) 추적 (D-070 §3.5) ──────────
// 회수해야 할 복선을 등록해 두면 ①집필 시 writer 프롬프트에 "회수 안 된 복선"으로
// 주입되고 ②발행 전 미회수 경고가 뜬다. planted/resolved_node는 절을 가리킨다(FK SET NULL).
#[derive(Serialize, sqlx::FromRow)]
struct ThreadRow {
    id: i64,
    label: String,
    status: String,
    planted_node: Option<i64>,
    resolved_node: Option<i64>,
    planted_title: Option<String>,
    resolved_title: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct SectionOpt {
    id: i64,
    label: String,
}

async fn section_options(state: &AppState, project_id: i64) -> Result<Vec<SectionOpt>> {
    Ok(sqlx::query_as::<_, SectionOpt>(
        r#"SELECT s.id, COALESCE(c.title,'') || ' › ' || s.title AS label
           FROM book_nodes s LEFT JOIN book_nodes c ON c.id = s.parent_id
           WHERE s.project_id=$1 AND s.kind='section' ORDER BY s.order_index"#,
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?)
}

pub async fn threads_page(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let threads = sqlx::query_as::<_, ThreadRow>(
        r#"SELECT t.id, t.label, t.status, t.planted_node, t.resolved_node,
                  p.title AS planted_title, r.title AS resolved_title
           FROM book_threads t
           LEFT JOIN book_nodes p ON p.id = t.planted_node
           LEFT JOIN book_nodes r ON r.id = t.resolved_node
           WHERE t.project_id=$1 ORDER BY (t.status='resolved'), t.id"#,
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let sections = section_options(&state, id).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("threads", &threads);
    ctx.insert("sections", &sections);
    ctx.insert("studio_screen", "threads");
    Ok(render(&state, "studio/threads.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ThreadAddForm {
    pub label: String,
    #[serde(default)]
    pub planted_node: Option<i64>,
}

pub async fn thread_add(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<ThreadAddForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) && !form.label.trim().is_empty() {
                sqlx::query("INSERT INTO book_threads (project_id, label, planted_node, status) VALUES ($1,$2,$3,'open')")
                    .bind(id).bind(form.label.trim()).bind(form.planted_node)
                    .execute(&state.pool).await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/threads")))
}

#[derive(Deserialize)]
pub struct ThreadResolveForm {
    #[serde(default)]
    pub resolved_node: Option<i64>,
}

pub async fn thread_resolve(
    State(state): State<AppState>,
    session: Session,
    Path((id, tid)): Path<(i64, i64)>,
    Form(form): Form<ThreadResolveForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                sqlx::query("UPDATE book_threads SET status='resolved', resolved_node=$3 WHERE id=$2 AND project_id=$1")
                    .bind(id).bind(tid).bind(form.resolved_node)
                    .execute(&state.pool).await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/threads")))
}

pub async fn thread_reopen(
    State(state): State<AppState>,
    session: Session,
    Path((id, tid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                sqlx::query("UPDATE book_threads SET status='open', resolved_node=NULL WHERE id=$2 AND project_id=$1")
                    .bind(id).bind(tid).execute(&state.pool).await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/threads")))
}

pub async fn thread_delete(
    State(state): State<AppState>,
    session: Session,
    Path((id, tid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                sqlx::query("DELETE FROM book_threads WHERE id=$2 AND project_id=$1")
                    .bind(id).bind(tid).execute(&state.pool).await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/threads")))
}

// ── /studio/{id}/publish — 발행 ───────────────────────────────────
#[derive(Serialize, sqlx::FromRow)]
struct BoardOpt {
    slug: String,
    name: String,
}

pub async fn publish(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let boards = sqlx::query_as::<_, BoardOpt>("SELECT slug, name FROM boards ORDER BY id")
        .fetch_all(&state.pool)
        .await?;
    let (sections, chars): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(char_count),0)::bigint FROM book_nodes WHERE project_id=$1 AND kind='section'",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    // 발행 전 미회수 복선 경고(§3.5)
    let open_threads: Vec<String> = sqlx::query_scalar(
        "SELECT label FROM book_threads WHERE project_id=$1 AND status='open' ORDER BY id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("boards", &boards);
    ctx.insert("sections", &sections);
    ctx.insert("total_chars", &chars);
    ctx.insert("open_threads", &open_threads);
    ctx.insert("studio_screen", "publish");
    Ok(render(&state, "studio/publish.html", &ctx)?.into_response())
}

/// GET .../export/markdown — 전문 마크다운 다운로드.
pub async fn export_markdown(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let (title, md) = crate::book::compile_markdown(&state.pool, id).await?;
    let fname =
        percent_encoding::utf8_percent_encode(&format!("{title}.md"), percent_encoding::NON_ALPHANUMERIC)
            .to_string();
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "text/markdown; charset=utf-8".to_string()),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename*=UTF-8''{fname}"),
            ),
        ],
        md,
    )
        .into_response())
}

/// GET .../export/print — 인쇄 최적화 HTML(브라우저에서 PDF로 저장).
pub async fn export_print(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    #[derive(Serialize, sqlx::FromRow)]
    struct PNode {
        kind: String,
        title: String,
        content: String,
    }
    let nodes = sqlx::query_as::<_, PNode>(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("nodes", &nodes);
    Ok(render(&state, "studio/print.html", &ctx)?.into_response())
}

/// Typst 마크업에 안전하게 텍스트를 넣기 위해 문자열 리터럴 `#"..."`로 감싼다(특수문자 무해화).
fn typst_text(s: &str) -> String {
    let cleaned = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r'], " ");
    format!("#\"{cleaned}\"")
}

async fn build_typst(pool: &sqlx::PgPool, project_id: i64) -> Result<(String, String)> {
    let (title,): (String,) = sqlx::query_as("SELECT title FROM book_projects WHERE id=$1").bind(project_id).fetch_one(pool).await?;
    let nodes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    ).bind(project_id).fetch_all(pool).await?;
    let mut s = String::from("#set page(numbering: \"1\")\n#set par(justify: true)\n#set text(size: 11pt)\n");
    s.push_str(&format!("#align(center)[#text(22pt, weight: \"bold\")[{}]]\n#v(2em)\n", typst_text(&title)));
    for (kind, t, content) in &nodes {
        if kind == "chapter" {
            s.push_str(&format!("#pagebreak(weak: true)\n#heading(level: 1)[{}]\n", typst_text(t.trim())));
        } else {
            s.push_str(&format!("#heading(level: 2)[{}]\n", typst_text(t.trim())));
            for para in content.split("\n\n") {
                let p = para.trim();
                if !p.is_empty() {
                    s.push_str(&format!("{}\n\n", typst_text(p)));
                }
            }
        }
    }
    Ok((title, s))
}

/// Typst CLI로 책 PDF 바이트를 생성. 미설치/실패 시 None(호출부가 폴백 처리).
/// export_pdf(다운로드)와 publish_board(첨부) 양쪽에서 재사용.
async fn render_pdf(pool: &sqlx::PgPool, project_id: i64) -> Option<(String, Vec<u8>)> {
    let bin = std::env::var("TYPST_BIN").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "typst".into());
    let available = tokio::process::Command::new(&bin).arg("--version").output().await.map(|o| o.status.success()).unwrap_or(false);
    if !available {
        return None;
    }
    let (title, src) = build_typst(pool, project_id).await.ok()?;
    let dir = std::env::temp_dir().join(format!("rboard-typst-{}", uuid::Uuid::new_v4()));
    let _ = tokio::fs::create_dir_all(&dir).await;
    let typ = dir.join("book.typ");
    let pdf = dir.join("book.pdf");
    let result: std::result::Result<Vec<u8>, String> = async {
        tokio::fs::write(&typ, src.as_bytes()).await.map_err(|e| e.to_string())?;
        let out = tokio::process::Command::new(&bin).arg("compile").arg(&typ).arg(&pdf).output().await.map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        tokio::fs::read(&pdf).await.map_err(|e| e.to_string())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    match result {
        Ok(bytes) => Some((title, bytes)),
        Err(e) => {
            eprintln!("[studio] Typst PDF 실패(project {project_id}): {e}");
            None
        }
    }
}

/// GET .../export/pdf — Typst CLI로 서버 PDF 생성. 미설치/실패 시 인쇄 HTML로 폴백(의존성 0).
pub async fn export_pdf(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/").into_response()); };
    let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio").into_response()); };
    if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio").into_response()); }

    match render_pdf(&state.pool, id).await {
        Some((title, bytes)) => {
            let fname = percent_encoding::utf8_percent_encode(&format!("{title}.pdf"), percent_encoding::NON_ALPHANUMERIC).to_string();
            Ok((
                [
                    (axum::http::header::CONTENT_TYPE, "application/pdf".to_string()),
                    (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{fname}")),
                ],
                bytes,
            ).into_response())
        }
        // Typst 미설치/실패 시 인쇄용 HTML(브라우저 PDF로 저장)로 폴백(의존성 0).
        None => Ok(Redirect::to(&format!("/studio/{id}/export/print?pdf=unavailable")).into_response()),
    }
}

#[derive(Deserialize)]
pub struct PublishBoard {
    pub board: String,
}

/// POST .../publish/board — 요약본 게시글(초안) + 전문 md 첨부로 게시판 발행.
pub async fn publish_board(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<PublishBoard>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio"));
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio"));
    }
    let Some((board_id,)): Option<(i64,)> =
        sqlx::query_as("SELECT id FROM boards WHERE slug=$1").bind(form.board.trim()).fetch_optional(&state.pool).await?
    else {
        return Ok(Redirect::to(&format!("/studio/{id}/publish")));
    };
    // 요약본 본문(게시글) — 전체 전문은 첨부로.
    let (title, html) = crate::book::compile_board_html(&state.pool, id).await?;
    let content = crate::handlers::post::sanitize_html(&html);
    let post_id: i64 = sqlx::query_scalar(
        "INSERT INTO posts (board_id, user_id, title, content, is_draft) VALUES ($1,$2,$3,$4,true) RETURNING id",
    )
    .bind(board_id)
    .bind(user.id)
    .bind(&title)
    .bind(&content)
    .fetch_one(&state.pool)
    .await?;
    // 전문 마크다운을 첨부로 저장.
    let (_, md) = crate::book::compile_markdown(&state.pool, id).await?;
    let dir = format!("{}/attach", form.board.trim());
    let upload_dir = std::path::Path::new(&state.config.upload_dir);
    let _ = tokio::fs::create_dir_all(upload_dir.join(&dir)).await;
    let stored = format!("{dir}/{}.md", uuid::Uuid::new_v4());
    if tokio::fs::write(upload_dir.join(&stored), md.as_bytes()).await.is_ok() {
        let _ = sqlx::query(
            "INSERT INTO attachments (post_id, filename, stored_name, size) VALUES ($1,$2,$3,$4)",
        )
        .bind(post_id)
        .bind(format!("{title}.md"))
        .bind(&stored)
        .bind(md.len() as i64)
        .execute(&state.pool)
        .await;
    }
    // 전문 PDF도 첨부(Typst 설치 시, §D "전문=PDF+md"). 미설치/실패면 md만(graceful).
    if let Some((_, pdf)) = render_pdf(&state.pool, id).await {
        let stored_pdf = format!("{dir}/{}.pdf", uuid::Uuid::new_v4());
        if tokio::fs::write(upload_dir.join(&stored_pdf), &pdf).await.is_ok() {
            let _ = sqlx::query(
                "INSERT INTO attachments (post_id, filename, stored_name, size) VALUES ($1,$2,$3,$4)",
            )
            .bind(post_id)
            .bind(format!("{title}.pdf"))
            .bind(&stored_pdf)
            .bind(pdf.len() as i64)
            .execute(&state.pool)
            .await;
        }
    }
    let _ = sqlx::query("INSERT INTO book_exports (project_id, format, ref) VALUES ($1,'board',$2)")
        .bind(id)
        .bind(post_id.to_string())
        .execute(&state.pool)
        .await;
    sqlx::query("UPDATE book_projects SET status='published' WHERE id=$1").bind(id).execute(&state.pool).await?;
    // 임시저장 초안으로 — 게시판 편집에서 최종 검토·발행(자동 게시 X).
    Ok(Redirect::to(&format!("/post/{post_id}/edit")))
}

/// POST .../publish/serial — 장별 연재: 각 장을 게시판 **초안 글 1개씩**으로(전문 포함). 자동 게시 X.
pub async fn publish_serial(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<PublishBoard>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/")); };
    let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio")); };
    if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio")); }
    let Some((board_id,)): Option<(i64,)> =
        sqlx::query_as("SELECT id FROM boards WHERE slug=$1").bind(form.board.trim()).fetch_optional(&state.pool).await?
    else { return Ok(Redirect::to(&format!("/studio/{id}/publish"))); };

    let (book_title, chapters) = crate::book::compile_chapters(&state.pool, id).await?;
    let mut n = 0i64;
    for (i, (chap_title, html)) in chapters.iter().enumerate() {
        if html.trim().is_empty() { continue; }
        let title = format!("{book_title} ({}화) {chap_title}", i + 1);
        let content = crate::handlers::post::sanitize_html(html);
        let post_id: i64 = sqlx::query_scalar(
            "INSERT INTO posts (board_id, user_id, title, content, is_draft) VALUES ($1,$2,$3,$4,true) RETURNING id",
        ).bind(board_id).bind(user.id).bind(&title).bind(&content).fetch_one(&state.pool).await?;
        let _ = sqlx::query("INSERT INTO book_exports (project_id, format, ref) VALUES ($1,'serial',$2)")
            .bind(id).bind(post_id.to_string()).execute(&state.pool).await;
        n += 1;
    }
    sqlx::query("UPDATE book_projects SET status='published' WHERE id=$1").bind(id).execute(&state.pool).await?;
    // 연재는 글이 여러 개 → 해당 게시판 목록으로(모두 초안, 검토 후 발행).
    Ok(Redirect::to(&format!("/board/{}?published={n}", form.board.trim())))
}

/// POST .../publish/wiki — 위키 발행: 색인 1개 + 장별 문서. 제목 충돌 시 갱신(자동 노출 X, 검토 후).
pub async fn publish_wiki(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/")); };
    let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio")); };
    if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio")); }

    let (book_title, chapters) = crate::book::compile_chapters(&state.pool, id).await?;
    // 색인 페이지: 장 제목을 [[위키링크]]로
    let mut index = format!("<p>{}</p>\n<h3>목차</h3>\n<ul>\n", super::post::sanitize_html(&project.synopsis));
    for (chap_title, _) in &chapters {
        let page = format!("{book_title}: {chap_title}");
        index.push_str(&format!("<li>[[{}]]</li>\n", page));
    }
    index.push_str("</ul>\n");
    let upsert = |title: String, content: String| {
        let pool = state.pool.clone();
        async move {
            let _ = sqlx::query(
                "INSERT INTO wiki_pages (title, content, updated_at) VALUES ($1,$2,now())
                 ON CONFLICT (title) DO UPDATE SET content=EXCLUDED.content, updated_at=now()",
            ).bind(title).bind(content).execute(&pool).await;
        }
    };
    upsert(book_title.clone(), crate::handlers::post::sanitize_html(&index)).await;
    for (chap_title, html) in &chapters {
        let page = format!("{book_title}: {chap_title}");
        upsert(page, crate::handlers::post::sanitize_html(html)).await;
    }
    let _ = sqlx::query("INSERT INTO book_exports (project_id, format, ref) VALUES ($1,'wiki',$2)")
        .bind(id).bind(&book_title).execute(&state.pool).await;
    sqlx::query("UPDATE book_projects SET status='published' WHERE id=$1").bind(id).execute(&state.pool).await?;
    // 위키 색인 문서로 이동(검토).
    let enc = percent_encoding::utf8_percent_encode(&book_title, percent_encoding::NON_ALPHANUMERIC).to_string();
    Ok(Redirect::to(&format!("/wiki/{enc}")))
}

// ── /studio/{id}/node/{nid} — 섹션 검토·버전·파급 ─────────────────
#[derive(Serialize, sqlx::FromRow)]
struct NodeView {
    id: i64,
    title: String,
    brief: String,
    content: String,
    summary: String,
    status: String,
    char_count: i64,
    target_chars: i64,
    order_index: i64,
}
#[derive(Serialize, sqlx::FromRow)]
struct RevRow {
    id: i64,
    source: String,
    reason: String,
    chars: i64,
    created_at: chrono::DateTime<chrono::Utc>,
}

/// 절 수정/재생성 시 그 이후(하류) 완료 섹션을 stale 표시(본문은 보존, 자동 재생성 안 함 §C).
async fn mark_downstream_stale(
    pool: &sqlx::PgPool,
    project_id: i64,
    order_index: i64,
) -> std::result::Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE book_nodes SET status='stale'
         WHERE project_id=$1 AND kind='section' AND order_index > $2 AND status IN ('drafted','approved')",
    )
    .bind(project_id)
    .bind(order_index)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn node_view(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio").into_response());
    }
    let node = sqlx::query_as::<_, NodeView>(
        "SELECT id, title, brief, content, summary, status, char_count, target_chars, order_index
         FROM book_nodes WHERE id=$1 AND project_id=$2",
    )
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(node) = node else {
        return Ok(Redirect::to(&format!("/studio/{id}/outline")).into_response());
    };
    let revs = sqlx::query_as::<_, RevRow>(
        "SELECT id, source, reason, char_length(content)::bigint AS chars, created_at
         FROM book_node_revisions WHERE node_id=$1 ORDER BY id DESC",
    )
    .bind(nid)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("revs", &revs);
    ctx.insert("studio_screen", "node");
    Ok(render(&state, "studio/node.html", &ctx)?.into_response())
}

/// GET /studio/{id}/node/{nid}/panel — 모달용 본문 fragment(base 미상속).
/// 목차 화면의 레이어 팝업이 fetch로 가져온다. 폼은 같은 핸들러(edit/regenerate/approve/revert)를 쓴다.
pub async fn node_panel(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Response> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok((axum::http::StatusCode::FORBIDDEN, "권한이 없습니다.").into_response());
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok((axum::http::StatusCode::NOT_FOUND, "프로젝트 없음").into_response());
    };
    if !can_access(project.created_by, &user) {
        return Ok((axum::http::StatusCode::FORBIDDEN, "권한이 없습니다.").into_response());
    }
    let node = sqlx::query_as::<_, NodeView>(
        "SELECT id, title, brief, content, summary, status, char_count, target_chars, order_index
         FROM book_nodes WHERE id=$1 AND project_id=$2",
    )
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(node) = node else {
        return Ok((axum::http::StatusCode::NOT_FOUND, "절 없음").into_response());
    };
    let revs = sqlx::query_as::<_, RevRow>(
        "SELECT id, source, reason, char_length(content)::bigint AS chars, created_at
         FROM book_node_revisions WHERE node_id=$1 ORDER BY id DESC",
    )
    .bind(nid)
    .fetch_all(&state.pool)
    .await?;
    // 가장 최근 퇴고 잡이 실패(failed)로 끝났으면 모달에 사유 노출 → 백그라운드 실패가 묻히지
    // 않게. (이후 성공한 퇴고가 있으면 최신 잡이 done이라 표시 안 됨 = 잔상 방지.)
    let review_error: Option<String> = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT status, last_error FROM book_jobs WHERE node_id=$1 AND kind='review'
         ORDER BY id DESC LIMIT 1",
    )
    .bind(nid)
    .fetch_optional(&state.pool)
    .await?
    .filter(|(st, _)| st == "failed")
    .and_then(|(_, err)| err);
    // csrf_token이 필요해 page_context를 재사용(나머지 컨텍스트는 fragment에서 미사용).
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("revs", &revs);
    ctx.insert("review_error", &review_error);
    Ok(render(&state, "studio/node_panel.html", &ctx)?.into_response())
}

/// 섹션 order_index 조회(파급 처리용). 없으면 None.
async fn node_order(state: &AppState, id: i64, nid: i64) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar("SELECT order_index FROM book_nodes WHERE id=$1 AND project_id=$2")
        .bind(nid)
        .bind(id)
        .fetch_optional(&state.pool)
        .await?)
}

#[derive(Deserialize)]
pub struct NodeContent {
    #[serde(default)]
    pub content: String,
}

/// POST .../edit — 사람이 본문 직접 수정. 버전 보관 + 하류 stale.
pub async fn node_edit(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    Form(form): Form<NodeContent>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                if let Some(oi) = node_order(&state, id, nid).await? {
                    let content = form.content.trim();
                    let cc = content.chars().count() as i64;
                    sqlx::query("UPDATE book_nodes SET content=$3, char_count=$4, status='drafted', updated_at=now() WHERE id=$2 AND project_id=$1")
                        .bind(id).bind(nid).bind(content).bind(cc)
                        .execute(&state.pool).await?;
                    sqlx::query("INSERT INTO book_node_revisions (node_id, content, source, reason) VALUES ($1,$2,'human','직접 수정')")
                        .bind(nid).bind(content)
                        .execute(&state.pool).await?;
                    mark_downstream_stale(&state.pool, id, oi).await?;
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

/// POST .../regenerate — 이 절만 다시 집필(잡 적재). 하류 stale.
pub async fn node_regenerate(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                if let Some(oi) = node_order(&state, id, nid).await? {
                    sqlx::query("UPDATE book_nodes SET status='pending' WHERE id=$1 AND project_id=$2")
                        .bind(nid).bind(id).execute(&state.pool).await?;
                    // 중복 잡 방지
                    sqlx::query(
                        "INSERT INTO book_jobs (project_id, node_id, kind)
                         SELECT $1,$2,'section' WHERE NOT EXISTS
                         (SELECT 1 FROM book_jobs WHERE node_id=$2 AND status IN ('pending','running'))",
                    )
                    .bind(id).bind(nid).execute(&state.pool).await?;
                    mark_downstream_stale(&state.pool, id, oi).await?;
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

#[derive(Deserialize)]
pub struct NodeReviewForm {
    /// 이 절 퇴고의 방향 지시(선택).
    #[serde(default)]
    pub directive: Option<String>,
}

/// POST .../review — 이 절만 AI 퇴고(절별, 잡 적재). 작가 지시(directive) 반영.
pub async fn node_review(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    Form(form): Form<NodeReviewForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let directive = form.directive.as_deref().unwrap_or("");
                crate::book::enqueue_review_one(&state.pool, id, nid, directive).await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

/// POST .../approve — 검토 완료(approved).
pub async fn node_approve(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                sqlx::query("UPDATE book_nodes SET status='approved' WHERE id=$1 AND project_id=$2 AND content<>''")
                    .bind(nid).bind(id).execute(&state.pool).await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

/// GET .../revision/{rev} — 지정 버전의 본문을 평문으로(되돌리기 전에 내용 확인용).
/// 페이로드 절약을 위해 버전 목록엔 본문을 안 싣고, 펼칠 때만 이 엔드포인트로 가져온다.
pub async fn node_revision(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid, rev)): Path<(i64, i64, i64)>,
) -> Result<Response> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let content: Option<String> = sqlx::query_scalar(
                    "SELECT content FROM book_node_revisions WHERE id=$1 AND node_id=$2",
                )
                .bind(rev).bind(nid).fetch_optional(&state.pool).await?;
                if let Some(c) = content {
                    return Ok((
                        [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                        c,
                    )
                        .into_response());
                }
            }
        }
    }
    Ok(axum::http::StatusCode::NOT_FOUND.into_response())
}

/// POST .../revert/{rev} — 지정 버전으로 되돌리기(새 버전으로 기록).
/// 되돌리기는 '복원'이므로 하류를 stale로 만들지 않고, 직전 변경으로 생긴 하류 stale을 해제한다.
pub async fn node_revert(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid, rev)): Path<(i64, i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let old: Option<(String, String)> = sqlx::query_as(
                    "SELECT content, summary FROM book_node_revisions WHERE id=$1 AND node_id=$2",
                )
                .bind(rev)
                .bind(nid)
                .fetch_optional(&state.pool)
                .await?;
                if let Some((content, summary)) = old {
                    let cc = content.chars().count() as i64;
                    sqlx::query("UPDATE book_nodes SET content=$3, summary=$4, char_count=$5, status='drafted', updated_at=now() WHERE id=$2 AND project_id=$1")
                        .bind(id).bind(nid).bind(&content).bind(&summary).bind(cc)
                        .execute(&state.pool).await?;
                    sqlx::query("INSERT INTO book_node_revisions (node_id, content, summary, source, reason) VALUES ($1,$2,$3,'human','되돌리기')")
                        .bind(nid).bind(&content).bind(&summary)
                        .execute(&state.pool).await?;
                    // 복원이므로 하류를 stale로 만들지 않고, 앞선 변경으로 생긴 하류 stale을 해제(→drafted).
                    if let Some(oi) = node_order(&state, id, nid).await? {
                        sqlx::query(
                            "UPDATE book_nodes SET status='drafted'
                             WHERE project_id=$1 AND order_index>$2 AND kind='section' AND status='stale'",
                        )
                        .bind(id)
                        .bind(oi)
                        .execute(&state.pool)
                        .await?;
                    }
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

// ── /studio/{id}/write — 집필 제어 ────────────────────────────────
#[derive(Deserialize)]
pub struct WriteStartForm {
    /// 지정 시 그 장의 절만 집필/퇴고(장 단위). 비우면 전체.
    #[serde(default)]
    pub chapter: Option<i64>,
    /// 퇴고 시 작가의 추가 지시(방향성). 집필에선 무시. 비우면 기본 4관점만.
    #[serde(default)]
    pub directive: Option<String>,
}

/// POST /studio/{id}/write/start — 미작성/stale 섹션을 잡큐에 적재(워커가 처리).
/// `chapter`가 있으면 그 장만, 없으면 전체. 일시정지 상태였으면 재개도 겸한다.
pub async fn write_start(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    headers: axum::http::HeaderMap,
    Form(form): Form<WriteStartForm>,
) -> Result<Response> {
    let mut started: i64 = 0;
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                started = crate::book::enqueue_sections(&state.pool, id, form.chapter).await? as i64;
            }
        }
    }
    // fetch 제출(X-Requested-With: fetch)이면 JSON만 반환 → 프런트가 페이지 이동 없이
    // 토스트로 알리고 그 자리에서 진행(WebSocket)을 본다(스크롤 상단 점프 방지).
    let is_fetch = headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("fetch"))
        .unwrap_or(false);
    if is_fetch {
        Ok(axum::Json(serde_json::json!({ "started": started })).into_response())
    } else {
        // JS 미사용 폴백: 적재 건수를 배너로 전달하며 목차 화면으로.
        Ok(Redirect::to(&format!("/studio/{id}/outline?started={started}")).into_response())
    }
}

/// POST /studio/{id}/review/start — 완료된 절을 AI 퇴고 잡으로 적재(워커가 처리).
/// `chapter`가 있으면 그 장만. write_start와 같은 fetch/리다이렉트 패턴.
pub async fn review_start(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    headers: axum::http::HeaderMap,
    Form(form): Form<WriteStartForm>,
) -> Result<Response> {
    let mut started: i64 = 0;
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let directive = form.directive.as_deref().unwrap_or("");
                started = crate::book::enqueue_reviews(&state.pool, id, form.chapter, directive).await? as i64;
            }
        }
    }
    let is_fetch = headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("fetch"))
        .unwrap_or(false);
    if is_fetch {
        Ok(axum::Json(serde_json::json!({ "started": started })).into_response())
    } else {
        Ok(Redirect::to(&format!("/studio/{id}/outline?started={started}")).into_response())
    }
}

/// POST /studio/{id}/write/pause|resume|stop —
/// pause/resume: paused 토글. stop: 대기 잡을 비우고 집필 중단(작성된 본문은 보존).
pub async fn write_pause(
    State(state): State<AppState>,
    session: Session,
    Path((id, action)): Path<(i64, String)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                match action.as_str() {
                    "stop" => {
                        // 대기 잡 제거 + 정지. 진행 중(running)은 끝까지 두고, 미생성 절은 pending 유지.
                        sqlx::query("DELETE FROM book_jobs WHERE project_id=$1 AND status='pending'")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                        sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                    }
                    "pause" => {
                        sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                    }
                    _ => {
                        // resume
                        sqlx::query("UPDATE book_projects SET paused=false WHERE id=$1")
                            .bind(id)
                            .execute(&state.pool)
                            .await?;
                    }
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}")))
}

#[derive(Deserialize)]
pub struct NodeAddForm {
    /// "chapter" | "section"
    #[serde(default)]
    pub kind: String,
    /// section이면 소속 장 id
    #[serde(default)]
    pub parent_id: Option<i64>,
    #[serde(default)]
    pub title: String,
}

/// POST /studio/{id}/outline/add — 장 또는 절을 수동 추가(장별 절 수 개별 조절).
pub async fn node_add(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<NodeAddForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                if form.kind == "section" {
                    // 소속 장이 이 프로젝트의 chapter인지 확인
                    if let Some(chap) = form.parent_id {
                        let chap_oi: Option<i64> = sqlx::query_scalar(
                            "SELECT order_index FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='chapter'",
                        )
                        .bind(chap)
                        .bind(id)
                        .fetch_optional(&state.pool)
                        .await?;
                        if let Some(co) = chap_oi {
                            // 삽입 위치 = 그 장의 마지막 절 다음(없으면 장 바로 뒤)
                            let pos: i64 = sqlx::query_scalar(
                                "SELECT COALESCE(MAX(order_index), $2) + 1 FROM book_nodes WHERE parent_id=$1",
                            )
                            .bind(chap)
                            .bind(co)
                            .fetch_one(&state.pool)
                            .await?;
                            sqlx::query("UPDATE book_nodes SET order_index = order_index + 1 WHERE project_id=$1 AND order_index >= $2")
                                .bind(id).bind(pos).execute(&state.pool).await?;
                            let t = if form.title.trim().is_empty() { "새 절" } else { form.title.trim() };
                            sqlx::query(
                                "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, target_chars, status)
                                 VALUES ($1,$2,$3,1,'section',$4,2000,'pending')",
                            )
                            .bind(id).bind(chap).bind(pos).bind(t)
                            .execute(&state.pool).await?;
                        }
                    }
                } else {
                    // 새 장은 맨 끝
                    let pos: i64 = sqlx::query_scalar(
                        "SELECT COALESCE(MAX(order_index), -1) + 1 FROM book_nodes WHERE project_id=$1",
                    )
                    .bind(id)
                    .fetch_one(&state.pool)
                    .await?;
                    let t = if form.title.trim().is_empty() { "새 장" } else { form.title.trim() };
                    sqlx::query(
                        "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title) VALUES ($1, NULL, $2, 0, 'chapter', $3)",
                    )
                    .bind(id).bind(pos).bind(t)
                    .execute(&state.pool).await?;
                }
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

/// POST /studio/{id}/outline/node/{nid}/delete — 절/장 삭제(장이면 하위 절 CASCADE).
pub async fn node_delete(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                // 안전장치: 집필/퇴고 진행 중이면 삭제 거부(워커가 처리 중인 노드 보호).
                if project_busy(&state, id).await? {
                    return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
                }
                sqlx::query("DELETE FROM book_nodes WHERE id=$2 AND project_id=$1")
                    .bind(id)
                    .bind(nid)
                    .execute(&state.pool)
                    .await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_json_strips_code_fence() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(extract_json("```\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(extract_json("  {\"a\":1}  "), "{\"a\":1}");
    }

    #[test]
    fn outline_form_empty_counts_parse_as_none() {
        // 장수·절수를 비우면(자동) 브라우저가 빈 값으로 보낸다 — 과거엔 Option<i64>가 ""에서
        // 파싱 실패해 폼 전체가 깨져 "디폴트로 생성 불가"였다. 이제 빈 값은 None으로.
        let f: OutlineGenForm =
            serde_urlencoded::from_str("chapters=&sections_per=&chars_per=2000").unwrap();
        assert_eq!(f.chapters, None);
        assert_eq!(f.sections_per, None);
        assert_eq!(f.chars_per, Some(2000));
        // 숫자를 넣으면 그대로 파싱.
        let g: OutlineGenForm =
            serde_urlencoded::from_str("chapters=3&sections_per=2&chars_per=1500").unwrap();
        assert_eq!((g.chapters, g.sections_per, g.chars_per), (Some(3), Some(2), Some(1500)));
        // 필드 자체가 없어도 OK(기본 None).
        let h: OutlineGenForm = serde_urlencoded::from_str("chars_per=2000").unwrap();
        assert_eq!((h.chapters, h.sections_per), (None, None));
    }

    #[test]
    fn parse_outline_json_shape() {
        let j = r#"{"chapters":[{"title":"1장","sections":[{"title":"1절","brief":"핵심"},{"title":"2절"}]}]}"#;
        let p: OutlineJson = serde_json::from_str(j).unwrap();
        assert_eq!(p.chapters.len(), 1);
        assert_eq!(p.chapters[0].sections.len(), 2);
        assert_eq!(p.chapters[0].sections[0].brief, "핵심");
        assert_eq!(p.chapters[0].sections[1].brief, ""); // brief 누락도 허용
    }

    #[test]
    fn parse_outline_tolerant() {
        // ① 정상 스키마(로컬에서 잘 되던 출력) — 그대로 통과(회귀 없음). 코드펜스도 허용.
        let ok = "```json\n{\"chapters\":[{\"title\":\"1장\",\"sections\":[{\"title\":\"1절\",\"brief\":\"핵심\"}]}]}\n```";
        let p = parse_outline(ok).expect("정상 스키마");
        assert_eq!(p.chapters.len(), 1);
        assert_eq!(p.chapters[0].sections[0].brief, "핵심");

        // ② 추론형 모델 변형 스키마(structure/part/chapter_number/summary) — 흡수해야.
        let weird = r#"{"title":"테스트","structure":[
            {"part":1,"title":"1부","chapters":[
                {"chapter_number":1,"title":"파도","summary":"도착"},
                {"chapter_number":2,"title":"숲","summary":"탐험"}
            ]},
            {"part":2,"title":"2부","chapters":[
                {"chapter_number":3,"title":"유적","summary":"발견"}
            ]}
        ]}"#;
        let p = parse_outline(weird).expect("변형 스키마 복구");
        assert_eq!(p.chapters.len(), 2, "part→chapter 매핑");
        assert_eq!(p.chapters[0].title, "1부");
        assert_eq!(p.chapters[0].sections.len(), 2, "chapters→sections 매핑");
        assert_eq!(p.chapters[0].sections[0].title, "파도");
        assert_eq!(p.chapters[0].sections[0].brief, "도착", "summary→brief 매핑");

        // ③ 도저히 못 읽으면 None.
        assert!(parse_outline("그냥 산문 텍스트, JSON 아님").is_none());
    }
}
