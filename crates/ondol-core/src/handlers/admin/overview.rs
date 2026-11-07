use axum::extract::State;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use sea_orm::{
    EntityTrait, PaginatorTrait,
};
use serde::Serialize;
use tower_sessions::Session;

use crate::entities::{
    boards, comments, posts,
    users,
};
use crate::error::Result;
use crate::AppState;
use crate::handlers::{page_context, render};
use crate::handlers::guard::{caps, AdminEntry, RequireCap};

/// 일별 방문자 수 — 대시보드 미니 차트와 접속자 통계 페이지가 공유한다 (D-021/D-029).
#[derive(Serialize, sqlx::FromRow)]
struct DayCount {
    day: String,
    cnt: i64,
}

pub async fn dashboard(State(state): State<AppState>, session: Session, AdminEntry(user): AdminEntry) -> Result<Response> {
    let member_cnt = users::Entity::find().count(&state.db).await?;
    let board_cnt = boards::Entity::find().count(&state.db).await?;
    let post_cnt = posts::Entity::find().count(&state.db).await?;
    let comment_cnt = comments::Entity::find().count(&state.db).await?;

    // 방문자 통계 (D-021)
    let visitors_today: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM visitor_log WHERE visit_date = CURRENT_DATE")
            .fetch_one(&state.pool)
            .await?;
    let visitors_yesterday: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM visitor_log WHERE visit_date = CURRENT_DATE - 1",
    )
    .fetch_one(&state.pool)
    .await?;
    // 누적 방문자는 **추정치**로 읽는다 (D-157) — 매 대시보드 로드마다 무제한 테이블을
    // 전체 COUNT 하면 행이 쌓일수록 선형으로 느려진다. 통계 카드 한 칸에 그 비용은 과하다.
    // `reltuples` 는 ANALYZE 시점의 추정이라 오차가 있지만, 정확한 값이 필요한 자리가 아니다.
    // (보존정리 D-157 로 이 테이블은 90일 창을 유지한다.)
    let visitors_total: i64 = sqlx::query_scalar(
        "SELECT GREATEST(reltuples, 0)::bigint FROM pg_class WHERE relname = 'visitor_log'",
    )
    .fetch_optional(&state.pool)
    .await?
    .unwrap_or(0);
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
pub(super) fn parse_user_agent(ua: &str) -> (&'static str, &'static str, &'static str) {
    let lower = ua.to_lowercase();
    let is_bot = lower.contains("bot") || lower.contains("crawl") || lower.contains("spider");
    // 번역 필요한 라벨은 카탈로그 키(ua.*)로 반환 — 표시 시점에 t()로 번역 (D-093 후속).
    // 고유명(Chrome/Windows 등)은 그대로; translate 폴백이 키 원문(=고유명)을 돌려주므로 템플릿은 전부 t()로 감싼다.
    let browser = if is_bot {
        "ua.bot"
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
        "ua.none"
    } else {
        "ua.other"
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
        "ua.other"
    };
    // 기기: iPad/안드로이드 태블릿(Android인데 Mobile 표기 없음)은 태블릿,
    // Mobile 표기가 있으면 모바일, 그 외는 데스크탑.
    // 한계: iPadOS 13+의 Safari는 데스크탑(Macintosh) UA를 보내므로 데스크탑으로 집계됨
    let device = if is_bot {
        "ua.bot"
    } else if ua.contains("iPad") || ua.contains("Tablet") || (ua.contains("Android") && !ua.contains("Mobile")) {
        "ua.tablet"
    } else if ua.contains("Mobile") || ua.contains("iPhone") {
        "ua.mobile"
    } else if ua.is_empty() {
        "ua.other"
    } else {
        "ua.desktop"
    };
    (browser, os, device)
}

pub async fn visitors_page(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Stats>) -> Result<Response> {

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
        v.sort_by_key(|e| std::cmp::Reverse(e.1));
        v
    };

    // 그래프 데이터 (D-029): 최근 30일을 일별 × (전체/기기/OS/브라우저)로 집계해
    // JSON으로 내려주고, 템플릿의 Chart.js가 버튼 전환으로 그린다 (페이지 이동 없음)
    // 최신순 표본 — ORDER BY 없이는 임의 2만 건이라 최근 방문이 빠질 수 있다(브라우저 5천 표본과 동일 방식)
    let day_rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT visit_date::text, user_agent, referer FROM visitor_log WHERE visit_date > CURRENT_DATE - 30 ORDER BY id DESC LIMIT 20000",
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
    // AI 세그먼트 (D-110 P3): 봇 크롤링(UA)·AI 서비스發 유입(referrer) 일별 시리즈 + 30일 합계
    let mut by_ai: std::collections::HashMap<&'static str, Vec<i64>> = Default::default();
    let mut ai_bot_total: std::collections::HashMap<&'static str, i64> = Default::default();
    let mut ai_ref_total: std::collections::HashMap<&'static str, i64> = Default::default();
    // SNS 유입 (D-256 §9-2, Phase 1.5) — 채널 API 없이 referrer만으로 "뭐가 먹혔나"에 답한다.
    // 별도 차트는 없다 — AI 세그먼트와 성격이 달라 같은 차트에 섞으면 오독된다. 30일 합계만.
    let mut social_ref_total: std::collections::HashMap<&'static str, i64> = Default::default();
    let len = days.len();
    for (date, ua, referer) in &day_rows {
        let Some(&i) = day_idx.get(date.as_str()) else { continue };
        total[i] += 1;
        let (b, o, d) = parse_user_agent(ua);
        by_device.entry(d).or_insert_with(|| vec![0; len])[i] += 1;
        by_os.entry(o).or_insert_with(|| vec![0; len])[i] += 1;
        by_browser.entry(b).or_insert_with(|| vec![0; len])[i] += 1;
        if let Some(bot) = crate::domain::geo::classify_ai_agent(ua) {
            by_ai.entry(bot.name).or_insert_with(|| vec![0; len])[i] += 1;
            *ai_bot_total.entry(bot.name).or_default() += 1;
        }
        if let Some(svc) = crate::domain::geo::ai_referrer(referer) {
            // 유입은 "서비스명 →" 라벨로 크롤링 봇과 한 차트에서 구분
            let label: &'static str = match svc {
                "ChatGPT" => "ChatGPT →",
                "Perplexity" => "Perplexity →",
                "Gemini" => "Gemini →",
                "Claude" => "Claude →",
                _ => "AI →",
            };
            by_ai.entry(label).or_insert_with(|| vec![0; len])[i] += 1;
            *ai_ref_total.entry(svc).or_default() += 1;
        }
        if let Some(ch) = crate::domain::geo::social_referrer(referer) {
            *social_ref_total.entry(ch).or_default() += 1;
        }
    }
    // 차트 라벨(ua.* 키/고유명)을 현재 UI 언어로 번역해 내려준다 — JS는 라벨을 그대로 그린다 (D-093 후속).
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let tr_keys = |m: std::collections::HashMap<&'static str, Vec<i64>>| -> std::collections::HashMap<String, Vec<i64>> {
        m.into_iter().map(|(k, v)| (crate::i18n::translate(&ui, k), v)).collect()
    };
    let chart_data = serde_json::json!({
        "days": days, "total": total,
        "device": tr_keys(by_device), "os": tr_keys(by_os), "browser": tr_keys(by_browser),
        // AI 봇/유입 라벨은 고유명이라 번역 불필요
        "ai": by_ai,
    });

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("recent", &recent);
    ctx.insert("daily", &daily);
    ctx.insert("browser_stats", &sorted_desc(browser_cnt));
    ctx.insert("os_stats", &sorted_desc(os_cnt));
    ctx.insert("device_stats", &sorted_desc(device_cnt));
    ctx.insert("ai_bot_stats", &sorted_desc(ai_bot_total));
    ctx.insert("ai_ref_stats", &sorted_desc(ai_ref_total));
    ctx.insert("social_ref_stats", &sorted_desc(social_ref_total));
    ctx.insert("chart_data", &chart_data);
    Ok(render(&state, "admin/visitors.html", &ctx)?.into_response())
}

// ----- 게시판 관리 -----

