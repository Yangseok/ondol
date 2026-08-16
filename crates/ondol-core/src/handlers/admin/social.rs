//! SNS 마케팅 발행 관리 화면 (D-253) — 설계는 `docs/SOCIAL-PUBLISHING.md`.
//!
//! 화면 구성이 §4의 작업 구조를 따른다. 특히 **홈이 목록이 아니라 캘린더**인 것이 핵심이다:
//! 마케터의 질문은 "무엇이 있나"가 아니라 "언제가 비었나"이고, 공백과 중복 발행은
//! 목록에서는 보이지 않는다.
//!
//! 권한은 두 갈래다(§4-3). 작성·발행은 `Promo`, **채널 자격증명 관리만 `Settings`** —
//! 외주 마케터에게 회사 SNS 계정 비밀번호를 알려주는 상황을 구조로 없앤다.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::domain::social;
use crate::error::{AppError, Result};
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, paginate, render, ADMIN_PER_PAGE};
use crate::AppState;

// ───────────────────────── 공용 조회 타입 ─────────────────────────

#[derive(Serialize, sqlx::FromRow)]
struct PostRow {
    id: i64,
    body: String,
    link_url: String,
    status: String,
    scheduled_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    /// 채널 라벨을 쉼표로 이어 붙인 것 — 목록/캘린더에서 "어디로 나가나"를 한눈에.
    channels: Option<String>,
    /// 실패한 전달 수. 0보다 크면 캘린더 칸에 빨간 점이 뜬다.
    failed: i64,
}

/// 캘린더 한 칸.
#[derive(Serialize)]
struct Day {
    /// YYYY-MM-DD (사이트 시간대 기준)
    date: String,
    /// 화면 표시용 MM/DD — 문자열 날짜에 Tera `date` 필터를 쓰면 파싱이 불안정하다.
    label: String,
    weekday: usize,
    is_today: bool,
    /// 월간 격자가 물고 온 앞뒤 달의 날짜인가 — 흐리게 그려 혼동을 막는다.
    is_other_month: bool,
    posts: Vec<PostRow>,
}

/// 컨텍스트에 이미 들어 있는 UI 언어를 꺼낸다(page_context 가 넣어 준다).
fn lang_of(ctx: &tera::Context) -> String {
    ctx.get("lang")
        .and_then(|v| v.as_str())
        .unwrap_or(crate::i18n::DEFAULT_LANG)
        .to_string()
}

/// 사이트 시간대의 "오늘".
fn today_local(state: &AppState) -> NaiveDate {
    Utc::now().with_timezone(&state.config.timezone()).date_naive()
}

/// 사이트 시간대 기준 그 주의 월요일.
fn week_start(d: NaiveDate) -> NaiveDate {
    d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64)
}

/// 월간 그리드의 (첫 칸, 칸 수).
///
/// 첫 칸은 **그 달 1일이 속한 주의 월요일**이라 앞달 며칠이 딸려 오고, 마지막 주도 뒷달로
/// 넘어간다 — 달력이 늘 7의 배수여야 격자가 깨지지 않기 때문이다. 그래서 칸 수는 35 또는 42다
/// (2월 1일이 월요일인 평년만 28 = 정확히 4주).
///
/// 주 시작 요일은 주간 뷰(`week_start`)와 **반드시 같아야** 한다. 다르면 같은 화면에서
/// 주간과 월간의 열이 어긋나 사용자가 요일을 잘못 읽는다.
fn month_grid(year: i32, month: u32) -> (NaiveDate, usize) {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_else(|| {
        // 잘못된 월(0, 13…)이 들어와도 화면이 죽지 않게 그 해 1월로 떨어뜨린다.
        NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or_default()
    });
    let start = week_start(first);
    // 다음 달 1일의 전날 = 이 달 말일.
    let next_month_first = if month >= 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }
    .unwrap_or(first);
    let last = next_month_first - chrono::Duration::days(1);
    // 말일이 속한 주의 일요일까지 채운다.
    let end = week_start(last) + chrono::Duration::days(6);
    let cells = (end - start).num_days() as usize + 1;
    (start, cells)
}

/// 사이트 시간대의 로컬 날짜 → UTC 순간. 시간대 전환으로 존재하지 않는 시각이면
/// 그날의 유효한 첫 순간으로 밀어 준다(패닉 금지 — 캘린더가 통째로 죽는다).
fn local_day_start(state: &AppState, d: NaiveDate) -> DateTime<Utc> {
    let tz = state.config.timezone();
    let naive = d.and_hms_opt(0, 0, 0).unwrap_or_else(|| d.and_hms_opt(12, 0, 0).expect("정오는 항상 유효"));
    match tz.from_local_datetime(&naive).earliest() {
        Some(dt) => dt.with_timezone(&Utc),
        // 서머타임 시작으로 자정이 없는 지역이 있다 (예: 일부 남미 국가).
        None => tz
            .from_local_datetime(&naive.date().and_hms_opt(1, 0, 0).expect("01시는 유효"))
            .earliest()
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
    }
}

/// 기간 안의 발행 글을 채널 라벨·실패수와 함께 읽는다.
async fn posts_between(
    state: &AppState,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Vec<PostRow>> {
    Ok(sqlx::query_as::<_, PostRow>(
        r#"SELECT p.id, p.body, p.link_url, p.status, p.scheduled_at, p.created_at,
                  (SELECT string_agg(a.label, ', ' ORDER BY a.id)
                     FROM social_deliveries d JOIN social_accounts a ON a.id = d.account_id
                    WHERE d.post_id = p.id) AS channels,
                  (SELECT COUNT(*) FROM social_deliveries d
                    WHERE d.post_id = p.id AND d.status = 'failed') AS failed
             FROM social_posts p
            WHERE p.status <> 'draft'
              AND COALESCE(p.scheduled_at, p.created_at) >= $1
              AND COALESCE(p.scheduled_at, p.created_at) < $2
            ORDER BY COALESCE(p.scheduled_at, p.created_at)"#,
    )
    .bind(from)
    .bind(to)
    .fetch_all(&state.pool)
    .await?)
}

// ───────────────────────── ① 캘린더 (홈) ─────────────────────────

#[derive(Deserialize)]
pub struct CalendarQuery {
    /// 주 시작일(YYYY-MM-DD). 주간 뷰에서만 쓴다. 없으면 이번 주.
    pub week: Option<String>,
    /// 월(YYYY-MM). 월간 뷰에서만 쓴다. 없으면 이번 달.
    pub month: Option<String>,
    /// "week"(기본) | "month"
    pub view: Option<String>,
}

/// GET /admin/social — 주간/월간 캘린더.
///
/// 두 뷰는 **같은 `Day` 구조·같은 템플릿·같은 조회 함수**를 쓰고 격자의 시작과 칸 수만 다르다.
/// 뷰마다 자료구조를 따로 두면 한쪽만 고치는 실수가 나고, 그러면 두 뷰가 서로 다른 사실을 보여준다.
pub async fn calendar(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(q): Query<CalendarQuery>,
) -> Result<Response> {
    let today = today_local(&state);
    let is_month = q.view.as_deref() == Some("month");

    // 뷰에 따라 격자의 시작과 칸 수만 달라진다 — 이후 로직은 완전히 공유한다.
    let (start, cells, focus_month) = if is_month {
        let (y, m) = q
            .month
            .as_deref()
            .and_then(parse_year_month)
            .unwrap_or((today.year(), today.month()));
        let (start, cells) = month_grid(y, m);
        (start, cells, Some(m))
    } else {
        let start = q
            .week
            .as_deref()
            .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
            .map(week_start)
            .unwrap_or_else(|| week_start(today));
        (start, 7, None)
    };
    let end = start + chrono::Duration::days(cells as i64);

    let rows = posts_between(&state, local_day_start(&state, start), local_day_start(&state, end)).await?;

    let tz = state.config.timezone();
    let mut days: Vec<Day> = (0..cells)
        .map(|i| {
            let d = start + chrono::Duration::days(i as i64);
            Day {
                date: d.format("%Y-%m-%d").to_string(),
                // 월간은 칸이 좁아 일(日)만 보인다. 주간은 월/일을 다 보여준다.
                label: if is_month {
                    d.day().to_string()
                } else {
                    d.format("%m/%d").to_string()
                },
                weekday: i % 7,
                is_today: d == today,
                // 월간 격자는 앞뒤 달을 물고 온다 — 그 칸은 흐리게 그려 혼동을 막는다.
                is_other_month: focus_month.is_some_and(|m| d.month() != m),
                posts: Vec::new(),
            }
        })
        .collect();

    for row in rows {
        let when = row.scheduled_at.unwrap_or(row.created_at).with_timezone(&tz).date_naive();
        let idx = (when - start).num_days();
        if idx >= 0 && (idx as usize) < cells {
            days[idx as usize].posts.push(row);
        }
    }

    // 실패는 별도 화면이 아니라 눈앞에 있어야 한다(§4-1).
    let (failed_count,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM social_deliveries WHERE status = 'failed'",
    )
    .fetch_one(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("days", &days);
    // 요일 머리 — 카탈로그에서 읽는다(D-093). 캘린더는 월요일 시작이다.
    let weekday_labels: Vec<String> = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
        .iter()
        .map(|d| crate::i18n::translate(&lang_of(&ctx), &format!("common.wd_{d}")))
        .collect();
    ctx.insert("weekday_labels", &weekday_labels);
    ctx.insert("is_month", &is_month);

    // 이동 링크 — 뷰별로 다른 파라미터를 쓰므로 완성된 문자열로 넘긴다(템플릿에서 조립하지 않는다).
    if is_month {
        let focus = start + chrono::Duration::days(10); // 격자 첫 칸은 앞달일 수 있어 안쪽 날짜로 잡는다
        let (py, pm) = prev_month(focus.year(), focus.month());
        let (ny, nm) = next_month(focus.year(), focus.month());
        ctx.insert("title_label", &format!("{}-{:02}", focus.year(), focus.month()));
        ctx.insert("prev_url", &format!("/admin/social?view=month&month={py}-{pm:02}"));
        ctx.insert("next_url", &format!("/admin/social?view=month&month={ny}-{nm:02}"));
        ctx.insert("today_url", &format!("/admin/social?view=month&month={}-{:02}", today.year(), today.month()));
        ctx.insert("other_view_url", &"/admin/social".to_string());
    } else {
        ctx.insert("title_label", &start.format("%Y-%m-%d").to_string());
        ctx.insert("prev_url", &format!("/admin/social?week={}", (start - chrono::Duration::days(7)).format("%Y-%m-%d")));
        ctx.insert("next_url", &format!("/admin/social?week={}", (start + chrono::Duration::days(7)).format("%Y-%m-%d")));
        ctx.insert("today_url", &format!("/admin/social?week={}", week_start(today).format("%Y-%m-%d")));
        ctx.insert(
            "other_view_url",
            &format!("/admin/social?view=month&month={}-{:02}", start.year(), start.month()),
        );
    }
    ctx.insert("failed_count", &failed_count);
    Ok(render(&state, "admin/social_calendar.html", &ctx)?.into_response())
}

/// "YYYY-MM" → (년, 월). 형식이 어긋나거나 월이 1~12 밖이면 None(호출부가 이번 달로 떨어뜨린다).
fn parse_year_month(s: &str) -> Option<(i32, u32)> {
    let (y, m) = s.trim().split_once('-')?;
    let y = y.parse::<i32>().ok()?;
    let m = m.parse::<u32>().ok()?;
    (1..=12).contains(&m).then_some((y, m))
}

fn prev_month(y: i32, m: u32) -> (i32, u32) {
    if m <= 1 { (y - 1, 12) } else { (y, m - 1) }
}

fn next_month(y: i32, m: u32) -> (i32, u32) {
    if m >= 12 { (y + 1, 1) } else { (y, m + 1) }
}

// ───────────────────────── ② 목록 ─────────────────────────

#[derive(Deserialize)]
pub struct ListQuery {
    pub q: Option<String>,
    pub p: Option<i64>,
}

/// GET /admin/social/list — 상태·본문 검색이 있는 목록.
pub async fn list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(params): Query<ListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM social_posts WHERE ($1 = '' OR body ILIKE $2)")
            .bind(&q)
            .bind(&like)
            .fetch_one(&state.pool)
            .await?;
    let pager = paginate(params.p.unwrap_or(1), total, ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, PostRow>(
        r#"SELECT p.id, p.body, p.link_url, p.status, p.scheduled_at, p.created_at,
                  (SELECT string_agg(a.label, ', ' ORDER BY a.id)
                     FROM social_deliveries d JOIN social_accounts a ON a.id = d.account_id
                    WHERE d.post_id = p.id) AS channels,
                  (SELECT COUNT(*) FROM social_deliveries d
                    WHERE d.post_id = p.id AND d.status = 'failed') AS failed
             FROM social_posts p
            WHERE ($1 = '' OR p.body ILIKE $2)
            ORDER BY p.id DESC LIMIT $3 OFFSET $4"#,
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("rows", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/social_list.html", &ctx)?.into_response())
}

// ───────────────────────── ③ 작성 ─────────────────────────

#[derive(Serialize, sqlx::FromRow)]
struct AccountRow {
    id: i64,
    kind: String,
    label: String,
    target: String,
    is_active: bool,
    needs_reauth: bool,
    last_error: String,
}

async fn active_accounts(state: &AppState) -> Result<Vec<AccountRow>> {
    Ok(sqlx::query_as::<_, AccountRow>(
        "SELECT id, kind, label, target, is_active, needs_reauth, last_error
           FROM social_accounts WHERE is_active ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await?)
}

#[derive(Deserialize)]
pub struct NewQuery {
    /// 캘린더 빈 칸에서 넘어올 때 그 날짜를 미리 채운다.
    pub date: Option<String>,
    /// 저장 실패 사유(리다이렉트 플래시). 값은 i18n 키 접미사다.
    pub error: Option<String>,
}

/// GET /admin/social/new — 작성 폼.
pub async fn new_form(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(q): Query<NewQuery>,
) -> Result<Response> {
    let accounts = active_accounts(&state).await?;
    let campaigns: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, name FROM social_campaigns WHERE NOT is_archived ORDER BY id DESC").fetch_all(&state.pool).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    // 기본값이 곧 실력이다(§11-2 ①) — 날짜를 받아오면 그대로, 아니면 내일 저녁으로 채운다.
    let tz = state.config.timezone();
    let default_at = q
        .date
        .as_deref()
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .unwrap_or_else(|| today_local(&state) + chrono::Duration::days(1));
    ctx.insert("accounts", &accounts);
    ctx.insert("campaigns", &campaigns);
    // AI 초안 블록은 **항상 보인다** — 배정이 없으면 버튼 대신 안내를 띄운다.
    // 예전에는 배정 없을 때 블록 자체를 숨겨서, "AI 모델을 지정했는데 왜 안 보이나"가
    // 조용히 사라지는 실패였다(사용자 실제 겪음). 오류도 `.ok()`로 삼키지 않고 남긴다(D-101).
    let ai_assigned = match crate::ai::resolve_preset(&state.pool, &state.config.app_secret, AI_PURPOSE).await {
        Ok(preset) => preset.is_some(),
        Err(e) => {
            tracing::warn!("[social] AI 배정 조회 실패({AI_PURPOSE}): {e}");
            false
        }
    };
    ctx.insert("social_ai", &true);
    ctx.insert("social_ai_assigned", &ai_assigned);
    // 플래시 키는 화이트리스트로만 통과시킨다 — 쿼리스트링이 그대로 i18n 키가 되면
    // 임의 키 조회가 열린다.
    if let Some(e) = q.error.as_deref().filter(|e| {
        matches!(*e, "empty" | "nochannel" | "webhook" | "secret" | "target" | "input")
    }) {
        ctx.insert("error", e);
    }
    ctx.insert("default_at", &format!("{}T20:00", default_at.format("%Y-%m-%d")));
    ctx.insert("now_local", &Utc::now().with_timezone(&tz).format("%Y-%m-%dT%H:%M").to_string());
    Ok(render(&state, "admin/social_new.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct PostForm {
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub link_url: String,
    #[serde(default)]
    pub utm_campaign: String,
    #[serde(default)]
    pub image_path: String,
    /// 체크된 채널 계정 id (`account_ids` 다중 값)
    #[serde(default)]
    pub account_ids: Vec<i64>,
    /// "now" | "schedule"
    #[serde(default)]
    pub when: String,
    #[serde(default)]
    pub scheduled_at: String,
    /// manual | ai_edited | ai_asis (§12-4) — "AI 초안이 실제로 성과가 좋은가"를
    /// 나중에 우리 데이터로 답하기 위한 표시. 화면이 보내지 않으면 manual.
    #[serde(default)]
    pub origin: String,
    /// 캠페인(§4-2, D-259) — 선택 사항. 비우면 campaign_id NULL로 그냥 존재한다.
    #[serde(default)]
    pub campaign_id: String,
}

/// 미리보기 + 점검 결과를 담는 화면용 구조.
#[derive(Serialize)]
struct Preview {
    account_id: i64,
    label: String,
    kind: String,
    body: String,
    truncated: bool,
    len: usize,
    max: usize,
}

/// 폼 → 채널별 미리보기. **큐 적재와 같은 함수를 쓴다**(§7-2) —
/// 미리보기와 실제 발행이 갈라지면 미리보기는 거짓말이 된다.
/// `campaign_utm`: 캠페인이 주는 (utm_source, utm_campaign) 기본값 — 없으면 `("", "")`.
/// 포스트의 자유텍스트 `utm_campaign` 이 있으면 그게 캠페인 값을 덮는다(오버라이드, D-259).
fn build_previews(form: &PostForm, accounts: &[AccountRow], campaign_utm: &(String, String)) -> Vec<Preview> {
    let effective_campaign = if !form.utm_campaign.trim().is_empty() { form.utm_campaign.trim() } else { campaign_utm.1.as_str() };
    accounts
        .iter()
        .filter(|a| form.account_ids.contains(&a.id))
        .map(|a| {
            let source = if !campaign_utm.0.is_empty() { campaign_utm.0.as_str() } else { a.kind.as_str() };
            let link = social::append_utm(&form.link_url, source, effective_campaign);
            let r = social::render(&form.body, &link, &a.kind);
            Preview {
                account_id: a.id,
                label: a.label.clone(),
                kind: a.kind.clone(),
                len: r.body.chars().count(),
                max: social::limits(&a.kind).body_max,
                body: r.body,
                truncated: r.truncated,
            }
        })
        .collect()
}

/// 캠페인의 (utm_source, utm_campaign) 기본값을 조회한다. 없거나 보관됐으면 `("", "")`.
async fn resolve_campaign_utm(state: &AppState, campaign_id: &str) -> Result<(String, String)> {
    let Ok(cid) = campaign_id.trim().parse::<i64>() else { return Ok(Default::default()) };
    Ok(sqlx::query_as("SELECT utm_source, utm_campaign FROM social_campaigns WHERE id = $1 AND NOT is_archived")
        .bind(cid)
        .fetch_optional(&state.pool)
        .await?
        .unwrap_or_default())
}

/// POST /admin/social/preview — 작성 중 미리보기·점검 갱신 (HTMX 부분 렌더).
pub async fn preview(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    // 채널 체크박스가 같은 이름으로 여러 번 오므로 `Vec<i64>` 를 받는 axum_extra 쪽이 필요하다.
    axum_extra::extract::Form(form): axum_extra::extract::Form<PostForm>,
) -> Result<Response> {
    let accounts = active_accounts(&state).await?;
    let campaign_utm = resolve_campaign_utm(&state, &form.campaign_id).await?;
    let previews = build_previews(&form, &accounts, &campaign_utm);
    let kinds: Vec<String> = previews.iter().map(|p| p.kind.clone()).collect();
    let checks = social::checks(&form.body, &form.link_url, !form.image_path.trim().is_empty(), &kinds);

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("previews", &previews);
    ctx.insert("checks", &checks);
    Ok(render(&state, "admin/_social_preview.html", &ctx)?.into_response())
}

/// POST /admin/social/new — 저장 + 큐 적재.
pub async fn create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<PostForm>,
) -> Result<Redirect> {
    let body = form.body.trim();
    if body.is_empty() {
        return Ok(Redirect::to("/admin/social/new?error=empty"));
    }
    if form.account_ids.is_empty() {
        return Ok(Redirect::to("/admin/social/new?error=nochannel"));
    }

    let accounts = active_accounts(&state).await?;
    let chosen: Vec<&AccountRow> =
        accounts.iter().filter(|a| form.account_ids.contains(&a.id)).collect();
    if chosen.is_empty() {
        return Ok(Redirect::to("/admin/social/new?error=nochannel"));
    }

    // 예약이면 시각을 사이트 시간대로 해석한다. 과거 시각은 즉시 발행으로 본다 —
    // 거부하면 "5분 전 시각을 골랐다"는 이유로 글이 사라진다.
    let scheduled_at: DateTime<Utc> = if form.when.trim() == "schedule" {
        parse_local(&state, form.scheduled_at.trim()).unwrap_or_else(Utc::now)
    } else {
        Utc::now()
    };

    // 캠페인(§4-2, D-259) — 선택 사항. utm_source/utm_campaign 기본값을 준다.
    // 포스트의 자유텍스트 utm_campaign 필드가 있으면 그게 캠페인 값을 덮는다(오버라이드).
    let campaign_id_val: Option<i64> = form.campaign_id.trim().parse().ok();
    let (campaign_utm_source, campaign_utm_campaign) = resolve_campaign_utm(&state, &form.campaign_id).await?;
    let effective_campaign = if !form.utm_campaign.trim().is_empty() { form.utm_campaign.trim().to_string() } else { campaign_utm_campaign };

    // 승인 게이트(§4-4, D-259) — 켜져 있고 승인 권한이 없으면 review 로 멈춘다.
    // 전달은 승인 시점에 만든다(검토 중 문구가 바뀔 수 있어서, §7-2 의 "확정 시점"이
    // 여기선 승인 시점이다) — 대신 고른 채널을 pending_account_ids 에 잠시 들고 있는다.
    let requires_review = crate::handlers::setting_value(&state, "social_require_approval", "0").await? == "1"
        && !user.access().has(crate::domain::access::Capability::SocialApprove);
    let account_ids_str = form.account_ids.iter().map(i64::to_string).collect::<Vec<_>>().join(" ");

    let mut tx = state.pool.begin().await?;
    let (post_id,): (i64,) = sqlx::query_as(
        "INSERT INTO social_posts (author_id, body, link_url, image_path, utm_campaign,
                                   origin, status, scheduled_at, campaign_id, pending_account_ids)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
    )
    .bind(user.id)
    .bind(body)
    .bind(form.link_url.trim())
    .bind(form.image_path.trim())
    .bind(&effective_campaign)
    // 화이트리스트 — 폼 값이 그대로 컬럼에 들어가지 않게 한다.
    .bind(match form.origin.trim() {
        "ai_edited" => "ai_edited",
        "ai_asis" => "ai_asis",
        _ => "manual",
    })
    .bind(if requires_review { "review" } else { "scheduled" })
    // review 상태에도 scheduled_at 을 저장해 둔다 — 작성자가 고른 시각을 잃지 않는다.
    // 워커는 status='scheduled' 인 것만 보므로 review 상태로는 절대 새 나가지 않는다.
    .bind(Some(scheduled_at))
    .bind(campaign_id_val)
    .bind(if requires_review { account_ids_str.as_str() } else { "" })
    .fetch_one(&mut *tx)
    .await?;

    if requires_review {
        tx.commit().await?;
        notify_approvers(&state, &format!("nt.social_review_new\u{1f}{}", user.nickname)).await;
        return Ok(Redirect::to(&format!("/admin/social/{post_id}")));
    }

    // 채널별 문구를 **여기서 확정**한다(§7-2).
    for a in &chosen {
        let source = if !campaign_utm_source.is_empty() { campaign_utm_source.as_str() } else { a.kind.as_str() };
        let link = social::append_utm(form.link_url.trim(), source, &effective_campaign);
        let rendered = social::render(body, &link, &a.kind);
        sqlx::query(
            "INSERT INTO social_deliveries (post_id, account_id, rendered_body, next_attempt_at)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(post_id)
        .bind(a.id)
        .bind(&rendered.body)
        .bind(scheduled_at)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    Ok(Redirect::to(&format!("/admin/social/{post_id}")))
}

/// 사이트 시간대의 `YYYY-MM-DDTHH:MM` → UTC.
fn parse_local(state: &AppState, s: &str) -> Option<DateTime<Utc>> {
    let naive = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()?;
    state
        .config
        .timezone()
        .from_local_datetime(&naive)
        .earliest()
        .map(|dt| dt.with_timezone(&Utc))
}


// ───────────────────────── AI 초안 생성 (§12) ─────────────────────────

/// AI 용도 키 — `/admin/ai` 의 용도별 모델 배정에서 이 키로 프리셋을 고른다.
/// 기존 배정 구조(`ai_assignments`)를 그대로 쓴다 — 새 설정 화면을 만들지 않는다.
pub const AI_PURPOSE: &str = "social";

/// 한 번에 뽑는 변형 수. **사람이 고르게 하는 것이 목적**이므로 1안은 의미가 없고,
/// 너무 많으면 고르는 일 자체가 부담이 된다(§12-1).
const VARIANT_COUNT: usize = 3;

#[derive(Deserialize)]
pub struct AiForm {
    /// 무엇을 홍보할지 — 원본 글/상품 대신 운영자가 직접 적은 메모도 허용한다.
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub link_url: String,
    /// 이미 쓰던 본문이 있으면 "이걸 다듬어" 로 동작한다(퇴고).
    #[serde(default)]
    pub body: String,
    /// "짧게" 같은 퇴고 지시.
    #[serde(default)]
    pub directive: String,
}

#[derive(Serialize)]
struct Variant {
    text: String,
    len: usize,
    /// 근거에 없는 숫자 — 환각 의심(§12-2). 비어 있으면 표시하지 않는다.
    invented: Vec<String>,
}

/// POST /admin/social/ai — 변형 3안 생성 (HTMX 부분 렌더).
///
/// **초안 생성기이지 최종본 생성기가 아니다**(§12-1): 결과를 본문에 자동으로 넣지 않고,
/// 사람이 하나를 고르는 단계를 건너뛸 수 없게 둔다. 품질 때문이기도 하지만
/// 3안을 놓고 고르는 행위 자체가 훈련이기 때문이다(§11-5).
pub async fn ai_draft(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Form(form): Form<AiForm>,
) -> Result<Response> {
    let uid = user.id;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;

    // 사람이 유발한 호출이므로 예산이 걸린 경로를 쓴다 (D-149) — 한 사람이 하루치를
    // 다 태우는 것을 막는다. 쿼터 초과는 아래에서 오류로 드러난다(§12-5 4).
    let writer = crate::ai::resolve_writer_metered(
        &state.pool,
        &state.config.app_secret,
        AI_PURPOSE,
        &state.http,
        std::time::Duration::from_secs(state.config.ai_timeout_secs),
        uid,
        state.config.ai_daily_limit,
    )
    .await?;
    let Some(writer) = writer.filter(|w| w.is_enabled()) else {
        // 배정이 없으면 조용히 비활성 — 파생 사이트에 LLM 사용을 강제하지 않는다(D-026).
        ctx.insert("ai_unassigned", &true);
        return Ok(render(&state, "admin/_social_ai.html", &ctx)?.into_response());
    };

    // 근거(facts) — 환각 대조의 기준이 된다. 원본이 없으면 대조할 것도 없다(§12-5 3).
    let facts = build_facts(&form);
    let system = crate::i18n::translate(&lang_of(&ctx), "social.ai_system");
    let user_prompt = format!(
        "{facts}\n\n요청: 위 사실만 사용해 SNS 마케팅 문구 {VARIANT_COUNT}개를 서로 다른 톤으로 만들어라. \
         숫자·날짜·가격을 새로 만들지 말 것. 링크는 본문에 넣지 말 것(시스템이 붙인다).{}",
        if form.directive.trim().is_empty() {
            String::new()
        } else {
            format!(" 지시: {}", form.directive.trim())
        }
    );

    let schema = serde_json::json!({
        "name": "social_variants",
        "schema": {
            "type": "object",
            "properties": {
                "variants": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["variants"]
        }
    });

    let raw = writer.generate_json(&system, &user_prompt, 800, schema).await;
    match raw {
        Ok(text) => {
            let variants = parse_variants(&text)
                .into_iter()
                .take(VARIANT_COUNT)
                .map(|t| Variant {
                    len: t.chars().count(),
                    invented: social::invented_numbers(&t, &facts),
                    text: t,
                })
                .collect::<Vec<_>>();
            if variants.is_empty() {
                ctx.insert("ai_error", &"parse");
            } else {
                ctx.insert("variants", &variants);
                ctx.insert("grounded", &!facts.trim().is_empty());
            }
        }
        Err(e) => {
            // 쿼터 초과는 조용히 실패하지 않는다(§12-5 4).
            tracing::warn!("[social] AI 초안 생성 실패: {e}");
            ctx.insert("ai_error", &"call");
        }
    }
    Ok(render(&state, "admin/_social_ai.html", &ctx)?.into_response())
}

/// 프롬프트에 실을 근거. 비어 있으면 대조할 사실이 없다는 뜻이다.
fn build_facts(form: &AiForm) -> String {
    let mut lines = Vec::new();
    if !form.topic.trim().is_empty() {
        lines.push(format!("내용: {}", form.topic.trim()));
    }
    if !form.body.trim().is_empty() {
        lines.push(format!("기존 문구: {}", form.body.trim()));
    }
    if !form.link_url.trim().is_empty() {
        lines.push(format!("링크: {}", form.link_url.trim()));
    }
    lines.join("\n")
}

/// 모델 응답에서 변형 목록을 꺼낸다.
///
/// `generate_json` 은 스키마 미지원 프로바이더에서 **일반 생성으로 폴백**하므로,
/// JSON이 아닐 수 있다. 그때는 줄 단위로 끊어 쓴다 — 폴백 경로에서 화면이 비면
/// "AI가 안 된다"로 보이지만 실제로는 파싱만 실패한 것이다.
fn parse_variants(raw: &str) -> Vec<String> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
        if let Some(arr) = v.get("variants").and_then(|x| x.as_array()) {
            let out: Vec<String> = arr
                .iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !out.is_empty() {
                return out;
            }
        }
    }
    // 폴백: 빈 줄로 나뉜 덩어리 → 없으면 줄 단위. 번호 머리("1. ")는 떼어 낸다.
    let chunks: Vec<String> = raw
        .split("\n\n")
        .map(|c| strip_bullet(c.trim()))
        .filter(|c| !c.is_empty())
        .collect();
    if chunks.len() > 1 {
        return chunks;
    }
    raw.lines()
        .map(|l| strip_bullet(l.trim()))
        .filter(|l| !l.is_empty())
        .collect()
}

/// "1. ", "- ", "• " 같은 목록 머리 제거.
fn strip_bullet(s: &str) -> String {
    let t = s.trim_start_matches(['-', '*', '•', ' ']);
    let t = match t.find('.') {
        Some(i) if i <= 2 && t[..i].chars().all(|c| c.is_ascii_digit()) => t[i + 1..].trim_start(),
        _ => t,
    };
    t.trim().to_string()
}

// ───────────────────────── ④ 상세 ─────────────────────────

#[derive(Serialize, sqlx::FromRow)]
struct DeliveryRow {
    id: i64,
    label: String,
    kind: String,
    rendered_body: String,
    status: String,
    attempts: i32,
    failure_kind: String,
    last_error: String,
    external_ref: String,
    next_attempt_at: DateTime<Utc>,
    sent_at: Option<DateTime<Utc>>,
}

/// GET /admin/social/{id} — 전달별 상태·오류·재시도.
pub async fn detail(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Response> {
    let post = sqlx::query_as::<_, PostRow>(
        r#"SELECT p.id, p.body, p.link_url, p.status, p.scheduled_at, p.created_at,
                  NULL::text AS channels, 0::bigint AS failed
             FROM social_posts p WHERE p.id = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| AppError::not_found("social post"))?;

    let deliveries = sqlx::query_as::<_, DeliveryRow>(
        "SELECT d.id, a.label, a.kind, d.rendered_body, d.status, d.attempts,
                d.failure_kind, d.last_error, d.external_ref, d.next_attempt_at, d.sent_at
           FROM social_deliveries d JOIN social_accounts a ON a.id = d.account_id
          WHERE d.post_id = $1 ORDER BY d.id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    let reject_reason: String = sqlx::query_scalar("SELECT reject_reason FROM social_posts WHERE id = $1").bind(id).fetch_one(&state.pool).await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("post", &post);
    ctx.insert("deliveries", &deliveries);
    if !reject_reason.is_empty() {
        ctx.insert("reject_reason", &reject_reason);
    }
    Ok(render(&state, "admin/social_detail.html", &ctx)?.into_response())
}

/// POST /admin/social/{id}/retry — 실패한 전달을 다시 대기로.
///
/// `auth`/`invalid` 실패도 재시도 대상에 넣는다: 운영자가 토큰을 고친 뒤 누르는 버튼이기 때문이다.
/// 자동 재시도(워커)와 수동 재시도는 다른 판단이다.
pub async fn retry(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query(
        "UPDATE social_deliveries
            SET status = 'pending', attempts = 0, next_attempt_at = now(), claimed_at = NULL
          WHERE post_id = $1 AND status = 'failed'",
    )
    .bind(id)
    .execute(&state.pool)
    .await?;
    // `failed` 뿐 아니라 `draft` 도 되살린다 — 취소(cancel)가 글을 `draft` 로 되돌리므로,
    // `failed` 만 보면 "취소한 글을 재시도"가 전달만 pending 으로 바꾸고 글은 draft 에 남아
    // 영원히 발행되지 않는다(워커는 `publishing` 인 글만 집는다).
    sqlx::query(
        "UPDATE social_posts SET status = 'publishing'
          WHERE id = $1 AND status IN ('failed', 'draft')",
    )
    .bind(id)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to(&format!("/admin/social/{id}")))
}

/// POST /admin/social/{id}/cancel — 아직 안 나간 예약을 되돌린다.
///
/// 이미 나간 것은 되돌릴 수 없다(§14-7: 삭제 전파는 하지 않는다). 그래서 `sent`는 건드리지 않는다.
pub async fn cancel(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query(
        // 취소는 **운영자가 의도한 행동**이지 오류가 아니다. `invalid` 로 두면 화면에
        // "요청 오류 — 내용을 고쳐야 합니다"가 떠서, 고칠 것도 없는데 고치라고 한다.
        "UPDATE social_deliveries SET status = 'failed', failure_kind = $2,
                last_error = '', claimed_at = NULL
          WHERE post_id = $1 AND status IN ('pending', 'sending')",
    )
    .bind(id)
    .bind(social::CANCELED)
    .execute(&state.pool)
    .await?;
    sqlx::query("UPDATE social_posts SET status = 'draft' WHERE id = $1 AND status <> 'done'")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to(&format!("/admin/social/{id}")))
}

/// POST /admin/social/{id}/delete
pub async fn delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM social_posts WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social"))
}

// ───────────────────────── ⑤ 채널 계정 (운영자 전용) ─────────────────────────

/// 채널 자격증명 조작을 감사 로그에 남긴다 (D-138). 토큰을 쥔 조작이라 권한 부여와 같은 급이다.
async fn audit_account(state: &AppState, actor: &crate::auth::CurrentUser, op: &str, detail: &str) {
    crate::audit::record(
        state,
        actor,
        crate::audit::AuditEntry {
            action: crate::audit::AuditAction::SocialAccountChange,
            target_kind: "social_account",
            target_id: None,
            target_name: op,
            detail,
            ip: "",
        },
    )
    .await;
}

/// GET /admin/social/accounts — `Settings` 권한. 작성자는 열 수 없다(§4-3).
pub async fn accounts_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Query(q): Query<AccountsQuery>,
) -> Result<Response> {
    let rows = sqlx::query_as::<_, AccountRow>(
        "SELECT id, kind, label, target, is_active, needs_reauth, last_error
           FROM social_accounts ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("accounts", &rows);
    // 자동 발행 채널 + Tier D 반자동 브리지 채널(D-260) 모두 이 드롭다운에서 고른다 —
    // account_create가 둘 다 is_known_kind()로 받고, 화면 분기는 kind 값 하나로 충분하다.
    let kinds: Vec<&str> = social::KINDS.iter().chain(social::MANUAL_KINDS.iter()).copied().collect();
    ctx.insert("kinds", &kinds);
    ctx.insert("manual_kinds", &social::MANUAL_KINDS);
    // 자격증명을 저장할 수 없는 상태라면 등록 화면에서 미리 말해 준다 —
    // "저장했는데 발행이 안 된다"보다 낫다.
    ctx.insert("secret_missing", &state.config.app_secret.trim().is_empty());
    if let Some(e) = q.error.as_deref().filter(|e| {
        matches!(*e, "input" | "webhook" | "secret" | "target" | "test" | "notfound" | "kind")
    }) {
        ctx.insert("error", e);
    }
    ctx.insert("tested", &q.tested.is_some());
    ctx.insert("ok", &q.ok.is_some());
    Ok(render(&state, "admin/social_accounts.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct AccountsQuery {
    pub error: Option<String>,
    pub tested: Option<String>,
    pub ok: Option<String>,
}

#[derive(Deserialize)]
pub struct AccountForm {
    pub kind: String,
    #[serde(default)]
    pub label: String,
    pub credential: String,
    #[serde(default)]
    pub target: String,
}

/// POST /admin/social/accounts — 채널 연결.
pub async fn account_create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Form(form): Form<AccountForm>,
) -> Result<Redirect> {
    let kind = form.kind.trim();
    let credential = form.credential.trim();
    if !social::is_known_kind(kind) || credential.is_empty() {
        return Ok(Redirect::to("/admin/social/accounts?error=input"));
    }
    // 디스코드는 URL 자체가 자격증명이고 사용자 입력이므로 등록 시 1차 검증한다.
    if kind == social::DISCORD
        && (!crate::socialpub::discord::is_discord_webhook(credential)
            || !crate::handlers::api::webhook_url_is_safe(credential).await)
    {
        return Ok(Redirect::to("/admin/social/accounts?error=webhook"));
    }
    if kind == social::TELEGRAM && form.target.trim().is_empty() {
        return Ok(Redirect::to("/admin/social/accounts?error=target"));
    }

    // 평문 저장은 하지 않는다(D-071). APP_SECRET 이 없으면 **저장 자체를 거부**한다 —
    // 조용히 평문으로 흐르면 암호화한다는 약속이 깨진다.
    let enc = match crate::crypto::encrypt(&state.config.app_secret, credential) {
        Ok(v) => v,
        Err(_) => return Ok(Redirect::to("/admin/social/accounts?error=secret")),
    };

    let label = if form.label.trim().is_empty() { kind } else { form.label.trim() };
    sqlx::query(
        "INSERT INTO social_accounts (kind, label, credential, target) VALUES ($1, $2, $3, $4)",
    )
    .bind(kind)
    .bind(label)
    .bind(&enc)
    .bind(form.target.trim())
    .execute(&state.pool)
    .await?;
    audit_account(&state, &user, "add", kind).await;
    Ok(Redirect::to("/admin/social/accounts?ok=1"))
}

/// POST /admin/social/accounts/{id}/delete
pub async fn account_delete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM social_accounts WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    audit_account(&state, &user, "delete", &id.to_string()).await;
    Ok(Redirect::to("/admin/social/accounts"))
}

/// POST /admin/social/accounts/{id}/toggle
pub async fn account_toggle(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_accounts SET is_active = NOT is_active WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/accounts"))
}

/// POST /admin/social/accounts/{id}/test — 실제로 한 건 보내 본다.
///
/// "저장은 됐는데 진짜 되는지 모르겠다"를 없애는 버튼이다. 발행 큐를 거치지 않고
/// 즉시 호출하므로 결과를 바로 보여줄 수 있다.
pub async fn account_test(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, credential, target FROM social_accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((kind, credential, target)) = row else {
        return Ok(Redirect::to("/admin/social/accounts?error=notfound"));
    };
    let Some(adapter) = crate::socialpub::adapter(&kind) else {
        return Ok(Redirect::to("/admin/social/accounts?error=kind"));
    };
    let Ok(credential) = crate::crypto::decrypt(&state.config.app_secret, &credential) else {
        return Ok(Redirect::to("/admin/social/accounts?error=secret"));
    };

    // 이 메시지를 실제로 받는 사람은 **버튼을 누른 운영자**다(자기 채널로 보내 확인한다).
    // 기본 언어로 고정하면 영어/일본어로 쓰는 운영자가 한국어 테스트 메시지를 받는다 —
    // 메일이 "보낸 사람의 언어"를 쓰는 것(D-151)과 같은 이유로 UI 언어를 따른다.
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let msg = crate::i18n::translate(&ui, "social.test_message");
    // 이미지 없이 테스트한다 — 인스타그램은 이미지가 필수라 테스트 발송이 그 사실을
    // 그대로 알려준다("이미지 필요" 오류가 뜨면 그게 곧 정상 동작 확인이다, D-259).
    let result = adapter.publish(&state.http, &credential, &target, &msg, None).await;
    let redirect = match result {
        Ok(_) => {
            sqlx::query(
                "UPDATE social_accounts SET needs_reauth = FALSE, last_error = '' WHERE id = $1",
            )
            .bind(id)
            .execute(&state.pool)
            .await?;
            "/admin/social/accounts?tested=1"
        }
        Err(e) => {
            sqlx::query("UPDATE social_accounts SET last_error = $2 WHERE id = $1")
                .bind(id)
                .bind(&e.detail)
                .execute(&state.pool)
                .await?;
            "/admin/social/accounts?error=test"
        }
    };
    audit_account(&state, &user, "test", &kind).await;
    Ok(Redirect::to(redirect))
}

// ───────────────────────── ④ 자동화 규칙 (D-258, Phase 2) ─────────────────────────
//
// 템플릿(social_templates)은 별도 화면이 없다 — 목업(SOCIAL-PUBLISHING-MOCKUP.html)도
// 규칙 하나당 문구 하나를 규칙 생성 폼 안에서 관리한다. `rule_create`가 템플릿을
// upsert 하고 그 id를 규칙에 물린다.

#[derive(Serialize, sqlx::FromRow)]
struct RuleRow {
    id: i64,
    name: String,
    trigger_kind: String,
    trigger_spec: String,
    template_body: String,
    account_ids: String,
    auto_level: String,
    hold_minutes: i32,
    max_per_hour: i32,
    quiet_from: Option<chrono::NaiveTime>,
    quiet_to: Option<chrono::NaiveTime>,
    is_active: bool,
    last_run_at: Option<DateTime<Utc>>,
    fail_streak: i32,
}

/// GET /admin/social/rules — 목록 + 새 규칙 폼.
pub async fn rules_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(q): Query<RulesQuery>,
) -> Result<Response> {
    let rules = sqlx::query_as::<_, RuleRow>(
        "SELECT r.id, r.name, r.trigger_kind, r.trigger_spec,
                COALESCE(t.body, '') AS template_body, r.account_ids, r.auto_level,
                r.hold_minutes, r.max_per_hour, r.quiet_from, r.quiet_to,
                r.is_active, r.last_run_at, r.fail_streak
           FROM social_rules r LEFT JOIN social_templates t ON t.id = r.template_id
          ORDER BY r.id DESC",
    )
    .fetch_all(&state.pool)
    .await?;
    let accounts = active_accounts(&state).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("rules", &rules);
    ctx.insert("accounts", &accounts);
    ctx.insert("event_kinds", &["post.created", "order.created"]);
    if let Some(e) = q.error.as_deref().filter(|e| matches!(*e, "input")) {
        ctx.insert("error", e);
    }
    ctx.insert("ok", &q.ok.is_some());
    Ok(render(&state, "admin/social_rules.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct RulesQuery {
    pub error: Option<String>,
    pub ok: Option<String>,
}

#[derive(Deserialize)]
pub struct RuleForm {
    pub name: String,
    pub trigger_kind: String,
    pub trigger_spec: String,
    pub template_body: String,
    #[serde(default)]
    pub account_ids: Vec<i64>,
    pub auto_level: String,
    pub hold_minutes: i32,
    pub max_per_hour: i32,
    #[serde(default)]
    pub quiet_from: String,
    #[serde(default)]
    pub quiet_to: String,
}

fn parse_quiet(s: &str) -> Option<chrono::NaiveTime> {
    chrono::NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

/// 화이트리스트 — 폼 값이 그대로 컬럼에 들어가지 않게 한다.
fn valid_rule_form(form: &RuleForm) -> bool {
    !form.name.trim().is_empty()
        && matches!(form.trigger_kind.as_str(), "event" | "schedule")
        && !form.trigger_spec.trim().is_empty()
        && !form.template_body.trim().is_empty()
        && !form.account_ids.is_empty()
        && matches!(form.auto_level.as_str(), "suggest" | "hold" | "publish")
}

/// POST /admin/social/rules — 생성.
pub async fn rule_create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    // account_ids 가 반복 체크박스 필드라 axum_extra::extract::Form 이 필요하다
    // (PostForm 과 같은 이유, D-253) — 일반 axum::Form 은 이걸 시퀀스로 못 읽는다.
    axum_extra::extract::Form(form): axum_extra::extract::Form<RuleForm>,
) -> Result<Redirect> {
    if !valid_rule_form(&form) {
        return Ok(Redirect::to("/admin/social/rules?error=input"));
    }
    let mut tx = state.pool.begin().await?;
    let (template_id,): (i64,) =
        sqlx::query_as("INSERT INTO social_templates (name, body) VALUES ($1, $2) RETURNING id")
            .bind(form.name.trim())
            .bind(form.template_body.trim())
            .fetch_one(&mut *tx)
            .await?;
    let account_ids = form.account_ids.iter().map(i64::to_string).collect::<Vec<_>>().join(" ");
    sqlx::query(
        "INSERT INTO social_rules (name, trigger_kind, trigger_spec, template_id, account_ids,
                                    auto_level, hold_minutes, max_per_hour, quiet_from, quiet_to)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
    )
    .bind(form.name.trim())
    .bind(&form.trigger_kind)
    .bind(form.trigger_spec.trim())
    .bind(template_id)
    .bind(&account_ids)
    .bind(&form.auto_level)
    .bind(form.hold_minutes.max(0))
    .bind(form.max_per_hour.max(0))
    .bind(parse_quiet(&form.quiet_from))
    .bind(parse_quiet(&form.quiet_to))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/social/rules?ok=1"))
}

/// POST /admin/social/rules/{id}/toggle — 활성/비활성 전환. 자동 비활성(D-258 §10-5 #5)된
/// 규칙을 사람이 다시 켤 때도 이 경로다 — 켤 때 연속 실패를 초기화한다(원인을 고쳤다고 보고).
pub async fn rule_toggle(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query(
        "UPDATE social_rules SET is_active = NOT is_active,
                fail_streak = CASE WHEN is_active THEN fail_streak ELSE 0 END
          WHERE id = $1",
    )
    .bind(id)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/social/rules?ok=1"))
}

/// POST /admin/social/rules/{id}/delete.
pub async fn rule_delete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM social_rules WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/social/rules?ok=1"))
}

// ───────────────────────── ⑤ 승인 흐름 (D-259, Phase 2.5) ─────────────────────────
//
// 위키 승인 화면(D-038)은 diff 를 안 보여주고 승인/반려 시 작성자에게 알림도 안 간다
// (조사로 확인). PRD §4-4 가 요구하는 셋 — ①이력 ②알림 ③반려는 그대로 둔다 — 을 여기서
// 채운다. 승인 이후 재수정→재검토 되돌리기는 만들지 않는다 — 예약된 포스트를 편집하는
// 기능 자체가 이 코드베이스에 없다(취소/재시도/삭제뿐). 없는 진입점의 방어를 만드는 건
// 추측성 설계라 스코프에서 뺐다(D-259).

#[derive(Serialize, sqlx::FromRow)]
struct ReviewRow {
    id: i64,
    body: String,
    link_url: String,
    scheduled_at: Option<DateTime<Utc>>,
    author_name: Option<String>,
    pending_account_ids: String,
}

/// GET /admin/social/review — 검토 대기 목록.
pub async fn review_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::SocialApprove>,
    Query(q): Query<RulesQuery>,
) -> Result<Response> {
    let rows = sqlx::query_as::<_, ReviewRow>(
        "SELECT p.id, p.body, p.link_url, p.scheduled_at, u.nickname AS author_name, p.pending_account_ids
           FROM social_posts p LEFT JOIN users u ON u.id = p.author_id
          WHERE p.status = 'review' ORDER BY p.scheduled_at",
    )
    .fetch_all(&state.pool)
    .await?;
    let accounts = active_accounts(&state).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("reviews", &rows);
    ctx.insert("accounts", &accounts);
    if let Some(e) = q.error.as_deref().filter(|e| matches!(*e, "input")) {
        ctx.insert("error", e);
    }
    ctx.insert("ok", &q.ok.is_some());
    Ok(render(&state, "admin/social_review.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ReviewActionForm {
    /// 수정 후 승인일 때만 채워진다(그대로 승인이면 폼에 없거나 원문과 같다).
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub reason: String,
}

/// body, link_url, utm_campaign, scheduled_at, pending_account_ids, author_id
type ReviewRawRow = (String, String, String, Option<DateTime<Utc>>, String, Option<i64>);

/// review 상태 글 하나를 승인 확정한다(그대로 또는 수정 후) — 공통 로직.
/// 전달을 여기서 **비로소 만든다**(§7-2 — 검토 중엔 문구가 바뀔 수 있어 확정 시점이 아니다).
async fn approve_review_post(
    state: &AppState,
    approver: &crate::auth::CurrentUser,
    id: i64,
    new_body: Option<&str>,
    reason: &str,
) -> Result<()> {
    let row: Option<ReviewRawRow> = sqlx::query_as(
        "SELECT body, link_url, utm_campaign, scheduled_at, pending_account_ids, author_id
           FROM social_posts WHERE id = $1 AND status = 'review'",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((old_body, link_url, utm_campaign, scheduled_at, pending_account_ids, author_id)) = row else {
        return Ok(()); // 이미 처리됐거나 없음 — 조용히 무시(중복 클릭 방어)
    };
    let scheduled_at = scheduled_at.unwrap_or_else(Utc::now);
    let body = new_body.unwrap_or(&old_body);
    let edited = new_body.is_some_and(|b| b != old_body);

    let ids: Vec<i64> = pending_account_ids.split_whitespace().filter_map(|s| s.parse().ok()).collect();
    let accounts: Vec<(i64, String)> = if ids.is_empty() {
        vec![]
    } else {
        sqlx::query_as("SELECT id, kind FROM social_accounts WHERE id = ANY($1) AND is_active").bind(&ids).fetch_all(&state.pool).await?
    };

    let mut tx = state.pool.begin().await?;
    if edited {
        // 이력 — wiki_revisions 와 같은 모양. 승인자가 자기가 고친 것도 남긴다(누가 무엇을 왜 바꿨나).
        sqlx::query("INSERT INTO social_post_revisions (post_id, body, editor_id, editor_name, reason) VALUES ($1,$2,$3,$4,$5)")
            .bind(id)
            .bind(body)
            .bind(approver.id)
            .bind(&approver.nickname)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE social_posts SET body = $2, status = 'scheduled', approved_by = $3 WHERE id = $1")
        .bind(id)
        .bind(body)
        .bind(approver.id)
        .execute(&mut *tx)
        .await?;
    for (aid, kind) in &accounts {
        let link = social::append_utm(&link_url, kind, &utm_campaign);
        let rendered = social::render(body, &link, kind);
        sqlx::query("INSERT INTO social_deliveries (post_id, account_id, rendered_body, next_attempt_at) VALUES ($1,$2,$3,$4)")
            .bind(id)
            .bind(aid)
            .bind(&rendered.body)
            .bind(scheduled_at)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;

    if let Some(author_id) = author_id {
        let key = if edited { "nt.social_review_edited_approved" } else { "nt.social_review_approved" };
        notify_user(state, author_id, &format!("{key}\u{1f}{}", approver.nickname)).await;
    }
    Ok(())
}

/// POST /admin/social/review/{id}/approve — 그대로 승인.
pub async fn review_approve(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::SocialApprove>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    approve_review_post(&state, &user, id, None, "").await?;
    Ok(Redirect::to("/admin/social/review?ok=1"))
}

/// POST /admin/social/review/{id}/edit_approve — 그 자리에서 고친 뒤 승인(§4-4 인라인 수정).
pub async fn review_edit_approve(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::SocialApprove>,
    Path(id): Path<i64>,
    Form(form): Form<ReviewActionForm>,
) -> Result<Redirect> {
    let body = form.body.trim();
    if body.is_empty() {
        return Ok(Redirect::to("/admin/social/review?error=input"));
    }
    approve_review_post(&state, &user, id, Some(body), form.reason.trim()).await?;
    Ok(Redirect::to("/admin/social/review?ok=1"))
}

/// POST /admin/social/review/{id}/reject — 반려. 방향 자체가 틀린 글은 고치는 게 아니라
/// 되돌린다(§4-4) — 승인자가 고쳐 쓰는 게 기본이 되면 그건 승인이 아니라 대필이다.
pub async fn review_reject(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::SocialApprove>,
    Path(id): Path<i64>,
    Form(form): Form<ReviewActionForm>,
) -> Result<Redirect> {
    let (author_id,): (Option<i64>,) =
        sqlx::query_as("SELECT author_id FROM social_posts WHERE id = $1 AND status = 'review'").bind(id).fetch_optional(&state.pool).await?.unwrap_or((None,));
    sqlx::query("UPDATE social_posts SET status = 'draft', reject_reason = $2 WHERE id = $1 AND status = 'review'")
        .bind(id)
        .bind(form.reason.trim())
        .execute(&state.pool)
        .await?;
    if let Some(author_id) = author_id {
        notify_user(&state, author_id, &format!("nt.social_review_rejected\u{1f}{}", user.nickname)).await;
    }
    Ok(Redirect::to("/admin/social/review?ok=1"))
}

/// `SocialApprove` 보유자 전원에게 알림(새 검토 요청) — SuperAdmin 도 그룹 없이 전 권한을
/// 자동 보유하므로 `is_admin` 을 함께 본다.
async fn notify_approvers(state: &AppState, message: &str) {
    if let Err(e) = sqlx::query(
        "INSERT INTO notifications (user_id, message)
           SELECT DISTINCT u.id FROM users u
            LEFT JOIN user_groups ug ON ug.user_id = u.id
            LEFT JOIN member_group_caps c ON c.group_id = ug.group_id AND c.capability = 'social_approve'
          WHERE u.is_admin OR c.capability IS NOT NULL",
    )
    .bind(message)
    .execute(&state.pool)
    .await
    {
        tracing::warn!(target: "ondol_core::handlers", "[social-review] 승인자 알림 실패: {e}");
    }
}

/// 특정 회원 한 명에게 알림 (승인/반려 결과를 작성자에게).
async fn notify_user(state: &AppState, user_id: i64, message: &str) {
    if let Err(e) = sqlx::query("INSERT INTO notifications (user_id, message) VALUES ($1, $2)").bind(user_id).bind(message).execute(&state.pool).await {
        tracing::warn!(target: "ondol_core::handlers", "[social-review] 작성자 알림 실패: {e}");
    }
}

// ───────────────────────── ⑥ 캠페인 (D-259, Phase 2.5) ─────────────────────────

#[derive(Serialize, sqlx::FromRow)]
struct CampaignRow {
    id: i64,
    name: String,
    utm_source: String,
    utm_campaign: String,
    starts_on: Option<chrono::NaiveDate>,
    ends_on: Option<chrono::NaiveDate>,
    is_archived: bool,
    post_count: i64,
}

/// GET /admin/social/campaigns — 목록 + 생성 폼.
pub async fn campaigns_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
) -> Result<Response> {
    let rows = sqlx::query_as::<_, CampaignRow>(
        "SELECT c.id, c.name, c.utm_source, c.utm_campaign, c.starts_on, c.ends_on, c.is_archived,
                (SELECT COUNT(*) FROM social_posts p WHERE p.campaign_id = c.id) AS post_count
           FROM social_campaigns c ORDER BY c.id DESC",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("campaigns", &rows);
    Ok(render(&state, "admin/social_campaigns.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct CampaignForm {
    pub name: String,
    #[serde(default)]
    pub utm_source: String,
    #[serde(default)]
    pub utm_campaign: String,
    #[serde(default)]
    pub starts_on: String,
    #[serde(default)]
    pub ends_on: String,
}

/// POST /admin/social/campaigns — 생성(작성 화면의 "+ 새 캠페인" 인라인 생성도 이 경로).
pub async fn campaign_create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Form(form): Form<CampaignForm>,
) -> Result<Redirect> {
    let name = form.name.trim();
    if name.is_empty() {
        return Ok(Redirect::to("/admin/social/campaigns?error=input"));
    }
    sqlx::query(
        "INSERT INTO social_campaigns (name, utm_source, utm_campaign, starts_on, ends_on)
         VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(name)
    .bind(form.utm_source.trim())
    .bind(form.utm_campaign.trim())
    .bind(chrono::NaiveDate::parse_from_str(form.starts_on.trim(), "%Y-%m-%d").ok())
    .bind(chrono::NaiveDate::parse_from_str(form.ends_on.trim(), "%Y-%m-%d").ok())
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/social/campaigns?ok=1"))
}

/// POST /admin/social/campaigns/{id}/archive — 보관(삭제 아님, 과거 포스트의 집계 기준이라 남긴다).
pub async fn campaign_archive(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_campaigns SET is_archived = NOT is_archived WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/social/campaigns?ok=1"))
}

// ───────────────────────── ⑦ 슬롯 큐 + 반자동 브리지 (D-260, Phase 3) ─────────────────────────
//
// 슬롯 채움은 워커(`socialpub::worker::evaluate_slots`)가 한다 — 여기는 슬롯 CRUD, 재활용
// 큐 관리(에버그린 표시/해제), Tier D 반자동 브리지(§6-3)의 "완료 처리"만 다룬다.

/// 재활용 후보로 보여줄 최소 경과일 — §10-4 "M개월 뒤"의 M. 정확한 성과 지표(§9-4가 이미
/// "social_metrics는 아직 없다"고 명시)가 없어 **경과일 + 링크 보유**로만 추린다 — 진짜
/// 성과 기반 추천은 post 단위 유입 집계가 생긴 뒤의 후속 과제다(D-260, 정직하게 스코프 컷).
const RECYCLE_MIN_AGE_DAYS: i64 = 90;

#[derive(Serialize, sqlx::FromRow)]
pub struct SlotRow {
    id: i64,
    trigger_spec: String,
    account_ids: String,
    is_active: bool,
    last_filled_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct EvergreenRow {
    id: i64,
    body: String,
    link_url: String,
    evergreen_recycled_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct RecycleCandidateRow {
    id: i64,
    body: String,
    link_url: String,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct ManualPendingRow {
    delivery_id: i64,
    post_id: i64,
    body: String,
    link_url: String,
    kind: String,
    label: String,
    /// 반자동 브리지 채널의 `credential` = 글쓰기 페이지 URL(§6-3, 자격증명이 아니다).
    write_url: String,
}

/// GET /admin/social/queue — 슬롯·재활용 큐·반자동 브리지 대기열.
pub async fn queue_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(q): Query<RulesQuery>,
) -> Result<Response> {
    let slots = sqlx::query_as::<_, SlotRow>("SELECT id, trigger_spec, account_ids, is_active, last_filled_at FROM social_slots ORDER BY id").fetch_all(&state.pool).await?;
    let queue = sqlx::query_as::<_, EvergreenRow>(
        "SELECT id, body, link_url, evergreen_recycled_at FROM social_posts
          WHERE is_evergreen AND status = 'done' ORDER BY evergreen_recycled_at NULLS FIRST, id",
    )
    .fetch_all(&state.pool)
    .await?;
    let candidates = sqlx::query_as::<_, RecycleCandidateRow>(
        "SELECT id, body, link_url, created_at FROM social_posts
          WHERE status = 'done' AND NOT is_evergreen AND link_url <> ''
            AND created_at <= now() - ($1 || ' days')::interval
          ORDER BY created_at DESC LIMIT 20",
    )
    .bind(RECYCLE_MIN_AGE_DAYS.to_string())
    .fetch_all(&state.pool)
    .await?;

    let manual_rows: Vec<(i64, i64, String, String, String, String, String)> = sqlx::query_as(
        "SELECT d.id, p.id, p.body, p.link_url, a.kind, a.label, a.credential
           FROM social_deliveries d
           JOIN social_posts p ON p.id = d.post_id
           JOIN social_accounts a ON a.id = d.account_id
          WHERE d.status = $1 ORDER BY d.id",
    )
    .bind(social::MANUAL_PENDING)
    .fetch_all(&state.pool)
    .await?;
    let manual: Vec<ManualPendingRow> = manual_rows
        .into_iter()
        .map(|(delivery_id, post_id, body, link_url, kind, label, enc)| {
            let write_url = crate::crypto::decrypt(&state.config.app_secret, &enc).unwrap_or_default();
            ManualPendingRow { delivery_id, post_id, body, link_url, kind, label, write_url }
        })
        .collect();

    let accounts = active_accounts(&state).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("slots", &slots);
    ctx.insert("queue", &queue);
    ctx.insert("candidates", &candidates);
    ctx.insert("manual", &manual);
    ctx.insert("accounts", &accounts);
    if let Some(e) = q.error.as_deref().filter(|e| matches!(*e, "input")) {
        ctx.insert("error", e);
    }
    ctx.insert("ok", &q.ok.is_some());
    Ok(render(&state, "admin/social_queue.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct SlotForm {
    pub trigger_spec: String,
    #[serde(default)]
    pub account_ids: Vec<i64>,
}

/// POST /admin/social/queue/slots — 슬롯 생성. `trigger_spec`은 규칙과 같은 형식이라
/// `domain::social_rule::parse_schedule`로 미리 검증한다 — 여기서 안 걸러지면 워커가
/// 매 틱 조용히 파싱 실패만 로그로 남기고 그 슬롯은 영원히 안 채워진다.
pub async fn slot_create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<SlotForm>,
) -> Result<Redirect> {
    if crate::domain::social_rule::parse_schedule(form.trigger_spec.trim()).is_none() || form.account_ids.is_empty() {
        return Ok(Redirect::to("/admin/social/queue?error=input"));
    }
    let account_ids = form.account_ids.iter().map(i64::to_string).collect::<Vec<_>>().join(" ");
    sqlx::query("INSERT INTO social_slots (trigger_spec, account_ids) VALUES ($1, $2)")
        .bind(form.trigger_spec.trim())
        .bind(&account_ids)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

pub async fn slot_toggle(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_slots SET is_active = NOT is_active WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

pub async fn slot_delete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM social_slots WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

/// POST /admin/social/queue/evergreen/{id}/add — 재활용 큐에 추가. **이 클릭이 §10-4가
/// 말하는 L1이다** — 사람이 이 글을 "다시 써도 좋다"고 판단한 순간.
pub async fn evergreen_add(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_posts SET is_evergreen = TRUE WHERE id = $1 AND status = 'done'").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

pub async fn evergreen_remove(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_posts SET is_evergreen = FALSE WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

/// POST /admin/social/queue/manual/{id}/complete — Tier D 반자동 브리지(§6-3)의 마지막
/// 확인. 사람이 붙여넣고 발행 버튼을 실제로 눌렀다는 자기 신고다 — 우리가 검증할 방법이
/// 없다(공식 API가 없는 채널이라는 게 애초 전제).
pub async fn manual_complete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_deliveries SET status = 'sent', sent_at = now() WHERE id = $1 AND status = $2")
        .bind(id)
        .bind(social::MANUAL_PENDING)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn week_start_is_monday_for_every_day_of_the_week() {
        // 2026-08-10 은 월요일.
        let monday = NaiveDate::from_ymd_opt(2026, 8, 10).unwrap();
        for i in 0..7 {
            let d = monday + chrono::Duration::days(i);
            assert_eq!(week_start(d), monday, "{d} 의 주 시작이 어긋남");
        }
        // 다음 주 월요일은 자기 자신.
        let next = monday + chrono::Duration::days(7);
        assert_eq!(week_start(next), next);
    }

    #[test]
    fn year_month_parsing_rejects_garbage() {
        assert_eq!(parse_year_month("2026-08"), Some((2026, 8)));
        assert_eq!(parse_year_month(" 2026-01 "), Some((2026, 1)));
        // 잘못된 값은 None → 호출부가 이번 달로 떨어뜨린다(화면이 죽지 않는다).
        assert_eq!(parse_year_month("2026-13"), None, "13월은 없다");
        assert_eq!(parse_year_month("2026-00"), None);
        assert_eq!(parse_year_month("nope"), None);
        assert_eq!(parse_year_month(""), None);
    }

    #[test]
    fn month_stepping_wraps_across_the_year() {
        assert_eq!(prev_month(2026, 1), (2025, 12));
        assert_eq!(next_month(2026, 12), (2027, 1));
        assert_eq!(prev_month(2026, 8), (2026, 7));
        assert_eq!(next_month(2026, 8), (2026, 9));
    }

    #[test]
    fn month_grid_always_fills_whole_weeks() {
        // 격자가 7의 배수가 아니면 달력 레이아웃이 깨진다.
        for (y, m) in [(2026, 1), (2026, 2), (2026, 8), (2026, 12), (2024, 2), (2027, 3)] {
            let (start, cells) = month_grid(y, m);
            assert_eq!(cells % 7, 0, "{y}-{m}: {cells}칸은 주 단위가 아니다");
            assert_eq!(start.weekday(), chrono::Weekday::Mon, "{y}-{m}: 월요일에서 시작해야 한다");
        }
    }

    #[test]
    fn month_grid_covers_the_entire_month() {
        // 말일이 격자 밖으로 밀려나면 그 날 예약이 화면에서 사라진다.
        for (y, m, last_day) in [(2026, 1, 31), (2026, 2, 28), (2024, 2, 29), (2026, 12, 31)] {
            let (start, cells) = month_grid(y, m);
            let end = start + chrono::Duration::days(cells as i64 - 1);
            let first = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
            let last = NaiveDate::from_ymd_opt(y, m, last_day).unwrap();
            assert!(start <= first, "{y}-{m}: 1일이 격자 앞으로 벗어났다");
            assert!(end >= last, "{y}-{m}: 말일이 격자 뒤로 벗어났다");
        }
    }

    #[test]
    fn month_grid_survives_an_invalid_month() {
        // 쿼리스트링으로 아무 값이나 들어와도 화면이 죽으면 안 된다.
        let (start, cells) = month_grid(2026, 13);
        assert_eq!(cells % 7, 0);
        assert_eq!(start.weekday(), chrono::Weekday::Mon);
    }

    #[test]
    fn month_and_week_views_share_the_same_first_weekday() {
        // 두 뷰의 열이 어긋나면 사용자가 요일을 잘못 읽는다.
        let (m_start, _) = month_grid(2026, 8);
        assert_eq!(m_start.weekday(), week_start(m_start).weekday());
    }

    #[test]
    fn week_start_crosses_month_and_year_boundaries() {
        // 2027-01-01 은 금요일 → 그 주 월요일은 2026-12-28.
        let jan1 = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        assert_eq!(week_start(jan1), NaiveDate::from_ymd_opt(2026, 12, 28).unwrap());
    }
}
