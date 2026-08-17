//! ① 캘린더 (홈, §4-1) — `/admin/social`.
//!
//! 주간/월간 두 뷰는 **같은 `Day` 구조·같은 템플릿·같은 조회 함수**를 쓰고 격자의 시작과
//! 칸 수만 다르다. 뷰마다 자료구조를 따로 두면 한쪽만 고치는 실수가 나고, 그러면 두 뷰가
//! 서로 다른 사실을 보여준다.

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::{lang_of, today_local, PostRow, POST_COLUMNS};
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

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

#[derive(Deserialize)]
pub struct CalendarQuery {
    /// 주 시작일(YYYY-MM-DD). 주간 뷰에서만 쓴다. 없으면 이번 주.
    pub week: Option<String>,
    /// 월(YYYY-MM). 월간 뷰에서만 쓴다. 없으면 이번 달.
    pub month: Option<String>,
    /// "week"(기본) | "month"
    pub view: Option<String>,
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
    let naive =
        d.and_hms_opt(0, 0, 0).unwrap_or_else(|| d.and_hms_opt(12, 0, 0).expect("정오는 항상 유효"));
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
    Ok(sqlx::query_as::<_, PostRow>(&format!(
        r#"SELECT {POST_COLUMNS}
             FROM social_posts p
            WHERE p.status <> 'draft'
              AND COALESCE(p.scheduled_at, p.created_at) >= $1
              AND COALESCE(p.scheduled_at, p.created_at) < $2
            ORDER BY COALESCE(p.scheduled_at, p.created_at)"#
    ))
    .bind(from)
    .bind(to)
    .fetch_all(&state.pool)
    .await?)
}

/// GET /admin/social — 주간/월간 캘린더.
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

    let rows =
        posts_between(&state, local_day_start(&state, start), local_day_start(&state, end)).await?;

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
    let (failed_count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM social_deliveries WHERE status = 'failed'")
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
        ctx.insert(
            "today_url",
            &format!("/admin/social?view=month&month={}-{:02}", today.year(), today.month()),
        );
        ctx.insert("other_view_url", &"/admin/social".to_string());
    } else {
        ctx.insert("title_label", &start.format("%Y-%m-%d").to_string());
        ctx.insert(
            "prev_url",
            &format!("/admin/social?week={}", (start - chrono::Duration::days(7)).format("%Y-%m-%d")),
        );
        ctx.insert(
            "next_url",
            &format!("/admin/social?week={}", (start + chrono::Duration::days(7)).format("%Y-%m-%d")),
        );
        ctx.insert(
            "today_url",
            &format!("/admin/social?week={}", week_start(today).format("%Y-%m-%d")),
        );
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
