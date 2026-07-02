use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect,
};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::application::order_status::{ChangeOrderStatusService, ChangeStatusRequest};
use crate::application::register_member::{RegisterMemberService, RegisterRequest};
use crate::auth::{current_user, CurrentUser};
use crate::domain::access::Capability;
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::infrastructure::order_repository::SeaOrmOrderRepository;
use crate::entities::{
    board_groups, boards, comments, menus, pages, point_history, posts, reports, site_settings,
    users,
};
use crate::error::Result;
use crate::{points, AppState};

use super::{page_context, render};
// 테마는 전부 패키지(themes/<id>/) — 내장 색상 테마(default/dark/forest)도 패키지로 이관됨 (D-066).
// 활성/검증/목록은 installed_themes()를 단일 기준으로 쓴다.

/// 특정 관리 권한 보유자만 통과 (D-048). 슈퍼관리자/is_admin은 모든 권한.
pub async fn require_cap(
    state: &AppState,
    session: &Session,
    cap: crate::domain::access::Capability,
) -> Result<Option<CurrentUser>> {
    let user = current_user(&state.db, session).await?;
    match user {
        Some(u) if u.has(cap) => Ok(Some(u)),
        _ => Ok(None),
    }
}

/// 관리 권한을 하나라도 가진 스태프만 통과 (대시보드 등 공통 진입).
async fn require_staff(state: &AppState, session: &Session) -> Result<Option<CurrentUser>> {
    let user = current_user(&state.db, session).await?;
    match user {
        Some(u) if u.access().is_staff() => Ok(Some(u)),
        _ => Ok(None),
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct BoardRow {
    id: i64,
    slug: String,
    name: String,
    description: String,
    write_level: i64,
    group_name: Option<String>,
    manager_name: Option<String>,
    manager_count: i64,
    skin: String,
    post_count: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct MemberRow {
    id: i64,
    username: String,
    nickname: String,
    email: String,
    is_admin: bool,
    level: i64,
    point: i64,
    is_dormant: bool,
    withdrawing: bool,
    created_at: DateTime<Utc>,
    post_count: i64,
}

#[derive(Deserialize)]
pub struct BoardForm {
    /// 수정 폼은 slug를 보내지 않으므로(고정값) 기본값을 허용한다
    #[serde(default)]
    pub slug: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub group_id: String,
    #[serde(default)]
    pub categories: String,
    #[serde(default)]
    pub skin: String,
    // 권한 레벨/포인트 (D-019) — 생성 폼은 보내지 않으므로 기본값 사용
    pub list_level: Option<i64>,
    pub read_level: Option<i64>,
    pub write_level: Option<i64>,
    pub comment_level: Option<i64>,
    pub download_level: Option<i64>,
    pub point_write: Option<i64>,
    pub point_comment: Option<i64>,
    pub point_download: Option<i64>,
    /// 부관리자 아이디(username). 빈 값이면 해제
    #[serde(default)]
    pub manager: String,
}

#[derive(Deserialize)]
pub struct GroupForm {
    pub name: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

#[derive(Deserialize)]
pub struct MenuForm {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
    /// 상위 메뉴 id 문자열 (빈 값=최상위, D-050)
    #[serde(default)]
    pub parent: String,
}

#[derive(Deserialize)]
pub struct MemberUpdateForm {
    pub nickname: String,
    pub email: String,
    #[serde(default)]
    pub is_admin: Option<String>,
    // 순위(레벨)는 그룹 배정으로 관리한다 (D-048) — level 필드 폐지
    /// 차단 (D-021)
    #[serde(default)]
    pub is_blocked: Option<String>,
}

#[derive(Deserialize)]
pub struct PointForm {
    pub amount: i64,
    pub reason: String,
}

#[derive(Deserialize)]
pub struct MailForm {
    /// "1"이면 전체 회원에게. 비어 있으면 아래 ids로 선택 발송.
    #[serde(default)]
    pub all: Option<String>,
    /// 선택 발송 시 받는 회원 id들(체크박스 다중 선택).
    #[serde(default)]
    pub ids: Vec<i64>,
    pub subject: String,
    pub body: String,
}

#[derive(Deserialize)]
pub struct SettingsForm {
    pub theme: String,
    /// 렌더 모드 (D-066 P3): classic(서버 렌더) | headless(외부 Next/Vue가 API로 렌더)
    #[serde(default)]
    pub render_mode: String,
    #[serde(default)]
    pub site_name: String,
    #[serde(default)]
    pub site_description: String,
    #[serde(default)]
    pub footer_text: String,
    // 운영/스팸 방어 (D-021)
    #[serde(default)]
    pub write_interval_sec: String,
    #[serde(default)]
    pub banned_words: String,
    #[serde(default)]
    pub banned_ips: String,
    #[serde(default)]
    pub admin_ips: String,
    /// 이메일 인증 가입 (D-022)
    #[serde(default)]
    pub require_email_verification: Option<String>,
    /// 휴면/탈퇴 유예 (D-023)
    #[serde(default)]
    pub dormant_days: String,
    #[serde(default)]
    pub withdraw_grace_days: String,
    /// 상점 (D-032/D-033)
    #[serde(default)]
    pub shop_bank_account: String,
    #[serde(default)]
    pub shop_point_rate: String,
    #[serde(default)]
    pub shop_ship_fee: String,
    #[serde(default)]
    pub shop_free_ship_threshold: String,
    /// 검색엔진 사이트 인증 (D-041)
    #[serde(default)]
    pub google_site_verification: String,
    #[serde(default)]
    pub naver_site_verification: String,
    /// 위키 접근제어 (D-047)
    #[serde(default)]
    pub wiki_create_level: String,
    #[serde(default)]
    pub wiki_edit_level: String,
    #[serde(default)]
    pub wiki_require_approval: Option<String>,
    /// 자동 등업 (D-058)
    #[serde(default)]
    pub promotion_allow_demote: Option<String>,
    #[serde(default)]
    pub promotion_bonus_point: String,
    /// 상단 공지 바 (D-063)
    #[serde(default)]
    pub announce_text: String,
    #[serde(default)]
    pub announce_link: String,
}

pub async fn dashboard(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_staff(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let member_cnt = users::Entity::find().count(&state.db).await?;
    let board_cnt = boards::Entity::find().count(&state.db).await?;
    let post_cnt = posts::Entity::find().count(&state.db).await?;
    let comment_cnt = comments::Entity::find().count(&state.db).await?;

    // 방문자 통계 (D-021)
    #[derive(Serialize, sqlx::FromRow)]
    struct DayCount {
        day: String,
        cnt: i64,
    }
    let visitors_today: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM visitor_log WHERE visit_date = CURRENT_DATE")
            .fetch_one(&state.pool)
            .await?;
    let visitors_yesterday: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM visitor_log WHERE visit_date = CURRENT_DATE - 1",
    )
    .fetch_one(&state.pool)
    .await?;
    let visitors_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM visitor_log")
        .fetch_one(&state.pool)
        .await?;
    let visitors_week = sqlx::query_as::<_, DayCount>(
        r#"SELECT visit_date::text AS day, COUNT(*) AS cnt
           FROM visitor_log WHERE visit_date > CURRENT_DATE - 7
           GROUP BY visit_date ORDER BY visit_date DESC"#,
    )
    .fetch_all(&state.pool)
    .await?;

    // 상점 주문 현황 (D-033)
    let pending_orders: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM shop_orders WHERE status = 'pending'")
            .fetch_one(&state.pool)
            .await?;
    let paid_orders: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM shop_orders WHERE status IN ('paid','shipping')")
            .fetch_one(&state.pool)
            .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("stat_pending_orders", &pending_orders);
    ctx.insert("stat_active_orders", &paid_orders);
    ctx.insert("stat_members", &member_cnt);
    ctx.insert("stat_boards", &board_cnt);
    ctx.insert("stat_posts", &post_cnt);
    ctx.insert("stat_comments", &comment_cnt);
    ctx.insert("visitors_today", &visitors_today);
    ctx.insert("visitors_yesterday", &visitors_yesterday);
    ctx.insert("visitors_total", &visitors_total);
    ctx.insert("visitors_week", &visitors_week);
    Ok(render(&state, "admin/dashboard.html", &ctx)?.into_response())
}

// ----- 접속자 통계 (D-029, 그누보드 접속자집계 대응) -----

/// User-Agent 문자열에서 (브라우저, OS, 기기)를 추정한다 — 표시용 간이 분류
fn parse_user_agent(ua: &str) -> (&'static str, &'static str, &'static str) {
    let lower = ua.to_lowercase();
    let is_bot = lower.contains("bot") || lower.contains("crawl") || lower.contains("spider");
    let browser = if is_bot {
        "봇"
    } else if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("OPR/") || ua.contains("Opera") {
        "Opera"
    } else if ua.contains("SamsungBrowser") {
        "Samsung Internet"
    } else if ua.contains("Whale/") {
        "Whale"
    } else if ua.contains("Chrome/") || ua.contains("CriOS") {
        "Chrome"
    } else if ua.contains("Firefox/") || ua.contains("FxiOS") {
        "Firefox"
    } else if ua.contains("Safari/") {
        "Safari"
    } else if ua.contains("MSIE") || ua.contains("Trident") {
        "IE"
    } else if ua.is_empty() {
        "(없음)"
    } else {
        "기타"
    };
    let os = if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("iPhone") || ua.contains("iPad") {
        "iOS"
    } else if ua.contains("Mac OS X") {
        "macOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        "기타"
    };
    // 기기: iPad/안드로이드 태블릿(Android인데 Mobile 표기 없음)은 태블릿,
    // Mobile 표기가 있으면 모바일, 그 외는 데스크탑.
    // 한계: iPadOS 13+의 Safari는 데스크탑(Macintosh) UA를 보내므로 데스크탑으로 집계됨
    let device = if is_bot {
        "봇"
    } else if ua.contains("iPad") || ua.contains("Tablet") || (ua.contains("Android") && !ua.contains("Mobile")) {
        "태블릿"
    } else if ua.contains("Mobile") || ua.contains("iPhone") {
        "모바일"
    } else if ua.is_empty() {
        "기타"
    } else {
        "데스크탑"
    };
    (browser, os, device)
}

pub async fn visitors_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Stats).await? else {
        return Ok(Redirect::to("/").into_response());
    };

    // 최근 접속 100건 (시각/IP/브라우저/OS/유입경로)
    #[derive(sqlx::FromRow)]
    struct RawVisit {
        created_at: DateTime<Utc>,
        ip: String,
        user_agent: String,
        referer: String,
    }
    #[derive(Serialize)]
    struct VisitRow {
        created_at: DateTime<Utc>,
        ip: String,
        browser: &'static str,
        os: &'static str,
        device: &'static str,
        referer: String,
        user_agent: String,
    }
    let recent: Vec<VisitRow> = sqlx::query_as::<_, RawVisit>(
        "SELECT created_at, ip, user_agent, referer FROM visitor_log ORDER BY id DESC LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|v| {
        let (browser, os, device) = parse_user_agent(&v.user_agent);
        VisitRow { created_at: v.created_at, ip: v.ip, browser, os, device, referer: v.referer, user_agent: v.user_agent }
    })
    .collect();

    // 최근 30일 일별 방문자
    #[derive(Serialize, sqlx::FromRow)]
    struct DayCount {
        day: String,
        cnt: i64,
    }
    let daily = sqlx::query_as::<_, DayCount>(
        r#"SELECT visit_date::text AS day, COUNT(*) AS cnt
           FROM visitor_log WHERE visit_date > CURRENT_DATE - 30
           GROUP BY visit_date ORDER BY visit_date DESC"#,
    )
    .fetch_all(&state.pool)
    .await?;

    // 최근 30일 브라우저/OS 분포 (최대 5000건 표본)
    let agents: Vec<(String,)> = sqlx::query_as(
        "SELECT user_agent FROM visitor_log WHERE visit_date > CURRENT_DATE - 30 ORDER BY id DESC LIMIT 5000",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut browser_cnt: std::collections::HashMap<&'static str, i64> = Default::default();
    let mut os_cnt: std::collections::HashMap<&'static str, i64> = Default::default();
    let mut device_cnt: std::collections::HashMap<&'static str, i64> = Default::default();
    for (ua,) in &agents {
        let (b, o, d) = parse_user_agent(ua);
        *browser_cnt.entry(b).or_default() += 1;
        *os_cnt.entry(o).or_default() += 1;
        *device_cnt.entry(d).or_default() += 1;
    }
    let sorted_desc = |m: std::collections::HashMap<&'static str, i64>| {
        let mut v: Vec<(&'static str, i64)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v
    };

    // 그래프 데이터 (D-029): 최근 30일을 일별 × (전체/기기/OS/브라우저)로 집계해
    // JSON으로 내려주고, 템플릿의 Chart.js가 버튼 전환으로 그린다 (페이지 이동 없음)
    let day_rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT visit_date::text, user_agent FROM visitor_log WHERE visit_date > CURRENT_DATE - 30 LIMIT 20000",
    )
    .fetch_all(&state.pool)
    .await?;
    let today = chrono::Utc::now().date_naive();
    let days: Vec<String> = (0..30)
        .rev()
        .map(|i| (today - chrono::Duration::days(i)).format("%Y-%m-%d").to_string())
        .collect();
    let day_idx: std::collections::HashMap<&str, usize> =
        days.iter().enumerate().map(|(i, d)| (d.as_str(), i)).collect();
    let mut total = vec![0i64; days.len()];
    let mut by_device: std::collections::HashMap<&'static str, Vec<i64>> = Default::default();
    let mut by_os: std::collections::HashMap<&'static str, Vec<i64>> = Default::default();
    let mut by_browser: std::collections::HashMap<&'static str, Vec<i64>> = Default::default();
    let len = days.len();
    for (date, ua) in &day_rows {
        let Some(&i) = day_idx.get(date.as_str()) else { continue };
        total[i] += 1;
        let (b, o, d) = parse_user_agent(ua);
        by_device.entry(d).or_insert_with(|| vec![0; len])[i] += 1;
        by_os.entry(o).or_insert_with(|| vec![0; len])[i] += 1;
        by_browser.entry(b).or_insert_with(|| vec![0; len])[i] += 1;
    }
    let chart_data = serde_json::json!({
        "days": days, "total": total,
        "device": by_device, "os": by_os, "browser": by_browser,
    });

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("recent", &recent);
    ctx.insert("daily", &daily);
    ctx.insert("browser_stats", &sorted_desc(browser_cnt));
    ctx.insert("os_stats", &sorted_desc(os_cnt));
    ctx.insert("device_stats", &sorted_desc(device_cnt));
    ctx.insert("chart_data", &chart_data);
    Ok(render(&state, "admin/visitors.html", &ctx)?.into_response())
}

// ----- 게시판 관리 -----

/// GET /admin/boards — 게시판 목록(이름/주소 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn boards(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Boards).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM boards b WHERE ($1 = '' OR b.name ILIKE $2 OR b.slug ILIKE $2)",
    )
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    let board_list = sqlx::query_as::<_, BoardRow>(
        r#"SELECT b.id, b.slug, b.name, b.description, b.write_level, b.skin,
                  g.name AS group_name, m.username AS manager_name,
                  (SELECT COUNT(*) FROM board_managers bm WHERE bm.board_id = b.id) AS manager_count,
                  (SELECT COUNT(*) FROM posts p WHERE p.board_id = b.id) AS post_count
           FROM boards b
           LEFT JOIN board_groups g ON g.id = b.group_id
           LEFT JOIN users m ON m.id = b.manager_id
           WHERE ($1 = '' OR b.name ILIKE $2 OR b.slug ILIKE $2)
           ORDER BY b.id LIMIT $3 OFFSET $4"#,
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("boards", &board_list);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/boards.html", &ctx)?.into_response())
}

/// GET /admin/boards/new — 새 게시판 등록 폼
pub async fn board_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Boards).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let groups = board_groups::Entity::find()
        .order_by_asc(board_groups::Column::SortOrder)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("groups", &groups);
    ctx.insert("skins", &installed_skins(&state));
    Ok(render(&state, "admin/board_new.html", &ctx)?.into_response())
}

fn parse_group_id(raw: &str) -> Option<i64> {
    raw.parse::<i64>().ok()
}

/// 설치된 스킨 패키지 목록 (D-066): `skins_dir` 하위에서 `templates/board.html`을 가진 디렉터리.
/// 반환 `(id, 표시이름)` — `skin.toml`의 `name = "..."` 있으면 사용, 없으면 id.
pub fn installed_skins(state: &AppState) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&state.config.skins_dir) else {
        return out;
    };
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.join("templates").join("board.html").is_file() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let name = std::fs::read_to_string(dir.join("skin.toml"))
            .ok()
            .and_then(|t| {
                t.lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("name") && l.contains('='))
                    .and_then(|l| l.split('=').nth(1))
                    .map(|v| v.trim().trim_matches('"').to_string())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        out.push((id, name));
    }
    out.sort();
    out
}

/// 설치된 테마 패키지 목록 (D-066): `themes_dir` 하위에서 `theme.toml`을 가진 디렉터리.
/// 반환 `(id, 표시이름)` — `theme.toml`의 `name = "..."` 있으면 사용, 없으면 id.
pub fn installed_themes(state: &AppState) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&state.config.themes_dir) else {
        return out;
    };
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.join("theme.toml").is_file() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let name = std::fs::read_to_string(dir.join("theme.toml"))
            .ok()
            .and_then(|t| {
                t.lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("name") && l.contains('='))
                    .and_then(|l| l.split('=').nth(1))
                    .map(|v| v.trim().trim_matches('"').to_string())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        out.push((id, name));
    }
    out.sort();
    out
}

fn normalize_skin(state: &AppState, raw: &str) -> String {
    // 기본 목록(list, 코어) 또는 설치된 스킨 패키지(gallery/blog/magazine…) id만 통과 (D-066).
    // gallery/blog도 이제 skins/ 패키지라 installed_skins로 검증된다.
    match raw {
        "list" => "list".to_string(),
        other if installed_skins(state).iter().any(|(id, _)| id == other) => other.to_string(),
        _ => "list".to_string(),
    }
}

fn clamp_level(v: Option<i64>, fallback: i64) -> i64 {
    v.unwrap_or(fallback).clamp(1, 10)
}

/// 부관리자 username → 회원 id (없거나 빈 값이면 None)
async fn resolve_manager(state: &AppState, username: &str) -> Result<Option<i64>> {
    let name = username.trim();
    if name.is_empty() {
        return Ok(None);
    }
    Ok(users::Entity::find()
        .filter(users::Column::Username.eq(name))
        .one(&state.db)
        .await?
        .map(|u| u.id))
}

/// 공백/쉼표/줄바꿈으로 구분된 username 목록 → 실재 회원 id (D-049 다중 관리자)
async fn resolve_managers(state: &AppState, raw: &str) -> Result<Vec<i64>> {
    let names: Vec<String> = raw
        .split([',', ' ', '\n', '\r', '\t'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ANY($1)")
        .bind(&names)
        .fetch_all(&state.pool)
        .await?;
    Ok(ids)
}

/// 게시판 관리자 명단(board_managers) 교체 + 대표 manager_id 동기화
async fn set_board_managers(state: &AppState, board_id: i64, manager_ids: &[i64]) -> Result<()> {
    sqlx::query("DELETE FROM board_managers WHERE board_id = $1")
        .bind(board_id)
        .execute(&state.pool)
        .await?;
    for uid in manager_ids {
        sqlx::query("INSERT INTO board_managers (board_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(board_id)
            .bind(uid)
            .execute(&state.pool)
            .await?;
    }
    Ok(())
}

pub async fn board_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<BoardForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let slug = form.slug.trim().to_lowercase();
    let name = form.name.trim();
    if !slug.is_empty()
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !name.is_empty()
    {
        let exists = boards::Entity::find()
            .filter(boards::Column::Slug.eq(&slug))
            .one(&state.db)
            .await?;
        if exists.is_none() {
            boards::ActiveModel {
                slug: Set(slug),
                name: Set(name.to_string()),
                description: Set(form.description.trim().to_string()),
                group_id: Set(parse_group_id(&form.group_id)),
                categories: Set(form.categories.trim().to_string()),
                skin: Set(normalize_skin(&state, &form.skin)),
                list_level: Set(clamp_level(form.list_level, 1)),
                read_level: Set(clamp_level(form.read_level, 1)),
                write_level: Set(clamp_level(form.write_level, 2)),
                comment_level: Set(clamp_level(form.comment_level, 2)),
                download_level: Set(clamp_level(form.download_level, 2)),
                point_write: Set(form.point_write.unwrap_or(10)),
                point_comment: Set(form.point_comment.unwrap_or(5)),
                point_download: Set(form.point_download.unwrap_or(0).max(0)),
                manager_id: Set(resolve_manager(&state, &form.manager).await?),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to("/admin/boards"))
}

pub async fn board_edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Boards).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(board) = boards::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/boards").into_response());
    };
    let groups = board_groups::Entity::find()
        .order_by_asc(board_groups::Column::SortOrder)
        .all(&state.db)
        .await?;
    // 게시판 관리자 명단 (D-049): board_managers의 username 목록
    let managers: Vec<String> = sqlx::query_scalar(
        "SELECT u.username FROM board_managers bm JOIN users u ON u.id = bm.user_id WHERE bm.board_id = $1 ORDER BY u.username",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    // 권한 등급(member_groups)을 드롭다운으로 — 순위(rank)가 곧 저장값 (D-048 #2)
    #[derive(Serialize, sqlx::FromRow)]
    struct PermGroup {
        name: String,
        rank: i64,
    }
    let perm_groups: Vec<PermGroup> = sqlx::query_as(
        "SELECT DISTINCT ON (rank) name, rank FROM member_groups ORDER BY rank, sort_order",
    )
    .fetch_all(&state.pool)
    .await?;
    let perm_ranks: Vec<i64> = perm_groups.iter().map(|g| g.rank).collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("board", &board);
    ctx.insert("groups", &groups);
    ctx.insert("managers", &managers.join(", "));
    ctx.insert("perm_groups", &perm_groups);
    ctx.insert("perm_ranks", &perm_ranks);
    ctx.insert("skins", &installed_skins(&state));
    Ok(render(&state, "admin/board_edit.html", &ctx)?.into_response())
}

pub async fn board_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<BoardForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let Some(board) = boards::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/boards"));
    };
    let name = form.name.trim();
    if !name.is_empty() {
        // 다중 관리자 (D-049): username 목록 → board_managers, 대표는 manager_id에 동기화(목록 표시용)
        let manager_ids = resolve_managers(&state, &form.manager).await?;
        let mut am: boards::ActiveModel = board.into();
        am.name = Set(name.to_string());
        am.description = Set(form.description.trim().to_string());
        am.group_id = Set(parse_group_id(&form.group_id));
        am.categories = Set(form.categories.trim().to_string());
        am.skin = Set(normalize_skin(&state, &form.skin));
        am.list_level = Set(clamp_level(form.list_level, 1));
        am.read_level = Set(clamp_level(form.read_level, 1));
        am.write_level = Set(clamp_level(form.write_level, 2));
        am.comment_level = Set(clamp_level(form.comment_level, 2));
        am.download_level = Set(clamp_level(form.download_level, 2));
        am.point_write = Set(form.point_write.unwrap_or(10));
        am.point_comment = Set(form.point_comment.unwrap_or(5));
        am.point_download = Set(form.point_download.unwrap_or(0).max(0));
        am.manager_id = Set(manager_ids.first().copied());
        am.update(&state.db).await?;
        set_board_managers(&state, id, &manager_ids).await?;
    }
    Ok(Redirect::to("/admin/boards"))
}

pub async fn board_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    // 디스크 파일(첨부·에디터 이미지)은 CASCADE 대상이 아니므로, 삭제 전에 잡큐에 적재해
    // 백그라운드 워커가 비동기로 지운다 (D-065). 게시물/댓글/첨부 행은 FK CASCADE로 삭제.
    crate::file_jobs::enqueue_for_boards(&state.pool, &[id]).await?;
    boards::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/boards"))
}

/// POST /admin/boards/bulk-delete — 선택한 게시판 일괄 삭제.
/// 단건 삭제와 동일하게 디스크 파일은 잡큐로 비동기 정리한다 (D-065).
pub async fn boards_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::file_jobs::enqueue_for_boards(&state.pool, &form.ids).await?;
        boards::Entity::delete_many()
            .filter(boards::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/boards"))
}

// ----- 게시판 그룹 관리 -----

pub async fn groups(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Boards).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let group_list = sqlx::query_as::<_, GroupRow>(
        r#"SELECT g.id, g.name, g.sort_order,
                  (SELECT COUNT(*) FROM boards b WHERE b.group_id = g.id) AS board_count
           FROM board_groups g ORDER BY g.sort_order, g.id"#,
    )
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("groups", &group_list);
    Ok(render(&state, "admin/groups.html", &ctx)?.into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct GroupRow {
    id: i64,
    name: String,
    sort_order: i64,
    board_count: i64,
}

pub async fn group_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<GroupForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let name = form.name.trim();
    if !name.is_empty() {
        board_groups::ActiveModel {
            name: Set(name.to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/groups"))
}

pub async fn group_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<GroupForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let name = form.name.trim();
    if !name.is_empty() {
        if let Some(group) = board_groups::Entity::find_by_id(id).one(&state.db).await? {
            let mut am: board_groups::ActiveModel = group.into();
            am.name = Set(name.to_string());
            am.sort_order = Set(form.sort_order.unwrap_or(0));
            am.update(&state.db).await?;
        }
    }
    Ok(Redirect::to("/admin/groups"))
}

pub async fn group_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    // 그룹 삭제 시 소속 게시판은 group_id가 NULL(기타)로 남는다 (ON DELETE SET NULL)
    board_groups::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/groups"))
}

/// POST /admin/groups/bulk-delete — 선택한 게시판그룹 일괄 삭제
/// (소속 게시판은 group_id가 NULL로 남는다, group_delete와 동일)
pub async fn groups_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        board_groups::Entity::delete_many()
            .filter(board_groups::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/groups"))
}

// ----- 메뉴 관리 -----

pub async fn menus_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Settings).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let all = menus::Entity::find()
        .order_by_asc(menus::Column::SortOrder)
        .order_by_asc(menus::Column::Id)
        .all(&state.db)
        .await?;
    // 트리 순서로 평탄화: 상위 → 그 하위들, 깊이(depth) 포함 (D-050 관리 목록)
    #[derive(Serialize)]
    struct MenuRow {
        id: i64,
        title: String,
        url: String,
        sort_order: i64,
        parent_id: Option<i64>,
        depth: i64,
    }
    let row = |m: &menus::Model, depth: i64| MenuRow {
        id: m.id,
        title: m.title.clone(),
        url: m.url.clone(),
        sort_order: m.sort_order,
        parent_id: m.parent_id,
        depth,
    };
    let mut menu_rows: Vec<MenuRow> = Vec::new();
    for top in all.iter().filter(|m| m.parent_id.is_none()) {
        menu_rows.push(row(top, 0));
        for child in all.iter().filter(|m| m.parent_id == Some(top.id)) {
            menu_rows.push(row(child, 1));
        }
    }
    // 안전망: 부모가 사라진 고아 항목도 최상위로 노출(누락 방지)
    for m in &all {
        if !menu_rows.iter().any(|r| r.id == m.id) {
            menu_rows.push(row(m, 0));
        }
    }
    // 상위 메뉴 후보 = 최상위 메뉴만 (2뎁스 유지)
    let top_menus = menus::Entity::find()
        .filter(menus::Column::ParentId.is_null())
        .order_by_asc(menus::Column::SortOrder)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("menu_list", &menu_rows);
    ctx.insert("top_menus", &top_menus);
    Ok(render(&state, "admin/menus.html", &ctx)?.into_response())
}

/// 상위 메뉴 문자열 → 검증된 parent_id. 빈 값/자기자신/비최상위는 None(=최상위) (D-050, 2뎁스 유지)
async fn resolve_menu_parent(state: &AppState, raw: &str, self_id: Option<i64>) -> Result<Option<i64>> {
    let Some(pid) = raw.trim().parse::<i64>().ok() else {
        return Ok(None);
    };
    if Some(pid) == self_id {
        return Ok(None);
    }
    match menus::Entity::find_by_id(pid).one(&state.db).await? {
        Some(p) if p.parent_id.is_none() => Ok(Some(pid)),
        _ => Ok(None),
    }
}

pub async fn menu_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<MenuForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Settings).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    let url = form.url.trim();
    if !title.is_empty() && !url.is_empty() {
        let parent_id = resolve_menu_parent(&state, &form.parent, None).await?;
        menus::ActiveModel {
            title: Set(title.to_string()),
            url: Set(url.to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            parent_id: Set(parent_id),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/menus"))
}

pub async fn menu_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<MenuForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Settings).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    let url = form.url.trim();
    if !title.is_empty() && !url.is_empty() {
        if let Some(menu) = menus::Entity::find_by_id(id).one(&state.db).await? {
            // 자식이 있는 메뉴는 다시 하위로 만들 수 없다(3뎁스 방지)
            let has_children = menus::Entity::find()
                .filter(menus::Column::ParentId.eq(id))
                .count(&state.db)
                .await?
                > 0;
            let parent_id = if has_children {
                None
            } else {
                resolve_menu_parent(&state, &form.parent, Some(id)).await?
            };
            let mut am: menus::ActiveModel = menu.into();
            am.title = Set(title.to_string());
            am.url = Set(url.to_string());
            am.sort_order = Set(form.sort_order.unwrap_or(0));
            am.parent_id = Set(parent_id);
            am.update(&state.db).await?;
        }
    }
    Ok(Redirect::to("/admin/menus"))
}

pub async fn menu_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Settings).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    menus::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/menus"))
}

/// POST /admin/menus/{id}/move/{dir} — 형제(같은 상위) 메뉴 사이에서 위/아래로 이동.
/// 이동 후 형제들의 sort_order를 0,1,2…로 재부여해 결정적으로 반영(동일값 문제 회피).
pub async fn menu_move(
    State(state): State<AppState>,
    session: Session,
    Path((id, dir)): Path<(i64, String)>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Settings).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let Some(menu) = menus::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/menus"));
    };
    // 같은 상위(최상위면 parent_id IS NULL)의 형제들을 표시 순서대로 로드
    let mut q = menus::Entity::find();
    q = match menu.parent_id {
        Some(pid) => q.filter(menus::Column::ParentId.eq(pid)),
        None => q.filter(menus::Column::ParentId.is_null()),
    };
    let mut siblings = q
        .order_by_asc(menus::Column::SortOrder)
        .order_by_asc(menus::Column::Id)
        .all(&state.db)
        .await?;
    let Some(idx) = siblings.iter().position(|m| m.id == id) else {
        return Ok(Redirect::to("/admin/menus"));
    };
    let target = match dir.as_str() {
        "up" if idx > 0 => idx - 1,
        "down" if idx + 1 < siblings.len() => idx + 1,
        _ => return Ok(Redirect::to("/admin/menus")), // 가장자리 등 → 변화 없음
    };
    siblings.swap(idx, target);
    // 형제 전체에 1,2,3… 순차 표시순서 부여(바뀐 행만). 1-기반이라 "표시순서"로 자연스럽다.
    // sqlx UPDATE는 대상이 사라져도(0건) 오류 없이 넘어가 동시 삭제 등에 견고
    // (ActiveModel::update의 RecordNotUpdated 회피).
    for (i, m) in siblings.iter().enumerate() {
        let pos = i as i64 + 1;
        if m.sort_order != pos {
            sqlx::query("UPDATE menus SET sort_order = $1 WHERE id = $2")
                .bind(pos)
                .bind(m.id)
                .execute(&state.pool)
                .await?;
        }
    }
    Ok(Redirect::to("/admin/menus"))
}

#[derive(Deserialize)]
pub struct MenuBulkForm {
    #[serde(default)]
    pub ids: Vec<i64>,
}

/// POST /admin/menus/bulk-delete — 선택한 메뉴 일괄 삭제 (하위 메뉴는 FK CASCADE)
pub async fn menus_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<MenuBulkForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Settings).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        menus::Entity::delete_many()
            .filter(menus::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/menus"))
}

/// 체크박스 일괄 삭제 공용 폼 (ids 다중값)
#[derive(Deserialize)]
pub struct IdsForm {
    #[serde(default)]
    pub ids: Vec<i64>,
}

/// POST /admin/faqs/bulk-delete
pub async fn faqs_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Faqs).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::faqs::Entity::delete_many()
            .filter(crate::entities::faqs::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/faqs"))
}

/// POST /admin/pages/bulk-delete
pub async fn pages_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Pages).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        pages::Entity::delete_many()
            .filter(pages::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/pages"))
}

/// POST /admin/polls/bulk-delete (poll_items/poll_votes는 FK CASCADE)
pub async fn polls_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Polls).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::polls::Entity::delete_many()
            .filter(crate::entities::polls::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/polls"))
}

/// POST /admin/promo/popup/bulk-delete
pub async fn popups_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::popups::Entity::delete_many()
            .filter(crate::entities::popups::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

/// POST /admin/promo/banner/bulk-delete
pub async fn banners_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::banners::Entity::delete_many()
            .filter(crate::entities::banners::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

/// POST /admin/shop/products/bulk-delete (이미지 파일 정리 — 개별 삭제와 동일)
pub async fn shop_products_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        let images: Vec<(String,)> =
            sqlx::query_as("SELECT image FROM shop_products WHERE id = ANY($1)")
                .bind(&form.ids)
                .fetch_all(&state.pool)
                .await?;
        sqlx::query("DELETE FROM shop_products WHERE id = ANY($1)")
            .bind(&form.ids)
            .execute(&state.pool)
            .await?;
        for (image,) in images {
            if !image.is_empty() {
                let _ = tokio::fs::remove_file(
                    std::path::Path::new(&state.config.upload_dir).join(&image),
                )
                .await;
            }
        }
    }
    Ok(Redirect::to("/admin/shop/products"))
}

// ----- 회원 관리 -----

pub async fn members(
    State(state): State<AppState>,
    session: Session,
    headers: axum::http::HeaderMap,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let q = params.q.unwrap_or_default().trim().to_string();
    // htmx 요청이면 목록 영역(#members-region)만 부분 렌더 (D-076)
    let fragment = headers.contains_key("HX-Request");
    members_page(&state, &session, user, &q, params.page.unwrap_or(1), "", fragment).await
}

/// 회원 목록 페이지 렌더 (목록 GET + 등록 실패 시 에러 재렌더 공용 — D-053)
async fn members_page(
    state: &AppState,
    session: &Session,
    user: CurrentUser,
    q: &str,
    page: i64,
    error: &str,
    fragment: bool,
) -> Result<Response> {
    // 검색: 아이디/닉네임/이메일 (D-043)
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM users u
         WHERE ($1 = '' OR u.username ILIKE $2 OR u.nickname ILIKE $2 OR u.email ILIKE $2)",
    )
    .bind(q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = super::paginate(page, total, super::ADMIN_PER_PAGE);
    let member_list = sqlx::query_as::<_, MemberRow>(
        r#"SELECT u.id, u.username, u.nickname, u.email, u.is_admin, u.level, u.point,
                  u.is_dormant, (u.deleted_at IS NOT NULL) AS withdrawing, u.created_at,
                  (SELECT COUNT(*) FROM posts p WHERE p.user_id = u.id) AS post_count
           FROM users u
           WHERE ($1 = '' OR u.username ILIKE $2 OR u.nickname ILIKE $2 OR u.email ILIKE $2)
           ORDER BY u.id LIMIT $3 OFFSET $4"#,
    )
    .bind(q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(state, session, &Some(user)).await?;
    ctx.insert("pager", &pager);
    ctx.insert("q", q);
    ctx.insert("members", &member_list);
    if !error.is_empty() {
        ctx.insert("error", error);
    }
    // htmx 부분 요청이면 목록 영역만, 아니면 전체 페이지.
    let tpl = if fragment { "admin/_members_list.html" } else { "admin/members.html" };
    Ok(render(state, tpl, &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct MemberCreateForm {
    pub username: String,
    pub password: String,
    pub nickname: String,
    #[serde(default)]
    pub email: String,
}

/// 관리자 회원 등록 (D-053) — 공개 가입과 동일한 유스케이스를 재사용하되,
/// 이메일 인증 없이(email_verified=true) 즉시 활성 회원으로 만든다.
pub async fn member_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<MemberCreateForm>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let service = RegisterMemberService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let request = RegisterRequest {
        username: form.username.clone(),
        password: form.password.clone(),
        password2: form.password.clone(),
        nickname: form.nickname.clone(),
        email: form.email.clone(),
        email_verified: true,
    };
    match service.register(request).await? {
        Ok(_) => Ok(Redirect::to("/admin/members").into_response()),
        Err(e) => members_page(&state, &session, user, "", 1, super::user::reg_error_message(&e), false).await,
    }
}

pub async fn member_detail(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(member) = users::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/members").into_response());
    };
    let history = point_history::Entity::find()
        .filter(point_history::Column::UserId.eq(id))
        .order_by_desc(point_history::Column::Id)
        .limit(30)
        .all(&state.db)
        .await?;
    let post_cnt = posts::Entity::find()
        .filter(posts::Column::UserId.eq(id))
        .count(&state.db)
        .await?;
    let comment_cnt = comments::Entity::find()
        .filter(comments::Column::UserId.eq(id))
        .count(&state.db)
        .await?;

    // 그룹 배정 (D-048): 전체 그룹 + 이 회원이 속한 그룹 id
    #[derive(Serialize, sqlx::FromRow)]
    struct GroupOpt {
        id: i64,
        name: String,
        rank: i64,
    }
    let all_groups: Vec<GroupOpt> = sqlx::query_as(
        "SELECT id, name, rank FROM member_groups ORDER BY sort_order, rank, id",
    )
    .fetch_all(&state.pool)
    .await?;
    let member_group_ids: Vec<i64> =
        sqlx::query_scalar("SELECT group_id FROM user_groups WHERE user_id = $1")
            .bind(id)
            .fetch_all(&state.pool)
            .await?;

    // 등업 진행 현황 + 이력 (D-058)
    let progress = crate::application::promote_member::member_progress(&state, id).await?;
    #[derive(Serialize, sqlx::FromRow)]
    struct PromoHist {
        kind: String,
        note: String,
        group_name: String,
        created_at: DateTime<Utc>,
    }
    let promo_history: Vec<PromoHist> = sqlx::query_as(
        r#"SELECT h.kind, h.note, COALESCE(g.name, '(삭제된 그룹)') AS group_name, h.created_at
           FROM promotion_history h LEFT JOIN member_groups g ON g.id = h.group_id
           WHERE h.user_id = $1 ORDER BY h.id DESC LIMIT 20"#,
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("member", &member);
    ctx.insert("point_history", &history);
    ctx.insert("member_posts", &post_cnt);
    ctx.insert("member_comments", &comment_cnt);
    ctx.insert("all_groups", &all_groups);
    ctx.insert("member_group_ids", &member_group_ids);
    ctx.insert("promo_progress", &progress);
    ctx.insert("promo_history", &promo_history);
    Ok(render(&state, "admin/member_detail.html", &ctx)?.into_response())
}

pub async fn member_update(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<MemberUpdateForm>,
) -> Result<Redirect> {
    let Some(me) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(member) = users::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/members"));
    };
    let nickname = form.nickname.trim();
    if !nickname.is_empty() {
        let mut am: users::ActiveModel = member.into();
        am.nickname = Set(nickname.to_string());
        am.email = Set(form.email.trim().to_string());
        // 순위(레벨)는 그룹 배정으로 관리한다 (D-048) — 직접 입력 폐지
        // 본인의 관리자 권한 해제/차단 불가 (잠금 방지)
        if me.id != id {
            am.is_admin = Set(form.is_admin.is_some());
            am.is_blocked = Set(form.is_blocked.is_some());
        }
        am.update(&state.db).await?;
    }
    Ok(Redirect::to(&format!("/admin/members/{}", id)))
}

pub async fn member_point(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<PointForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Members).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if users::Entity::find_by_id(id).one(&state.db).await?.is_some() {
        let reason = if form.reason.trim().is_empty() {
            "관리자 지급/차감".to_string()
        } else {
            format!("관리자: {}", form.reason.trim())
        };
        points::give(&state.db, id, form.amount, &reason).await?;
    }
    Ok(Redirect::to(&format!("/admin/members/{}", id)))
}

pub async fn member_toggle_admin(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(me) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/"));
    };
    if me.id != id {
        if let Some(target) = users::Entity::find_by_id(id).one(&state.db).await? {
            let toggled = !target.is_admin;
            let mut am: users::ActiveModel = target.into();
            am.is_admin = Set(toggled);
            am.update(&state.db).await?;
        }
    }
    Ok(Redirect::to("/admin/members"))
}

pub async fn member_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(me) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/"));
    };
    if me.id != id {
        // 회원의 글/댓글/알림/포인트 내역은 FK ON DELETE CASCADE로 함께 삭제된다.
        users::Entity::delete_by_id(id).exec(&state.db).await?;
    }
    Ok(Redirect::to("/admin/members"))
}

// ----- 회원 메일 발송 -----

pub async fn mail_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Mail).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    mail_page(&state, &session, user, "", "").await
}

async fn mail_page(state: &AppState, session: &Session, user: CurrentUser, error: &str, message: &str) -> Result<Response> {
    let members = users::Entity::find()
        .filter(users::Column::Email.ne(""))
        .order_by_asc(users::Column::Id)
        .all(&state.db)
        .await?;
    // 발송 큐 현황 (D-027)
    #[derive(Serialize, sqlx::FromRow)]
    struct QueueStat {
        status: String,
        cnt: i64,
    }
    let stats = sqlx::query_as::<_, QueueStat>(
        "SELECT status, COUNT(*) AS cnt FROM mail_queue GROUP BY status",
    )
    .fetch_all(&state.pool)
    .await?;
    let stat_of = |s: &str| stats.iter().find(|r| r.status == s).map(|r| r.cnt).unwrap_or(0);
    let mut ctx = page_context(state, session, &Some(user)).await?;
    ctx.insert("queue_pending", &stat_of("pending"));
    ctx.insert("queue_sent", &stat_of("sent"));
    ctx.insert("queue_failed", &stat_of("failed"));
    ctx.insert("members", &members);
    ctx.insert("smtp_configured", &state.mailer.is_enabled());
    if !error.is_empty() {
        ctx.insert("error", error);
    }
    if !message.is_empty() {
        ctx.insert("message", message);
    }
    Ok(render(state, "admin/mail.html", &ctx)?.into_response())
}

pub async fn mail_send(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<MailForm>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Mail).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    if !state.mailer.is_enabled() {
        return mail_page(&state, &session, user, "SMTP가 설정되지 않았습니다. SMTP_HOST/SMTP_USER/SMTP_PASS 환경변수를 설정하세요.", "").await;
    }
    if form.subject.trim().is_empty() || form.body.trim().is_empty() {
        return mail_page(&state, &session, user, "제목과 내용을 입력해 주세요.", "").await;
    }

    // 전체 발송이거나(all=1), 선택한 회원(ids)에게. 이메일 미등록자는 제외.
    let recipients: Vec<users::Model> = if form.all.is_some() {
        users::Entity::find()
            .filter(users::Column::Email.ne(""))
            .all(&state.db)
            .await?
    } else if !form.ids.is_empty() {
        users::Entity::find()
            .filter(users::Column::Id.is_in(form.ids.clone()))
            .filter(users::Column::Email.ne(""))
            .all(&state.db)
            .await?
    } else {
        vec![]
    };
    if recipients.is_empty() {
        return mail_page(&state, &session, user, "받는 사람을 선택해 주세요(전체 또는 회원 선택).", "").await;
    }

    // 동기 발송 대신 큐 적재 (D-027): 백그라운드 워커가 60초 주기로 배치 발송한다
    for m in &recipients {
        sqlx::query("INSERT INTO mail_queue (to_email, subject, body) VALUES ($1, $2, $3)")
            .bind(&m.email)
            .bind(form.subject.trim())
            .bind(form.body.trim())
            .execute(&state.pool)
            .await?;
    }
    let msg = format!("{}건을 발송 큐에 등록했습니다. 잠시 후 순차 발송됩니다.", recipients.len());
    mail_page(&state, &session, user, "", &msg).await
}

// ----- 메일 템플릿 관리 (시나리오별 제목/본문 — 발송 시 {{변수}} 치환) -----

#[derive(Serialize, sqlx::FromRow)]
struct MailTemplateView {
    scenario: String,
    label: String,
    subject: String,
    body: String,
}

/// GET /admin/mail/templates — 시나리오별 템플릿 편집 화면.
pub async fn mail_templates_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Mail).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let mut templates = Vec::new();
    for (scenario, label) in crate::mail::MAIL_SCENARIOS {
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT subject, body FROM mail_templates WHERE scenario = $1")
                .bind(scenario)
                .fetch_optional(&state.pool)
                .await?;
        let (subject, body) = row.unwrap_or_default();
        templates.push(MailTemplateView {
            scenario: scenario.to_string(),
            label: label.to_string(),
            subject,
            body,
        });
    }
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("templates", &templates);
    if let Some(saved) = session.remove::<String>("tpl_saved").await? {
        ctx.insert("message", &saved);
    }
    Ok(render(&state, "admin/mail_templates.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct MailTemplateForm {
    pub subject: String,
    pub body: String,
}

/// POST /admin/mail/templates/{scenario} — 템플릿 저장(upsert). 알려진 시나리오만 허용.
pub async fn mail_template_save(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Path(scenario): axum::extract::Path<String>,
    Form(form): Form<MailTemplateForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Mail).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let known = crate::mail::MAIL_SCENARIOS.iter().any(|(s, _)| *s == scenario);
    if known && !form.subject.trim().is_empty() && !form.body.trim().is_empty() {
        sqlx::query(
            "INSERT INTO mail_templates (scenario, subject, body, updated_at)
             VALUES ($1, $2, $3, now())
             ON CONFLICT (scenario) DO UPDATE SET subject = EXCLUDED.subject, body = EXCLUDED.body, updated_at = now()",
        )
        .bind(&scenario)
        .bind(form.subject.trim())
        .bind(&form.body)
        .execute(&state.pool)
        .await?;
        session.insert("tpl_saved", "템플릿을 저장했습니다.").await?;
    }
    Ok(Redirect::to("/admin/mail/templates"))
}

// ----- 사이트 설정 (테마) -----

pub async fn settings_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Settings).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    // 설치된 테마 패키지 (id, 표시이름) — 내장 색상 테마도 패키지로 이관됨 (D-066)
    ctx.insert("themes", &installed_themes(&state));
    ctx.insert("render_mode", &super::setting_value(&state, "render_mode", "classic").await?);
    ctx.insert("op_interval", &super::setting_value(&state, "write_interval_sec", "30").await?);
    ctx.insert("op_banned_words", &super::setting_value(&state, "banned_words", "").await?);
    ctx.insert("op_banned_ips", &super::setting_value(&state, "banned_ips", "").await?);
    ctx.insert("op_admin_ips", &super::setting_value(&state, "admin_ips", "").await?);
    ctx.insert("op_email_verify", &(super::setting_value(&state, "require_email_verification", "0").await? == "1"));
    ctx.insert("op_dormant_days", &super::setting_value(&state, "dormant_days", "365").await?);
    ctx.insert("op_grace_days", &super::setting_value(&state, "withdraw_grace_days", "7").await?);
    ctx.insert("op_shop_bank", &super::setting_value(&state, "shop_bank_account", "").await?);
    ctx.insert("op_shop_point_rate", &super::setting_value(&state, "shop_point_rate", "1").await?);
    ctx.insert("op_shop_ship_fee", &super::setting_value(&state, "shop_ship_fee", "0").await?);
    ctx.insert("op_shop_free_ship", &super::setting_value(&state, "shop_free_ship_threshold", "0").await?);
    ctx.insert("op_google_verify", &super::setting_value(&state, "google_site_verification", "").await?);
    ctx.insert("op_naver_verify", &super::setting_value(&state, "naver_site_verification", "").await?);
    // 위키 권한 (D-047) — 등급 드롭다운(D-046)
    ctx.insert("tiers", &crate::permissions::TIERS);
    ctx.insert("op_wiki_create_level", &super::setting_value(&state, "wiki_create_level", "5").await?.parse::<i64>().unwrap_or(5));
    ctx.insert("op_wiki_edit_level", &super::setting_value(&state, "wiki_edit_level", "2").await?.parse::<i64>().unwrap_or(2));
    ctx.insert("op_wiki_approval", &(super::setting_value(&state, "wiki_require_approval", "0").await? == "1"));
    // 자동 등업 (D-058)
    ctx.insert("op_promo_demote", &(super::setting_value(&state, "promotion_allow_demote", "0").await? == "1"));
    ctx.insert("op_promo_bonus", &super::setting_value(&state, "promotion_bonus_point", "0").await?);
    // 상단 공지 바 (D-063)
    ctx.insert("op_announce_text", &super::setting_value(&state, "announce_text", "").await?);
    ctx.insert("op_announce_link", &super::setting_value(&state, "announce_link", "").await?);
    Ok(render(&state, "admin/settings.html", &ctx)?.into_response())
}

pub async fn settings_update(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<SettingsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Settings).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    async fn upsert(state: &AppState, key: &str, value: &str) -> Result<()> {
        match site_settings::Entity::find_by_id(key.to_string()).one(&state.db).await? {
            Some(row) => {
                let mut am: site_settings::ActiveModel = row.into();
                am.value = Set(value.to_string());
                am.update(&state.db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set(key.to_string()),
                    value: Set(value.to_string()),
                }
                .insert(&state.db)
                .await?;
            }
        }
        Ok(())
    }

    // 내장 테마(색상) 또는 설치된 테마 패키지만 활성화 허용 (D-066).
    // 패키지 테마의 레이아웃 오버레이는 기동 시 적용되므로 활성 변경 후 재시작 필요(P2에서 핫스왑).
    let theme_ok = form.theme == "default"
        || installed_themes(&state).iter().any(|(id, _)| id == &form.theme);
    if theme_ok {
        upsert(&state, "theme", &form.theme).await?;
    }
    // 렌더 모드 (D-066 P3) — classic | headless
    let render_mode = if form.render_mode == "headless" { "headless" } else { "classic" };
    upsert(&state, "render_mode", render_mode).await?;
    let site_name = form.site_name.trim();
    if !site_name.is_empty() {
        upsert(&state, "site_name", site_name).await?;
    }
    upsert(&state, "site_description", form.site_description.trim()).await?;
    upsert(&state, "footer_text", form.footer_text.trim()).await?;
    // 운영/스팸 방어 (D-021)
    let interval = form.write_interval_sec.trim().parse::<i64>().unwrap_or(30).max(0);
    upsert(&state, "write_interval_sec", &interval.to_string()).await?;
    upsert(&state, "banned_words", form.banned_words.trim()).await?;
    upsert(&state, "banned_ips", form.banned_ips.trim()).await?;
    upsert(&state, "admin_ips", form.admin_ips.trim()).await?;
    upsert(
        &state,
        "require_email_verification",
        if form.require_email_verification.is_some() { "1" } else { "0" },
    )
    .await?;
    let dormant = form.dormant_days.trim().parse::<i64>().unwrap_or(365).max(0);
    upsert(&state, "dormant_days", &dormant.to_string()).await?;
    let grace = form.withdraw_grace_days.trim().parse::<i64>().unwrap_or(7).max(0);
    upsert(&state, "withdraw_grace_days", &grace.to_string()).await?;
    // 상점 (D-032)
    upsert(&state, "shop_bank_account", form.shop_bank_account.trim()).await?;
    let rate = form.shop_point_rate.trim().parse::<i64>().unwrap_or(1).clamp(0, 100);
    upsert(&state, "shop_point_rate", &rate.to_string()).await?;
    let fee = form.shop_ship_fee.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert(&state, "shop_ship_fee", &fee.to_string()).await?;
    let free = form.shop_free_ship_threshold.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert(&state, "shop_free_ship_threshold", &free.to_string()).await?;
    // 검색엔진 사이트 인증 (D-041)
    upsert(&state, "google_site_verification", form.google_site_verification.trim()).await?;
    upsert(&state, "naver_site_verification", form.naver_site_verification.trim()).await?;
    // 위키 접근제어 (D-047)
    let wc = form.wiki_create_level.trim().parse::<i64>().unwrap_or(5).clamp(1, 10);
    upsert(&state, "wiki_create_level", &wc.to_string()).await?;
    let we = form.wiki_edit_level.trim().parse::<i64>().unwrap_or(2).clamp(1, 10);
    upsert(&state, "wiki_edit_level", &we.to_string()).await?;
    upsert(&state, "wiki_require_approval", if form.wiki_require_approval.is_some() { "1" } else { "0" }).await?;
    // 자동 등업 (D-058)
    upsert(&state, "promotion_allow_demote", if form.promotion_allow_demote.is_some() { "1" } else { "0" }).await?;
    let bonus = form.promotion_bonus_point.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert(&state, "promotion_bonus_point", &bonus.to_string()).await?;
    // 상단 공지 바 (D-063)
    upsert(&state, "announce_text", form.announce_text.trim()).await?;
    upsert(&state, "announce_link", form.announce_link.trim()).await?;
    Ok(Redirect::to("/admin/settings"))
}

// ----- 페이지(컨텐츠) 관리 (D-020) -----

#[derive(Deserialize)]
pub struct PageForm {
    #[serde(default)]
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub content: String,
}

/// GET /admin/pages — 페이지 목록(제목/주소 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn pages_list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Pages).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM pages WHERE ($1 = '' OR title ILIKE $2 OR slug ILIKE $2)",
    )
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    #[derive(Serialize, sqlx::FromRow)]
    struct PageRow {
        id: i64,
        slug: String,
        title: String,
        updated_at: DateTime<Utc>,
    }
    let list = sqlx::query_as::<_, PageRow>(
        "SELECT id, slug, title, updated_at FROM pages
         WHERE ($1 = '' OR title ILIKE $2 OR slug ILIKE $2)
         ORDER BY id LIMIT $3 OFFSET $4",
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("pages", &list);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/pages.html", &ctx)?.into_response())
}

/// GET /admin/pages/new — 새 페이지 등록 폼(주소+제목 → 생성 후 내용 편집)
pub async fn page_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Pages).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/page_new.html", &ctx)?.into_response())
}

pub async fn page_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PageForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Pages).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let slug = form.slug.trim().to_lowercase();
    let title = form.title.trim();
    if !slug.is_empty()
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !title.is_empty()
    {
        let exists = pages::Entity::find()
            .filter(pages::Column::Slug.eq(&slug))
            .one(&state.db)
            .await?;
        if exists.is_none() {
            let created = pages::ActiveModel {
                slug: Set(slug),
                title: Set(title.to_string()),
                content: Set(String::new()),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
            return Ok(Redirect::to(&format!("/admin/pages/{}/edit", created.id)));
        }
    }
    Ok(Redirect::to("/admin/pages"))
}

pub async fn page_edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Pages).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(page) = pages::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/pages").into_response());
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("page", &page);
    Ok(render(&state, "admin/page_edit.html", &ctx)?.into_response())
}

pub async fn page_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<PageForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Pages).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let Some(page) = pages::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/pages"));
    };
    let title = form.title.trim();
    if !title.is_empty() {
        let mut am: pages::ActiveModel = page.into();
        am.title = Set(title.to_string());
        am.content = Set(crate::handlers::post::sanitize_html(form.content.trim()));
        am.updated_at = Set(chrono::Utc::now().fixed_offset());
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/pages"))
}

pub async fn page_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Pages).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    pages::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/pages"))
}

// ----- 신고 관리 (D-020) -----

#[derive(Serialize, sqlx::FromRow)]
struct ReportRow {
    id: i64,
    reason: String,
    resolved: bool,
    created_at: DateTime<Utc>,
    reporter: String,
    post_id: Option<i64>,
    comment_id: Option<i64>,
    target_post_id: Option<i64>,
    summary: Option<String>,
}

pub async fn reports_list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Reports).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM reports")
        .fetch_one(&state.pool)
        .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, ReportRow>(
        r#"SELECT r.id, r.reason, r.resolved, r.created_at, u.username AS reporter,
                  r.post_id, r.comment_id,
                  COALESCE(r.post_id, c.post_id) AS target_post_id,
                  COALESCE(p.title, LEFT(c.content, 40)) AS summary
           FROM reports r
           JOIN users u ON u.id = r.reporter_id
           LEFT JOIN posts p ON p.id = r.post_id
           LEFT JOIN comments c ON c.id = r.comment_id
           ORDER BY r.resolved, r.id DESC LIMIT $1 OFFSET $2"#,
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("reports", &rows);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/reports.html", &ctx)?.into_response())
}

pub async fn report_resolve(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Reports).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if let Some(r) = reports::Entity::find_by_id(id).one(&state.db).await? {
        let mut am: reports::ActiveModel = r.into();
        am.resolved = Set(true);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/reports"))
}

/// POST /admin/reports/bulk-delete — 선택한 신고 건 일괄 삭제(신고 기록만 삭제, 대상 글/댓글은 보존).
pub async fn reports_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Reports).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        reports::Entity::delete_many()
            .filter(reports::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/reports"))
}

/// POST /admin/reports/{id}/delete — 신고 건 단일 삭제(대상 글/댓글은 보존).
pub async fn report_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Reports).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    reports::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/reports"))
}

// ----- WAF 관리 (D-040) -----

#[derive(Serialize, sqlx::FromRow)]
struct WafEventRow {
    id: i64,
    ip: String,
    user_agent: String,
    path: String,
    rule: String,
    action: String,
    created_at: DateTime<Utc>,
}

/// site_settings 단일 키 upsert (관리 화면 공용)
async fn upsert_setting(state: &AppState, key: &str, value: &str) -> Result<()> {
    match site_settings::Entity::find_by_id(key.to_string()).one(&state.db).await? {
        Some(row) => {
            let mut am: site_settings::ActiveModel = row.into();
            am.value = Set(value.to_string());
            am.update(&state.db).await?;
        }
        None => {
            site_settings::ActiveModel {
                key: Set(key.to_string()),
                value: Set(value.to_string()),
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(())
}

pub async fn waf_page(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Waf).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM waf_events")
        .fetch_one(&state.pool)
        .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    let events = sqlx::query_as::<_, WafEventRow>(
        "SELECT id, ip, user_agent, path, rule, action, created_at
         FROM waf_events ORDER BY id DESC LIMIT $1 OFFSET $2",
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("events", &events);
    ctx.insert("pager", &pager);
    ctx.insert("waf_ua_block", &super::setting_value(&state, "waf_ua_block", "").await?);
    ctx.insert("waf_honeypots", &super::setting_value(&state, "waf_honeypots", "").await?);
    ctx.insert("waf_rate_limit", &super::setting_value(&state, "waf_rate_limit", "0").await?);
    Ok(render(&state, "admin/waf.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct WafForm {
    pub waf_ua_block: String,
    pub waf_honeypots: String,
    pub waf_rate_limit: String,
}

pub async fn waf_update(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<WafForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Waf).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    upsert_setting(&state, "waf_ua_block", form.waf_ua_block.trim()).await?;
    upsert_setting(&state, "waf_honeypots", form.waf_honeypots.trim()).await?;
    let rate = form.waf_rate_limit.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert_setting(&state, "waf_rate_limit", &rate.to_string()).await?;
    Ok(Redirect::to("/admin/waf"))
}

// ----- 그룹/권한 관리 (D-048) -----

#[derive(Serialize)]
struct GroupView {
    id: i64,
    name: String,
    rank: i64,
    is_system: bool,
    member_count: i64,
    caps: Vec<String>, // 권한 라벨
}

fn all_caps() -> Vec<(String, String)> {
    crate::domain::access::ALL
        .iter()
        .map(|c| (c.as_str().to_string(), c.label().to_string()))
        .collect()
}

pub async fn roles_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Roles).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    #[derive(sqlx::FromRow)]
    struct GRow {
        id: i64,
        name: String,
        rank: i64,
        is_system: bool,
        member_count: i64,
    }
    let rows: Vec<GRow> = sqlx::query_as(
        r#"SELECT g.id, g.name, g.rank, g.is_system,
                  (SELECT COUNT(*) FROM user_groups ug WHERE ug.group_id = g.id) AS member_count
           FROM member_groups g ORDER BY g.sort_order, g.rank, g.id"#,
    )
    .fetch_all(&state.pool)
    .await?;
    let cap_rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT group_id, capability FROM member_group_caps")
            .fetch_all(&state.pool)
            .await?;
    let groups: Vec<GroupView> = rows
        .into_iter()
        .map(|g| GroupView {
            caps: cap_rows
                .iter()
                .filter(|(gid, _)| *gid == g.id)
                .filter_map(|(_, c)| Capability::from_str(c).map(|c| c.as_str().to_string()))
                .collect(),
            id: g.id,
            name: g.name,
            rank: g.rank,
            is_system: g.is_system,
            member_count: g.member_count,
        })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("groups", &groups);
    ctx.insert("all_caps", &all_caps());
    Ok(render(&state, "admin/roles.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct RoleForm {
    pub name: String,
    #[serde(default)]
    pub rank: String,
    #[serde(default)]
    pub caps: Vec<String>,
}

async fn write_role_caps(state: &AppState, group_id: i64, caps: &[String]) -> Result<()> {
    sqlx::query("DELETE FROM member_group_caps WHERE group_id = $1")
        .bind(group_id)
        .execute(&state.pool)
        .await?;
    for cap in caps {
        if let Some(c) = Capability::from_str(cap) {
            sqlx::query("INSERT INTO member_group_caps (group_id, capability) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(group_id)
                .bind(c.as_str())
                .execute(&state.pool)
                .await?;
        }
    }
    Ok(())
}

pub async fn role_create(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<RoleForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Roles).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let name = form.name.trim();
    if name.is_empty() {
        return Ok(Redirect::to("/admin/roles"));
    }
    let rank = form.rank.trim().parse::<i64>().unwrap_or(2).clamp(1, 10);
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO member_groups (name, rank) VALUES ($1, $2)
         ON CONFLICT (name) DO UPDATE SET rank = EXCLUDED.rank RETURNING id",
    )
    .bind(name)
    .bind(rank)
    .fetch_one(&state.pool)
    .await?;
    write_role_caps(&state, id, &form.caps).await?;
    Ok(Redirect::to("/admin/roles"))
}

pub async fn role_update(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<RoleForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Roles).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let rank = form.rank.trim().parse::<i64>().unwrap_or(2).clamp(1, 10);
    // 시스템 그룹은 이름 변경 불가(권한/순위만)
    sqlx::query("UPDATE member_groups SET rank = $1, name = CASE WHEN is_system THEN name ELSE $2 END WHERE id = $3")
        .bind(rank)
        .bind(form.name.trim())
        .bind(id)
        .execute(&state.pool)
        .await?;
    write_role_caps(&state, id, &form.caps).await?;
    Ok(Redirect::to("/admin/roles"))
}

pub async fn role_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Roles).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    sqlx::query("DELETE FROM member_groups WHERE id = $1 AND NOT is_system")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/roles"))
}

#[derive(Deserialize)]
pub struct MemberGroupsForm {
    #[serde(default)]
    pub groups: Vec<i64>,
}

/// POST /admin/members/{id}/groups — 회원의 그룹 배정 (회원 관리 권한)
pub async fn member_groups_update(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<MemberGroupsForm>,
) -> Result<Redirect> {
    let Some(actor) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/"));
    };
    // 권한상승 차단: 액터가 부여 가능한 그룹만 변경한다. 부여 불가(상위 권한) 그룹의
    // 기존 배정은 건드리지 않고 보존한다(스코프 밖 임명을 박탈하지도, 신설하지도 못함).
    let existing: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM user_groups WHERE user_id = $1")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    let mut final_groups: std::collections::HashSet<i64> = std::collections::HashSet::new();
    for gid in &existing {
        if !actor_may_grant_group(&state, &actor, *gid).await? {
            final_groups.insert(*gid); // 스코프 밖 기존 그룹 보존
        }
    }
    for gid in &form.groups {
        if actor_may_grant_group(&state, &actor, *gid).await? {
            final_groups.insert(*gid);
        }
    }
    sqlx::query("DELETE FROM user_groups WHERE user_id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    for gid in &final_groups {
        sqlx::query("INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(gid)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to(&format!("/admin/members/{id}")))
}

/// 액터가 부여(배정)해도 되는 그룹인가 — 권한상승 차단(보안).
/// 슈퍼관리자가 아니면, 그룹이 가진 **모든 관리 권한**을 액터도 보유해야 한다.
/// (자신에게 없는 권한을 남에게 주는 것 = 권한상승. 권한 없는 콘텐츠 그룹은 누구나 배정 가능.)
async fn actor_may_grant_group(state: &AppState, actor: &CurrentUser, group_id: i64) -> Result<bool> {
    if actor.has(Capability::SuperAdmin) {
        return Ok(true);
    }
    let caps: Vec<String> =
        sqlx::query_scalar("SELECT capability FROM member_group_caps WHERE group_id = $1")
            .bind(group_id)
            .fetch_all(&state.pool)
            .await?;
    Ok(caps
        .iter()
        .all(|c| Capability::from_str(c).map(|cap| actor.has(cap)).unwrap_or(true)))
}

// ----- 자동 등업 관리 (D-058) -----

/// GET /admin/promotions — 규칙 목록 + 승인 대기 큐(auto=false) + 그룹 드롭다운.
pub async fn promotions_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct RuleRow {
        id: i64,
        target_group_id: i64,
        group_name: String,
        target_rank: i64,
        min_points: i64,
        min_posts: i64,
        min_comments: i64,
        min_days: i64,
        is_active: bool,
        auto: bool,
    }
    let rules: Vec<RuleRow> = sqlx::query_as(
        r#"SELECT pr.id, pr.target_group_id, g.name AS group_name, g.rank AS target_rank,
                  pr.min_points, pr.min_posts, pr.min_comments, pr.min_days, pr.is_active, pr.auto
           FROM promotion_rules pr JOIN member_groups g ON g.id = pr.target_group_id
           ORDER BY g.rank, pr.sort_order, pr.id"#,
    )
    .fetch_all(&state.pool)
    .await?;

    // 규칙이 아직 없는 그룹만 "규칙 추가" 드롭다운에 (그룹당 규칙 1개, UNIQUE)
    #[derive(Serialize, sqlx::FromRow)]
    struct GroupOpt {
        id: i64,
        name: String,
        rank: i64,
    }
    let group_opts: Vec<GroupOpt> = sqlx::query_as(
        r#"SELECT id, name, rank FROM member_groups
           WHERE id NOT IN (SELECT target_group_id FROM promotion_rules)
           ORDER BY rank, sort_order, id"#,
    )
    .fetch_all(&state.pool)
    .await?;

    // 승인 대기 큐: auto=false 규칙의 4조건을 충족하지만 아직 해당 등급 미만인 회원
    #[derive(Serialize, sqlx::FromRow)]
    struct Pending {
        user_id: i64,
        username: String,
        nickname: String,
        group_id: i64,
        group_name: String,
    }
    let pending: Vec<Pending> = sqlx::query_as(
        r#"SELECT u.id AS user_id, u.username, u.nickname,
                  g.id AS group_id, g.name AS group_name
           FROM promotion_rules pr
           JOIN member_groups g ON g.id = pr.target_group_id
           JOIN users u ON TRUE
           WHERE pr.is_active AND NOT pr.auto
             AND u.point >= pr.min_points
             AND (SELECT COUNT(*) FROM posts p WHERE p.user_id = u.id) >= pr.min_posts
             AND (SELECT COUNT(*) FROM comments c WHERE c.user_id = u.id) >= pr.min_comments
             AND GREATEST(0, EXTRACT(DAY FROM (now() - u.created_at))) >= pr.min_days
             AND g.rank > COALESCE((SELECT MAX(g2.rank) FROM user_groups ug
                   JOIN member_groups g2 ON g2.id = ug.group_id WHERE ug.user_id = u.id), 1)
           ORDER BY g.rank DESC, u.id
           LIMIT 200"#,
    )
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("rules", &rules);
    ctx.insert("group_opts", &group_opts);
    ctx.insert("pending", &pending);
    Ok(render(&state, "admin/promotions.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct PromotionForm {
    #[serde(default)]
    pub target_group_id: String,
    #[serde(default)]
    pub min_points: String,
    #[serde(default)]
    pub min_posts: String,
    #[serde(default)]
    pub min_comments: String,
    #[serde(default)]
    pub min_days: String,
    #[serde(default)]
    pub auto: Option<String>,
    #[serde(default)]
    pub is_active: Option<String>,
}

fn parse_nonneg(s: &str) -> i64 {
    s.trim().parse::<i64>().unwrap_or(0).max(0)
}

/// POST /admin/promotions — 규칙 생성/수정(그룹당 1개, target_group_id 기준 upsert).
pub async fn promotion_save(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PromotionForm>,
) -> Result<Redirect> {
    let Some(actor) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(gid) = form.target_group_id.trim().parse::<i64>().ok() else {
        return Ok(Redirect::to("/admin/promotions"));
    };
    // 권한상승 차단: 자동 부여될 대상 그룹을 액터가 부여할 수 있어야 규칙 생성 허용
    if !actor_may_grant_group(&state, &actor, gid).await? {
        return Ok(Redirect::to("/admin/promotions"));
    }
    sqlx::query(
        r#"INSERT INTO promotion_rules (target_group_id, min_points, min_posts, min_comments, min_days, auto, is_active)
           VALUES ($1, $2, $3, $4, $5, $6, $7)
           ON CONFLICT (target_group_id) DO UPDATE SET
             min_points = EXCLUDED.min_points, min_posts = EXCLUDED.min_posts,
             min_comments = EXCLUDED.min_comments, min_days = EXCLUDED.min_days,
             auto = EXCLUDED.auto, is_active = EXCLUDED.is_active"#,
    )
    .bind(gid)
    .bind(parse_nonneg(&form.min_points))
    .bind(parse_nonneg(&form.min_posts))
    .bind(parse_nonneg(&form.min_comments))
    .bind(parse_nonneg(&form.min_days))
    .bind(form.auto.is_some())
    .bind(form.is_active.is_some())
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/promotions"))
}

/// POST /admin/promotions/{id}/delete
pub async fn promotion_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Members).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    sqlx::query("DELETE FROM promotion_rules WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/promotions"))
}

/// POST /admin/promotions/reevaluate — 전체 회원 재평가(규칙 변경 후 소급 적용).
pub async fn promotion_reevaluate(
    State(state): State<AppState>,
    session: Session,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Members).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM users WHERE deleted_at IS NULL")
        .fetch_all(&state.pool)
        .await?;
    for uid in ids {
        if let Err(e) = crate::application::promote_member::evaluate(&state, uid).await {
            tracing::warn!("[promotion] 재평가 실패(user {}): {}", uid, e.message);
        }
    }
    Ok(Redirect::to("/admin/promotions"))
}

#[derive(Deserialize)]
pub struct ManualGroupForm {
    pub group_id: i64,
}

/// POST /admin/promotions/approve — 승인 큐에서 수동 승급(관리자 확인).
pub async fn promotion_approve(
    State(state): State<AppState>,
    session: Session,
    Path(user_id): Path<i64>,
    Form(form): Form<ManualGroupForm>,
) -> Result<Redirect> {
    let Some(actor) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/"));
    };
    grant_group(&state, &actor, user_id, form.group_id, "관리자 승인 등업").await?;
    Ok(Redirect::to("/admin/promotions"))
}

/// 회원 상세에서 수동 승급. POST /admin/members/{id}/promote
pub async fn member_promote(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<ManualGroupForm>,
) -> Result<Redirect> {
    let Some(actor) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/"));
    };
    grant_group(&state, &actor, id, form.group_id, "관리자 수동 등업").await?;
    Ok(Redirect::to(&format!("/admin/members/{id}")))
}

/// 회원 상세에서 수동 강등. POST /admin/members/{id}/demote
pub async fn member_demote(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<ManualGroupForm>,
) -> Result<Redirect> {
    let Some(actor) = require_cap(&state, &session, Capability::Members).await? else {
        return Ok(Redirect::to("/"));
    };
    // 스코프 밖(상위 권한) 그룹은 강등으로 박탈할 수 없다(권한상승/사보타주 차단)
    if !actor_may_grant_group(&state, &actor, form.group_id).await? {
        return Ok(Redirect::to(&format!("/admin/members/{id}")));
    }
    // 시스템 그룹이라도 회원에서 제거는 허용(그룹 자체 삭제와 다름)
    sqlx::query("DELETE FROM user_groups WHERE user_id = $1 AND group_id = $2")
        .bind(id)
        .bind(form.group_id)
        .execute(&state.pool)
        .await?;
    sqlx::query("INSERT INTO promotion_history (user_id, group_id, kind, note) VALUES ($1, $2, 'demote', '관리자 수동 강등')")
        .bind(id)
        .bind(form.group_id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to(&format!("/admin/members/{id}")))
}

/// 수동 그룹 부여 공통: user_groups INSERT + history(manual) + 알림.
/// 권한상승 차단: 액터가 부여 가능한 그룹만 허용.
async fn grant_group(state: &AppState, actor: &CurrentUser, user_id: i64, group_id: i64, note: &str) -> Result<()> {
    if !actor_may_grant_group(state, actor, group_id).await? {
        return Ok(());
    }
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM member_groups WHERE id = $1")
            .bind(group_id)
            .fetch_optional(&state.pool)
            .await?;
    let Some(name) = name else {
        return Ok(());
    };
    sqlx::query("INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(user_id)
        .bind(group_id)
        .execute(&state.pool)
        .await?;
    sqlx::query("INSERT INTO promotion_history (user_id, group_id, kind, note) VALUES ($1, $2, 'manual', $3)")
        .bind(user_id)
        .bind(group_id)
        .bind(note)
        .execute(&state.pool)
        .await?;
    sqlx::query("INSERT INTO notifications (user_id, message, post_id, is_read) VALUES ($1, $2, NULL, false)")
        .bind(user_id)
        .bind(format!("'{}' 등급으로 등업되었습니다.", name))
        .execute(&state.pool)
        .await?;
    Ok(())
}

// ----- FAQ 관리 (D-022) -----

#[derive(Deserialize)]
pub struct FaqForm {
    pub question: String,
    pub answer: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

/// GET /admin/faqs — FAQ 목록(질문 검색 + 페이지네이션). 등록/수정은 별도 페이지.
pub async fn faqs_list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Faqs).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM faqs WHERE ($1 = '' OR question ILIKE $2)")
            .bind(&q)
            .bind(&like)
            .fetch_one(&state.pool)
            .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    #[derive(Serialize, sqlx::FromRow)]
    struct FaqRow {
        id: i64,
        question: String,
        sort_order: i64,
    }
    let items = sqlx::query_as::<_, FaqRow>(
        "SELECT id, question, sort_order FROM faqs
         WHERE ($1 = '' OR question ILIKE $2)
         ORDER BY sort_order, id LIMIT $3 OFFSET $4",
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("faqs", &items);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/faqs.html", &ctx)?.into_response())
}

/// GET /admin/faqs/new — 새 FAQ 등록 폼
pub async fn faq_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Faqs).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/faq_new.html", &ctx)?.into_response())
}

/// GET /admin/faqs/{id}/edit — FAQ 수정 폼
pub async fn faq_edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Faqs).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(faq) = crate::entities::faqs::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/faqs").into_response());
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("faq", &faq);
    Ok(render(&state, "admin/faq_edit.html", &ctx)?.into_response())
}

/// POST /admin/faqs/{id}/edit — FAQ 수정
pub async fn faq_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<FaqForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Faqs).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let question = form.question.trim();
    let answer = form.answer.trim();
    if !question.is_empty() && !answer.is_empty() {
        if let Some(faq) = crate::entities::faqs::Entity::find_by_id(id).one(&state.db).await? {
            let mut am: crate::entities::faqs::ActiveModel = faq.into();
            am.question = Set(question.to_string());
            am.answer = Set(answer.to_string());
            am.sort_order = Set(form.sort_order.unwrap_or(0));
            am.update(&state.db).await?;
        }
    }
    Ok(Redirect::to("/admin/faqs"))
}

pub async fn faq_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<FaqForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Faqs).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let question = form.question.trim();
    let answer = form.answer.trim();
    if !question.is_empty() && !answer.is_empty() {
        crate::entities::faqs::ActiveModel {
            question: Set(question.to_string()),
            answer: Set(answer.to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/faqs"))
}

pub async fn faq_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Faqs).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::faqs::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/faqs"))
}

// ----- 1:1 문의 관리 (D-022) -----

#[derive(Serialize, sqlx::FromRow)]
struct InquiryRow {
    id: i64,
    title: String,
    content: String,
    answer: Option<String>,
    created_at: DateTime<Utc>,
    username: String,
    nickname: String,
}

#[derive(Deserialize)]
pub struct AnswerForm {
    pub answer: String,
}

pub async fn inquiries_list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Inquiries).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM inquiries")
        .fetch_one(&state.pool)
        .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, InquiryRow>(
        r#"SELECT i.id, i.title, i.content, i.answer, i.created_at, u.username, u.nickname
           FROM inquiries i JOIN users u ON u.id = i.user_id
           ORDER BY (i.answer IS NOT NULL), i.id DESC LIMIT $1 OFFSET $2"#,
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("inquiries", &rows);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/inquiries.html", &ctx)?.into_response())
}

pub async fn inquiry_answer(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<AnswerForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Inquiries).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let answer = form.answer.trim();
    if let Some(inq) = crate::entities::inquiries::Entity::find_by_id(id).one(&state.db).await? {
        if !answer.is_empty() {
            let user_id = inq.user_id;
            let title_short: String = inq.title.chars().take(30).collect();
            let mut am: crate::entities::inquiries::ActiveModel = inq.into();
            am.answer = Set(Some(answer.to_string()));
            am.answered_at = Set(Some(chrono::Utc::now().fixed_offset()));
            am.update(&state.db).await?;
            // 답변 알림 (알림함에서 확인)
            crate::entities::notifications::ActiveModel {
                user_id: Set(user_id),
                message: Set(format!("1:1 문의 '{}'에 답변이 등록되었습니다. [내 문의]에서 확인하세요.", title_short)),
                post_id: Set(None),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to("/admin/inquiries"))
}

/// POST /admin/inquiries/{id}/delete — 문의 단일 삭제.
pub async fn inquiry_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Inquiries).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::inquiries::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/inquiries"))
}

/// POST /admin/inquiries/bulk-delete — 선택한 문의 일괄 삭제.
pub async fn inquiries_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Inquiries).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        crate::entities::inquiries::Entity::delete_many()
            .filter(crate::entities::inquiries::Column::Id.is_in(form.ids))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to("/admin/inquiries"))
}

// ----- 설문조사 관리 (D-023) -----

#[derive(Deserialize)]
pub struct PollForm {
    pub question: String,
    /// 줄바꿈으로 구분된 항목들
    pub items: String,
}

/// GET /admin/polls — 설문 목록(질문 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn polls_list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<super::ListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Polls).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM polls WHERE ($1 = '' OR question ILIKE $2)")
            .bind(&q)
            .bind(&like)
            .fetch_one(&state.pool)
            .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    #[derive(Serialize, sqlx::FromRow)]
    struct PollRow {
        id: i64,
        question: String,
        is_active: bool,
        created_at: DateTime<Utc>,
        total_votes: i64,
    }
    let rows = sqlx::query_as::<_, PollRow>(
        r#"SELECT p.id, p.question, p.is_active, p.created_at,
                  -- SUM(BIGINT)은 NUMERIC을 반환하므로 i64 디코딩을 위해 BIGINT로 캐스팅
                  COALESCE((SELECT SUM(i.votes) FROM poll_items i WHERE i.poll_id = p.id), 0)::BIGINT AS total_votes
           FROM polls p
           WHERE ($1 = '' OR p.question ILIKE $2)
           ORDER BY p.id DESC LIMIT $3 OFFSET $4"#,
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("polls", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/polls.html", &ctx)?.into_response())
}

/// GET /admin/polls/new — 새 설문 등록 폼
pub async fn poll_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Polls).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/poll_new.html", &ctx)?.into_response())
}

pub async fn poll_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PollForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Polls).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let question = form.question.trim();
    let items: Vec<&str> = form.items.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if !question.is_empty() && items.len() >= 2 {
        let poll = crate::entities::polls::ActiveModel {
            question: Set(question.to_string()),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
        for item in items {
            crate::entities::poll_items::ActiveModel {
                poll_id: Set(poll.id),
                title: Set(item.to_string()),
                votes: Set(0),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to("/admin/polls"))
}

pub async fn poll_toggle(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Polls).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if let Some(p) = crate::entities::polls::Entity::find_by_id(id).one(&state.db).await? {
        let toggled = !p.is_active;
        let mut am: crate::entities::polls::ActiveModel = p.into();
        am.is_active = Set(toggled);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/polls"))
}

pub async fn poll_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Polls).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::polls::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/polls"))
}

// ----- 팝업/배너 관리 (D-023) -----

#[derive(Deserialize)]
pub struct PopupForm {
    pub title: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Deserialize)]
pub struct BannerForm {
    pub title: String,
    pub image_url: String,
    #[serde(default)]
    pub link_url: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

/// 팝업/배너 목록 파라미터: 두 리스트 각각 검색(pq/bq) + 페이지(pp/bp)
#[derive(serde::Deserialize)]
pub struct PromoListQuery {
    pub pq: Option<String>,
    pub pp: Option<i64>,
    pub bq: Option<String>,
    pub bp: Option<i64>,
}

/// GET /admin/promo — 팝업·배너 목록(각각 제목 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn promo_list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<PromoListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Promo).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let pq = params.pq.unwrap_or_default().trim().to_string();
    let bq = params.bq.unwrap_or_default().trim().to_string();
    let plike = format!("%{pq}%");
    let blike = format!("%{bq}%");

    // 팝업
    #[derive(Serialize, sqlx::FromRow)]
    struct PopupRow {
        id: i64,
        title: String,
        is_active: bool,
    }
    let (ptotal,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM popups WHERE ($1 = '' OR title ILIKE $2)")
            .bind(&pq)
            .bind(&plike)
            .fetch_one(&state.pool)
            .await?;
    let popup_pager = super::paginate(params.pp.unwrap_or(1), ptotal, super::ADMIN_PER_PAGE);
    let popup_list = sqlx::query_as::<_, PopupRow>(
        "SELECT id, title, is_active FROM popups WHERE ($1 = '' OR title ILIKE $2)
         ORDER BY id DESC LIMIT $3 OFFSET $4",
    )
    .bind(&pq)
    .bind(&plike)
    .bind(popup_pager.per_page)
    .bind(popup_pager.offset)
    .fetch_all(&state.pool)
    .await?;

    // 배너
    #[derive(Serialize, sqlx::FromRow)]
    struct BannerRow {
        id: i64,
        title: String,
        image_url: String,
        link_url: String,
        sort_order: i64,
    }
    let (btotal,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM banners WHERE ($1 = '' OR title ILIKE $2)")
            .bind(&bq)
            .bind(&blike)
            .fetch_one(&state.pool)
            .await?;
    let banner_pager = super::paginate(params.bp.unwrap_or(1), btotal, super::ADMIN_PER_PAGE);
    let banner_list = sqlx::query_as::<_, BannerRow>(
        "SELECT id, title, image_url, link_url, sort_order FROM banners WHERE ($1 = '' OR title ILIKE $2)
         ORDER BY sort_order, id LIMIT $3 OFFSET $4",
    )
    .bind(&bq)
    .bind(&blike)
    .bind(banner_pager.per_page)
    .bind(banner_pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("popup_list", &popup_list);
    ctx.insert("banner_list", &banner_list);
    ctx.insert("popup_pager", &popup_pager);
    ctx.insert("banner_pager", &banner_pager);
    ctx.insert("pq", &pq);
    ctx.insert("bq", &bq);
    ctx.insert("pp", &popup_pager.page);
    ctx.insert("bp", &banner_pager.page);
    Ok(render(&state, "admin/promo.html", &ctx)?.into_response())
}

/// GET /admin/promo/popup/new — 새 팝업 등록 폼
pub async fn popup_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Promo).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/popup_new.html", &ctx)?.into_response())
}

/// GET /admin/promo/banner/new — 새 배너 등록 폼
pub async fn banner_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Promo).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/banner_new.html", &ctx)?.into_response())
}

pub async fn popup_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PopupForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    if !title.is_empty() {
        crate::entities::popups::ActiveModel {
            title: Set(title.to_string()),
            content: Set(crate::handlers::post::sanitize_html(form.content.trim())),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn popup_toggle(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if let Some(p) = crate::entities::popups::Entity::find_by_id(id).one(&state.db).await? {
        let toggled = !p.is_active;
        let mut am: crate::entities::popups::ActiveModel = p.into();
        am.is_active = Set(toggled);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn popup_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::popups::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/promo"))
}

pub async fn banner_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<BannerForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    let image = form.image_url.trim();
    if !title.is_empty() && !image.is_empty() {
        crate::entities::banners::ActiveModel {
            title: Set(title.to_string()),
            image_url: Set(image.to_string()),
            link_url: Set(form.link_url.trim().to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn banner_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Promo).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::banners::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/promo"))
}

// ----- 글 일괄 삭제 (D-023) -----

#[derive(Deserialize)]
pub struct PostsPageParams {
    pub board_id: Option<i64>,
    pub q: Option<String>,
    pub page: Option<i64>,
}

#[derive(Deserialize)]
pub struct BulkDeleteForm {
    #[serde(default)]
    pub ids: Vec<i64>,
    pub board_id: Option<i64>,
}

pub async fn posts_manage(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<PostsPageParams>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Boards).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct ManageRow {
        id: i64,
        title: String,
        nickname: String,
        is_draft: bool,
        created_at: DateTime<Utc>,
        comment_count: i64,
    }
    let boards_list = boards::Entity::find().order_by_asc(boards::Column::Id).all(&state.db).await?;
    let board_id = params.board_id.or(boards_list.first().map(|b| b.id)).unwrap_or(0);
    // 검색: 제목/글쓴이 (D-043)
    let q = params.q.unwrap_or_default();
    let q = q.trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = $1
             AND ($2 = '' OR p.title ILIKE $3 OR u.nickname ILIKE $3 OR p.guest_name ILIKE $3)"#,
    )
    .bind(board_id)
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, ManageRow>(
        r#"SELECT p.id, p.title, COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                  p.is_draft, p.created_at,
                  (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count
           FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = $1
             AND ($2 = '' OR p.title ILIKE $3 OR u.nickname ILIKE $3 OR p.guest_name ILIKE $3)
           ORDER BY p.id DESC LIMIT $4 OFFSET $5"#,
    )
    .bind(board_id)
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("boards", &boards_list);
    ctx.insert("sel_board", &board_id);
    ctx.insert("posts", &rows);
    ctx.insert("q", &q);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/posts.html", &ctx)?.into_response())
}

pub async fn posts_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<BulkDeleteForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Boards).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.ids.is_empty() {
        // 첨부파일 디스크 정리 후 글 삭제 (댓글/첨부 행은 CASCADE)
        let files: Vec<(String,)> = sqlx::query_as(
            "SELECT stored_name FROM attachments WHERE post_id = ANY($1)",
        )
        .bind(&form.ids)
        .fetch_all(&state.pool)
        .await?;
        for (stored,) in &files {
            let _ = tokio::fs::remove_file(
                std::path::Path::new(&state.config.upload_dir).join(stored),
            )
            .await;
        }
        sqlx::query("DELETE FROM posts WHERE id = ANY($1)")
            .bind(&form.ids)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to(&format!(
        "/admin/posts?board_id={}",
        form.board_id.unwrap_or(0)
    )))
}

// ----- 상점 관리 (D-032) -----

#[derive(Serialize, sqlx::FromRow)]
struct ShopProductRow {
    id: i64,
    name: String,
    price: i64,
    stock: i64,
    image: String,
    is_active: bool,
    category_name: Option<String>,
    order_count: i64,
}

/// GET /admin/shop/products — 상품 목록 + 카테고리 관리 + 등록 폼
/// 상품 목록 검색 파라미터: 페이지 + 상품명 검색 + 카테고리 필터 (D-061)
#[derive(serde::Deserialize)]
pub struct ProductListQuery {
    pub page: Option<i64>,
    pub q: Option<String>,
    /// 카테고리 id (빈 값=전체) — 빈 문자열 파싱 오류를 피하려 String으로 받는다
    pub cat: Option<String>,
}

/// GET /admin/shop/products — 상품 목록(페이지네이션 + 상품명 검색 + 카테고리 필터). 등록은 /new로 분리.
pub async fn shop_products(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<ProductListQuery>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Shop).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let cat: Option<i64> = params.cat.as_deref().and_then(|s| s.trim().parse().ok());

    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM shop_products p
         WHERE ($1 = '' OR p.name ILIKE $2) AND ($3::bigint IS NULL OR p.category_id = $3)",
    )
    .bind(&q)
    .bind(&like)
    .bind(cat)
    .fetch_one(&state.pool)
    .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    let products = sqlx::query_as::<_, ShopProductRow>(
        r#"SELECT p.id, p.name, p.price, p.stock, p.image, p.is_active, c.name AS category_name,
                  (SELECT COUNT(*) FROM shop_order_items i WHERE i.product_id = p.id) AS order_count
           FROM shop_products p LEFT JOIN shop_categories c ON c.id = p.category_id
           WHERE ($1 = '' OR p.name ILIKE $2) AND ($3::bigint IS NULL OR p.category_id = $3)
           ORDER BY p.id DESC LIMIT $4 OFFSET $5"#,
    )
    .bind(&q)
    .bind(&like)
    .bind(cat)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let categories: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, name, sort_order FROM shop_categories ORDER BY sort_order, id")
            .fetch_all(&state.pool)
            .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("products", &products);
    ctx.insert("categories", &categories);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    ctx.insert("cat", &cat);
    ctx.insert("cat_str", &cat.map(|c| c.to_string()).unwrap_or_default());
    Ok(render(&state, "admin/shop_products.html", &ctx)?.into_response())
}

/// GET /admin/shop/products/new — 새 상품 등록 폼(목록과 분리)
pub async fn shop_product_new_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Shop).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let categories: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, name, sort_order FROM shop_categories ORDER BY sort_order, id")
            .fetch_all(&state.pool)
            .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("categories", &categories);
    Ok(render(&state, "admin/shop_product_new.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ShopCategoryForm {
    pub name: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

pub async fn shop_category_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<ShopCategoryForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.name.trim().is_empty() {
        sqlx::query("INSERT INTO shop_categories (name, sort_order) VALUES ($1, $2)")
            .bind(form.name.trim())
            .bind(form.sort_order.unwrap_or(0))
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/shop/products"))
}

pub async fn shop_category_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    // 소속 상품은 category_id가 NULL로 남는다 (ON DELETE SET NULL)
    sqlx::query("DELETE FROM shop_categories WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/shop/products"))
}

/// 상품 등록/수정 멀티파트 폼 파싱 (CSRF는 쿼리 스트링 — D-016)
struct ShopProductInput {
    name: String,
    category_id: Option<i64>,
    price: i64,
    stock: i64,
    summary: String,
    content: String,
    is_active: bool,
    image: Option<(String, axum::body::Bytes)>,
}

async fn parse_product_multipart(mut multipart: axum::extract::Multipart) -> ShopProductInput {
    let mut input = ShopProductInput {
        name: String::new(),
        category_id: None,
        price: 0,
        stock: 0,
        summary: String::new(),
        content: String::new(),
        is_active: false,
        image: None,
    };
    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "image" {
            let filename = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    input.image = Some((filename, bytes));
                }
            }
            continue;
        }
        let Ok(value) = field.text().await else { continue };
        match name.as_str() {
            "name" => input.name = value.trim().to_string(),
            "category_id" => input.category_id = value.parse().ok().filter(|v| *v > 0),
            "price" => input.price = value.parse().unwrap_or(0).max(0),
            "stock" => input.stock = value.parse().unwrap_or(0).max(0),
            "summary" => input.summary = value.trim().to_string(),
            "content" => input.content = super::post::sanitize_html(&value),
            "is_active" => input.is_active = value == "1",
            _ => {}
        }
    }
    input
}

/// 상품 이미지를 uploads/shop/ 에 저장하고 상대 경로를 돌려준다 (이미지가 아니면 None)
async fn save_product_image(
    state: &AppState,
    image: &Option<(String, axum::body::Bytes)>,
) -> Result<Option<String>> {
    let Some((filename, bytes)) = image else { return Ok(None) };
    let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
    if !["jpg", "jpeg", "png", "gif", "webp"].contains(&ext.as_str()) || bytes.len() > 8 * 1024 * 1024 {
        return Ok(None);
    }
    let dir = std::path::Path::new(&state.config.upload_dir);
    tokio::fs::create_dir_all(dir.join("shop")).await.map_err(anyhow::Error::from)?;
    let stored = format!("shop/{}.{}", uuid::Uuid::new_v4(), ext);
    tokio::fs::write(dir.join(&stored), bytes).await.map_err(anyhow::Error::from)?;
    Ok(Some(stored))
}

/// POST /admin/shop/products — 상품 등록
pub async fn shop_product_create(
    State(state): State<AppState>,
    session: Session,
    multipart: axum::extract::Multipart,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let input = parse_product_multipart(multipart).await;
    if input.name.is_empty() {
        return Ok(Redirect::to("/admin/shop/products"));
    }
    let image = save_product_image(&state, &input.image).await?.unwrap_or_default();
    sqlx::query(
        r#"INSERT INTO shop_products (category_id, name, price, stock, summary, content, image, is_active)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(input.category_id)
    .bind(&input.name)
    .bind(input.price)
    .bind(input.stock)
    .bind(&input.summary)
    .bind(&input.content)
    .bind(&image)
    .bind(input.is_active)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/shop/products"))
}

/// GET /admin/shop/products/{id}/edit — 수정 폼
pub async fn shop_product_edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Shop).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct Edit {
        id: i64,
        category_id: Option<i64>,
        name: String,
        price: i64,
        stock: i64,
        summary: String,
        content: String,
        image: String,
        is_active: bool,
    }
    let Some(product) = sqlx::query_as::<_, Edit>(
        "SELECT id, category_id, name, price, stock, summary, content, image, is_active FROM shop_products WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(Redirect::to("/admin/shop/products").into_response());
    };
    let categories: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, name, sort_order FROM shop_categories ORDER BY sort_order, id")
            .fetch_all(&state.pool)
            .await?;
    // 옵션 (D-033): 옵션이 1개라도 있으면 재고는 옵션 단위로 관리된다
    #[derive(Serialize, sqlx::FromRow)]
    struct OptRow {
        id: i64,
        name: String,
        extra_price: i64,
        stock: i64,
        sort_order: i64,
    }
    let options = sqlx::query_as::<_, OptRow>(
        "SELECT id, name, extra_price, stock, sort_order FROM shop_product_options WHERE product_id = $1 ORDER BY sort_order, id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("product", &product);
    ctx.insert("categories", &categories);
    ctx.insert("options", &options);
    Ok(render(&state, "admin/shop_product_edit.html", &ctx)?.into_response())
}

/// POST /admin/shop/products/{id}/edit — 상품 수정 (새 이미지 업로드 시 기존 파일 삭제)
pub async fn shop_product_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    multipart: axum::extract::Multipart,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let input = parse_product_multipart(multipart).await;
    if input.name.is_empty() {
        return Ok(Redirect::to("/admin/shop/products"));
    }
    sqlx::query(
        r#"UPDATE shop_products SET category_id = $1, name = $2, price = $3, stock = $4,
           summary = $5, content = $6, is_active = $7 WHERE id = $8"#,
    )
    .bind(input.category_id)
    .bind(&input.name)
    .bind(input.price)
    .bind(input.stock)
    .bind(&input.summary)
    .bind(&input.content)
    .bind(input.is_active)
    .bind(id)
    .execute(&state.pool)
    .await?;
    if let Some(new_image) = save_product_image(&state, &input.image).await? {
        let old: Option<(String,)> = sqlx::query_as("SELECT image FROM shop_products WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
        sqlx::query("UPDATE shop_products SET image = $1 WHERE id = $2")
            .bind(&new_image)
            .bind(id)
            .execute(&state.pool)
            .await?;
        if let Some((old_path,)) = old {
            if !old_path.is_empty() {
                let _ = tokio::fs::remove_file(
                    std::path::Path::new(&state.config.upload_dir).join(&old_path),
                )
                .await;
            }
        }
    }
    Ok(Redirect::to("/admin/shop/products"))
}

/// POST /admin/shop/products/{id}/delete — 주문 이력은 스냅샷(product_name/price)이라 보존된다
pub async fn shop_product_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let old: Option<(String,)> = sqlx::query_as("SELECT image FROM shop_products WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
    sqlx::query("DELETE FROM shop_products WHERE id = $1").bind(id).execute(&state.pool).await?;
    if let Some((image,)) = old {
        if !image.is_empty() {
            let _ = tokio::fs::remove_file(
                std::path::Path::new(&state.config.upload_dir).join(&image),
            )
            .await;
        }
    }
    Ok(Redirect::to("/admin/shop/products"))
}

/// GET /admin/shop/orders — 주문 목록
#[derive(Deserialize)]
pub struct ShopOrdersParams {
    pub status: Option<String>,
    pub q: Option<String>,
    pub page: Option<i64>,
}

pub async fn shop_orders(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<ShopOrdersParams>,
) -> Result<Response> {
    let Some(user) = require_cap(&state, &session, Capability::Shop).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let filter = params.status.unwrap_or_default();
    // 검색: 주문번호/주문자/입금자 (D-043)
    let q = params.q.unwrap_or_default();
    let q = q.trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM shop_orders o
           WHERE ($1 = '' OR o.status = $1)
             AND ($2 = '' OR o.order_no ILIKE $3 OR o.orderer_name ILIKE $3 OR o.depositor_name ILIKE $3)"#,
    )
    .bind(&filter)
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = super::paginate(params.page.unwrap_or(1), total, super::ADMIN_PER_PAGE);
    #[derive(Serialize, sqlx::FromRow)]
    struct Row {
        id: i64,
        order_no: String,
        orderer_name: String,
        depositor_name: String,
        phone: String,
        total: i64,
        status: String,
        courier: String,
        tracking_no: String,
        created_at: DateTime<Utc>,
        username: Option<String>,
        item_count: i64,
    }
    let mut rows = sqlx::query_as::<_, Row>(
        r#"SELECT o.id, o.order_no, o.orderer_name, o.depositor_name, o.phone, o.total, o.status,
                  o.courier, o.tracking_no, o.created_at, u.username,
                  (SELECT COUNT(*) FROM shop_order_items i WHERE i.order_id = o.id) AS item_count
           FROM shop_orders o LEFT JOIN users u ON u.id = o.user_id
           WHERE ($1 = '' OR o.status = $1)
             AND ($2 = '' OR o.order_no ILIKE $3 OR o.orderer_name ILIKE $3 OR o.depositor_name ILIKE $3)
           ORDER BY o.id DESC LIMIT $4 OFFSET $5"#,
    )
    .bind(&filter)
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    #[derive(Serialize)]
    struct View {
        #[serde(flatten)]
        row: Row,
        status_label: &'static str,
    }
    let views: Vec<View> = rows
        .drain(..)
        .map(|r| View { status_label: super::shop::status_label(&r.status), row: r })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("orders", &views);
    ctx.insert("statuses", &super::shop::STATUS_LABELS);
    ctx.insert("status_filter", &filter);
    ctx.insert("q", &q);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/shop_orders.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct OrderStatusForm {
    pub status: String,
    #[serde(default)]
    pub courier: String,
    #[serde(default)]
    pub tracking_no: String,
}

/// POST /admin/shop/orders/{id}/status — 상태 변경
/// 입금확인(→paid) 시 구매 포인트 적립(shop_point_rate %), 취소 시 재고 복원 + 적립 회수
pub async fn shop_order_status(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<OrderStatusForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    // 적립률 설정을 읽어 유스케이스에 위임 (DDD, D-036)
    // 상태 전이 규칙(입금확인 적립·취소 재고복원/적립회수·취소 종결)은 도메인이 책임진다.
    let point_rate: i64 = super::setting_value(&state, "shop_point_rate", "1")
        .await?
        .parse()
        .unwrap_or(1);
    let service = ChangeOrderStatusService::new(SeaOrmOrderRepository::new(
        state.db.clone(),
        state.pool.clone(),
    ));
    service
        .change(ChangeStatusRequest {
            order_id: id,
            new_status: form.status.clone(),
            courier: form.courier.clone(),
            tracking_no: form.tracking_no.clone(),
            point_rate,
        })
        .await?;
    Ok(Redirect::to("/admin/shop/orders"))
}

// ----- 상품 옵션 관리 (D-033) -----

#[derive(Deserialize)]
pub struct ShopOptionForm {
    pub name: String,
    #[serde(default)]
    pub extra_price: Option<i64>,
    #[serde(default)]
    pub stock: Option<i64>,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

/// POST /admin/shop/products/{id}/options — 옵션 추가
pub async fn shop_option_create(
    State(state): State<AppState>,
    session: Session,
    Path(product_id): Path<i64>,
    Form(form): Form<ShopOptionForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if !form.name.trim().is_empty() {
        sqlx::query(
            "INSERT INTO shop_product_options (product_id, name, extra_price, stock, sort_order) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(product_id)
        .bind(form.name.trim())
        .bind(form.extra_price.unwrap_or(0))
        .bind(form.stock.unwrap_or(0).max(0))
        .bind(form.sort_order.unwrap_or(0))
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/admin/shop/products/{product_id}/edit")))
}

/// POST /admin/shop/options/{id}/edit — 옵션 수정 (이름/추가금/재고/순서)
pub async fn shop_option_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<ShopOptionForm>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let row: Option<(i64,)> = sqlx::query_as("SELECT product_id FROM shop_product_options WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
    let Some((product_id,)) = row else {
        return Ok(Redirect::to("/admin/shop/products"));
    };
    if !form.name.trim().is_empty() {
        sqlx::query(
            "UPDATE shop_product_options SET name = $1, extra_price = $2, stock = $3, sort_order = $4 WHERE id = $5",
        )
        .bind(form.name.trim())
        .bind(form.extra_price.unwrap_or(0))
        .bind(form.stock.unwrap_or(0).max(0))
        .bind(form.sort_order.unwrap_or(0))
        .bind(id)
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/admin/shop/products/{product_id}/edit")))
}

/// POST /admin/shop/options/{id}/delete — 장바구니의 해당 옵션 항목은 CASCADE 삭제,
/// 주문 이력은 option_name 스냅샷이라 보존된다
pub async fn shop_option_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_cap(&state, &session, Capability::Shop).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let row: Option<(i64,)> = sqlx::query_as("SELECT product_id FROM shop_product_options WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
    sqlx::query("DELETE FROM shop_product_options WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to(&match row {
        Some((pid,)) => format!("/admin/shop/products/{pid}/edit"),
        None => "/admin/shop/products".to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::parse_user_agent;

    #[test]
    fn classifies_chrome_on_windows() {
        let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                  (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
        let (browser, os, device) = parse_user_agent(ua);
        assert_eq!(browser, "Chrome");
        assert_eq!(os, "Windows");
        assert_eq!(device, "데스크탑");
    }

    #[test]
    fn classifies_bot() {
        let (browser, _, device) = parse_user_agent("Googlebot/2.1 (+http://www.google.com/bot.html)");
        assert_eq!(browser, "봇");
        assert_eq!(device, "봇");
    }

    #[test]
    fn empty_ua_has_no_browser() {
        let (browser, os, _) = parse_user_agent("");
        assert_eq!(browser, "(없음)");
        assert_eq!(os, "기타");
    }
}
