use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::handlers::{page_context, render};
use crate::error::Result;
use crate::AppState;
use super::*;

// ── /studio/{id}/bible — 작품 바이블(캐논·캐릭터·세계관·플롯비트) (D-070 §1) ──────────
// 여기 등록한 설정은 집필·퇴고 프롬프트에 주입돼 장편 일관성을 유지한다.
#[derive(Serialize, sqlx::FromRow)]
struct CanonRow { id: i64, statement: String, status: String, source: String }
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
    // 대기(모델 제안) 캐논을 먼저 보여준다 — 승인 전에는 프롬프트에 주입되지 않는다 (D-158).
    let canon = sqlx::query_as::<_, CanonRow>(
        "SELECT id, statement, status, source FROM book_canon WHERE project_id=$1
         ORDER BY (status = 'pending') DESC, id",
    ).bind(id).fetch_all(&state.pool).await?;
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
async fn bible_guard(state: &AppState, session: &Session, id: i64) -> Result<bool> {
    if let Some(user) = gate(state, session).await? {
        if let Some(project) = load_project(state, id).await? {
            return Ok(can_access(project.created_by, &user));
        }
    }
    Ok(false)
}

/// POST .../bible/canon/{item}/approve — 모델이 제안한 캐논을 승인한다 (D-158).
///
/// 승인 전에는 프롬프트에 주입되지 않는다. "삭제" 대신 "승인"을 기본 동작으로 둔 이유 —
/// 자동 승격은 오탐이 섞이므로, 사람이 한 번 읽고 통과시킨 것만 불변 설정이 되어야 한다.
pub async fn canon_approve(
    State(state): State<AppState>,
    session: Session,
    Path((id, item)): Path<(i64, i64)>,
) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? {
        sqlx::query("UPDATE book_canon SET status='approved' WHERE id=$2 AND project_id=$1")
            .bind(id)
            .bind(item)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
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

// ── 바이블 항목 수정 (D-107 후속) — add와 같은 폼 구조, 행별 펼침 편집에서 제출 ──

/// POST /studio/{id}/bible/canon/{item} — 캐논 문장 수정(source·locked는 불변).
pub async fn canon_update(State(state): State<AppState>, session: Session, Path((id, item)): Path<(i64, i64)>, Form(f): Form<CanonAddForm>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? && !f.statement.trim().is_empty() {
        sqlx::query("UPDATE book_canon SET statement=$3 WHERE id=$2 AND project_id=$1")
            .bind(id).bind(item).bind(f.statement.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// POST /studio/{id}/bible/character/{item} — 캐릭터 전 필드 수정.
pub async fn character_update(State(state): State<AppState>, session: Session, Path((id, item)): Path<(i64, i64)>, Form(f): Form<CharacterAddForm>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? && !f.name.trim().is_empty() {
        sqlx::query("UPDATE book_characters SET name=$3, role=$4, appearance=$5, personality=$6, motivation=$7, flaw=$8, arc=$9, voice=$10, relationships=$11 WHERE id=$2 AND project_id=$1")
            .bind(id).bind(item).bind(f.name.trim()).bind(f.role.trim()).bind(f.appearance.trim()).bind(f.personality.trim())
            .bind(f.motivation.trim()).bind(f.flaw.trim()).bind(f.arc.trim()).bind(f.voice.trim()).bind(f.relationships.trim())
            .execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// POST /studio/{id}/bible/lore/{item} — 세계관 항목 수정.
pub async fn lore_update(State(state): State<AppState>, session: Session, Path((id, item)): Path<(i64, i64)>, Form(f): Form<LoreAddForm>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? && !f.key.trim().is_empty() {
        let kind = if f.kind.trim().is_empty() { "setting" } else { f.kind.trim() };
        sqlx::query(r#"UPDATE book_lore SET kind=$3, "key"=$4, value=$5 WHERE id=$2 AND project_id=$1"#)
            .bind(id).bind(item).bind(kind).bind(f.key.trim()).bind(f.value.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// POST /studio/{id}/bible/beat/{item} — 플롯 비트 수정(순서는 불변).
pub async fn beat_update(State(state): State<AppState>, session: Session, Path((id, item)): Path<(i64, i64)>, Form(f): Form<BeatAddForm>) -> Result<Redirect> {
    if bible_guard(&state, &session, id).await? && !f.label.trim().is_empty() {
        sqlx::query("UPDATE book_plot_beats SET label=$3, description=$4 WHERE id=$2 AND project_id=$1")
            .bind(id).bind(item).bind(f.label.trim()).bind(f.description.trim()).execute(&state.pool).await?;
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
    /// "from_canon"이면 창작이 아니라 캐논에 등장한 인물의 구조화 추출(D-107 후속, character 전용).
    #[serde(default)]
    pub mode: String,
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
        "canon" => sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 AND status='approved' ORDER BY id").bind(id).fetch_all(&state.pool).await?,
        _ => return Ok(axum::Json(serde_json::json!({"error":"target"})).into_response()),
    };
    let Some(preset) = studio_preset_opt(&state, "planner").await else {
        return Ok(axum::Json(serde_json::json!({"error":"ai"})).into_response());
    };
    let writer = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산
    let kind_label = if project.kind == "nonfiction" { "논픽션" } else { "소설" };
    // 캐논은 항상 컨텍스트로 — 제안이 확정 설정과 모순되지 않게, 추출 모드에선 원재료(D-107 후속).
    // (target이 canon일 땐 existing이 이미 캐논이라 중복 주입하지 않는다.)
    let canon: Vec<String> = if target == "canon" {
        Vec::new()
    } else {
        sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 AND status='approved' ORDER BY id")
            .bind(id)
            .fetch_all(&state.pool)
            .await?
    };
    let ctx = crate::book::SuggestCtx {
        kind_label,
        title: &project.title,
        genre: &project.genre,
        logline: &project.logline,
        synopsis: &project.synopsis,
        tone: &project.tone,
        seed: &project.seed,
        canon: &canon,
        existing: &existing,
        directive: form.directive.trim(),
        from_canon: form.mode.trim() == "from_canon" && target == "character",
    };
    let (system, prompt) = crate::book::build_suggest_prompt(target, &ctx);
    let system = crate::book::with_lang(system, &project.writing_lang); // D-094
    match writer.generate(&system, &prompt, preset.max_tokens()).await {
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

    let ui = crate::handlers::ui_lang(&state, &session).await;
    let report: String = match studio_preset_opt(&state, "planner").await {
        None => crate::i18n::translate(&ui, "st.banner.report_no_model"),
        Some(preset) => {
            let writer = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산
            let canon: Vec<String> = sqlx::query_scalar("SELECT statement FROM book_canon WHERE project_id=$1 AND status='approved' ORDER BY id").bind(id).fetch_all(&state.pool).await?;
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
            let system = crate::book::with_lang(system, &project.writing_lang); // D-094
            // 추론형 모델은 사고에 토큰을 먼저 쓰므로 하한을 넉넉히(2000~8192) 둔다.
            match writer.generate(&system, &prompt, preset.max_tokens()).await {
                Ok(t) => t.trim().to_string(),
                Err(e) => crate::i18n::translate(&ui, "st.banner.report_fail").replace("{err}", &e.to_string()),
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
    let Some(preset) = studio_preset_opt(&state, "planner").await else {
        return Ok(axum::Json(serde_json::json!({"error":"ai"})).into_response());
    };
    let writer = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산
    let kind = if form.kind == "nonfiction" { "논픽션" } else { "소설" };
    // 시드(아이디어)는 별도 입력. 비어 있으면 기존 시놉시스를 씨앗으로 사용.
    let seed = if form.seed.trim().is_empty() { form.synopsis.trim() } else { form.seed.trim() };
    let (system, prompt) =
        crate::book::build_plan_prompt(kind, form.title.trim(), form.genre.trim(), seed);
    let system = crate::book::with_lang(system, &project.writing_lang); // D-094
    match writer.generate(&system, &prompt, preset.max_tokens()).await {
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

