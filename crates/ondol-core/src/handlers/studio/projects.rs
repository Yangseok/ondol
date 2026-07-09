use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::handlers::{page_context, render};
use crate::error::Result;
use crate::AppState;
use super::*;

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
    /// AI 집필 언어 (D-094) — 비우면 사이트 기본(config.default_lang).
    #[serde(default)]
    pub writing_lang: String,
}

/// 지원 집필 언어로 정규화 — 미지원/빈값이면 사이트 기본 언어 (D-094).
fn norm_writing_lang(state: &AppState, v: &str) -> String {
    let v = v.trim();
    if crate::i18n::available().iter().any(|l| l == v) {
        v.to_string()
    } else {
        state.config.default_lang.clone()
    }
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
    let wlang = norm_writing_lang(&state, &form.writing_lang);
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO book_projects (title, kind, genre, seed, created_by, writing_lang)
         VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
    )
    .bind(title)
    .bind(kind)
    .bind(form.genre.trim())
    .bind(form.topic.trim())
    .bind(user.id)
    .bind(&wlang)
    .fetch_one(&state.pool)
    .await?;

    // D-071: 모델 설정은 프로젝트별이 아니라 관리자(▸ AI 모델 관리)의 studio 배정을 공용으로 사용.
    // (프로젝트 생성 시 별도 모델 시드 없음 — model_preset 폼값은 하위호환으로 무시.)
    Ok(Redirect::to(&format!("/studio/{id}/plan")))
}

#[derive(Deserialize)]
pub struct WritingLangForm {
    #[serde(default)]
    pub writing_lang: String,
}

/// POST /studio/{id}/writing-lang — 프로젝트 집필 언어 변경 (D-094).
pub async fn writing_lang_set(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<WritingLangForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                let wlang = norm_writing_lang(&state, &form.writing_lang);
                sqlx::query("UPDATE book_projects SET writing_lang=$2 WHERE id=$1")
                    .bind(id)
                    .bind(&wlang)
                    .execute(&state.pool)
                    .await?;
            }
        }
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
        Some("ai") => {
            let ui = crate::handlers::ui_lang(&state, &session).await;
            Some(crate::i18n::translate(&ui, "st.banner.no_model_plan"))
        }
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

