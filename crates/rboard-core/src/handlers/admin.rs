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

use crate::auth::{current_user, CurrentUser};
use crate::entities::{
    board_groups, boards, comments, menus, pages, point_history, posts, reports, site_settings,
    users,
};
use crate::error::Result;
use crate::{mail, points, AppState};

use super::{page_context, render};

pub const THEMES: [&str; 3] = ["default", "dark", "forest"];

async fn require_admin(state: &AppState, session: &Session) -> Result<Option<CurrentUser>> {
    let user = current_user(&state.db, session).await?;
    match user {
        Some(u) if u.is_admin => Ok(Some(u)),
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
}

#[derive(Deserialize)]
pub struct MemberUpdateForm {
    pub nickname: String,
    pub email: String,
    #[serde(default)]
    pub is_admin: Option<String>,
    /// 회원 레벨 1~10 (D-019)
    pub level: Option<i64>,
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
    pub target: String,
    pub subject: String,
    pub body: String,
}

#[derive(Deserialize)]
pub struct SettingsForm {
    pub theme: String,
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
}

pub async fn dashboard(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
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

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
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
    let Some(user) = require_admin(&state, &session).await? else {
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

pub async fn boards(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let board_list = sqlx::query_as::<_, BoardRow>(
        r#"SELECT b.id, b.slug, b.name, b.description, b.write_level, b.skin,
                  g.name AS group_name, m.username AS manager_name,
                  (SELECT COUNT(*) FROM posts p WHERE p.board_id = b.id) AS post_count
           FROM boards b
           LEFT JOIN board_groups g ON g.id = b.group_id
           LEFT JOIN users m ON m.id = b.manager_id
           ORDER BY b.id"#,
    )
    .fetch_all(&state.pool)
    .await?;
    let groups = board_groups::Entity::find()
        .order_by_asc(board_groups::Column::SortOrder)
        .all(&state.db)
        .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("boards", &board_list);
    ctx.insert("groups", &groups);
    Ok(render(&state, "admin/boards.html", &ctx)?.into_response())
}

fn parse_group_id(raw: &str) -> Option<i64> {
    raw.parse::<i64>().ok()
}

fn normalize_skin(raw: &str) -> String {
    if raw == "gallery" { "gallery".to_string() } else { "list".to_string() }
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

pub async fn board_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<BoardForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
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
                skin: Set(normalize_skin(&form.skin)),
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
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(board) = boards::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/boards").into_response());
    };
    let groups = board_groups::Entity::find()
        .order_by_asc(board_groups::Column::SortOrder)
        .all(&state.db)
        .await?;
    let manager_name = match board.manager_id {
        Some(mid) => users::Entity::find_by_id(mid)
            .one(&state.db)
            .await?
            .map(|u| u.username),
        None => None,
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("board", &board);
    ctx.insert("groups", &groups);
    ctx.insert("manager_name", &manager_name);
    Ok(render(&state, "admin/board_edit.html", &ctx)?.into_response())
}

pub async fn board_edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<BoardForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let Some(board) = boards::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/boards"));
    };
    let name = form.name.trim();
    if !name.is_empty() {
        let manager_id = resolve_manager(&state, &form.manager).await?;
        let mut am: boards::ActiveModel = board.into();
        am.name = Set(name.to_string());
        am.description = Set(form.description.trim().to_string());
        am.group_id = Set(parse_group_id(&form.group_id));
        am.categories = Set(form.categories.trim().to_string());
        am.skin = Set(normalize_skin(&form.skin));
        am.list_level = Set(clamp_level(form.list_level, 1));
        am.read_level = Set(clamp_level(form.read_level, 1));
        am.write_level = Set(clamp_level(form.write_level, 2));
        am.comment_level = Set(clamp_level(form.comment_level, 2));
        am.download_level = Set(clamp_level(form.download_level, 2));
        am.point_write = Set(form.point_write.unwrap_or(10));
        am.point_comment = Set(form.point_comment.unwrap_or(5));
        am.point_download = Set(form.point_download.unwrap_or(0).max(0));
        am.manager_id = Set(manager_id);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/boards"))
}

pub async fn board_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    // 게시물/댓글/첨부는 FK ON DELETE CASCADE로 함께 삭제된다.
    boards::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/boards"))
}

// ----- 게시판 그룹 관리 -----

pub async fn groups(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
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
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    // 그룹 삭제 시 소속 게시판은 group_id가 NULL(기타)로 남는다 (ON DELETE SET NULL)
    board_groups::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/groups"))
}

// ----- 메뉴 관리 -----

pub async fn menus_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let menu_list = menus::Entity::find()
        .order_by_asc(menus::Column::SortOrder)
        .order_by_asc(menus::Column::Id)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("menu_list", &menu_list);
    Ok(render(&state, "admin/menus.html", &ctx)?.into_response())
}

pub async fn menu_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<MenuForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    let url = form.url.trim();
    if !title.is_empty() && !url.is_empty() {
        menus::ActiveModel {
            title: Set(title.to_string()),
            url: Set(url.to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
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
    if require_admin(&state, &session).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let title = form.title.trim();
    let url = form.url.trim();
    if !title.is_empty() && !url.is_empty() {
        if let Some(menu) = menus::Entity::find_by_id(id).one(&state.db).await? {
            let mut am: menus::ActiveModel = menu.into();
            am.title = Set(title.to_string());
            am.url = Set(url.to_string());
            am.sort_order = Set(form.sort_order.unwrap_or(0));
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
    if require_admin(&state, &session).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    menus::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/menus"))
}

// ----- 회원 관리 -----

pub async fn members(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let member_list = sqlx::query_as::<_, MemberRow>(
        r#"SELECT u.id, u.username, u.nickname, u.email, u.is_admin, u.level, u.point,
                  u.is_dormant, (u.deleted_at IS NOT NULL) AS withdrawing, u.created_at,
                  (SELECT COUNT(*) FROM posts p WHERE p.user_id = u.id) AS post_count
           FROM users u ORDER BY u.id"#,
    )
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("members", &member_list);
    Ok(render(&state, "admin/members.html", &ctx)?.into_response())
}

pub async fn member_detail(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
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

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("member", &member);
    ctx.insert("point_history", &history);
    ctx.insert("member_posts", &post_cnt);
    ctx.insert("member_comments", &comment_cnt);
    Ok(render(&state, "admin/member_detail.html", &ctx)?.into_response())
}

pub async fn member_update(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<MemberUpdateForm>,
) -> Result<Redirect> {
    let Some(me) = require_admin(&state, &session).await? else {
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
        if let Some(level) = form.level {
            am.level = Set(level.clamp(1, 10));
        }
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
    if require_admin(&state, &session).await?.is_none() {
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
    let Some(me) = require_admin(&state, &session).await? else {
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
    let Some(me) = require_admin(&state, &session).await? else {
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
    let Some(user) = require_admin(&state, &session).await? else {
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
    ctx.insert("smtp_configured", &mail::config_from_env().is_some());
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
    Form(form): Form<MailForm>,
) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    if mail::config_from_env().is_none() {
        return mail_page(&state, &session, user, "SMTP가 설정되지 않았습니다. SMTP_HOST/SMTP_USER/SMTP_PASS 환경변수를 설정하세요.", "").await;
    }
    if form.subject.trim().is_empty() || form.body.trim().is_empty() {
        return mail_page(&state, &session, user, "제목과 내용을 입력해 주세요.", "").await;
    }

    let recipients: Vec<users::Model> = if form.target == "all" {
        users::Entity::find()
            .filter(users::Column::Email.ne(""))
            .all(&state.db)
            .await?
    } else {
        match form.target.parse::<i64>() {
            Ok(uid) => users::Entity::find_by_id(uid)
                .one(&state.db)
                .await?
                .into_iter()
                .filter(|m| !m.email.is_empty())
                .collect(),
            Err(_) => vec![],
        }
    };
    if recipients.is_empty() {
        return mail_page(&state, &session, user, "받는 사람이 없습니다.", "").await;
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

// ----- 사이트 설정 (테마) -----

pub async fn settings_form(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("themes", &THEMES);
    ctx.insert("op_interval", &super::setting_value(&state, "write_interval_sec", "30").await?);
    ctx.insert("op_banned_words", &super::setting_value(&state, "banned_words", "").await?);
    ctx.insert("op_banned_ips", &super::setting_value(&state, "banned_ips", "").await?);
    ctx.insert("op_admin_ips", &super::setting_value(&state, "admin_ips", "").await?);
    ctx.insert("op_email_verify", &(super::setting_value(&state, "require_email_verification", "0").await? == "1"));
    ctx.insert("op_dormant_days", &super::setting_value(&state, "dormant_days", "365").await?);
    ctx.insert("op_grace_days", &super::setting_value(&state, "withdraw_grace_days", "7").await?);
    Ok(render(&state, "admin/settings.html", &ctx)?.into_response())
}

pub async fn settings_update(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<SettingsForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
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

    if THEMES.contains(&form.theme.as_str()) {
        upsert(&state, "theme", &form.theme).await?;
    }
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

pub async fn pages_list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let list = pages::Entity::find().order_by_asc(pages::Column::Id).all(&state.db).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("pages", &list);
    Ok(render(&state, "admin/pages.html", &ctx)?.into_response())
}

pub async fn page_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PageForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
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
    let Some(user) = require_admin(&state, &session).await? else {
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
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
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

pub async fn reports_list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let rows = sqlx::query_as::<_, ReportRow>(
        r#"SELECT r.id, r.reason, r.resolved, r.created_at, u.username AS reporter,
                  r.post_id, r.comment_id,
                  COALESCE(r.post_id, c.post_id) AS target_post_id,
                  COALESCE(p.title, LEFT(c.content, 40)) AS summary
           FROM reports r
           JOIN users u ON u.id = r.reporter_id
           LEFT JOIN posts p ON p.id = r.post_id
           LEFT JOIN comments c ON c.id = r.comment_id
           ORDER BY r.resolved, r.id DESC LIMIT 200"#,
    )
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("reports", &rows);
    Ok(render(&state, "admin/reports.html", &ctx)?.into_response())
}

pub async fn report_resolve(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    if let Some(r) = reports::Entity::find_by_id(id).one(&state.db).await? {
        let mut am: reports::ActiveModel = r.into();
        am.resolved = Set(true);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/reports"))
}

// ----- FAQ 관리 (D-022) -----

#[derive(Deserialize)]
pub struct FaqForm {
    pub question: String,
    pub answer: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

pub async fn faqs_list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let items = crate::entities::faqs::Entity::find()
        .order_by_asc(crate::entities::faqs::Column::SortOrder)
        .order_by_asc(crate::entities::faqs::Column::Id)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("faqs", &items);
    Ok(render(&state, "admin/faqs.html", &ctx)?.into_response())
}

pub async fn faq_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<FaqForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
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

pub async fn inquiries_list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let rows = sqlx::query_as::<_, InquiryRow>(
        r#"SELECT i.id, i.title, i.content, i.answer, i.created_at, u.username, u.nickname
           FROM inquiries i JOIN users u ON u.id = i.user_id
           ORDER BY (i.answer IS NOT NULL), i.id DESC LIMIT 200"#,
    )
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("inquiries", &rows);
    Ok(render(&state, "admin/inquiries.html", &ctx)?.into_response())
}

pub async fn inquiry_answer(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<AnswerForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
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

// ----- 설문조사 관리 (D-023) -----

#[derive(Deserialize)]
pub struct PollForm {
    pub question: String,
    /// 줄바꿈으로 구분된 항목들
    pub items: String,
}

pub async fn polls_list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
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
           FROM polls p ORDER BY p.id DESC"#,
    )
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("polls", &rows);
    Ok(render(&state, "admin/polls.html", &ctx)?.into_response())
}

pub async fn poll_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PollForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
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

pub async fn promo_list(State(state): State<AppState>, session: Session) -> Result<Response> {
    let Some(user) = require_admin(&state, &session).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let popup_list = crate::entities::popups::Entity::find()
        .order_by_desc(crate::entities::popups::Column::Id)
        .all(&state.db)
        .await?;
    let banner_list = crate::entities::banners::Entity::find()
        .order_by_asc(crate::entities::banners::Column::SortOrder)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("popup_list", &popup_list);
    ctx.insert("banner_list", &banner_list);
    Ok(render(&state, "admin/promo.html", &ctx)?.into_response())
}

pub async fn popup_create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<PopupForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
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
    if require_admin(&state, &session).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    crate::entities::banners::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/promo"))
}

// ----- 글 일괄 삭제 (D-023) -----

#[derive(Deserialize)]
pub struct PostsPageParams {
    pub board_id: Option<i64>,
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
    let Some(user) = require_admin(&state, &session).await? else {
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
    let rows = sqlx::query_as::<_, ManageRow>(
        r#"SELECT p.id, p.title, COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                  p.is_draft, p.created_at,
                  (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count
           FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = $1 ORDER BY p.id DESC LIMIT 100"#,
    )
    .bind(board_id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("boards", &boards_list);
    ctx.insert("sel_board", &board_id);
    ctx.insert("posts", &rows);
    Ok(render(&state, "admin/posts.html", &ctx)?.into_response())
}

pub async fn posts_bulk_delete(
    State(state): State<AppState>,
    session: Session,
    axum_extra::extract::Form(form): axum_extra::extract::Form<BulkDeleteForm>,
) -> Result<Redirect> {
    if require_admin(&state, &session).await?.is_none() {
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
