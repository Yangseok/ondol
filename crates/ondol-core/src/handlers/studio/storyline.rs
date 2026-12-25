//! 작품 바이블의 관계·사건·복선 탭 (D-326) — 회차에 따라 달라지는 설정.
//!
//! 여기서 읽는 것은 **작가가 보는 화면**이다. 숨긴 항목과 뒤 회차의 것도 모두 보인다.
//! 모델에 보낼 관계·사건은 [`crate::book::PromptBible`] 에서만 나온다 (D-318).
//!
//! 저장은 화면의 옆 패널이 fetch 로 부른다 — 답은 항상 JSON 이고, 틀린 까닭은 코드로 준다
//! (`label`·`title`·`long`·`same`·`character`·`dup`·`node`·`early`·`dir`). 문구는 화면이 번역한다.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::guard_project;
use crate::domain::storyline::{current_episode, effective_relations, event_visible, thread_overdue, Start};
use crate::error::Result;
use crate::AppState;

fn answer(code: StatusCode, body: serde_json::Value) -> Response {
    (code, axum::Json(body)).into_response()
}
fn refuse(error: &str) -> Response {
    answer(StatusCode::BAD_REQUEST, serde_json::json!({ "error": error }))
}
fn forbidden() -> Response {
    answer(StatusCode::FORBIDDEN, serde_json::json!({"error": "auth"}))
}
fn not_found() -> Response {
    answer(StatusCode::NOT_FOUND, serde_json::json!({"error": "not_found"}))
}

/// 폼의 번호 칸 — 비었거나 0 이면 "고르지 않음"이고, 숫자가 아니면 없는 번호(-1)로 읽는다.
fn picked(raw: &str) -> Option<i64> {
    match raw.trim() {
        "" | "0" => None,
        s => Some(s.parse().unwrap_or(-1)),
    }
}

/// 이 책의 절인가 — 폼에서 온 회차 번호는 늘 이것으로 확인한다. 남의 책 절과 장(章)은 아니다.
async fn is_section(pool: &sqlx::PgPool, project_id: i64, node_id: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='section')")
        .bind(node_id)
        .bind(project_id)
        .fetch_one(pool)
        .await
}

/// 글자 상한 — 화면의 입력 칸(`maxlength`)과 같다. 관계·사건은 회차마다 모델에 가는 글이라 끝없이 길면 안 된다.
const LABEL_MAX: usize = 200;
const NOTE_MAX: usize = 500;
const STORY_TIME_MAX: usize = 100;

/// 보낸 칸이 상한보다 긴가 — 글자 수로 센다. 안 보낸 칸은 길지 않다.
fn too_long(text: Option<&str>, max: usize) -> bool {
    text.is_some_and(|s| s.trim().chars().count() > max)
}

/// 거둘 회차가 심은 회차보다 앞인가. 둘 중 하나라도 없거나 이 책의 절이 아니면 아니다.
pub(super) async fn due_before_planted(pool: &sqlx::PgPool, project_id: i64, due: Option<i64>, planted: Option<i64>) -> sqlx::Result<bool> {
    let (Some(due), Some(planted)) = (due, planted) else { return Ok(false) };
    let early: Option<bool> = sqlx::query_scalar(
        "SELECT (d.order_index, d.id) < (p.order_index, p.id) FROM book_nodes d, book_nodes p
          WHERE d.id=$2 AND p.id=$3 AND d.project_id=$1 AND p.project_id=$1 AND d.kind='section' AND p.kind='section'",
    )
    .bind(project_id)
    .bind(due)
    .bind(planted)
    .fetch_optional(pool)
    .await?;
    Ok(early.unwrap_or(false))
}

/// 유일 제약에 걸렸는가 — 같은 두 사람·같은 시작의 관계가 이미 있다.
fn is_duplicate(e: &sqlx::Error) -> bool {
    e.as_database_error().is_some_and(|d| d.is_unique_violation())
}

// ── 화면용 조회 ─────────────────────────────────────────────────────────────

/// 회차 하나 — `no` 는 책에서 몇 번째 절인가(1부터).
#[derive(Serialize, Clone)]
pub(super) struct Episode {
    pub id: i64,
    pub no: i64,
    pub title: String,
    #[serde(skip)]
    pub order: i64,
}

#[derive(Serialize)]
struct RelationStep {
    id: i64,
    label: String,
    note: String,
    /// now(기준 회차의 관계) · past(그 전의 것) · later(아직 시작 전) · lost(시작 회차가 지워짐)
    state: &'static str,
    /// 시작 회차 번호. 처음부터면 0, 자리를 잃었으면 없다.
    start_no: Option<i64>,
    start_node: Option<i64>,
    ai_hidden: bool,
}

#[derive(Serialize)]
struct RelationPair {
    from_id: i64,
    to_id: i64,
    from_name: String,
    to_name: String,
    steps: Vec<RelationStep>,
}

#[derive(Serialize)]
struct EventView {
    id: i64,
    title: String,
    note: String,
    story_time: String,
    /// shown(지금 쓰는 회차까지 나옴) · later(뒤 회차에 나옴) · lost(나오는 회차가 지워짐)
    state: &'static str,
    episode_no: Option<i64>,
    /// 나오는 회차의 절 번호 — 고치는 폼이 지금 값을 채운다.
    node_id: Option<i64>,
    ai_hidden: bool,
}

#[derive(Serialize)]
struct ThreadView {
    id: i64,
    label: String,
    open: bool,
    planted_no: Option<i64>,
    resolved_no: Option<i64>,
    /// 거둔 회차의 절 번호 — 거둔 회차를 고르는 칸이 쓴다.
    resolved_node: Option<i64>,
    due_node: Option<i64>,
    due_no: Option<i64>,
    /// 거둘 회차로 고를 수 있는 가장 앞 회차 — 심은 회차부터다.
    from_no: i64,
    ai_hidden: bool,
}

#[derive(Serialize, Default)]
struct ThreadGroups {
    late: Vec<ThreadView>,
    now: Vec<ThreadView>,
    rest: Vec<ThreadView>,
    done: Vec<ThreadView>,
}

/// 관계·사건·복선 탭이 그릴 것 전부.
#[derive(Serialize)]
pub(super) struct Storyline {
    episodes: Vec<Episode>,
    /// 지금 쓰는 회차 — 앞에서부터 다 쓴 회차가 이어진 마지막 회차.
    current: Option<Episode>,
    /// 관계 탭의 기준 회차. 고르지 않으면 지금 쓰는 회차다.
    at: Option<Episode>,
    pairs: Vec<RelationPair>,
    events: Vec<EventView>,
    threads: ThreadGroups,
    /// 복선 전부, 적은 순서대로 — "AI에 보내지 않기" 탭이 쓴다.
    thread_list: Vec<ThreadName>,
}

#[derive(Serialize)]
struct ThreadName {
    id: i64,
    label: String,
    ai_hidden: bool,
}

/// 회차들과 지금 쓰는 회차의 자리.
///
/// "쓴 회차"는 글이 있는 완성 회차다. 앞 회차를 고쳐 "다시 봐야 함"(`stale`)이 된 회차도 글이 있으니 쓴 회차로 센다 —
/// 그러지 않으면 앞 회차를 고칠 때마다 지금 쓰는 회차가 뒤로 돌아가 지난 복선이 남은 복선으로 보인다.
pub(super) async fn load_episodes(pool: &sqlx::PgPool, project_id: i64) -> Result<(Vec<Episode>, Option<usize>)> {
    let rows: Vec<(i64, String, i64, bool)> = sqlx::query_as(
        "SELECT id, title, order_index, (status = ANY($2) OR status = 'stale') AND content <> '' FROM book_nodes
          WHERE project_id=$1 AND kind='section' ORDER BY order_index, id",
    )
    .bind(project_id)
    .bind(crate::book::COMPLETE_STATUSES)
    .fetch_all(pool)
    .await?;
    let done: Vec<bool> = rows.iter().map(|r| r.3).collect();
    let episodes =
        rows.into_iter().enumerate().map(|(i, (id, title, order, _))| Episode { id, no: i as i64 + 1, title, order }).collect();
    Ok((episodes, current_episode(&done)))
}

/// `at` 은 주소의 `?at=` — 이 책의 절이 아니면 무시하고 지금 쓰는 회차를 기준으로 삼는다.
pub(super) async fn load_storyline(pool: &sqlx::PgPool, project_id: i64, at: Option<i64>) -> Result<Storyline> {
    let (episodes, current) = load_episodes(pool, project_id).await?;
    let current = current.map(|i| episodes[i].clone());
    let at = at.and_then(|id| episodes.iter().find(|e| e.id == id).cloned()).or_else(|| current.clone());
    let episode_of = |node: Option<i64>| node.and_then(|id| episodes.iter().find(|e| e.id == id));

    // 관계 — 두 사람마다 한 묶음, 묶음 안에서는 시작 순서대로.
    #[derive(sqlx::FromRow)]
    struct RelationRow {
        id: i64,
        from_id: i64,
        to_id: i64,
        from_name: String,
        to_name: String,
        label: String,
        note: String,
        from_start: bool,
        from_node: Option<i64>,
        ai_hidden: bool,
    }
    let rows: Vec<RelationRow> = sqlx::query_as(
        "SELECT r.id, r.from_character AS from_id, r.to_character AS to_id, a.name AS from_name, b.name AS to_name,
                r.label, r.note, r.from_start, r.from_node, r.ai_hidden
           FROM book_relations r
           JOIN book_characters a ON a.id = r.from_character
           JOIN book_characters b ON b.id = r.to_character
          WHERE r.project_id=$1 ORDER BY r.id",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let starts: Vec<(i64, i64, Start)> = rows
        .iter()
        .map(|r| (r.from_id, r.to_id, Start::from_row(r.from_start, episode_of(r.from_node).map(|e| e.order))))
        .collect();
    // 회차가 하나도 없으면 "처음부터"의 관계만 있을 수 있다 — 그것이 지금의 관계다.
    let at_order = at.as_ref().map_or(i64::MIN, |e| e.order);
    let in_effect = effective_relations(&starts, at_order);
    let mut pairs: Vec<RelationPair> = Vec::new();
    for (i, r) in rows.into_iter().enumerate() {
        let start = starts[i].2;
        let step = RelationStep {
            id: r.id,
            label: r.label,
            note: r.note,
            state: match start {
                Start::Lost => "lost",
                _ if in_effect.contains(&i) => "now",
                s if s.started_by(at_order) => "past",
                _ => "later",
            },
            start_no: match start {
                Start::Beginning => Some(0),
                Start::At(_) => episode_of(r.from_node).map(|e| e.no),
                Start::Lost => None,
            },
            start_node: r.from_node,
            ai_hidden: r.ai_hidden,
        };
        match pairs.iter_mut().find(|p| (p.from_id, p.to_id) == (r.from_id, r.to_id)) {
            Some(pair) => pair.steps.push(step),
            None => pairs.push(RelationPair { from_id: r.from_id, to_id: r.to_id, from_name: r.from_name, to_name: r.to_name, steps: vec![step] }),
        }
    }
    for pair in &mut pairs {
        // 자리를 잃은 것은 맨 뒤에 둔다 — 어디에도 속하지 않는다.
        pair.steps.sort_by_key(|s| (s.start_no.is_none(), s.start_no));
    }

    let now_order = current.as_ref().map_or(i64::MIN, |e| e.order);
    let rows: Vec<(i64, String, String, String, Option<i64>, bool)> = sqlx::query_as(
        "SELECT id, title, note, story_time, node_id, ai_hidden FROM book_events
          WHERE project_id=$1 ORDER BY story_order, id",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let events = rows
        .into_iter()
        .map(|(id, title, note, story_time, node_id, ai_hidden)| {
            let episode = episode_of(node_id);
            EventView {
                id,
                title,
                note,
                story_time,
                state: match episode {
                    None => "lost",
                    Some(e) if event_visible(Some(e.order), now_order) => "shown",
                    Some(_) => "later",
                },
                episode_no: episode.map(|e| e.no),
                node_id: episode.map(|e| e.id),
                ai_hidden,
            }
        })
        .collect();

    #[derive(sqlx::FromRow)]
    struct ThreadRow {
        id: i64,
        label: String,
        status: String,
        planted_node: Option<i64>,
        resolved_node: Option<i64>,
        due_node: Option<i64>,
        ai_hidden: bool,
    }
    let rows: Vec<ThreadRow> = sqlx::query_as(
        "SELECT id, label, status, planted_node, resolved_node, due_node, ai_hidden FROM book_threads
          WHERE project_id=$1 ORDER BY id",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let thread_list = rows.iter().map(|r| ThreadName { id: r.id, label: r.label.clone(), ai_hidden: r.ai_hidden }).collect();
    let mut threads = ThreadGroups::default();
    for ThreadRow { id, label, status, planted_node: planted, resolved_node: resolved, due_node: due, ai_hidden } in rows {
        let open = status == "open";
        // 남의 책 절 번호가 들어 있어도 회차로 치지 않는다 — 이 책의 회차 목록에서만 찾는다.
        let due_episode = episode_of(due);
        let view = ThreadView {
            id,
            label,
            open,
            planted_no: episode_of(planted).map(|e| e.no),
            resolved_no: episode_of(resolved).map(|e| e.no),
            resolved_node: episode_of(resolved).map(|e| e.id),
            due_node: due_episode.map(|e| e.id),
            due_no: due_episode.map(|e| e.no),
            from_no: episode_of(planted).map_or(1, |e| e.no),
            ai_hidden,
        };
        let group = if !open {
            &mut threads.done
        } else if thread_overdue(true, due_episode.map(|e| e.order), now_order) {
            &mut threads.late
        } else if due_episode.is_some() && due_episode.map(|e| e.id) == current.as_ref().map(|e| e.id) {
            &mut threads.now
        } else {
            &mut threads.rest
        };
        group.push(view);
    }
    Ok(Storyline { episodes, current, at, pairs, events, threads, thread_list })
}

// ── 관계 ───────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct RelationForm {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    /// 고칠 때는 보낸 칸만 바꾼다.
    pub label: Option<String>,
    pub note: Option<String>,
    /// 시작 회차의 절 번호. 비었거나 0 이면 처음부터.
    pub start: Option<String>,
}

/// POST /studio/{id}/bible/relation/add — 누가 누구를 어떻게 여기는가, 언제부터.
pub async fn relation_add(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<RelationForm>,
) -> Result<Response> {
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(forbidden());
    }
    let label = form.label.as_deref().unwrap_or("").trim();
    if label.is_empty() {
        return Ok(refuse("label"));
    }
    if too_long(Some(label), LABEL_MAX) || too_long(form.note.as_deref(), NOTE_MAX) {
        return Ok(refuse("long"));
    }
    // 두 인물 모두 이 책의 인물이어야 한다 — 다른 책의 인물 번호를 섞어 보내도 받지 않는다.
    let (Some(from), Some(to)) = (picked(&form.from), picked(&form.to)) else {
        return Ok(refuse("character"));
    };
    let mine: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM book_characters WHERE project_id=$1 AND id = ANY($2)")
        .bind(id)
        .bind(vec![from, to])
        .fetch_one(&state.pool)
        .await?;
    if from == to {
        return Ok(refuse(if mine == 1 { "same" } else { "character" }));
    }
    if mine != 2 {
        return Ok(refuse("character"));
    }
    let start = picked(form.start.as_deref().unwrap_or(""));
    if let Some(node) = start {
        if !is_section(&state.pool, id, node).await? {
            return Ok(refuse("node"));
        }
    }
    let made = sqlx::query_scalar::<_, i64>(
        "INSERT INTO book_relations (project_id, from_character, to_character, label, note, from_start, from_node)
         VALUES ($1,$2,$3,$4,$5,$6 IS NULL,$6) RETURNING id",
    )
    .bind(id)
    .bind(from)
    .bind(to)
    .bind(label)
    .bind(form.note.as_deref().unwrap_or("").trim())
    .bind(start)
    .fetch_one(&state.pool)
    .await;
    match made {
        Ok(rid) => Ok(answer(StatusCode::OK, serde_json::json!({"ok": true, "id": rid}))),
        Err(e) if is_duplicate(&e) => Ok(refuse("dup")),
        Err(e) => Err(e.into()),
    }
}

/// POST /studio/{id}/bible/relation/{item} — 관계의 말·덧붙임·시작 회차를 고친다. 누가·누구를은 바꾸지 않는다.
///
/// 시작 회차만 보내면 "시작 회차 고르기"다 — 자리를 잃은 관계에 자리를 다시 준다.
pub async fn relation_update(
    State(state): State<AppState>,
    session: Session,
    Path((id, item)): Path<(i64, i64)>,
    Form(form): Form<RelationForm>,
) -> Result<Response> {
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(forbidden());
    }
    let label = form.label.as_deref().map(str::trim);
    if label == Some("") {
        return Ok(refuse("label"));
    }
    if too_long(label, LABEL_MAX) || too_long(form.note.as_deref(), NOTE_MAX) {
        return Ok(refuse("long"));
    }
    let start = form.start.as_deref().map(picked);
    if let Some(Some(node)) = start {
        if !is_section(&state.pool, id, node).await? {
            return Ok(refuse("node"));
        }
    }
    // `$5` 는 시작을 바꾸는가, `$6` 은 새 시작 회차(없으면 처음부터).
    let changed = sqlx::query(
        "UPDATE book_relations
            SET label = COALESCE($3, label), note = COALESCE($4, note),
                from_start = CASE WHEN $5 THEN $6 IS NULL ELSE from_start END,
                from_node  = CASE WHEN $5 THEN $6 ELSE from_node END
          WHERE id=$2 AND project_id=$1",
    )
    .bind(id)
    .bind(item)
    .bind(label)
    .bind(form.note.as_deref().map(str::trim))
    .bind(start.is_some())
    .bind(start.flatten())
    .execute(&state.pool)
    .await;
    match changed {
        Ok(done) if done.rows_affected() == 0 => Ok(not_found()),
        Ok(_) => Ok(answer(StatusCode::OK, serde_json::json!({"ok": true}))),
        Err(e) if is_duplicate(&e) => Ok(refuse("dup")),
        Err(e) => Err(e.into()),
    }
}

// ── 사건 ───────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct EventForm {
    pub title: Option<String>,
    pub note: Option<String>,
    pub story_time: Option<String>,
    /// 이 사건이 나오는 회차의 절 번호.
    pub node: Option<String>,
}

/// POST /studio/{id}/bible/event/add — 맨 뒤에 넣는다. 차례는 목록에서 옮긴다.
pub async fn event_add(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<EventForm>,
) -> Result<Response> {
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(forbidden());
    }
    let title = form.title.as_deref().unwrap_or("").trim();
    if title.is_empty() {
        return Ok(refuse("title"));
    }
    if too_long(Some(title), LABEL_MAX) || too_long(form.note.as_deref(), NOTE_MAX) || too_long(form.story_time.as_deref(), STORY_TIME_MAX) {
        return Ok(refuse("long"));
    }
    // 나오는 회차가 없는 사건은 언제부터 모델에 보낼지 알 수 없다 — 받지 않는다.
    let Some(node) = picked(form.node.as_deref().unwrap_or("")) else {
        return Ok(refuse("node"));
    };
    if !is_section(&state.pool, id, node).await? {
        return Ok(refuse("node"));
    }
    // 가장 큰 순서의 다음(첫 사건은 0). 끝값에 닿아 있으면 같은 값으로 두고 번호순에 맡긴다(넘치지 않게).
    // LEAST 는 NULL 을 건너뛰므로 빈 책의 MAX 를 먼저 -1 로 바꾼다.
    let eid: i64 = sqlx::query_scalar(
        "INSERT INTO book_events (project_id, title, note, story_time, node_id, story_order)
         VALUES ($1,$2,$3,$4,$5, (SELECT LEAST(COALESCE(MAX(story_order), -1), 9223372036854775806) + 1
                                    FROM book_events WHERE project_id=$1))
         RETURNING id",
    )
    .bind(id)
    .bind(title)
    .bind(form.note.as_deref().unwrap_or("").trim())
    .bind(form.story_time.as_deref().unwrap_or("").trim())
    .bind(node)
    .fetch_one(&state.pool)
    .await?;
    Ok(answer(StatusCode::OK, serde_json::json!({"ok": true, "id": eid})))
}

/// POST /studio/{id}/bible/event/{item} — 보낸 칸만 고친다.
pub async fn event_update(
    State(state): State<AppState>,
    session: Session,
    Path((id, item)): Path<(i64, i64)>,
    Form(form): Form<EventForm>,
) -> Result<Response> {
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(forbidden());
    }
    let title = form.title.as_deref().map(str::trim);
    if title == Some("") {
        return Ok(refuse("title"));
    }
    if too_long(title, LABEL_MAX) || too_long(form.note.as_deref(), NOTE_MAX) || too_long(form.story_time.as_deref(), STORY_TIME_MAX) {
        return Ok(refuse("long"));
    }
    let node = match form.node.as_deref().map(picked) {
        None => None,
        Some(None) => return Ok(refuse("node")),
        Some(Some(node)) if !is_section(&state.pool, id, node).await? => return Ok(refuse("node")),
        Some(node) => node,
    };
    let done = sqlx::query(
        "UPDATE book_events
            SET title = COALESCE($3, title), note = COALESCE($4, note),
                story_time = COALESCE($5, story_time), node_id = COALESCE($6, node_id)
          WHERE id=$2 AND project_id=$1",
    )
    .bind(id)
    .bind(item)
    .bind(title)
    .bind(form.note.as_deref().map(str::trim))
    .bind(form.story_time.as_deref().map(str::trim))
    .bind(node)
    .execute(&state.pool)
    .await?;
    if done.rows_affected() == 0 {
        return Ok(not_found());
    }
    Ok(answer(StatusCode::OK, serde_json::json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct MoveForm {
    #[serde(default)]
    pub dir: String,
}

/// POST /studio/{id}/bible/event/{item}/move — 이야기 속 차례에서 한 칸 앞(`up`)·뒤(`down`)로.
///
/// 옮길 때마다 책의 사건 순서를 0 부터 다시 매긴다 — 순서가 겹쳐 있거나(옛 자료·동시 추가) 끝값에
/// 닿아 있어도 차례가 하나로 정해지고 넘치지 않는다. 책 행을 잠가 두 사람이 동시에 옮겨도 섞이지 않는다.
pub async fn event_move(
    State(state): State<AppState>,
    session: Session,
    Path((id, item)): Path<(i64, i64)>,
    Form(form): Form<MoveForm>,
) -> Result<Response> {
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(forbidden());
    }
    let step: isize = match form.dir.as_str() {
        "up" => -1,
        "down" => 1,
        _ => return Ok(refuse("dir")),
    };
    let mut tx = state.pool.begin().await?;
    sqlx::query("SELECT id FROM book_projects WHERE id=$1 FOR UPDATE").bind(id).execute(&mut *tx).await?;
    let mut order: Vec<i64> = sqlx::query_scalar("SELECT id FROM book_events WHERE project_id=$1 ORDER BY story_order, id")
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    let Some(at) = order.iter().position(|e| *e == item) else {
        return Ok(not_found());
    };
    let to = at as isize + step;
    let moved = to >= 0 && (to as usize) < order.len();
    if moved {
        order.swap(at, to as usize);
    }
    sqlx::query(
        "UPDATE book_events e SET story_order = o.pos - 1
           FROM unnest($2::bigint[]) WITH ORDINALITY AS o(id, pos)
          WHERE e.id = o.id AND e.project_id=$1 AND e.story_order <> o.pos - 1",
    )
    .bind(id)
    .bind(&order)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(answer(StatusCode::OK, serde_json::json!({"ok": true, "moved": moved})))
}

// ── 복선의 거둘 회차 ─────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct DueForm {
    #[serde(default)]
    pub due_node: String,
}

/// POST /studio/{id}/threads/{tid}/due — 거둘 회차를 정하거나(절 번호) 비운다(빈 값).
pub async fn thread_due(
    State(state): State<AppState>,
    session: Session,
    Path((id, tid)): Path<(i64, i64)>,
    Form(form): Form<DueForm>,
) -> Result<Response> {
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(forbidden());
    }
    let due = picked(&form.due_node);
    // 없는 복선이 먼저다 — 다른 책 번호 아래에서는 회차가 맞는지조차 답하지 않는다.
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM book_threads WHERE id=$1 AND project_id=$2)")
        .bind(tid)
        .bind(id)
        .fetch_one(&state.pool)
        .await?;
    if !exists {
        return Ok(not_found());
    }
    if let Some(node) = due {
        if !is_section(&state.pool, id, node).await? {
            return Ok(refuse("node"));
        }
    }
    // 심은 회차보다 앞에서 거둘 수는 없다.
    let planted: Option<i64> = sqlx::query_scalar("SELECT planted_node FROM book_threads WHERE id=$1 AND project_id=$2")
        .bind(tid)
        .bind(id)
        .fetch_one(&state.pool)
        .await?;
    if due_before_planted(&state.pool, id, due, planted).await? {
        return Ok(refuse("early"));
    }
    sqlx::query("UPDATE book_threads SET due_node=$3 WHERE id=$2 AND project_id=$1")
        .bind(id)
        .bind(tid)
        .bind(due)
        .execute(&state.pool)
        .await?;
    Ok(answer(StatusCode::OK, serde_json::json!({"ok": true, "due": due})))
}
