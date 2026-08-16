//! SNS 자동화 규칙 도메인 (D-258, Phase 2) — 순수 판정 로직(DB/HTTP 무의존, TDD).
//!
//! 자동화의 버그는 대부분 **시간 계산과 상한 판정**에서 난다(`docs/SOCIAL-PUBLISHING.md` §10-8).
//! 여기서는 "지금이 규칙을 돌릴 시각인가 / 조용한 시간대라 미뤄야 하는가 / 이번 시간에
//! 더 보내도 되는가 / 이 규칙을 그만 돌려야 하는가"만 계산한다. 실제 트리거 평가·발행은
//! `events.rs`·`socialpub/worker.rs`가 한다.
//!
//! 슬롯 큐(§10-3, 빈 슬롯에 에버그린 콘텐츠 자동 배치)는 여기 없다 — 별도 테이블과 성과
//! 측정(§9)이 전제라 Phase 3다. 여기 있는 "일정 트리거"([`schedule_due`])는 그것과 다르다 —
//! `social_rules.trigger_spec` 문자열 하나로 "매주 화·목 20시"를 판정할 뿐, 큐에서 무엇을
//! 꺼낼지는 모른다(D-256, 이 둘을 같은 것으로 착각하면 Phase 2가 부풀고 Phase 3가 빈다).

use chrono::{DateTime, Datelike, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;

// ── 일정 트리거 ──

/// `trigger_spec`(예: `"TUE,THU@20:00"`) 파싱 결과 — 요일 목록 + 시각 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleSpec {
    pub days: Vec<Weekday>,
    pub at: NaiveTime,
}

fn weekday_from_abbr(s: &str) -> Option<Weekday> {
    match s.trim().to_uppercase().as_str() {
        "MON" => Some(Weekday::Mon),
        "TUE" => Some(Weekday::Tue),
        "WED" => Some(Weekday::Wed),
        "THU" => Some(Weekday::Thu),
        "FRI" => Some(Weekday::Fri),
        "SAT" => Some(Weekday::Sat),
        "SUN" => Some(Weekday::Sun),
        _ => None,
    }
}

/// `"MON,WED@09:30"` 형태를 파싱한다. 요일 약어(대소문자 무관) 콤마 목록 + `@HH:MM`.
/// 하나라도 못 읽으면 통째로 실패(부분 파싱해서 반쪽 규칙을 돌리지 않는다).
pub fn parse_schedule(spec: &str) -> Option<ScheduleSpec> {
    let (days_part, time_part) = spec.split_once('@')?;
    let at = NaiveTime::parse_from_str(time_part.trim(), "%H:%M").ok()?;
    let days: Option<Vec<Weekday>> = days_part.split(',').map(weekday_from_abbr).collect();
    let days = days?;
    if days.is_empty() {
        return None;
    }
    Some(ScheduleSpec { days, at })
}

/// 지금이 이 일정을 돌릴 시각인가. `last_run_at`이 **오늘 이 시각 이후**면 이미 돌았으므로
/// 다시 돌지 않는다 — 워커 틱(20초)마다 재평가되므로 이게 없으면 같은 창에서 여러 번 돈다.
/// 이 함수는 판정만 한다: 실제로 돌렸다면 호출부가 `last_run_at`을 갱신할 책임이 있다.
pub fn schedule_due(spec: &ScheduleSpec, now: DateTime<Utc>, tz: Tz, last_run_at: Option<DateTime<Utc>>) -> bool {
    let local = now.with_timezone(&tz);
    if !spec.days.contains(&local.weekday()) {
        return false;
    }
    if local.time() < spec.at {
        return false; // 아직 도래 안 함
    }
    if let Some(last) = last_run_at {
        let last_local = last.with_timezone(&tz);
        if last_local.date_naive() == local.date_naive() && last_local.time() >= spec.at {
            return false; // 오늘 이 창은 이미 돌았다
        }
    }
    true
}

// ── quiet hours (§10-5 #6) ──

/// 발행 시각이 금지 시간대(quiet hours) 안이면 다음 허용 시각(창이 끝나는 시각)으로 민다 —
/// 버리지 않는다. `from`/`to` 중 하나라도 없으면 제한 없음. 자정을 넘는 창(예: 23:00–08:00)을
/// 반드시 지원한다 — 이게 이 함수의 존재 이유다(한밤중 발행 방지가 실무에서 가장 흔한 사고, §10-5 #6).
pub fn shift_out_of_quiet_hours(at: DateTime<Utc>, from: Option<NaiveTime>, to: Option<NaiveTime>, tz: Tz) -> DateTime<Utc> {
    let (Some(from), Some(to)) = (from, to) else { return at };
    if from == to {
        return at; // 폭 0인 범위 — 하루 전체가 quiet이 되는 사고를 막는다
    }
    let local = at.with_timezone(&tz);
    let time = local.time();
    let wraps = from > to;
    let in_quiet = if wraps { time >= from || time < to } else { time >= from && time < to };
    if !in_quiet {
        return at;
    }
    // 비-wrap 이거나(항상 같은 날) wrap 의 자정 이후 구간(time < to)이면 오늘, 아니면 내일.
    let same_day = !wraps || time < to;
    let target_date = if same_day { local.date_naive() } else { local.date_naive() + chrono::Duration::days(1) };
    let target_local = target_date.and_time(to);
    tz.from_local_datetime(&target_local)
        .single()
        .unwrap_or_else(|| tz.from_utc_datetime(&target_local))
        .with_timezone(&Utc)
}

// ── 폭주 방어 (§10-5 #1) ──

/// 시간당 상한 판정 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Throttle {
    /// 정상 발행.
    Send,
    /// 상한을 막 넘겼다 — 이번 것부터는 묶어서(digest) 1건으로 낸다.
    Digest,
    /// 이번 시간에 묶음도 이미 나갔다 — 다음 창으로 미룬다(버리지 않는다).
    Defer,
}

/// 이번 시간에 벌써 몇 건 나갔는지(`sent_in_last_hour`)로 다음 것을 어떻게 처리할지 정한다.
/// 상한을 정확히 채운 순간의 **첫 초과분만 digest**가 되고(그 묶음이 "이번 시간의 몫"을
/// 대신 채운다), 그 이후 추가 초과분은 defer — 묶음도 무한정 커지면 그 자체가 스팸이 된다.
pub fn allowed_now(sent_in_last_hour: usize, max_per_hour: i32) -> Throttle {
    let max = max_per_hour.max(0) as usize;
    if sent_in_last_hour < max {
        Throttle::Send
    } else if sent_in_last_hour == max {
        Throttle::Digest
    } else {
        Throttle::Defer
    }
}

// ── 조용한 정지 감지 (§10-5 #5) ──

/// 이 이상 연속 실패하면 규칙을 자동 비활성화한다. `social::MAX_ATTEMPTS`(전달 재시도 5회)와
/// 같은 수를 썼다 — 다른 수를 골라야 할 근거가 없다.
pub const MAX_FAIL_STREAK: i32 = 5;

pub fn should_disable(fail_streak: i32) -> bool {
    fail_streak >= MAX_FAIL_STREAK
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seoul() -> Tz {
        chrono_tz::Asia::Seoul
    }

    fn utc_at(y: i32, m: u32, d: u32, hh: u32, mm: u32) -> DateTime<Utc> {
        // Asia/Seoul(UTC+9)의 y-m-d hh:mm 을 UTC로 — 테스트 입력을 로컬 감각으로 쓰기 위한 헬퍼.
        seoul().with_ymd_and_hms(y, m, d, hh, mm, 0).single().unwrap().with_timezone(&Utc)
    }

    // ── parse_schedule / schedule_due ──

    #[test]
    fn parse_schedule_reads_days_and_time_case_insensitively() {
        let s = parse_schedule("tue,THU@20:00").unwrap();
        assert_eq!(s.days, vec![Weekday::Tue, Weekday::Thu]);
        assert_eq!(s.at, NaiveTime::from_hms_opt(20, 0, 0).unwrap());
    }

    #[test]
    fn parse_schedule_rejects_malformed_input_wholesale() {
        assert!(parse_schedule("TUE,XXX@20:00").is_none(), "모르는 요일 하나로 전체 실패");
        assert!(parse_schedule("TUE,THU@25:99").is_none(), "잘못된 시각");
        assert!(parse_schedule("TUE,THU").is_none(), "@ 없음");
        assert!(parse_schedule("@20:00").is_none(), "요일 없음");
    }

    #[test]
    fn schedule_due_fires_only_on_matching_weekday_at_or_after_time() {
        let s = parse_schedule("TUE@20:00").unwrap();
        // 2026-08-18 은 화요일.
        assert!(!schedule_due(&s, utc_at(2026, 8, 18, 19, 59), seoul(), None), "시각 전");
        assert!(schedule_due(&s, utc_at(2026, 8, 18, 20, 0), seoul(), None), "정각 도래");
        assert!(schedule_due(&s, utc_at(2026, 8, 18, 20, 30), seoul(), None), "도래 후 지연 틱");
        assert!(!schedule_due(&s, utc_at(2026, 8, 19, 20, 0), seoul(), None), "수요일 — 요일 불일치");
    }

    #[test]
    fn schedule_due_does_not_refire_within_the_same_window() {
        let s = parse_schedule("TUE@20:00").unwrap();
        let fired_at = utc_at(2026, 8, 18, 20, 0);
        assert!(!schedule_due(&s, utc_at(2026, 8, 18, 20, 5), seoul(), Some(fired_at)), "같은 날 이미 실행됨");
        // 다음 주 같은 요일엔 다시 돈다.
        assert!(schedule_due(&s, utc_at(2026, 8, 25, 20, 0), seoul(), Some(fired_at)), "일주일 뒤 재도래");
    }

    // ── shift_out_of_quiet_hours ──

    #[test]
    fn no_quiet_hours_configured_passes_through() {
        let at = utc_at(2026, 8, 18, 3, 0);
        assert_eq!(shift_out_of_quiet_hours(at, None, None, seoul()), at);
    }

    #[test]
    fn plain_window_shifts_to_its_end_same_day() {
        let from = NaiveTime::from_hms_opt(9, 0, 0).unwrap();
        let to = NaiveTime::from_hms_opt(18, 0, 0).unwrap();
        let at = utc_at(2026, 8, 18, 10, 0); // 09~18 안
        let shifted = shift_out_of_quiet_hours(at, Some(from), Some(to), seoul());
        assert_eq!(shifted, utc_at(2026, 8, 18, 18, 0));
    }

    #[test]
    fn plain_window_leaves_time_outside_it_untouched() {
        let from = NaiveTime::from_hms_opt(9, 0, 0).unwrap();
        let to = NaiveTime::from_hms_opt(18, 0, 0).unwrap();
        let at = utc_at(2026, 8, 18, 20, 0);
        assert_eq!(shift_out_of_quiet_hours(at, Some(from), Some(to), seoul()), at);
    }

    #[test]
    fn midnight_crossing_window_evening_segment_shifts_to_next_day() {
        // 23:00–08:00 quiet — 자정을 넘는 경계. 이게 이 함수의 존재 이유다.
        let from = NaiveTime::from_hms_opt(23, 0, 0).unwrap();
        let to = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let at = utc_at(2026, 8, 18, 23, 30); // 저녁 구간
        let shifted = shift_out_of_quiet_hours(at, Some(from), Some(to), seoul());
        assert_eq!(shifted, utc_at(2026, 8, 19, 8, 0), "다음 날 08:00 으로");
    }

    #[test]
    fn midnight_crossing_window_morning_segment_shifts_to_same_day() {
        let from = NaiveTime::from_hms_opt(23, 0, 0).unwrap();
        let to = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let at = utc_at(2026, 8, 19, 3, 0); // 자정 넘은 새벽 구간
        let shifted = shift_out_of_quiet_hours(at, Some(from), Some(to), seoul());
        assert_eq!(shifted, utc_at(2026, 8, 19, 8, 0), "같은 날 08:00 으로");
    }

    #[test]
    fn midnight_crossing_window_daytime_is_untouched() {
        let from = NaiveTime::from_hms_opt(23, 0, 0).unwrap();
        let to = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let at = utc_at(2026, 8, 19, 12, 0);
        assert_eq!(shift_out_of_quiet_hours(at, Some(from), Some(to), seoul()), at);
    }

    #[test]
    fn zero_width_window_is_treated_as_no_restriction() {
        let t = NaiveTime::from_hms_opt(9, 0, 0).unwrap();
        let at = utc_at(2026, 8, 18, 9, 0);
        assert_eq!(shift_out_of_quiet_hours(at, Some(t), Some(t), seoul()), at);
    }

    // ── allowed_now ──

    #[test]
    fn allowed_now_sends_under_cap_digests_the_first_overflow_then_defers() {
        assert_eq!(allowed_now(0, 3), Throttle::Send);
        assert_eq!(allowed_now(2, 3), Throttle::Send);
        assert_eq!(allowed_now(3, 3), Throttle::Digest, "상한 도달 — 첫 초과분은 묶음");
        assert_eq!(allowed_now(4, 3), Throttle::Defer, "묶음도 이미 나간 뒤 — 다음 창으로");
        assert_eq!(allowed_now(10, 3), Throttle::Defer);
    }

    #[test]
    fn allowed_now_treats_non_positive_cap_as_always_over() {
        assert_eq!(allowed_now(0, 0), Throttle::Digest);
        assert_eq!(allowed_now(0, -1), Throttle::Digest, "음수 상한은 0 취급");
    }

    // ── should_disable ──

    #[test]
    fn should_disable_at_the_streak_threshold() {
        assert!(!should_disable(MAX_FAIL_STREAK - 1));
        assert!(should_disable(MAX_FAIL_STREAK));
        assert!(should_disable(MAX_FAIL_STREAK + 3));
    }
}
