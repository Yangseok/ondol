//! 작업대 — 회차 상태, 하루 목표와 기록, 일정표 (D-330).
//!
//! 책은 [`StudioProject`] 로만 얻는다(스튜디오 권한 + 본인 또는 관리자의 책). 추출기는 책까지만 보므로
//! 회차 번호는 쓸 때마다 `project_id` 로 다시 확인한다.

use std::collections::{HashMap, HashSet};

use ondol_core::axum::extract::{Path, Query, State};
use ondol_core::axum::http::{header, HeaderMap};
use ondol_core::axum::response::{IntoResponse, Redirect, Response};
use ondol_core::axum::routing::{get, post};
use ondol_core::axum::{Form, Json, Router};
use ondol_core::book::{readable_for_viewer, ReaderSection};
use ondol_core::chrono::{Datelike, Duration, Months, NaiveDate, Utc};
use ondol_core::error::{AppError, Result};
use ondol_core::handlers::{page_context, render};
use ondol_core::serde_json::{json, Value};
use ondol_core::studio::{ProjectFull, StudioProject};
use ondol_core::tower_sessions::Session;
use ondol_core::{sqlx, AppState};

use crate::daily::{self, DayLog};

/// 작가가 고르는 회차 상태. 코어의 절 상태(`book_nodes.status`)와 별개의 표시라 집필과 공개에 쓰이지 않는다.
const STAGES: [&str; 4] = ["idea", "draft", "revise", "done"];
const MAX_GOAL: i64 = 1_000_000;
/// 목표를 정한 적 없을 때 입력 칸에 미리 넣어 두는 값.
const DEFAULT_GOAL: i64 = 2_000;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/desk/desk.css", get(|| asset("text/css; charset=utf-8", include_str!("../static/desk.css"))))
        .route("/desk/desk.js", get(|| asset("text/javascript; charset=utf-8", include_str!("../static/desk.js"))))
        .route("/desk/{id}", get(index))
        .route("/desk/{id}/calendar", get(calendar))
        .route("/desk/{id}/goal", post(save_goal))
        .route("/desk/{id}/section/{nid}/stage", post(save_stage))
}

/// 화면이 `?v=` 를 붙여 부르므로 오래 두어도 된다.
async fn asset(kind: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "public, max-age=86400")], body).into_response()
}

/// `fetch` 로 부른 저장에는 JSON, 폼으로 부른 저장에는 돌아갈 화면.
fn saved(headers: &HeaderMap, project_id: i64) -> Response {
    if headers.get("x-requested-with").is_some_and(|v| v == "fetch") {
        Json(json!({ "ok": true })).into_response()
    } else {
        Redirect::to(&format!("/desk/{project_id}")).into_response()
    }
}

/// POST /desk/{id}/section/{nid}/stage
async fn save_stage(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
    Path((_, node_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let stage = form.get("stage").map(String::as_str).unwrap_or_default();
    if !STAGES.contains(&stage) {
        return Err(AppError::bad_request(""));
    }
    let stored = sqlx::query(
        "INSERT INTO studio_section_stage (node_id, stage)
         SELECT id, $3 FROM book_nodes WHERE id = $1 AND project_id = $2 AND kind = 'section'
         ON CONFLICT (node_id) DO UPDATE SET stage = EXCLUDED.stage, updated_at = now()",
    )
    .bind(node_id)
    .bind(project.id)
    .bind(stage)
    .execute(&state.pool)
    .await?
    .rows_affected();
    if stored == 0 {
        return Err(AppError::not_found(""));
    }
    Ok(saved(&headers, project.id))
}

/// POST /desk/{id}/goal — 목표는 책이 아니라 쓰는 사람의 것이다.
async fn save_goal(
    State(state): State<AppState>,
    StudioProject { user, project, .. }: StudioProject,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let chars = form
        .get("chars")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|n| (1..=MAX_GOAL).contains(n))
        .ok_or_else(|| AppError::bad_request(""))?;
    sqlx::query(
        "INSERT INTO studio_goals (user_id, daily_chars) VALUES ($1, $2)
         ON CONFLICT (user_id) DO UPDATE SET daily_chars = EXCLUDED.daily_chars",
    )
    .bind(user.id)
    .bind(chars)
    .execute(&state.pool)
    .await?;
    Ok(saved(&headers, project.id))
}

/// 회차 한 줄.
type SectionRow = (i64, String, bool, i64, String, Option<String>);

/// 책의 회차, 이야기 순서대로.
async fn sections(state: &AppState, project_id: i64) -> Result<Vec<SectionRow>> {
    Ok(sqlx::query_as(
        "SELECT n.id, n.title, n.content <> '', n.char_count, n.status, s.stage
           FROM book_nodes n LEFT JOIN studio_section_stage s ON s.node_id = n.id
          WHERE n.project_id = $1 AND n.kind = 'section' ORDER BY n.order_index",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?)
}

/// 지금 독자가 읽을 수 있는 회차 — 독자 화면과 같은 판정을 쓴다.
fn public_ids(project: &ProjectFull, rows: &[SectionRow]) -> HashSet<i64> {
    if project.status != "published" {
        return HashSet::new();
    }
    let sections: Vec<ReaderSection> =
        rows.iter().map(|r| ReaderSection { id: r.0, has_body: r.2, status: r.4.clone() }).collect();
    readable_for_viewer(&sections, false, project.published_upto).into_iter().collect()
}

/// 이어 쓸 회차의 자리: 마지막으로 초안을 남긴 회차, 없으면 글이 없는 첫 회차, 그것도 없으면 마지막 회차.
async fn next_to_write(state: &AppState, project_id: i64, rows: &[SectionRow]) -> Result<Option<usize>> {
    let drafted: Option<i64> = sqlx::query_scalar(
        "SELECT d.node_id FROM book_node_drafts d JOIN book_nodes n ON n.id = d.node_id
          WHERE n.project_id = $1 AND n.kind = 'section' ORDER BY d.updated_at DESC LIMIT 1",
    )
    .bind(project_id)
    .fetch_optional(&state.pool)
    .await?;
    Ok(drafted
        .and_then(|id| rows.iter().position(|r| r.0 == id))
        .or_else(|| rows.iter().position(|r| !r.2))
        .or_else(|| rows.len().checked_sub(1)))
}

/// 화면에 넘기는 하루. `bar_*` 는 막대의 길이(%).
fn day_json(d: &DayLog, longest: i64) -> Value {
    let bar = |n: i64| n.max(0) * 100 / longest.max(1);
    json!({ "date": d.day, "month": d.day.month(), "dom": d.day.day(), "weekday": d.day.weekday().num_days_from_sunday(),
            "human": d.human, "ai": d.ai, "bar_human": bar(d.human), "bar_ai": bar(d.ai) })
}

/// GET /desk/{id}
async fn index(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project, .. }: StudioProject,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response> {
    let tz = state.config.timezone();
    let today = daily::day_of(tz, Utc::now());
    // 분 단위 훅보다 먼저 연 화면에도 방금 확정한 글이 보이게.
    daily::recount(&state.pool, tz, project.id, today).await?;
    let written = daily::between(&state.pool, project.id, today - Duration::days(7), today).await?;
    let on = |day: NaiveDate| written.iter().find(|d| d.day == day).cloned().unwrap_or(DayLog { day, human: 0, ai: 0 });
    let now = on(today);
    let week: Vec<DayLog> = (1..=7).map(|i| on(today - Duration::days(i))).collect();
    let longest = week.iter().map(|d| d.human.max(d.ai)).max().unwrap_or(0);

    let goal: Option<i64> = sqlx::query_scalar("SELECT daily_chars FROM studio_goals WHERE user_id = $1")
        .bind(user.id)
        .fetch_optional(&state.pool)
        .await?;

    let rows = sections(&state, project.id).await?;
    let public = public_ids(&project, &rows);
    let next = next_to_write(&state, project.id, &rows).await?;
    let mut episodes: Vec<Value> = rows
        .iter()
        .enumerate()
        .map(|(i, (id, title, has_body, chars, status, stage))| {
            // 고른 적 없는 회차: 글이 있으면 초고, 없으면 구상으로 보인다. 저장하지는 않는다.
            let stage = stage.as_deref().unwrap_or(if *has_body { "draft" } else { "idea" });
            json!({ "id": id, "no": i + 1, "title": title, "chars": chars, "status": status, "stage": stage,
                    "public": public.contains(id), "next": next == Some(i) })
        })
        .collect();
    episodes.reverse();

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("next", &next.map(|i| json!({ "id": rows[i].0, "no": i + 1 })));
    ctx.insert("episodes", &episodes);
    ctx.insert("stages", &STAGES);
    ctx.insert("today", &json!({ "human": now.human, "ai": now.ai }));
    ctx.insert("week", &week.iter().map(|d| day_json(d, longest)).collect::<Vec<_>>());
    ctx.insert("goal", &goal);
    ctx.insert("goal_value", &goal.unwrap_or(DEFAULT_GOAL));
    ctx.insert("goal_max", &MAX_GOAL);
    // 내림이라야 다 채우기 전에 100% 로 보이지 않는다.
    ctx.insert("percent", &goal.map(|g| now.human.max(0) * 100 / g));
    ctx.insert("goal_left", &goal.map(|g| (g - now.human).max(0)));
    ctx.insert("editing_goal", &query.contains_key("goal"));
    ctx.insert("desk_tab", "work");
    page(&state, project, ctx, "desk/index.html")
}

/// "2026-12" → 그달 1일.
fn month_of(text: &str) -> Option<NaiveDate> {
    let (year, month) = text.split_once('-')?;
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(year, 4) || !digits(month, 2) {
        return None;
    }
    // 앞뒤 달의 주소도 네 자리 해로 남는 범위.
    NaiveDate::from_ymd_opt(year.parse().ok().filter(|y| (1000..9999).contains(y))?, month.parse().ok()?, 1)
}

/// GET /desk/{id}/calendar?month=2026-12
async fn calendar(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project, .. }: StudioProject,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response> {
    let tz = state.config.timezone();
    let today = daily::day_of(tz, Utc::now());
    daily::recount(&state.pool, tz, project.id, today).await?;
    let first = query.get("month").and_then(|m| month_of(m)).unwrap_or(today - Duration::days(i64::from(today.day0())));
    let next = first + Months::new(1);
    let written = daily::between(&state.pool, project.id, first, next - Duration::days(1)).await?;
    let days: Vec<Value> = first
        .iter_days()
        .take_while(|d| *d < next)
        .map(|day| {
            let log = written.iter().find(|w| w.day == day && (w.human, w.ai) != (0, 0));
            json!({ "date": day, "dom": day.day(), "weekday": day.weekday().num_days_from_sunday(), "month": day.month(),
                    "today": day == today, "past": day < today, "human": log.map(|l| l.human), "ai": log.map(|l| l.ai) })
        })
        .collect();
    let rows = sections(&state, project.id).await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("days", &days);
    ctx.insert("blank", &(!days.iter().any(|d| !d["human"].is_null())));
    ctx.insert("lead", &(0..first.weekday().num_days_from_sunday()).collect::<Vec<_>>());
    ctx.insert("trail", &(next.weekday().num_days_from_sunday()..7).filter(|_| next.weekday().num_days_from_sunday() > 0).collect::<Vec<_>>());
    ctx.insert("year", &first.year());
    ctx.insert("month", &first.month());
    ctx.insert("prev_month", &(first - Months::new(1)).format("%Y-%m").to_string());
    ctx.insert("next_month", &next.format("%Y-%m").to_string());
    // 공개는 앞에서부터 이어지므로 개수가 곧 마지막 번호다.
    ctx.insert("public_upto", &public_ids(&project, &rows).len());
    ctx.insert("desk_tab", "calendar");
    page(&state, project, ctx, "desk/calendar.html")
}

fn page(state: &AppState, project: ProjectFull, mut ctx: ondol_core::tera::Context, name: &str) -> Result<Response> {
    ctx.insert("project", &project);
    ctx.insert("studio_screen", "desk");
    ctx.insert("zone", state.config.timezone().name());
    Ok(render(state, name, &ctx)?.into_response())
}
