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
        "SELECT id, title, kind, genre, logline, synopsis, tone, audience, pov,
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
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO book_projects (title, kind, genre, synopsis, created_by)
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
    // (provider, model, base_url, api_key_env)
    let cfg: [(&str, &str, &str, &str, &str); 3] = match form.model_preset.as_str() {
        "local" => [
            ("planner", "openai_compat", "qwen2.5", "", ""),
            ("writer", "openai_compat", "qwen2.5", "", ""),
            ("summarizer", "openai_compat", "qwen2.5", "", ""),
        ],
        "api" => [
            ("planner", "anthropic", "claude-sonnet-4-6", "", "AI_API_KEY"),
            ("writer", "anthropic", "claude-sonnet-4-6", "", "AI_API_KEY"),
            ("summarizer", "anthropic", "claude-sonnet-4-6", "", "AI_API_KEY"),
        ],
        // 기본 'mix': 목차/요약은 외부(품질), 본문은 로컬(비용)
        _ => [
            ("planner", "anthropic", "claude-sonnet-4-6", "", "AI_API_KEY"),
            ("writer", "openai_compat", "qwen2.5-14b", "", ""),
            ("summarizer", "openai_compat", "qwen2.5-7b", "", ""),
        ],
    };
    for (role, provider, model, base_url, key_env) in cfg {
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
             (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND kind='section' AND status IN ('drafted','approved')) AS done,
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
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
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
                audience=$7, pov=$8, target_chars=$9, synopsis=$10 WHERE id=$1",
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
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!("/studio/{id}/plan")))
}
