//! 일정표와 예약 공개의 화면 (D-330, D-331). 규칙은 [`crate::release`] 에 있고 여기서는 받아서 보이기만 한다.

use std::collections::{HashMap, HashSet};

use ondol_core::axum::extract::{Path, Query, State};
use ondol_core::axum::http::{HeaderMap, StatusCode};
use ondol_core::axum::response::{IntoResponse, Redirect, Response};
use ondol_core::axum::routing::{get, post};
use ondol_core::axum::{Form, Json, Router};
use ondol_core::chrono::{DateTime, Datelike, Duration, Months, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use ondol_core::chrono_tz::Tz;
use ondol_core::error::{AppError, Result};
use ondol_core::handlers::{page_context, ui_lang};
use ondol_core::i18n::translate;
use ondol_core::serde_json::{json, Value};
use ondol_core::studio::{ProjectFull, StudioProject};
use ondol_core::tower_sessions::Session;
use ondol_core::{sqlx, AppState};

use crate::daily;
use crate::desk::{is_fetch, page, public_ids, sections, SectionRow};
use crate::release::{self, not_ready, Plan, Refusal};

/// 예약 칸에 미리 넣어 두는 시각.
const USUAL_HOUR: u32 = 20;
const LOCAL: &str = "%Y-%m-%dT%H:%M";

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/desk/{id}/calendar", get(calendar))
        .route("/desk/{id}/release", post(reserve))
        .route("/desk/{id}/release/affected", get(affected))
        .route("/desk/{id}/release/{rid}/cancel", post(cancel))
}

/// 고른 언어와 사이트의 시간대로 말한다.
pub(crate) struct Words {
    pub ui: String,
    pub tz: Tz,
}

impl Words {
    pub(crate) fn say(&self, key: &str, holes: &[(&str, &str)]) -> String {
        holes.iter().fold(translate(&self.ui, key), |s, (hole, value)| s.replace(&format!("{{{hole}}}"), value))
    }
    fn day(&self, day: NaiveDate) -> String {
        let names = translate(&self.ui, "dk.weekdays");
        let weekday = names.split(',').nth(day.weekday().num_days_from_sunday() as usize).unwrap_or_default();
        self.say("dk.day", &[("m", &day.month().to_string()), ("d", &day.day().to_string()), ("w", weekday)])
    }
    /// "12월 30일(수) 20:00"
    pub(crate) fn when(&self, at: DateTime<Utc>) -> String {
        let local = at.with_timezone(&self.tz);
        format!("{} {}", self.day(local.date_naive()), local.format("%H:%M"))
    }
    /// 공개할 수 없는 까닭 — 코어의 절 상태이거나 글이 없는 것(`empty`).
    fn state(&self, why: &str) -> String {
        translate(&self.ui, &if why == "empty" { "dk.rel.empty".to_string() } else { format!("st.w.s.{why}") })
    }
    /// 거절한 까닭 — (화면이 가르는 이름, 문장).
    fn refusal(&self, why: Refusal) -> (&'static str, String) {
        let at = |key: &str, n: i64, t| self.say(key, &[("n", &n.to_string()), ("when", &self.when(t))]);
        match why {
            Refusal::Unknown => ("node", self.say("dk.rel.need_node", &[])),
            Refusal::Unlimited => ("unlimited", self.say("dk.rel.unlimited", &[])),
            Refusal::Inside => ("inside", self.say("dk.rel.inside", &[])),
            Refusal::Past => ("past", self.say("dk.rel.past", &[])),
            Refusal::AheadLater(n, t) => ("ahead", at("dk.rel.ahead", n, t)),
            Refusal::BehindSooner(n, t) => ("behind", at("dk.rel.behind", n, t)),
        }
    }
}

/// 화면이 보내는 벽시계 시각. 서머타임으로 없는 시각은 받지 않고, 두 번 있는 시각은 앞의 것이다.
fn read_local(tz: Tz, text: &str) -> Option<DateTime<Utc>> {
    let naive = NaiveDateTime::parse_from_str(text, LOCAL).ok().filter(|_| text.len() == 16)?;
    tz.from_local_datetime(&naive).earliest().map(|t| t.with_timezone(&Utc))
}

/// 그날의 여느 공개 시각. 이미 지났으면 다음 정시다.
fn usual_time(tz: Tz, day: NaiveDate, now: DateTime<Utc>) -> String {
    let usual = day.and_hms_opt(USUAL_HOUR, 0, 0).unwrap_or_default();
    if tz.from_local_datetime(&usual).earliest().is_some_and(|t| t > now) {
        return usual.format(LOCAL).to_string();
    }
    let next = now.with_timezone(&tz) + Duration::hours(1);
    format!("{}T{:02}:00", next.date_naive(), next.hour())
}

/// 예약 한 줄: 번호, 회차, 정한 때, 상태, 까닭, 끝난 때.
type ReleaseRow = (i64, i64, DateTime<Utc>, String, String, Option<DateTime<Utc>>);

/// 회차마다의 마지막 예약 가운데 막힌 것 — 다시 예약했거나 그 뒤 직접 공개한 회차는 빠진다.
async fn blocked(state: &AppState, project_id: i64, plan: &Plan) -> Result<Vec<ReleaseRow>> {
    let last: Vec<ReleaseRow> = sqlx::query_as(
        "SELECT * FROM (SELECT DISTINCT ON (node_id) id, node_id, publish_at, status, reason, done_at
                          FROM studio_releases WHERE project_id = $1 ORDER BY node_id, id DESC) r
          WHERE status = 'blocked' ORDER BY publish_at, id",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(last.into_iter().filter(|r| plan.covered.is_some_and(|end| plan.number(r.1).is_some_and(|n| n > end))).collect())
}

/// 회차마다 언제 독자에게 보이는가 — `public`·`blocked`·`private` 이거나 예약한 때("12/30 20:00").
pub(crate) async fn public_states(state: &AppState, project: &ProjectFull, rows: &[SectionRow]) -> Result<Vec<String>> {
    let tz = state.config.timezone();
    let plan = Plan::load(&mut *state.pool.acquire().await?, project.id).await?;
    let stuck: HashSet<i64> = blocked(state, project.id, &plan).await?.into_iter().map(|r| r.1).collect();
    let public = public_ids(project, rows);
    // 뒤 회차가 열리면 그 앞도 열린다. 이른 것부터 늘어서 있어 처음 걸리는 것이 먼저 연다.
    let opens: Vec<(i64, DateTime<Utc>)> = plan.pending.iter().filter_map(|(id, at)| plan.number(*id).map(|n| (n, *at))).collect();
    Ok((1..)
        .zip(rows)
        .map(|(no, row)| {
            if public.contains(&row.0) {
                return "public".to_string();
            }
            if stuck.contains(&row.0) {
                return "blocked".to_string();
            }
            let next = opens.iter().find(|(n, _)| *n >= no && plan.covered.is_some_and(|end| no > end));
            next.map_or_else(|| "private".to_string(), |(_, at)| at.with_timezone(&tz).format("%m/%d %H:%M").to_string())
        })
        .collect())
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

/// 예약 패널에 넣을 것. 고를 회차가 없으면 `null`.
fn panel(words: &Words, project: &ProjectFull, rows: &[SectionRow], plan: &Plan, ids: &HashMap<i64, i64>, query: &HashMap<String, String>, now: DateTime<Utc>) -> Value {
    let waiting = |node: i64| plan.pending.iter().find(|(id, _)| *id == node).map(|(_, at)| *at);
    let free: Vec<(i64, &SectionRow)> =
        (1..).zip(rows).filter(|(no, row)| plan.covered.is_none_or(|end| *no > end) || waiting(row.0).is_some()).collect();
    let asked = query.get("node").and_then(|n| n.parse::<i64>().ok());
    let Some((no, row)) = free
        .iter()
        .find(|(_, row)| Some(row.0) == asked)
        .or_else(|| free.iter().find(|(_, row)| waiting(row.0).is_none()))
        .or_else(|| free.first())
        .copied()
    else {
        return Value::Null;
    };
    let node = row.0;
    let local = |at: DateTime<Utc>| at.with_timezone(&words.tz).format(LOCAL).to_string();
    let typed = query.get("at").cloned().or_else(|| waiting(node).map(local)).unwrap_or_else(|| usual_time(words.tz, daily::day_of(words.tz, now), now));
    let mut out = json!({ "node": node, "no": no, "at": typed, "old": ids.get(&node),
        "options": free.iter().map(|(no, row)| json!({ "id": row.0, "no": no, "title": row.1 })).collect::<Vec<_>>() });
    let checked = read_local(words.tz, &typed).map(|at| (at, plan.check(node, at, now)));
    match checked {
        None => out["error"] = words.say("dk.rel.need_time", &[]).into(),
        Some((_, Err(why))) => {
            out["error"] = words.refusal(why).1.into();
            out["unlimited"] = (why == Refusal::Unlimited).into();
        }
        Some((at, Ok(_))) => {
            let from = plan.opens_from(node, no, at);
            if from < no {
                out["together"] = words.say("dk.rel.together", &[("a", &from.to_string()), ("b", &no.to_string())]).into();
            }
            out["opens_book"] = (project.status != "published").into();
            out["not_ready"] = not_ready(&plan.sections, no)
                .into_iter()
                .map(|(n, why)| words.say("dk.rel.will_block_line", &[("n", &n.to_string()), ("s", &words.state(why))]))
                .collect();
        }
    }
    out
}

/// 막힌 예약의 알림: 언제, 왜, 지금은 어떤가.
fn notice(words: &Words, plan: &Plan, (_, node, at, _, reason, _): &ReleaseRow) -> Value {
    let no = plan.number(*node).unwrap_or_default();
    let (who, why) = reason.split_once(':').unwrap_or(("self", reason));
    let then = match (who, why) {
        (n, "order") => words.say("dk.rel.why_order", &[("n", n)]),
        ("self", why) => words.say("dk.rel.why_self", &[("s", &words.state(why))]),
        (n, why) => words.say("dk.rel.why_ahead", &[("n", n), ("s", &words.state(why))]),
    };
    let now = match not_ready(&plan.sections, no).first() {
        None => words.say("dk.rel.now_ready", &[]),
        Some((n, why)) => words.say("dk.rel.now_not", &[("n", &n.to_string()), ("s", &words.state(why))]),
    };
    json!({ "node": node, "head": words.say("dk.rel.blocked", &[("n", &no.to_string()), ("when", &words.when(*at))]), "then": then, "now": now })
}

/// GET /desk/{id}/calendar?month=2026-12 — `reserve` 를 붙이면 예약 패널을 연 채로 (`node`·`at` 은 미리 고를 값).
async fn calendar(
    State(state): State<AppState>,
    session: Session,
    studio: StudioProject,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response> {
    calendar_page(&state, &session, studio, &query, None).await
}

async fn calendar_page(state: &AppState, session: &Session, StudioProject { user, project, .. }: StudioProject, query: &HashMap<String, String>, refused: Option<String>) -> Result<Response> {
    let words = Words { ui: ui_lang(state, session).await, tz: state.config.timezone() };
    let (tz, now) = (words.tz, Utc::now());
    let today = daily::day_of(tz, now);
    daily::recount(&state.pool, tz, project.id, today).await?;
    let first = query
        .get("month")
        .and_then(|m| month_of(m))
        .or_else(|| query.get("at").and_then(|at| month_of(at.get(..7)?)))
        .unwrap_or(today - Duration::days(i64::from(today.day0())));
    let next = first + Months::new(1);
    let written = daily::between(&state.pool, project.id, first, next - Duration::days(1)).await?;

    let rows = sections(state, project.id).await?;
    let plan = Plan::load(&mut *state.pool.acquire().await?, project.id).await?;
    let stuck = blocked(state, project.id, &plan).await?;
    let mut shown: Vec<ReleaseRow> = sqlx::query_as(
        "SELECT id, node_id, CASE WHEN status = 'done' THEN COALESCE(done_at, publish_at) ELSE publish_at END AS at, status, reason, done_at
           FROM studio_releases WHERE project_id = $1 AND status IN ('done', 'pending') ORDER BY at, id",
    )
    .bind(project.id)
    .fetch_all(&state.pool)
    .await?;
    let ids: HashMap<i64, i64> = shown.iter().filter(|r| r.3 == "pending").map(|r| (r.1, r.0)).collect();
    shown.extend(stuck.iter().cloned());
    let mut on_day: HashMap<NaiveDate, Vec<Value>> = HashMap::new();
    for (_, node, at, status, ..) in &shown {
        let day = daily::day_of(tz, *at);
        if !(first..next).contains(&day) {
            continue;
        }
        let no = plan.number(*node).unwrap_or_default();
        let time = at.with_timezone(&tz).format("%H:%M").to_string();
        let from = if status == "pending" { plan.opens_from(*node, no, *at).min(no) } else { no };
        let which = if from < no { format!("{from}~{no}") } else { no.to_string() };
        let key = match status.as_str() {
            "done" => "dk.rel.it_done",
            "blocked" => "dk.rel.it_blocked",
            _ => "dk.rel.it_wait",
        };
        on_day.entry(day).or_default().push(json!({ "kind": status, "node": node, "text": words.say(key, &[("time", &time), ("n", &which)]) }));
    }
    let days: Vec<Value> = first
        .iter_days()
        .take_while(|d| *d < next)
        .map(|day| {
            let log = written.iter().find(|w| w.day == day && (w.human, w.ai) != (0, 0));
            json!({ "date": day, "dom": day.day(), "weekday": day.weekday().num_days_from_sunday(), "month": day.month(),
                    "today": day == today, "past": day < today, "human": log.map(|l| l.human), "ai": log.map(|l| l.ai),
                    "items": on_day.remove(&day).unwrap_or_default(), "label": words.day(day),
                    "at": (day >= today).then(|| usual_time(tz, day, now)) })
        })
        .collect();

    let mut ctx = page_context(state, session, &Some(user)).await?;
    ctx.insert("blank", &(!days.iter().any(|d| !d["human"].is_null() || d["items"].as_array().is_some_and(|i| !i.is_empty()))));
    ctx.insert("days", &days);
    ctx.insert("lead", &(0..first.weekday().num_days_from_sunday()).collect::<Vec<_>>());
    ctx.insert("trail", &(next.weekday().num_days_from_sunday()..7).filter(|_| next.weekday().num_days_from_sunday() > 0).collect::<Vec<_>>());
    ctx.insert("year", &first.year());
    ctx.insert("month", &first.month());
    ctx.insert("this_month", &first.format("%Y-%m").to_string());
    ctx.insert("prev_month", &(first - Months::new(1)).format("%Y-%m").to_string());
    ctx.insert("next_month", &next.format("%Y-%m").to_string());
    // 공개는 앞에서부터 이어지므로 개수가 곧 마지막 번호다.
    ctx.insert("public_upto", &public_ids(&project, &rows).len());
    ctx.insert("blocked", &stuck.iter().map(|r| notice(&words, &plan, r)).collect::<Vec<_>>());
    ctx.insert("reserving", &query.contains_key("reserve"));
    let mut open = panel(&words, &project, &rows, &plan, &ids, query, now);
    let status = if refused.is_some() { StatusCode::UNPROCESSABLE_ENTITY } else { StatusCode::OK };
    if let (Some(text), Some(panel)) = (refused, open.as_object_mut()) {
        panel.insert("error".into(), text.into());
    }
    ctx.insert("panel", &open);
    ctx.insert("desk_tab", "calendar");
    Ok((status, page(state, project, ctx, "desk/calendar.html")?).into_response())
}

/// POST /desk/{id}/release — 예약을 걸거나 때를 바꾼다.
async fn reserve(
    State(state): State<AppState>,
    session: Session,
    studio: StudioProject,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let words = Words { ui: ui_lang(&state, &session).await, tz: state.config.timezone() };
    let project_id = studio.project.id;
    let typed = form.get("publish_at").cloned().unwrap_or_default();
    let node = form.get("node").and_then(|n| n.parse::<i64>().ok()).unwrap_or_default();
    let (why, text) = match read_local(words.tz, &typed) {
        None => ("time", words.say("dk.rel.need_time", &[])),
        Some(at) => match release::schedule(&state.pool, project_id, node, at, Utc::now()).await? {
            Ok(no) => {
                let say = words.say("dk.rel.saved", &[("n", &no.to_string()), ("when", &words.when(at))]);
                return Ok(if is_fetch(&headers) {
                    Json(json!({ "ok": true, "say": say })).into_response()
                } else {
                    Redirect::to(&format!("/desk/{project_id}/calendar?month={}", at.with_timezone(&words.tz).format("%Y-%m"))).into_response()
                });
            }
            Err(why) => words.refusal(why),
        },
    };
    if is_fetch(&headers) {
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "ok": false, "why": why, "error": text }))).into_response());
    }
    let query = [("reserve", "1".to_string()), ("node", node.to_string()), ("at", typed)].map(|(k, v)| (k.to_string(), v)).into();
    calendar_page(&state, &session, studio, &query, Some(text)).await
}

/// POST /desk/{id}/release/{rid}/cancel — 대기 중인 예약만 취소된다. 막 실행되는 중이면 끝나기를 기다렸다가 거절한다.
async fn cancel(
    State(state): State<AppState>,
    session: Session,
    StudioProject { project, .. }: StudioProject,
    Path((_, id)): Path<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Response> {
    let words = Words { ui: ui_lang(&state, &session).await, tz: state.config.timezone() };
    let node: Option<i64> = sqlx::query_scalar(
        "UPDATE studio_releases SET status = 'canceled', done_at = now() WHERE id = $1 AND project_id = $2 AND status = 'pending' RETURNING node_id",
    )
    .bind(id)
    .bind(project.id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(node) = node else {
        let text = words.say("dk.rel.gone", &[]);
        return if is_fetch(&headers) {
            Ok((StatusCode::CONFLICT, Json(json!({ "ok": false, "error": text }))).into_response())
        } else {
            Err(AppError::new(StatusCode::CONFLICT, text))
        };
    };
    if !is_fetch(&headers) {
        return Ok(Redirect::to(&format!("/desk/{}/calendar", project.id)).into_response());
    }
    let plan = Plan::load(&mut *state.pool.acquire().await?, project.id).await?;
    let no = plan.number(node).unwrap_or_default();
    Ok(Json(json!({ "ok": true, "say": words.say("dk.rel.canceled", &[("n", &no.to_string())]) })).into_response())
}

/// GET /desk/{id}/release/affected?public=1&upto=12 — 발행 화면에서 이렇게 저장하면 걸어 둔 예약과 부딪치는가.
/// 부딪치지 않으면 `text` 가 `null` 이다.
async fn affected(
    State(state): State<AppState>,
    session: Session,
    StudioProject { project, .. }: StudioProject,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response> {
    let words = Words { ui: ui_lang(&state, &session).await, tz: state.config.timezone() };
    let plan = Plan::load(&mut *state.pool.acquire().await?, project.id).await?;
    let public = query.contains_key("public");
    let upto = query.get("upto").and_then(|n| n.trim().parse::<i64>().ok());
    let list: Vec<String> = plan
        .pending
        .iter()
        .filter_map(|(id, at)| plan.number(*id).map(|n| (n, *at)))
        // 공개로 두면 지금 새로 열리는 것만, 비공개로 바꾸면 남은 예약 모두.
        .filter(|(n, _)| !public || (upto.is_none_or(|end| *n <= end) && plan.covered.is_some_and(|end| *n > end)))
        .map(|(n, at)| words.say("dk.pub.item", &[("n", &n.to_string()), ("when", &words.when(at))]))
        .collect();
    let text = (!list.is_empty()).then(|| words.say(if public { "dk.pub.now" } else { "dk.pub.again" }, &[("list", &list.join(", "))]));
    Ok(Json(json!({ "text": text })).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ondol_core::chrono_tz::{America::New_York, Asia::Seoul};

    #[test]
    fn local_time_is_read_in_the_site_timezone() {
        for (tz, text, expected) in [
            (Seoul, "2026-12-30T20:00", Some("2026-12-30T11:00:00Z")),
            (Seoul, "2027-01-01T00:00", Some("2026-12-31T15:00:00Z")),
            // 서머타임: 없는 시각은 받지 않고, 두 번 있는 시각은 앞의 것.
            (New_York, "2026-03-08T02:30", None),
            (New_York, "2026-11-01T01:30", Some("2026-11-01T05:30:00Z")),
            (Seoul, "2026-2-3T4:05", None),
            (Seoul, "", None),
        ] {
            assert_eq!(read_local(tz, text), expected.map(|t| t.parse().unwrap()), "{tz} {text}");
        }
    }

    #[test]
    fn usual_time_is_never_past() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        for (now, d, expected) in [
            ("2026-12-25T05:00:00Z", 25, "2026-12-25T20:00"),
            ("2026-12-25T10:59:59Z", 25, "2026-12-25T20:00"),
            ("2026-12-25T11:00:00Z", 25, "2026-12-25T21:00"),
            ("2026-12-25T14:10:00Z", 25, "2026-12-26T00:00"),
            ("2026-12-25T14:10:00Z", 27, "2026-12-27T20:00"),
        ] {
            assert_eq!(usual_time(Seoul, day(d), now.parse().unwrap()), expected, "{now}");
        }
    }
}
