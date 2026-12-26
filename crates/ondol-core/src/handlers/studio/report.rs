//! 일관성 점검 리포트의 이력과 실행 전 예상 (S2-C, D-327).
//!
//! 성공한 점검만 남긴다. 실패는 오류 문구를 리포트처럼 보이지 않고 까닭만 알린다. 한 책에서 한 번에 하나만 돈다.
//! 예상([`estimate`])은 모델도 임베딩도 부르지 않는다 — 실제로 보낼 글을 조립해 글자를 셀 뿐이다.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::nodes::{json, json_auth};
use super::*;
use crate::book::{ActionEstimate, CostUnknown, ModelUse, Omitted, Reads, ReportOmitted, Scope};
use crate::domain::ai_cost::{estimate_tokens, CostRange, TokenRange};
use crate::error::Result;
use crate::handlers::{page_context, render, ui_lang};
use crate::i18n::translate;
use crate::AppState;

/// 이력에 보이는 리포트의 수.
const HISTORY: i64 = 50;
/// 이력과 결과 화면의 제목 길이(글자).
const TITLE_CHARS: usize = 60;
/// 이력의 제목을 찾을 만큼만 읽는 본문 길이(글자).
const TITLE_SOURCE: usize = 2_000;
/// 점검 잠금의 앞 번호 — (이 값, 책 번호) 두 칸 잠금이다. 배정은 `book/worker.rs` 의 목록에 잇는다.
const LOCK_REPORT: i32 = 727_008;
/// 결과 화면에서 이름을 대는 못 읽은 회차의 수. 나머지는 수로 말한다.
const NAMED: usize = 5;

/// 화면에 보일 금액.
#[derive(Serialize)]
struct CostView {
    low: String,
    high: String,
    /// 단가가 0 으로 적힌 모델뿐이다.
    free: bool,
}

impl CostView {
    fn of(cost: &CostRange) -> Self {
        let (low, high) = cost.text();
        Self { low, high, free: cost.high_micros == 0 }
    }
}

/// 예상 표 하나 — 리포트 화면과 실행 전 확인 창이 함께 그린다(`studio/estimate.html`).
#[derive(Serialize)]
struct EstimateView {
    targets: usize,
    calls_min: u32,
    calls_max: u32,
    in_low: i64,
    in_high: i64,
    out_high: Option<i64>,
    cost: Option<CostView>,
    cost_unknown: Option<CostUnknown>,
    model: String,
    reads: String,
    missing: usize,
    missing_names: Vec<String>,
    /// 점검에서 뺀 회차와 캐논 — 빠지는 쪽이 서로 달라 따로 말한다.
    cut_episodes: bool,
    cut_canon: bool,
}

impl EstimateView {
    fn of(e: &ActionEstimate, reads: String, missing: Missing) -> Self {
        Self {
            targets: e.targets,
            calls_min: e.calls.min_calls,
            calls_max: e.calls.max_calls,
            in_low: e.input.low,
            in_high: e.input.high,
            out_high: e.out_high,
            cost: e.cost.as_ref().ok().map(CostView::of),
            cost_unknown: e.cost.as_ref().err().copied(),
            model: e.model.clone(),
            reads,
            missing: missing.count,
            missing_names: missing.names,
            cut_episodes: missing.cut_episodes,
            cut_canon: missing.cut_canon,
        }
    }
}

/// 못 읽는 자료 — 전체 수와 이름들.
#[derive(Default)]
struct Missing {
    count: usize,
    names: Vec<String>,
    cut_episodes: bool,
    cut_canon: bool,
}

impl Missing {
    fn report(ui: &str, fiction: bool, o: &ReportOmitted) -> Self {
        let label = translate(ui, if fiction { "st.w.episode" } else { "st.w.section" });
        let mut names: Vec<String> =
            o.episodes.iter().map(|e| format!("{} {}", label.replace("{n}", &e.no.to_string()), e.title).trim().to_string()).collect();
        if o.canon > 0 {
            names.push(translate(ui, "st.w.om_canon").replace("{n}", &o.canon.to_string()));
        }
        Self { count: o.canon + o.summaries, names, cut_episodes: o.summaries > 0, cut_canon: o.canon > 0 }
    }

    fn writing(ui: &str, o: &Omitted) -> Self {
        let parts = [
            (o.summaries, "st.w.om_summaries"),
            (o.stale_summaries, "st.w.om_stale"),
            (o.canon, "st.w.om_canon"),
            (o.relations, "st.w.om_relations"),
            (o.events, "st.w.om_events"),
        ];
        let names = parts.iter().filter(|(n, _)| *n > 0).map(|(n, key)| translate(ui, key).replace("{n}", &n.to_string())).collect();
        Self { count: parts.iter().map(|(n, _)| n).sum(), names, ..Self::default() }
    }
}

/// 읽는 자료를 한 줄로. `lead` 는 수로 세지 않는 자료(앞 절 요약 등)다.
fn reads_line(ui: &str, lead: Option<&str>, r: &Reads) -> String {
    let counted = [
        (r.sections, "st.rp.r_sections"),
        (r.summaries, "st.rp.r_summaries"),
        (r.characters, "st.rp.r_characters"),
        (r.canon, "st.w.om_canon"),
        (r.lore, "st.rp.r_lore"),
        (r.threads, "st.rp.r_threads"),
    ];
    let mut parts: Vec<String> = lead.map(|key| translate(ui, key)).into_iter().collect();
    parts.extend(counted.iter().filter(|(n, _)| *n > 0).map(|(n, key)| translate(ui, key).replace("{n}", &n.to_string())));
    parts.join(", ")
}

/// 이 사람이 오늘 쓸 수 있는 호출을 다 썼는가. 소유자가 없는 책의 집필은 세지 않는다 (D-149).
async fn out_of_quota(state: &AppState, payer: Option<i64>) -> anyhow::Result<bool> {
    let Some(payer) = payer else { return Ok(false) };
    Ok(state.config.ai_daily_limit.reached(crate::ai::today_usage(&state.pool, payer).await?))
}

/// 점검 한 번에 보낼 글과 그 예상.
async fn report_plan(state: &AppState, project_id: i64, writing_lang: &str) -> Result<Option<ReportPlan>> {
    let Some((purpose, preset)) = studio_preset_for(state, "planner").await else { return Ok(None) };
    let price = crate::ai::preset_price(&state.pool, &purpose).await?;
    let request = crate::book::report_request(&state.pool, project_id, writing_lang, &preset).await?;
    let mut used = ModelUse::new(&preset, price, 0);
    let (system, user) = (estimate_tokens(&request.system), estimate_tokens(&request.user));
    used.add(1, 1, TokenRange { low: system.low + user.low, high: system.high + user.high + 1 });
    let estimate = ActionEstimate::of(0, vec![used], request.reads);
    Ok(Some(ReportPlan { preset, system: request.system, user: request.user, omitted: request.omitted, estimate }))
}

struct ReportPlan {
    preset: crate::ai::Preset,
    system: String,
    user: String,
    omitted: ReportOmitted,
    estimate: ActionEstimate,
}

#[derive(sqlx::FromRow)]
struct ReportRow {
    id: i64,
    body: String,
    model: String,
    est_input_low: i64,
    est_input_high: i64,
    est_cost_low_micros: Option<i64>,
    est_cost_high_micros: Option<i64>,
    est_cost_currency: Option<String>,
    omitted: String,
    created_at: chrono::DateTime<chrono::Utc>,
    hidden_after: bool,
}

/// 리포트 조회 — `body` 칸만 화면마다 다르다.
fn report_sql(body: &str, rest: &str) -> String {
    format!(
        "SELECT r.id, {body} AS body, r.model, r.est_input_low, r.est_input_high, r.est_cost_low_micros, r.est_cost_high_micros,
                r.est_cost_currency, r.omitted, r.created_at, r.hidden_seq < p.ai_hidden_seq AS hidden_after
           FROM book_reports r JOIN book_projects p ON p.id = r.project_id WHERE r.project_id=$1 {rest}"
    )
}

#[derive(Serialize)]
struct ReportView {
    id: i64,
    title: String,
    model: String,
    in_low: i64,
    in_high: i64,
    cost: Option<CostView>,
    missing: usize,
    /// "1화 ..., 2화 ... 외 3개"
    missing_line: String,
    cut_episodes: bool,
    cut_canon: bool,
    /// 이 점검 뒤에 작가가 설정을 숨겼다 — 본문에 그 설정이 남아 있을 수 있다 (D-324).
    hidden_after: bool,
    created_at: chrono::DateTime<chrono::Utc>,
}

impl ReportView {
    fn of(ui: &str, fiction: bool, r: &ReportRow) -> Self {
        let omitted: ReportOmitted = serde_json::from_str(&r.omitted).unwrap_or_default();
        let missing = Missing::report(ui, fiction, &omitted);
        // 회차는 다섯까지만 이름을 댄다. 빠진 설정의 수는 늘 끝에 붙인다.
        let (episodes, canon) = missing.names.split_at(omitted.episodes.len());
        let mut line = episodes.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
        if episodes.len() > NAMED {
            line.push_str(&translate(ui, "st.rp.and_more").replace("{n}", &(episodes.len() - NAMED).to_string()));
        }
        for c in canon {
            if !line.is_empty() {
                line.push_str(", ");
            }
            line.push_str(c);
        }
        let cost = match (r.est_cost_low_micros, r.est_cost_high_micros, &r.est_cost_currency) {
            (Some(low_micros), Some(high_micros), Some(currency)) => {
                Some(CostView::of(&CostRange { low_micros, high_micros, currency: currency.clone() }))
            }
            _ => None,
        };
        Self {
            id: r.id,
            title: report_title(&r.body).unwrap_or_else(|| translate(ui, "st.report")),
            model: r.model.clone(),
            in_low: r.est_input_low,
            in_high: r.est_input_high,
            cost,
            missing: missing.count,
            missing_line: line,
            cut_episodes: missing.cut_episodes,
            cut_canon: missing.cut_canon,
            hidden_after: r.hidden_after,
            created_at: r.created_at,
        }
    }
}

/// 리포트의 제목 — 본문에서 글자가 있는 첫 줄. 마크다운 표식은 걷어 낸다.
fn report_title(body: &str) -> Option<String> {
    let line = body.lines().find_map(|l| {
        let plain: String = l.chars().filter(|c| !matches!(c, '*' | '`' | '#' | '_' | '|')).collect();
        let plain = plain.trim().trim_start_matches(['-', '>', '•', ' ']).trim().to_string();
        plain.chars().any(char::is_alphanumeric).then_some(plain)
    })?;
    if line.chars().count() <= TITLE_CHARS {
        return Some(line);
    }
    Some(format!("{}…", line.chars().take(TITLE_CHARS).collect::<String>().trim_end()))
}

/// 본문에 제목이 나온 절. "11절" 안의 "1절" 은 나온 것이 아니다.
fn mentions(body: &str, title: &str) -> bool {
    let title = title.trim();
    if title.chars().count() < 2 {
        return false;
    }
    let digit_first = title.starts_with(|c: char| c.is_ascii_digit());
    body.match_indices(title).any(|(i, _)| !digit_first || !body[..i].ends_with(|c: char| c.is_ascii_digit()))
}

#[derive(Deserialize)]
pub struct ReportQuery {
    #[serde(default)]
    err: String,
}

/// GET /studio/{id}/report — 실행 전 예상과 지난 리포트.
pub async fn report_page(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
    Query(q): Query<ReportQuery>,
) -> Result<Response> {
    let ui = ui_lang(&state, &session).await;
    let fiction = project.kind == "fiction";
    let rows: Vec<ReportRow> =
        sqlx::query_as(&report_sql(&format!("left(r.body, {TITLE_SOURCE})"), "ORDER BY r.id DESC LIMIT $2"))
            .bind(project.id)
            .bind(HISTORY)
            .fetch_all(&state.pool)
            .await?;
    let reports: Vec<ReportView> = rows.iter().map(|r| ReportView::of(&ui, fiction, r)).collect();
    let plan = report_plan(&state, project.id, &project.writing_lang).await?;
    let est = plan
        .as_ref()
        .map(|p| EstimateView::of(&p.estimate, reads_line(&ui, None, &p.estimate.reads), Missing::report(&ui, fiction, &p.omitted)));
    let quota = out_of_quota(&state, Some(user.id)).await?;
    // 한도·모델 없음·도는 중은 지금 상태로 말한다 — 주소에 남은 옛 까닭을 되풀이하지 않는다.
    let notice = if est.is_none() {
        "ai"
    } else if report_running(&state.pool, project.id).await? {
        "busy"
    } else if quota {
        "quota"
    } else if matches!(q.err.as_str(), "fail" | "hidden") {
        q.err.as_str()
    } else {
        ""
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("est", &est);
    ctx.insert("reports", &reports);
    ctx.insert("notice", notice);
    ctx.insert("studio_screen", "report");
    Ok(render(&state, "studio/report.html", &ctx)?.into_response())
}

/// POST /studio/{id}/report/run — 점검을 돌려 저장하고 결과 화면으로 옮긴다(새로고침이 다시 돌리지 않게).
pub async fn report_run(
    State(state): State<AppState>,
    StudioProject { user, project }: StudioProject,
) -> Result<Redirect> {
    let page = format!("/studio/{}/report", project.id);
    let (project_id, lang, user_id) = (project.id, project.writing_lang, user.id);
    // 답을 기다리는 동안 화면을 떠나도 끝까지 돌린다 — 이미 돈을 쓴 답을 버리지 않는다.
    let task = tokio::spawn(async move { run_report(&state, project_id, &lang, user_id).await });
    let outcome = task.await.map_err(anyhow::Error::from)??;
    Ok(Redirect::to(&match outcome {
        Ok(id) => format!("{page}/{id}"),
        Err(why) => format!("{page}?err={why}"),
    }))
}

fn lock_key(project_id: i64) -> i32 {
    (project_id & i64::from(i32::MAX)) as i32
}

/// 이 책의 점검이 지금 도는가 — 어느 인스턴스에서든.
async fn report_running(pool: &sqlx::PgPool, project_id: i64) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pg_locks
          WHERE locktype='advisory' AND granted AND objsubid=2 AND classid::bigint=$1 AND objid::bigint=$2
            AND database=(SELECT oid FROM pg_database WHERE datname=current_database()))",
    )
    .bind(i64::from(LOCK_REPORT))
    .bind(i64::from(lock_key(project_id)))
    .fetch_one(pool)
    .await?)
}

/// 저장한 리포트의 번호, 또는 저장하지 않은 까닭(`ai`·`quota`·`fail`·`busy`·`hidden`).
///
/// 한 책에서 한 번에 하나만 돈다. 잠금은 풀 밖의 커넥션이 쥔다 — 답을 기다리는 몇 분 동안 풀의 자리를 차지하지 않고
/// (D-154), 서버가 꺼져 커넥션이 끊기면 저절로 풀린다.
async fn run_report(
    state: &AppState,
    project_id: i64,
    writing_lang: &str,
    user_id: i64,
) -> Result<std::result::Result<i64, &'static str>> {
    use sqlx::Connection;
    let mut lock = sqlx::PgConnection::connect(&state.config.database_url).await?;
    let free: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1, $2)")
        .bind(LOCK_REPORT)
        .bind(lock_key(project_id))
        .fetch_one(&mut lock)
        .await?;
    let outcome = if free { make_report(state, project_id, writing_lang, user_id).await } else { Ok(Err("busy")) };
    // 결과 화면으로 옮기기 전에 확실히 푼다.
    if free {
        let _ = sqlx::query("SELECT pg_advisory_unlock($1, $2)").bind(LOCK_REPORT).bind(lock_key(project_id)).execute(&mut lock).await;
    }
    let _ = lock.close().await;
    outcome
}

async fn make_report(
    state: &AppState,
    project_id: i64,
    writing_lang: &str,
    user_id: i64,
) -> Result<std::result::Result<i64, &'static str>> {
    // 설정 자료를 읽기 **전** 의 숨김 순번 — 비평과 같은 까닭으로 시각이 아니라 순번으로 견준다 (D-324).
    let hidden_seq: i64 =
        sqlx::query_scalar("SELECT ai_hidden_seq FROM book_projects WHERE id=$1").bind(project_id).fetch_one(&state.pool).await?;
    let Some(plan) = report_plan(state, project_id, writing_lang).await? else { return Ok(Err("ai")) };
    let writer = studio_writer(state, &plan.preset, user_id); // D-149: 사용자 일일 예산
    let body = match writer.generate(&plan.system, &plan.user, plan.preset.max_tokens()).await {
        Ok(text) if !text.trim().is_empty() => text.trim().to_string(),
        Ok(_) => {
            tracing::warn!("일관성 점검의 답이 비었다(project {project_id})");
            return Ok(Err("fail"));
        }
        Err(e) if crate::ai::is_quota_exceeded(&e) => return Ok(Err("quota")),
        Err(e) => {
            tracing::warn!("일관성 점검 호출 실패(project {project_id}): {e}");
            return Ok(Err("fail"));
        }
    };
    let e = &plan.estimate;
    let cost = e.cost.as_ref().ok();
    // 답을 기다리는 동안 작가가 설정을 숨겼으면 남기지 않는다 — 숨긴 내용이 답에 들어 있을 수 있다.
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO book_reports (project_id, body, model, est_input_low, est_input_high,
                                   est_cost_low_micros, est_cost_high_micros, est_cost_currency, omitted, hidden_seq)
         SELECT p.id,$2,$3,$4,$5,$6,$7,$8,$9,$10 FROM book_projects p WHERE p.id=$1 AND p.ai_hidden_seq=$10 RETURNING id",
    )
    .bind(project_id)
    .bind(&body)
    .bind(&e.model)
    .bind(e.input.low)
    .bind(e.input.high)
    .bind(cost.map(|c| c.low_micros))
    .bind(cost.map(|c| c.high_micros))
    .bind(cost.map(|c| c.currency.as_str()))
    .bind(serde_json::to_string(&plan.omitted).map_err(anyhow::Error::from)?)
    .bind(hidden_seq)
    .fetch_optional(&state.pool)
    .await?;
    Ok(id.ok_or("hidden"))
}

/// POST /studio/{id}/report/{rid}/delete — 리포트 하나를 지운다. 이 책의 것만.
pub async fn report_delete(
    State(state): State<AppState>,
    Path((id, rid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM book_reports WHERE id=$1 AND project_id=$2").bind(rid).bind(id).execute(&state.pool).await?;
    Ok(Redirect::to(&format!("/studio/{id}/report")))
}

/// 결과 화면에서 본문에 나온 절로 가는 길.
#[derive(Serialize)]
struct MentionView {
    id: i64,
    label: String,
}

/// GET /studio/{id}/report/{rid} — 저장한 리포트. 이 책의 것이 아니면 점검 화면으로 보낸다.
pub async fn report_view(
    State(state): State<AppState>,
    session: Session,
    Path((id, rid)): Path<(i64, i64)>,
    StudioProject { user, project }: StudioProject,
) -> Result<Response> {
    let row: Option<ReportRow> = sqlx::query_as(&report_sql("r.body", "AND r.id=$2"))
        .bind(id)
        .bind(rid)
        .fetch_optional(&state.pool)
        .await?;
    let Some(row) = row else { return Ok(Redirect::to(&format!("/studio/{id}/report")).into_response()) };
    let ui = ui_lang(&state, &session).await;
    let fiction = project.kind == "fiction";
    let label = translate(&ui, if fiction { "st.w.episode" } else { "st.w.section" });
    let nodes: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, title FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index")
            .bind(id)
            .fetch_all(&state.pool)
            .await?;
    let mentioned: Vec<MentionView> = nodes
        .iter()
        .enumerate()
        .filter(|(_, (_, title))| mentions(&row.body, title))
        .map(|(i, (id, title))| MentionView { id: *id, label: format!("{} {title}", label.replace("{n}", &(i + 1).to_string())) })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("rep", &ReportView::of(&ui, fiction, &row));
    ctx.insert("report", &row.body);
    // 마크다운을 안전한 HTML 로 — 모델이 쓴 태그는 걸러진다.
    ctx.insert("report_html", &crate::book::render_report_html(&row.body));
    ctx.insert("mentioned", &mentioned);
    ctx.insert("studio_screen", "report");
    Ok(render(&state, "studio/report_view.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct EstimateQuery {
    #[serde(default)]
    action: String,
    chapter: Option<i64>,
    node: Option<i64>,
    /// 비평을 적용할 때의 비평 번호와 범위(`flagged`|`chapter`).
    critique: Option<i64>,
    #[serde(default)]
    scope: String,
    /// 퇴고 지시문의 글자 수 — 글은 보내지 않는다.
    #[serde(default)]
    directive: usize,
}

/// GET /studio/{id}/estimate?action=report|write|resume|review|apply|critique&chapter=&node=&critique=&scope= — 누르기 전의 예상(JSON).
pub async fn estimate(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(q): Query<EstimateQuery>,
) -> Result<Response> {
    let Some((user, project)) = guard_project(&state, &session, id).await? else { return Ok(json_auth()) };
    let error = |code: StatusCode, why: &str| Ok(json(code, serde_json::json!({ "error": why })));
    if !matches!(q.action.as_str(), "report" | "write" | "resume" | "review" | "apply" | "critique") {
        return error(StatusCode::BAD_REQUEST, "action");
    }
    let ui = ui_lang(&state, &session).await;
    let fiction = project.kind == "fiction";
    // 고른 장·절이 이 책의 것인지 먼저 본다.
    let mut picked = String::new();
    if let Some((target, kind)) = q.node.map(|n| (n, "section")).or(q.chapter.map(|c| (c, "chapter"))) {
        let title: Option<String> = sqlx::query_scalar("SELECT title FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind=$3")
            .bind(target)
            .bind(id)
            .bind(kind)
            .fetch_optional(&state.pool)
            .await?;
        let Some(title) = title else { return error(StatusCode::NOT_FOUND, "not_found") };
        picked = title;
    }
    let scope = match (q.node, q.chapter) {
        (Some(node), _) => Scope::Node(node),
        (None, Some(chapter)) => Scope::Chapter(chapter),
        (None, None) => Scope::Book,
    };
    // 배정을 지운 사이라면 아래 조립이 실패한다 — 모델이 없다고 답한다.
    let role = match q.action.as_str() { "report" => "planner", "critique" => "critic", _ => "writer" };
    if studio_preset_for(&state, role).await.is_none() {
        return error(StatusCode::OK, "ai");
    }

    // 집필·퇴고(워커가 하는 일)는 책 주인의 한도에서, 점검·비평은 누른 사람의 한도에서 뺀다.
    let payer = if matches!(q.action.as_str(), "report" | "critique") { Some(user.id) } else { project.created_by };
    let mut omitted = serde_json::Value::Null;
    let view = match q.action.as_str() {
        "report" => {
            let Some(plan) = report_plan(&state, id, &project.writing_lang).await? else { return error(StatusCode::OK, "ai") };
            omitted = serde_json::to_value(&plan.omitted).map_err(anyhow::Error::from)?;
            EstimateView::of(&plan.estimate, reads_line(&ui, None, &plan.estimate.reads), Missing::report(&ui, fiction, &plan.omitted))
        }
        "critique" => {
            let Some(chapter) = q.chapter else { return error(StatusCode::NOT_FOUND, "not_found") };
            let Some(e) = critique_estimate(&state, id, chapter, &project.writing_lang).await? else {
                return error(StatusCode::NOT_FOUND, "not_found");
            };
            EstimateView::of(&e, reads_line(&ui, None, &e.reads), Missing::default())
        }
        "resume" => {
            let (e, writes) = crate::book::estimate_resume(&state, id).await?;
            let lead = if writes { "st.rp.r_before" } else { "st.rp.r_whole" };
            EstimateView::of(&e, reads_line(&ui, Some(lead), &e.reads), Missing::default())
        }
        action => {
            let (e, o, lead) = if action == "apply" {
                let critique = match q.critique {
                    Some(cid) => Critique::load(&state.pool, id, cid).await?,
                    None => None,
                };
                let Some(critique) = critique else { return error(StatusCode::NOT_FOUND, "not_found") };
                // 숨기기 전에 받은 비평은 적용되지 않는다 — 대상이 없다고 답하면 누른 폼이 그대로 가서 까닭을 듣는다.
                let orders = critique.orders(&q.scope).unwrap_or(CritiqueOrders::Sections(Vec::new()));
                let (e, o) = match orders {
                    CritiqueOrders::Chapter(chapter, directive) => {
                        crate::book::estimate_directed_reviews(&state, id, Scope::Chapter(chapter), |_| Some(directive.clone())).await?
                    }
                    CritiqueOrders::Sections(list) => {
                        let of = |node| list.iter().find(|(n, _)| *n == node).map(|(_, d)| d.trim().to_string());
                        crate::book::estimate_directed_reviews(&state, id, Scope::Book, of).await?
                    }
                };
                (e, o, "st.rp.r_whole")
            } else if action == "write" {
                let (e, o) = crate::book::estimate_sections(&state, id, scope).await?;
                (e, o, "st.rp.r_before")
            } else {
                let (e, o) = crate::book::estimate_reviews(&state, id, scope, q.directive.min(2_000)).await?;
                (e, o, "st.rp.r_whole")
            };
            // 여러 절이면 절마다 빠지는 것이 다르다 — 한 절일 때만 말한다.
            let missing = if e.targets == 1 {
                omitted = serde_json::to_value(o).map_err(anyhow::Error::from)?;
                Missing::writing(&ui, &o)
            } else {
                Missing::default()
            };
            EstimateView::of(&e, reads_line(&ui, Some(lead), &e.reads), missing)
        }
    };

    let title = translate(&ui, &format!("st.rp.ask_{}{}", q.action, if q.node.is_some() { "_one" } else { "" }))
        .replace("{n}", &view.targets.to_string())
        .replace("{title}", &picked);
    let quota = out_of_quota(&state, payer).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("est", &view);
    ctx.insert("quota", &quota);
    let html = render(&state, "studio/estimate.html", &ctx)?.0;
    let mut body = serde_json::to_value(&view).map_err(anyhow::Error::from)?;
    if let Some(map) = body.as_object_mut() {
        map.insert("action".into(), q.action.into());
        map.insert("title".into(), title.into());
        map.insert("omitted".into(), omitted);
        map.insert("quota".into(), quota.into());
        map.insert("html".into(), html.into());
    }
    Ok(json(StatusCode::OK, body))
}

/// 장 비평의 예상. 이 책의 장이 아니면 `None`.
async fn critique_estimate(state: &AppState, project_id: i64, chapter: i64, writing_lang: &str) -> Result<Option<ActionEstimate>> {
    let Some((purpose, preset)) = studio_preset_for(state, "critic").await else { return Ok(None) };
    let Some((title, sections)) = critique_sections(&state.pool, project_id, chapter).await? else { return Ok(None) };
    let price = crate::ai::preset_price(&state.pool, &purpose).await?;
    let bible = crate::book::PromptBible::load(&state.pool, project_id).await?;
    let (system, prompt) = critique_request(&bible, &title, &sections, writing_lang);
    let (s, p) = (estimate_tokens(&system), estimate_tokens(&prompt));
    let mut used = ModelUse::new(&preset, price, CRITIQUE_MIN_TOKENS);
    if !sections.is_empty() {
        used.add(1, 1, TokenRange { low: s.low + p.low, high: s.high + p.high + 1 });
    }
    let reads = Reads { sections: sections.len(), lore: 0, ..Reads::of(&bible, 0) };
    Ok(Some(ActionEstimate::of(sections.len(), vec![used], reads)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_the_first_line_with_letters() {
        for (body, title) in [
            ("## 폐역 시점이 두 가지\n본문", Some("폐역 시점이 두 가지")),
            ("\n---\n\n**문제 없음**", Some("문제 없음")),
            ("> - `수칙 4조`", Some("수칙 4조")),
            ("***\n\n| |", None),
            ("", None),
        ] {
            assert_eq!(report_title(body).as_deref(), title, "{body:?}");
        }
        assert_eq!(report_title(&"가".repeat(60)).unwrap().chars().count(), 60);
        assert_eq!(report_title(&"가".repeat(61)).unwrap(), format!("{}…", "가".repeat(60)));
    }

    #[test]
    fn a_mention_is_the_whole_title() {
        assert!(mentions("**1절**에서", "1절") && mentions("11절과 1절", "1절"));
        assert!(!mentions("11절에서", "1절"));
        assert!(mentions("‘붉은 모자’ 편", " 붉은 모자 "));
        assert!(!mentions("가 나 다", "나") && !mentions("본문", ""), "한 글자 제목은 우연히 겹친다");
    }

    #[test]
    fn long_lists_are_cut_but_the_count_is_kept() {
        let row = |episodes: usize, canon: usize| ReportRow {
            id: 1, body: "x1".into(), model: String::new(), est_input_low: 0, est_input_high: 0,
            est_cost_low_micros: None, est_cost_high_micros: None, est_cost_currency: None,
            omitted: serde_json::json!({
                "canon": canon, "summaries": episodes,
                "episodes": (1..=episodes).map(|no| serde_json::json!({"no": no, "title": format!("제목{no}")})).collect::<Vec<_>>(),
            }).to_string(),
            hidden_after: false, created_at: chrono::Utc::now(),
        };
        let line = |e, c| { let v = ReportView::of("ko", true, &row(e, c)); (v.missing, v.missing_line) };
        assert_eq!(line(0, 0), (0, String::new()));
        assert_eq!(line(2, 0), (2, "1화 제목1, 2화 제목2".into()));
        assert_eq!(line(0, 3), (3, "캐논 3건".into()));
        assert_eq!(line(5, 0), (5, "1화 제목1, 2화 제목2, 3화 제목3, 4화 제목4, 5화 제목5".into()));
        assert_eq!(line(9, 2), (11, "1화 제목1, 2화 제목2, 3화 제목3, 4화 제목4, 5화 제목5 외 4개, 캐논 2건".into()));
        assert_eq!(line(5, 1), (6, "1화 제목1, 2화 제목2, 3화 제목3, 4화 제목4, 5화 제목5, 캐논 1건".into()));
        // 못 읽는 값이면 없는 것으로 본다.
        let broken = ReportRow { omitted: "{".into(), ..row(0, 0) };
        assert_eq!(ReportView::of("ko", true, &broken).missing, 0);
    }
}
