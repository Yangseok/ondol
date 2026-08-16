//! 발행 시각 제안 도메인 (D-260, Phase 3 §11-3 B) — 순수 판정, DB/HTTP 무의존.
//!
//! "우리 데이터로 가능한 경험적 지식"(§11-1) 하나 — 요일별로 발행 직후 SNS 유입이
//! 평균보다 높았는지를 판정한다. **표본이 부족하면 반드시 침묵한다**(§11-3 B) — 3~4건으로
//! "화요일이 좋다"고 말하면 그건 데이터가 아니라 미신이고, 미신을 시스템이 말하면 사용자는
//! 그걸 사실로 배운다. 호출부(워커·화면)가 요일별 (발행 건수, 그 뒤 유입 수) 집계를 만들어
//! 넘기면, 여기서는 "평균보다 확실히 나은 요일이 있는가"만 계산한다.

use chrono::{NaiveDate, Weekday};

/// 표본 크기 하한. PRD §11-3 B의 예시가 "3건은 부족, 8건은 충분"이라 그 사이인 5로 잡았다 —
/// 정확한 통계적 근거가 아니라 "너무 적은 표본으로 말하지 않는다"는 원칙을 코드로 고정한 것.
pub const MIN_SAMPLES: usize = 5;

/// 요일 하나의 집계 — 그 요일에 발행한 건수와, 발행 이후 관측된 SNS 유입 합계.
#[derive(Debug, Clone, Copy)]
pub struct WeekdayStat {
    pub weekday: Weekday,
    pub deliveries: usize,
    pub referrals: usize,
}

/// 발행 시각 제안 — 표본이 충분하고 평균보다 확실히 나은 요일이 있을 때만 만들어진다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingSuggestion {
    pub weekday: Weekday,
    /// 이 요일의 (유입/발행) 비율 ÷ 전체 평균 비율. 화면에 "평균 대비 2.3배"로 쓴다.
    pub ratio: f64,
    pub samples: usize,
}

/// 요일별 집계에서 "이 요일에 내면 잘 된다"고 말할 수 있는 것을 고른다.
///
/// 표본이 [`MIN_SAMPLES`] 미만인 요일은 아예 후보에서 뺀다(그 요일이 실제로는 최고여도
/// 말하지 않는다 — 침묵이 근거 없는 조언보다 낫다). 남은 후보 중 비율이 가장 높은 것을
/// 고르되, **전체 평균보다 나아야만** 제안한다(전부 평균과 같으면 특별히 나은 요일이 없다는
/// 뜻이라 아무것도 추천하지 않는다).
pub fn suggest_weekday(stats: &[WeekdayStat]) -> Option<TimingSuggestion> {
    let total_deliveries: usize = stats.iter().map(|s| s.deliveries).sum();
    let total_referrals: usize = stats.iter().map(|s| s.referrals).sum();
    if total_deliveries == 0 {
        return None;
    }
    let overall_rate = total_referrals as f64 / total_deliveries as f64;
    if overall_rate <= 0.0 {
        return None; // 유입이 전혀 없으면 "어느 요일이 낫다"를 말할 근거가 없다
    }

    stats
        .iter()
        .filter(|s| s.deliveries >= MIN_SAMPLES)
        .filter_map(|s| {
            let rate = s.referrals as f64 / s.deliveries as f64;
            (rate > overall_rate).then_some((s, rate / overall_rate))
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(s, ratio)| TimingSuggestion { weekday: s.weekday, ratio, samples: s.deliveries })
}

// ── 주간 리듬 (§11-3 D) ──

/// 이 지역 시각(요일·시·오늘 날짜)과 마지막으로 보낸 날짜로 "지금 주간 요약을 보낼 때인가"를
/// 판정한다. 월요일 오전 9시 이후 딱 한 번 — 방문자 세션 방문 기록의 "하루 1회" 중복
/// 방지와 같은 이유로 순수 함수로 뺐다(`schedule_due`가 마지막 실행 시각을 보는 것과 대칭).
pub fn weekly_digest_due(weekday: Weekday, hour: u32, today: NaiveDate, last_sent: Option<NaiveDate>) -> bool {
    weekday == Weekday::Mon && hour >= 9 && last_sent != Some(today)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(weekday: Weekday, deliveries: usize, referrals: usize) -> WeekdayStat {
        WeekdayStat { weekday, deliveries, referrals }
    }

    #[test]
    fn no_data_means_no_suggestion() {
        assert!(suggest_weekday(&[]).is_none());
    }

    #[test]
    fn insufficient_samples_stay_silent_even_if_the_rate_looks_great() {
        // 화요일 2건에서 유입 20명 — 비율은 화려하지만 표본이 MIN_SAMPLES 미만이라 침묵한다.
        let stats = [stat(Weekday::Tue, 2, 20), stat(Weekday::Thu, 10, 10)];
        assert!(suggest_weekday(&stats).is_none());
    }

    #[test]
    fn a_clearly_better_weekday_with_enough_samples_is_suggested() {
        let stats = [
            stat(Weekday::Tue, 8, 40), // rate 5.0
            stat(Weekday::Thu, 10, 10), // rate 1.0
            stat(Weekday::Sat, 6, 6),  // rate 1.0
        ];
        // 전체 평균 = 56/24 ≈ 2.33, 화요일 비율 5.0 → 화요일이 평균 대비 훨씬 높다.
        let s = suggest_weekday(&stats).expect("화요일이 뽑혀야 한다");
        assert_eq!(s.weekday, Weekday::Tue);
        assert_eq!(s.samples, 8);
        assert!(s.ratio > 1.0);
    }

    #[test]
    fn uniform_performance_across_days_suggests_nothing() {
        // 모든 요일이 똑같이 도는데 하나를 콕 집어 "이날이 좋다"고 하면 그게 미신이다.
        let stats = [stat(Weekday::Tue, 10, 10), stat(Weekday::Thu, 10, 10), stat(Weekday::Sat, 10, 10)];
        assert!(suggest_weekday(&stats).is_none());
    }

    #[test]
    fn zero_referrals_everywhere_suggests_nothing() {
        let stats = [stat(Weekday::Tue, 10, 0), stat(Weekday::Thu, 10, 0)];
        assert!(suggest_weekday(&stats).is_none());
    }

    #[test]
    fn a_below_average_weekday_is_never_picked_even_as_the_best_of_bad_options() {
        // 화요일이 다른 요일보다는 낫지만 그래도 평균 미만이면, "그나마 나은 요일"을
        // 추천하지 않는다 — 평균에도 못 미치는 걸 "제안"이라고 부르면 안 된다.
        let stats = [stat(Weekday::Tue, 10, 5), stat(Weekday::Thu, 10, 20)];
        let s = suggest_weekday(&stats).unwrap();
        assert_eq!(s.weekday, Weekday::Thu, "평균 이상인 목요일만 제안 대상이다");
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn fires_monday_morning_when_not_already_sent_today() {
        assert!(weekly_digest_due(Weekday::Mon, 9, d(2026, 8, 17), None));
        assert!(weekly_digest_due(Weekday::Mon, 23, d(2026, 8, 17), Some(d(2026, 8, 10))));
    }

    #[test]
    fn does_not_fire_before_9am() {
        assert!(!weekly_digest_due(Weekday::Mon, 8, d(2026, 8, 17), None));
    }

    #[test]
    fn does_not_fire_on_other_weekdays() {
        assert!(!weekly_digest_due(Weekday::Tue, 10, d(2026, 8, 18), None));
    }

    #[test]
    fn does_not_refire_on_the_same_monday() {
        assert!(!weekly_digest_due(Weekday::Mon, 15, d(2026, 8, 17), Some(d(2026, 8, 17))));
    }
}
