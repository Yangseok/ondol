//! 하루 기록 (D-330) — 그날 확정한 글로 늘거나 줄어든 글자 수.
//!
//! 코어에 "저장됨" 신호를 만들지 않고 버전 이력에서 구한다. 버전마다 바로 앞 본문과의 글자 수 차이를 내고,
//! 사람이 확정한 것(`st.rev.edited`)과 AI 결과를 넣은 것(`st.rev.ai_applied`)만 따로 더한다. 가져오기·되돌리기·
//! 비우기·AI 집필은 더하지 않지만 다음 글의 바탕은 된다.
//!
//! 글자 수는 코어의 `char_count` 와 같다: 공백 포함, 유니코드 스칼라 하나가 한 글자(PostgreSQL `char_length`).

use std::collections::BTreeSet;

use ondol_core::chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use ondol_core::chrono_tz::Tz;
use ondol_core::sqlx::{self, PgPool};
use ondol_core::anyhow;

/// 센 곳에서 되돌아보는 시간. 버전의 시각은 트랜잭션이 시작한 때라 조금 늦게 보일 수 있다.
const LOOK_BACK_MIN: i64 = 3;

/// 하루의 기록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayLog {
    pub day: NaiveDate,
    /// 직접 써서 확정한 글자 수. 줄인 날은 음수다.
    pub human: i64,
    /// AI 결과를 넣어 확정한 글자 수.
    pub ai: i64,
}

/// 그 시각이 드는 날.
pub fn day_of(tz: Tz, at: DateTime<Utc>) -> NaiveDate {
    at.with_timezone(&tz).date_naive()
}

/// 그날의 처음(포함)과 끝(제외). 서머타임으로 자정이 건너뛰면 그날의 첫 시각이 처음이고, 자정이 두 번이면 앞의 것이다.
pub fn bounds(tz: Tz, day: NaiveDate) -> (DateTime<Utc>, DateTime<Utc>) {
    let start = |day: NaiveDate| {
        let midnight = day.and_time(NaiveTime::MIN);
        (0..=24)
            .find_map(|i| tz.from_local_datetime(&(midnight + Duration::minutes(i * 15))).earliest())
            .map_or_else(|| midnight.and_utc(), |t| t.with_timezone(&Utc))
    };
    (start(day), start(day + Duration::days(1)))
}

/// 책 한 권의 하루를 처음부터 다시 센다. 몇 번을 불러도 결과가 같다.
/// 센 글이 없던 날에는 줄을 만들지 않고, 이미 있는 줄은 고친다.
pub async fn recount(pool: &PgPool, tz: Tz, project_id: i64, day: NaiveDate) -> anyhow::Result<()> {
    let (from, to) = bounds(tz, day);
    sqlx::query(
        "INSERT INTO studio_daily_log AS l (project_id, day, human_chars, ai_applied_chars)
         SELECT p.id, $2, COALESCE(s.human, 0), COALESCE(s.ai, 0)
           FROM book_projects p CROSS JOIN LATERAL (
                SELECT count(*) AS n,
                       sum(char_length(r.content) - COALESCE(b.chars, 0)) FILTER (WHERE r.reason = 'st.rev.edited') AS human,
                       sum(char_length(r.content) - COALESCE(b.chars, 0)) FILTER (WHERE r.reason = 'st.rev.ai_applied') AS ai
                  FROM book_nodes n
                  JOIN book_node_revisions r ON r.node_id = n.id
                  -- 바로 앞 본문. 본문이 된 적 없는 버전은 건너뛰고, 비우기·초기화의 버전은 지워지기 전 글이라 뒤가 0 자다.
                  LEFT JOIN LATERAL (
                       SELECT CASE WHEN b.reason IN ('st.rev.cleared', 'st.rev.reset_kept') THEN 0 ELSE char_length(b.content) END AS chars
                         FROM book_node_revisions b
                        WHERE b.node_id = r.node_id AND b.id < r.id
                          AND b.reason NOT IN ('st.rev.conflict', 'st.rev.late', 'st.rev.draft')
                        ORDER BY b.id DESC LIMIT 1) b ON true
                 WHERE n.project_id = p.id AND r.created_at >= $3 AND r.created_at < $4
                   AND r.reason IN ('st.rev.edited', 'st.rev.ai_applied')) s
          WHERE p.id = $1 AND (s.n > 0 OR EXISTS (SELECT 1 FROM studio_daily_log o WHERE o.project_id = p.id AND o.day = $2))
         ON CONFLICT (project_id, day) DO UPDATE
            SET human_chars = EXCLUDED.human_chars, ai_applied_chars = EXCLUDED.ai_applied_chars
          WHERE (l.human_chars, l.ai_applied_chars) IS DISTINCT FROM (EXCLUDED.human_chars, EXCLUDED.ai_applied_chars)",
    )
    .bind(project_id)
    .bind(day)
    .bind(from)
    .bind(to)
    .execute(pool)
    .await?;
    Ok(())
}

/// 아직 세지 않은 글을 센다 — 1분마다 부른다. 어디까지 세었는지를 적어 두므로 서버가 멈춘 동안의 글도 빠지지 않는다.
/// 처음에는 어제부터 센다. 오래 멈췄으면 하루치씩 나아가며 적는다 — 중간에 끊겨도 거기서 잇는다.
pub async fn catch_up(pool: &PgPool, tz: Tz, now: DateTime<Utc>) -> anyhow::Result<()> {
    let counted: Option<DateTime<Utc>> = sqlx::query_scalar("SELECT counted_to FROM studio_daily_cursor").fetch_optional(pool).await?;
    let mut at = counted.unwrap_or_else(|| bounds(tz, day_of(tz, now) - Duration::days(1)).0).min(now);
    loop {
        let to = (at + Duration::days(1)).min(now);
        recount_between(pool, tz, at - Duration::minutes(LOOK_BACK_MIN), to).await?;
        sqlx::query(
            "INSERT INTO studio_daily_cursor (counted_to) VALUES ($1)
             ON CONFLICT (single) DO UPDATE SET counted_to = GREATEST(studio_daily_cursor.counted_to, EXCLUDED.counted_to)",
        )
        .bind(to)
        .execute(pool)
        .await?;
        if to >= now {
            return Ok(());
        }
        at = to;
    }
}

/// 그사이(`from` 제외, `to` 포함) 버전이 생긴 책의 그날들만 다시 센다.
/// 자정 직후에는 전날에 생긴 버전도 걸리므로 전날이 한 번 더 맞춰지고, 그 뒤로는 바뀌지 않는다.
pub async fn recount_between(pool: &PgPool, tz: Tz, from: DateTime<Utc>, to: DateTime<Utc>) -> anyhow::Result<()> {
    let recent: Vec<(i64, DateTime<Utc>)> = sqlx::query_as(
        "SELECT n.project_id, r.created_at FROM book_node_revisions r JOIN book_nodes n ON n.id = r.node_id
          WHERE r.created_at > $1 AND r.created_at <= $2 AND r.reason IN ('st.rev.edited', 'st.rev.ai_applied')",
    )
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    let days: BTreeSet<(i64, NaiveDate)> = recent.into_iter().map(|(project, at)| (project, day_of(tz, at))).collect();
    for (project, day) in days {
        recount(pool, tz, project, day).await?;
    }
    Ok(())
}

/// `from` 부터 `to` 까지(둘 다 포함) 적힌 날들, 이른 날부터.
pub async fn between(pool: &PgPool, project_id: i64, from: NaiveDate, to: NaiveDate) -> anyhow::Result<Vec<DayLog>> {
    let rows: Vec<(NaiveDate, i64, i64)> = sqlx::query_as(
        "SELECT day, human_chars, ai_applied_chars FROM studio_daily_log
          WHERE project_id = $1 AND day BETWEEN $2 AND $3 ORDER BY day",
    )
    .bind(project_id)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|(day, human, ai)| DayLog { day, human, ai }).collect())
}
