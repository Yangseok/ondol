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
// 관계·사건·복선 탭이 그리는 것과 그 저장은 `storyline.rs` 에 있다 (D-326).
// 여기 등록한 설정은 집필·퇴고 프롬프트에 주입돼 장편 일관성을 유지한다.
#[derive(Serialize, sqlx::FromRow)]
struct CanonRow { id: i64, statement: String, status: String, source: String, ai_hidden: bool }
#[derive(Serialize, sqlx::FromRow)]
struct CharacterRow {
    id: i64, name: String, role: String, appearance: String, personality: String,
    motivation: String, flaw: String, arc: String, voice: String, relationships: String,
    /// 작가만 보는 칸 — 처음부터 AI에 보내지 않는다 (D-324).
    secret: String,
    ai_hidden: bool,
    ai_hidden_fields: Vec<String>,
    /// 이 인물이 낀 관계의 수 — 인물을 지우면 함께 사라진다고 지우기 전에 알린다 (D-326).
    relation_count: i64,
}
#[derive(Serialize, sqlx::FromRow)]
struct LoreRow { id: i64, kind: String, key: String, value: String, ai_hidden: bool }
#[derive(Serialize, sqlx::FromRow)]
struct BeatRow { id: i64, label: String, description: String, ai_hidden: bool }
/// 작가가 보는 작품 바이블 — 승인 전 캐논까지 전부. 모델에 보내는 자료는 이것이 아니라
/// [`crate::book::PromptBible`] 이다 (D-318).
#[derive(Serialize)]
pub(super) struct AuthorBible {
    canon: Vec<CanonRow>,
    characters: Vec<CharacterRow>,
    lore: Vec<LoreRow>,
    beats: Vec<BeatRow>,
}

pub(super) async fn load_author_bible(state: &AppState, id: i64) -> Result<AuthorBible> {
    Ok(AuthorBible {
        // 대기(모델 제안) 캐논을 먼저 보여준다 — 승인 전에는 프롬프트에 주입되지 않는다 (D-158).
        canon: sqlx::query_as(
            "SELECT id, statement, status, source, ai_hidden FROM book_canon WHERE project_id=$1
             ORDER BY (status = 'pending') DESC, id",
        ).bind(id).fetch_all(&state.pool).await?,
        characters: sqlx::query_as(
            "SELECT c.id, c.name, c.role, c.appearance, c.personality, c.motivation, c.flaw, c.arc, c.voice, c.relationships, c.secret, c.ai_hidden, c.ai_hidden_fields,
                    (SELECT COUNT(*) FROM book_relations r
                      WHERE r.project_id = c.project_id AND (r.from_character = c.id OR r.to_character = c.id)) AS relation_count
               FROM book_characters c WHERE c.project_id=$1 ORDER BY c.order_index, c.id").bind(id).fetch_all(&state.pool).await?,
        lore: sqlx::query_as(r#"SELECT id, kind, "key", value, ai_hidden FROM book_lore WHERE project_id=$1 ORDER BY order_index, id"#).bind(id).fetch_all(&state.pool).await?,
        beats: sqlx::query_as("SELECT id, label, description, ai_hidden FROM book_plot_beats WHERE project_id=$1 ORDER BY order_index, id").bind(id).fetch_all(&state.pool).await?,
    })
}

#[derive(Deserialize)]
pub struct BibleQuery {
    /// 관계 탭의 기준 회차(절 번호). 숫자가 아니거나 이 책의 절이 아니면 지금 쓰는 회차다.
    #[serde(default)]
    pub at: String,
}

/// GET /studio/{id}/bible — 탭 다섯: 설정 자료 · 관계 · 사건 · 복선 · AI에 보내지 않기 (D-326).
pub async fn bible_page(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
    axum::extract::Query(query): axum::extract::Query<BibleQuery>,
) -> Result<Response> {
    let bible = load_author_bible(&state, project.id).await?;
    let story = super::storyline::load_storyline(&state.pool, project.id, query.at.trim().parse().ok()).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("canon", &bible.canon);
    ctx.insert("characters", &bible.characters);
    ctx.insert("lore", &bible.lore);
    ctx.insert("beats", &bible.beats);
    // 관계·사건·복선 탭과 "AI에 보내지 않기" 탭이 함께 쓴다.
    ctx.insert("story", &story);
    ctx.insert("studio_screen", "bible");
    Ok(render(&state, "studio/bible.html", &ctx)?.into_response())
}

/// POST .../bible/canon/{item}/approve — 모델이 제안한 캐논을 승인한다 (D-158).
///
/// 승인 전에는 프롬프트에 주입되지 않는다. "삭제" 대신 "승인"을 기본 동작으로 둔 이유 —
/// 자동 승격은 오탐이 섞이므로, 사람이 한 번 읽고 통과시킨 것만 불변 설정이 되어야 한다.
pub async fn canon_approve(
    State(state): State<AppState>,
    StudioProject { .. }: StudioProject,
    Path((id, item)): Path<(i64, i64)>,
) -> Result<Redirect> {
    sqlx::query("UPDATE book_canon SET status='approved' WHERE id=$2 AND project_id=$1")
        .bind(id)
        .bind(item)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

#[derive(Deserialize)]
pub struct CanonAddForm { pub statement: String }
pub async fn canon_add(State(state): State<AppState>, StudioProject { project, .. }: StudioProject, Form(f): Form<CanonAddForm>) -> Result<Redirect> {
    let id = project.id;
    if !f.statement.trim().is_empty() {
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
    /// 없으면(옛 화면을 덮어쓴 테마) 적어 둔 비밀을 건드리지 않는다.
    #[serde(default)] pub secret: Option<String>,
}
pub async fn character_add(State(state): State<AppState>, StudioProject { project, .. }: StudioProject, Form(f): Form<CharacterAddForm>) -> Result<Redirect> {
    let id = project.id;
    if !f.name.trim().is_empty() {
        sqlx::query("INSERT INTO book_characters (project_id, name, role, appearance, personality, motivation, flaw, arc, voice, relationships, secret) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,COALESCE($11,''))")
            .bind(id).bind(f.name.trim()).bind(f.role.trim()).bind(f.appearance.trim()).bind(f.personality.trim())
            .bind(f.motivation.trim()).bind(f.flaw.trim()).bind(f.arc.trim()).bind(f.voice.trim()).bind(f.relationships.trim())
            .bind(f.secret.as_deref().map(str::trim))
            .execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

#[derive(Deserialize)]
pub struct LoreAddForm { #[serde(default)] pub kind: String, pub key: String, #[serde(default)] pub value: String }
pub async fn lore_add(State(state): State<AppState>, StudioProject { project, .. }: StudioProject, Form(f): Form<LoreAddForm>) -> Result<Redirect> {
    let id = project.id;
    if !f.key.trim().is_empty() {
        let kind = if f.kind.trim().is_empty() { "setting" } else { f.kind.trim() };
        sqlx::query(r#"INSERT INTO book_lore (project_id, kind, "key", value) VALUES ($1,$2,$3,$4)"#).bind(id).bind(kind).bind(f.key.trim()).bind(f.value.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

#[derive(Deserialize)]
pub struct BeatAddForm { pub label: String, #[serde(default)] pub description: String }
pub async fn beat_add(State(state): State<AppState>, StudioProject { project, .. }: StudioProject, Form(f): Form<BeatAddForm>) -> Result<Redirect> {
    let id = project.id;
    if !f.label.trim().is_empty() {
        // 새 비트는 맨 끝 순서로
        sqlx::query("INSERT INTO book_plot_beats (project_id, label, description, order_index) VALUES ($1,$2,$3, COALESCE((SELECT MAX(order_index)+1 FROM book_plot_beats WHERE project_id=$1),0))")
            .bind(id).bind(f.label.trim()).bind(f.description.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

// ── 바이블 항목 수정 (D-107 후속) — add와 같은 폼 구조, 행별 펼침 편집에서 제출 ──

/// POST /studio/{id}/bible/canon/{item} — 캐논 문장 수정(source·locked는 불변).
pub async fn canon_update(State(state): State<AppState>, StudioProject { .. }: StudioProject, Path((id, item)): Path<(i64, i64)>, Form(f): Form<CanonAddForm>) -> Result<Redirect> {
    if !f.statement.trim().is_empty() {
        sqlx::query("UPDATE book_canon SET statement=$3 WHERE id=$2 AND project_id=$1")
            .bind(id).bind(item).bind(f.statement.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// POST /studio/{id}/bible/character/{item} — 캐릭터 전 필드 수정.
pub async fn character_update(State(state): State<AppState>, StudioProject { .. }: StudioProject, Path((id, item)): Path<(i64, i64)>, Form(f): Form<CharacterAddForm>) -> Result<Redirect> {
    if !f.name.trim().is_empty() {
        sqlx::query("UPDATE book_characters SET name=$3, role=$4, appearance=$5, personality=$6, motivation=$7, flaw=$8, arc=$9, voice=$10, relationships=$11, secret=COALESCE($12, secret) WHERE id=$2 AND project_id=$1")
            .bind(id).bind(item).bind(f.name.trim()).bind(f.role.trim()).bind(f.appearance.trim()).bind(f.personality.trim())
            .bind(f.motivation.trim()).bind(f.flaw.trim()).bind(f.arc.trim()).bind(f.voice.trim()).bind(f.relationships.trim())
            .bind(f.secret.as_deref().map(str::trim))
            .execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// POST /studio/{id}/bible/lore/{item} — 세계관 항목 수정.
pub async fn lore_update(State(state): State<AppState>, StudioProject { .. }: StudioProject, Path((id, item)): Path<(i64, i64)>, Form(f): Form<LoreAddForm>) -> Result<Redirect> {
    if !f.key.trim().is_empty() {
        let kind = if f.kind.trim().is_empty() { "setting" } else { f.kind.trim() };
        sqlx::query(r#"UPDATE book_lore SET kind=$3, "key"=$4, value=$5 WHERE id=$2 AND project_id=$1"#)
            .bind(id).bind(item).bind(kind).bind(f.key.trim()).bind(f.value.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// POST /studio/{id}/bible/beat/{item} — 플롯 비트 수정(순서는 불변).
pub async fn beat_update(State(state): State<AppState>, StudioProject { .. }: StudioProject, Path((id, item)): Path<(i64, i64)>, Form(f): Form<BeatAddForm>) -> Result<Redirect> {
    if !f.label.trim().is_empty() {
        sqlx::query("UPDATE book_plot_beats SET label=$3, description=$4 WHERE id=$2 AND project_id=$1")
            .bind(id).bind(item).bind(f.label.trim()).bind(f.description.trim()).execute(&state.pool).await?;
    }
    Ok(Redirect::to(&format!("/studio/{id}/bible")))
}

/// 바이블 항목 삭제 — 종류(table)를 경로로 받아 공통 처리.
pub async fn bible_delete(State(state): State<AppState>, StudioProject { .. }: StudioProject, Path((id, kind, item)): Path<(i64, String, i64)>) -> Result<Redirect> {
    let table = match kind.as_str() {
        "canon" => "book_canon",
        "character" => "book_characters",
        "lore" => "book_lore",
        "beat" => "book_plot_beats",
        "relation" => "book_relations",
        "event" => "book_events",
        _ => return Ok(Redirect::to(&format!("/studio/{id}/bible"))),
    };
    sqlx::query(&format!("DELETE FROM {table} WHERE id=$1 AND project_id=$2")).bind(item).bind(id).execute(&state.pool).await?;
    // 지운 것이 있던 탭으로 돌아간다.
    let tab = match kind.as_str() {
        "relation" => "#relations",
        "event" => "#events",
        _ => "",
    };
    Ok(Redirect::to(&format!("/studio/{id}/bible{tab}")))
}

#[derive(Deserialize)]
pub struct VisibilityForm {
    /// "1" 이면 AI에 보내지 않는다.
    #[serde(default)]
    pub hidden: String,
    /// 인물의 칸 하나만 바꿀 때 그 칸 이름. 비우면 항목 전체.
    #[serde(default)]
    pub field: String,
}

/// POST /studio/{id}/bible/{kind}/{item}/visibility — 설정 자료를 AI에 보낼지 (D-324).
///
/// 화면의 스위치가 fetch 로 부른다 — 답은 항상 JSON 이다. 숨기는 쪽으로 **실제로 바뀌었을 때만**
/// 책에 그때를 적고, 비평에서 나와 아직 돌지 않은 퇴고를 거둔다: 비평은 모델이 쓴 글이라 방금 숨긴
/// 내용을 담고 있을 수 있고, 그대로 두면 퇴고 지시문으로 모델에 다시 간다.
pub async fn bible_visibility(
    State(state): State<AppState>,
    session: Session,
    Path((id, kind, item)): Path<(i64, String, i64)>,
    Form(form): Form<VisibilityForm>,
) -> Result<Response> {
    use axum::http::StatusCode;
    let answer = |code: StatusCode, body: serde_json::Value| (code, axum::Json(body)).into_response();
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(answer(StatusCode::FORBIDDEN, serde_json::json!({"error": "auth"})));
    }
    let table = match kind.as_str() {
        "canon" => "book_canon",
        "character" => "book_characters",
        "lore" => "book_lore",
        "beat" => "book_plot_beats",
        "thread" => "book_threads",
        "relation" => "book_relations",
        "event" => "book_events",
        _ => return Ok(answer(StatusCode::NOT_FOUND, serde_json::json!({"error": "not_found"}))),
    };
    let field = form.field.trim();
    // 칸 이름은 정해 둔 것만 받는다 — 이름(name)은 없다. 이름을 숨기려면 인물 전체를 숨긴다.
    if !field.is_empty() && (kind != "character" || !crate::book::CHARACTER_FIELDS.contains(&field)) {
        return Ok(answer(StatusCode::BAD_REQUEST, serde_json::json!({"error": "field"})));
    }
    // `1`·`0` 만 받는다 — 칸이 빠졌거나 다른 값일 때 "보냄"으로 읽으면 숨긴 것이 풀린다.
    let hidden = match form.hidden.as_str() {
        "1" => true,
        "0" => false,
        _ => return Ok(answer(StatusCode::BAD_REQUEST, serde_json::json!({"error": "hidden"}))),
    };
    let mut tx = state.pool.begin().await?;
    // 바꾸기 전 값을 잠근 채 읽어, 두 번 누른 것과 처음 누른 것을 가른다.
    let changed: Option<bool> = if field.is_empty() {
        sqlx::query_scalar(&format!(
            "UPDATE {table} t SET ai_hidden=$3
               FROM (SELECT id, ai_hidden AS was FROM {table} WHERE id=$1 AND project_id=$2 FOR UPDATE) o
              WHERE t.id=o.id RETURNING o.was <> $3"
        ))
        .bind(item)
        .bind(id)
        .bind(hidden)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar(
            "UPDATE book_characters t
                SET ai_hidden_fields = CASE WHEN NOT $3 THEN array_remove(t.ai_hidden_fields, $4)
                                            WHEN o.was THEN t.ai_hidden_fields
                                            ELSE array_append(t.ai_hidden_fields, $4) END
               FROM (SELECT id, $4 = ANY(ai_hidden_fields) AS was FROM book_characters
                      WHERE id=$1 AND project_id=$2 FOR UPDATE) o
              WHERE t.id=o.id RETURNING o.was <> $3",
        )
        .bind(item)
        .bind(id)
        .bind(hidden)
        .bind(field)
        .fetch_optional(&mut *tx)
        .await?
    };
    let Some(changed) = changed else {
        return Ok(answer(StatusCode::NOT_FOUND, serde_json::json!({"error": "not_found"})));
    };
    let mut critiques_stale = false;
    let mut dropped_reviews = 0;
    if hidden && changed {
        // 순번을 올린다. 비평과 비평에서 나온 퇴고는 만들어질 때의 순번을 지니므로, 이 커밋보다 먼저
        // 설정을 읽은 것은 모두 옛 순번이다 — 시각으로 견주면 커밋 전에 읽은 비평을 놓친다.
        sqlx::query("UPDATE book_projects SET ai_hidden_seq=ai_hidden_seq+1, ai_hidden_at=clock_timestamp() WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        // 기다리던 비평 퇴고는 여기서 거둔다(지우지 않고 까닭을 남긴다). 돌던 것이 다시 대기로 오면 워커가 버린다.
        dropped_reviews = sqlx::query(
            "UPDATE book_jobs SET status='failed', last_error=$2
              WHERE project_id=$1 AND kind='review' AND status='pending' AND directive_origin='model'",
        )
        .bind(id)
        .bind(crate::book::REVIEW_DROPPED_HIDDEN)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        critiques_stale = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM book_critiques WHERE project_id=$1)")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(answer(StatusCode::OK, serde_json::json!({"ok": true, "hidden": hidden, "critiques_stale": critiques_stale, "dropped_reviews": dropped_reviews})))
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
    // 여기도 `StudioProject` 추출기를 쓰지 않는다 (D-231) — 이 응답은 폼 위의 JS 가
    // `r.json()` 으로 읽고 `d.error` 로 분기하는 계약이다(`bible.html`/`plan.html`).
    // 리다이렉트를 돌려주면 파싱이 깨져 버튼이 눌린 채로 멎는다.
    let Some((user, project)) = guard_project(&state, &session, id).await? else {
        return Ok(axum::Json(serde_json::json!({"error":"auth"})).into_response());
    };
    let target = form.target.trim();
    // 카테고리별 기존 항목 한 줄 요약(중복 회피용).
    let bible = crate::book::PromptBible::load(&state.pool, id).await?;
    let Some(existing) = bible.existing(target) else {
        return Ok(axum::Json(serde_json::json!({"error":"target"})).into_response());
    };
    let Some(preset) = studio_preset_opt(&state, "planner").await else {
        return Ok(axum::Json(serde_json::json!({"error":"ai"})).into_response());
    };
    let writer = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산
    let kind_label = if project.kind == "nonfiction" { "논픽션" } else { "소설" };
    // 캐논은 항상 컨텍스트로 — 제안이 확정 설정과 모순되지 않게, 추출 모드에선 원재료(D-107 후속).
    // (target이 canon일 땐 existing이 이미 캐논이라 중복 주입하지 않는다.)
    let canon: &[String] = if target == "canon" { &[] } else { bible.canon() };
    let ctx = crate::book::SuggestCtx {
        kind_label,
        title: &project.title,
        genre: &project.genre,
        logline: &project.logline,
        synopsis: &project.synopsis,
        tone: &project.tone,
        seed: &project.seed,
        canon,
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
            match v.get("items").cloned().unwrap_or(v) {
                // 숨긴 항목과 이름이 같은 제안은 여기서 뺀다 — 모델은 그 이름을 모른다 (D-324).
                serde_json::Value::Array(items) => {
                    Ok(axum::Json(serde_json::json!({"items": bible.without_hidden(target, items)})).into_response())
                }
                _ => Ok(axum::Json(serde_json::json!({"error":"parse"})).into_response()),
            }
        }
        Err(_) => Ok(axum::Json(serde_json::json!({"error":"fail"})).into_response()),
    }
}

// ── /studio/{id}/report — 전체 일관성 리포트 (D-070 §10) ──────────
pub async fn report_page(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
) -> Result<Response> {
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
    StudioProject { user, project }: StudioProject,
) -> Result<Response> {
    let id = project.id;
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let report: String = match studio_preset_opt(&state, "planner").await {
        None => crate::i18n::translate(&ui, "st.banner.report_no_model"),
        Some(preset) => {
            let writer = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산
            let bible = crate::book::PromptBible::load(&state.pool, id).await?;
            // 장별 요약(장 제목 + 절 요약)
            let nodes: Vec<(String, String, String, String)> = sqlx::query_as(
                "SELECT kind, title, summary, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
            ).bind(id).fetch_all(&state.pool).await?;
            let mut outline = String::new();
            for (kind, t, s, content) in &nodes {
                let s = crate::book::summary_or_excerpt(s, content);
                if kind == "chapter" {
                    outline.push_str(&format!("\n# {}\n", t.trim()));
                } else if !s.is_empty() {
                    outline.push_str(&format!("- {}: {s}\n", t.trim()));
                }
            }
            let (system, prompt) = crate::book::build_report_prompt(bible.canon(), &bible.character_notes(), &bible.open_threads(), &outline);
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
    // 여기도 `StudioProject` 추출기를 쓰지 않는다 (D-231) — 이 응답은 폼 위의 JS 가
    // `r.json()` 으로 읽고 `d.error` 로 분기하는 계약이다(`bible.html`/`plan.html`).
    // 리다이렉트를 돌려주면 파싱이 깨져 버튼이 눌린 채로 멎는다.
    let Some((user, project)) = guard_project(&state, &session, id).await? else {
        return Ok(axum::Json(serde_json::json!({"error":"auth"})).into_response());
    };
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
/// 복선 탭의 주소 — 복선을 고친 뒤 돌아갈 곳.
fn threads_tab(id: i64) -> String {
    format!("/studio/{id}/bible#threads")
}

/// GET /studio/{id}/threads — 옛 "복선 추적" 화면의 주소. 작품 바이블의 복선 탭으로 보낸다 (D-326).
///
/// 화면은 합쳤지만 주소는 남긴다 — 책갈피와 다른 글에 적어 둔 링크가 깨지지 않게.
pub async fn threads_page(StudioProject { project, .. }: StudioProject) -> Redirect {
    Redirect::to(&threads_tab(project.id))
}

#[derive(Deserialize)]
pub struct ThreadAddForm {
    pub label: String,
    #[serde(default, deserialize_with = "super::outline::empty_string_as_none")]
    pub planted_node: Option<i64>,
    /// 거두기로 한 회차 (D-326). 없어도 된다.
    #[serde(default, deserialize_with = "super::outline::empty_string_as_none")]
    pub due_node: Option<i64>,
}

pub async fn thread_add(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
    Form(form): Form<ThreadAddForm>,
) -> Result<Response> {
    let id = project.id;
    // 심기도 전에 거둘 수는 없다 — 넣자마자 "지남"이 된다. 화면의 폼도 막지만 여기서도 받지 않는다.
    if super::storyline::due_before_planted(&state.pool, id, form.due_node, form.planted_node).await? {
        return Ok(axum::http::StatusCode::BAD_REQUEST.into_response());
    }
    if !form.label.trim().is_empty() {
        // 절 번호는 폼에서 온다 — 이 책의 절이 아니면 비워 둔다.
        sqlx::query(
            "INSERT INTO book_threads (project_id, label, planted_node, due_node, status)
             VALUES ($1,$2,(SELECT id FROM book_nodes WHERE id=$3 AND project_id=$1 AND kind='section'),
                     (SELECT id FROM book_nodes WHERE id=$4 AND project_id=$1 AND kind='section'),'open')",
        )
            .bind(id).bind(form.label.trim()).bind(form.planted_node).bind(form.due_node)
            .execute(&state.pool).await?;
    }
    Ok(Redirect::to(&threads_tab(id)).into_response())
}

#[derive(Deserialize)]
pub struct ThreadResolveForm {
    #[serde(default, deserialize_with = "super::outline::empty_string_as_none")]
    pub resolved_node: Option<i64>,
}

pub async fn thread_resolve(
    State(state): State<AppState>,
    Path((id, tid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
    Form(form): Form<ThreadResolveForm>,
) -> Result<Redirect> {
    // 회차를 고르지 않고 "거둠"만 누르면 언제나 지금 쓰는 회차에서 거둔 것으로 적는다 (D-326).
    // 거두기로 한 회차로 적지 않는다 — 지난 복선은 그 회차에서 거두지 못한 것이고, 아직 쓰지 않은 회차로 적으면
    // "완료 보존 초기화"가 그 회차를 비울 때 이미 거둔 복선이 다시 열린다.
    let node = match form.resolved_node {
        Some(node) => Some(node),
        None => {
            let (episodes, current) = super::storyline::load_episodes(&state.pool, id).await?;
            current.map(|i| episodes[i].id)
        }
    };
    sqlx::query(
        "UPDATE book_threads SET status='resolved',
                resolved_node=(SELECT id FROM book_nodes WHERE id=$3 AND project_id=$1 AND kind='section')
          WHERE id=$2 AND project_id=$1",
    )
        .bind(id).bind(tid).bind(node)
        .execute(&state.pool).await?;
    Ok(Redirect::to(&threads_tab(id)))
}

pub async fn thread_reopen(
    State(state): State<AppState>,
    Path((id, tid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
) -> Result<Redirect> {
    sqlx::query("UPDATE book_threads SET status='open', resolved_node=NULL WHERE id=$2 AND project_id=$1")
        .bind(id).bind(tid).execute(&state.pool).await?;
    Ok(Redirect::to(&threads_tab(id)))
}

pub async fn thread_delete(
    State(state): State<AppState>,
    Path((id, tid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM book_threads WHERE id=$2 AND project_id=$1")
        .bind(id).bind(tid).execute(&state.pool).await?;
    Ok(Redirect::to(&threads_tab(id)))
}

