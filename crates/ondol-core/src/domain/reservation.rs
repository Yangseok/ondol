//! 예약·예매 도메인 (D-104) — 순수 판정 로직(DB/Redis/HTTP 무의존, TDD).
//!
//! "누가 선점에 성공하는가"의 원자적 승부는 스토어(ReservationStore — SET NX/Lua 또는
//! 인메모리)가 담당하고, 여기서는 그 전후의 **규칙**만 계산한다: 판매 창 판정, 1인 선점
//! 상한, 재고 차감 산술(InMemory 스토어와 Lua가 같은 의미를 갖도록 단일 정의), 좌석 표시
//! 상태, 대기 순번 표현.

use chrono::{DateTime, Utc};

/// 판매 창 상태 — 목록 배지·진입 가능 판정의 단일 기준.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaleStatus {
    /// 오픈 전 (open_at 미도래)
    Upcoming,
    /// 판매 중
    Open,
    /// 마감 (close_at 경과 또는 비활성)
    Closed,
}

/// 판매 창 판정. `close_at`이 없으면 매진 전까지 상시 판매.
pub fn sale_status(
    now: DateTime<Utc>,
    open_at: DateTime<Utc>,
    close_at: Option<DateTime<Utc>>,
    is_active: bool,
) -> SaleStatus {
    if !is_active {
        return SaleStatus::Closed;
    }
    if now < open_at {
        return SaleStatus::Upcoming;
    }
    match close_at {
        Some(c) if now >= c => SaleStatus::Closed,
        _ => SaleStatus::Open,
    }
}

/// 1인 선점 상한 — 이미 active_holds개를 쥔 사용자가 더 선점할 수 있는가.
pub fn can_add_hold(active_holds: u32, max_per_user: u32) -> bool {
    active_holds < max_per_user
}

/// 수량형 재고 차감 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockOutcome {
    /// 차감 성공 — 차감 후 잔여
    Decremented(i64),
    /// 잔여 부족 — 아무것도 바꾸지 않음
    SoldOut,
}

/// 재고 차감 산술 — Lua `stock_decr`와 **같은 의미**의 단일 정의.
/// InMemory 스토어가 이 함수를 쓰고, Redis 스토어의 Lua는 이 규칙의 이식이다.
/// qty가 0 이하이면 무의미한 요청이라 SoldOut으로 거부한다(음수 차감=몰래 복원 차단).
pub fn decr_stock(remain: i64, qty: i64) -> StockOutcome {
    if qty > 0 && remain >= qty {
        StockOutcome::Decremented(remain - qty)
    } else {
        StockOutcome::SoldOut
    }
}

/// 재고 복원 산술 — 총 정원을 넘겨 복원되지 않게 상한을 자른다(취소 중복 처리 방어).
pub fn restore_stock(remain: i64, qty: i64, capacity: i64) -> i64 {
    (remain + qty.max(0)).min(capacity)
}

/// 선점 유효 판정 — TTL 만료 전인가.
pub fn hold_is_active(expires_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now < expires_at
}

/// 좌석맵 표시 상태 — 우선순위: 판매완료 > 내 선점 > 타인 선점 > 빈 좌석.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SeatView {
    Free,
    Mine,
    Held,
    Booked,
}

pub fn seat_view(booked: bool, held_by: Option<&str>, my_token: &str) -> SeatView {
    if booked {
        SeatView::Booked
    } else {
        match held_by {
            Some(h) if h == my_token => SeatView::Mine,
            Some(_) => SeatView::Held,
            None => SeatView::Free,
        }
    }
}

/// 대기 순번 표현 — ZRANK(0-기반)·ZCARD를 사용자 안내 문구용 수치로.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct QueuePos {
    /// 내 앞 대기 인원 (= ZRANK)
    pub ahead: u64,
    /// 전체 대기 인원 (= ZCARD)
    pub total: u64,
}

impl QueuePos {
    /// 초당 admit_rate명 입장 기준 예상 대기 초 (0이면 산정 불가 → None).
    pub fn eta_secs(&self, admit_per_sec: u32) -> Option<u64> {
        (admit_per_sec > 0).then(|| self.ahead.div_ceil(admit_per_sec as u64))
    }
}

// ─────────────────────────────────────────────────────────────
// 기간형(숙박) 예약 (D-113) — 체크인/체크아웃 반개구간 [in, out) 규칙.
// 재고는 "겹치는 confirmed 예약 수 < 객실 수(capacity)" — 날짜별 테이블 없이
// overlap 카운트로 판정한다(원자성은 slot별 advisory lock이 담당).
// ─────────────────────────────────────────────────────────────

use chrono::NaiveDate;

/// 기간 예약 검증 실패 사유 — 핸들러가 i18n 키로 매핑한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StayError {
    /// 체크아웃이 체크인 이후가 아님 (out <= in)
    BadRange,
    /// 지난 날짜 체크인
    Past,
    /// 최대 박수 초과
    TooLong,
    /// 선택 기간에 빈 객실 없음
    Full,
}

/// 기간 검증 — 통과 시 박수(nights)를 돌려준다.
/// 체크인은 오늘부터, 체크아웃은 체크인 다음 날부터, 박수는 max_nights 이하.
pub fn validate_stay(
    check_in: NaiveDate,
    check_out: NaiveDate,
    today: NaiveDate,
    max_nights: i64,
) -> Result<i64, StayError> {
    if check_in < today {
        return Err(StayError::Past);
    }
    let nights = (check_out - check_in).num_days();
    if nights < 1 {
        return Err(StayError::BadRange);
    }
    if nights > max_nights {
        return Err(StayError::TooLong);
    }
    Ok(nights)
}

/// 반개구간 [in, out) 겹침 판정 — 체크아웃 날 새 체크인은 겹치지 않는다(백투백 허용).
pub fn ranges_overlap(
    a_in: NaiveDate,
    a_out: NaiveDate,
    b_in: NaiveDate,
    b_out: NaiveDate,
) -> bool {
    a_in < b_out && b_in < a_out
}

/// 기간 재고 판정 — 겹치는 확정 예약 수가 객실 수 미만이면 예약 가능.
pub fn stay_has_room(capacity: i64, overlapping: i64) -> bool {
    overlapping < capacity
}

/// 예매번호 생성 규칙 — RSV-YYYYMMDD-{6자리 대문자}. 유일성은 DB UNIQUE가 보증하고
/// 여기선 형식만 책임진다(주문번호 D-035와 동형).
pub fn booking_no(now: DateTime<Utc>, entropy: &str) -> String {
    let tail: String = entropy.chars().filter(|c| c.is_ascii_alphanumeric()).take(6).collect();
    format!("RSV-{}-{}", now.format("%Y%m%d"), tail.to_uppercase())
}

// ───────────────────────── 좌석 등급별 가격 (D-118) ─────────────────────────

/// 좌석번호에서 등급을 도출한다 — "VIP-03" → "VIP". 대시가 없으면 등급 없음(기본가).
/// 등급은 시드/관리 규약(seat_no = "<등급>-<번호>")이며 트랙 B 프런트와 동일한 해석이다.
pub fn seat_grade(seat_no: &str) -> Option<&str> {
    seat_no.split_once('-').map(|(g, _)| g).filter(|g| !g.is_empty())
}

/// 좌석 가격 판정: 등급이 등급가 목록에 있으면 그 가격, 없으면 회차 기본가.
/// (등급가는 회차별 테이블 reservation_grades — 없는 회차는 전 좌석 기본가로 동작해
/// 기존 데이터·단일가 회차와 하위호환)
pub fn seat_price(seat_no: &str, grades: &std::collections::HashMap<String, i64>, base: i64) -> i64 {
    seat_grade(seat_no)
        .and_then(|g| grades.get(g).copied())
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 8, 1, h, 0, 0).unwrap()
    }

    #[test]
    fn sale_window_transitions() {
        // 오픈 전 → 판매 중 → 마감, 경계는 "이상/미만"
        assert_eq!(sale_status(t(9), t(10), Some(t(20)), true), SaleStatus::Upcoming);
        assert_eq!(sale_status(t(10), t(10), Some(t(20)), true), SaleStatus::Open, "open_at 정각은 판매");
        assert_eq!(sale_status(t(19), t(10), Some(t(20)), true), SaleStatus::Open);
        assert_eq!(sale_status(t(20), t(10), Some(t(20)), true), SaleStatus::Closed, "close_at 정각은 마감");
        // close_at 없음 = 상시, 비활성은 항상 마감
        assert_eq!(sale_status(t(23), t(10), None, true), SaleStatus::Open);
        assert_eq!(sale_status(t(15), t(10), Some(t(20)), false), SaleStatus::Closed);
    }

    #[test]
    fn hold_cap_is_strict_upper_bound() {
        assert!(can_add_hold(0, 4));
        assert!(can_add_hold(3, 4));
        assert!(!can_add_hold(4, 4), "상한 도달 시 추가 선점 불가");
        assert!(!can_add_hold(0, 0), "상한 0 = 선점 금지 설정");
    }

    #[test]
    fn stock_decrement_is_all_or_nothing() {
        assert_eq!(decr_stock(10, 2), StockOutcome::Decremented(8));
        assert_eq!(decr_stock(2, 2), StockOutcome::Decremented(0), "정확히 소진 가능");
        assert_eq!(decr_stock(1, 2), StockOutcome::SoldOut, "부족하면 부분 차감 없이 거부");
        assert_eq!(decr_stock(0, 1), StockOutcome::SoldOut);
        // 0/음수 수량은 거부 — 음수 차감으로 재고를 몰래 불리는 경로 차단
        assert_eq!(decr_stock(10, 0), StockOutcome::SoldOut);
        assert_eq!(decr_stock(10, -3), StockOutcome::SoldOut);
    }

    #[test]
    fn stock_restore_never_exceeds_capacity() {
        assert_eq!(restore_stock(8, 2, 10), 10);
        assert_eq!(restore_stock(9, 5, 10), 10, "중복 취소 처리에도 정원 초과 없음");
        assert_eq!(restore_stock(5, -3, 10), 5, "음수 복원 무시");
    }

    #[test]
    fn hold_expiry_boundary() {
        assert!(hold_is_active(t(12), t(11)));
        assert!(!hold_is_active(t(12), t(12)), "만료 시각 정각부터 무효");
        assert!(!hold_is_active(t(12), t(13)));
    }

    #[test]
    fn seat_view_priority() {
        // 판매완료가 최우선 — held 정보가 남아 있어도 booked로 보인다
        assert_eq!(seat_view(true, Some("me"), "me"), SeatView::Booked);
        assert_eq!(seat_view(false, Some("me"), "me"), SeatView::Mine);
        assert_eq!(seat_view(false, Some("other"), "me"), SeatView::Held);
        assert_eq!(seat_view(false, None, "me"), SeatView::Free);
    }

    #[test]
    fn queue_eta_rounds_up() {
        let p = QueuePos { ahead: 101, total: 500 };
        assert_eq!(p.eta_secs(50), Some(3), "101명/50명·초 = 3초(올림)");
        assert_eq!(QueuePos { ahead: 0, total: 1 }.eta_secs(50), Some(0), "다음 입장");
        assert_eq!(p.eta_secs(0), None, "입장률 0이면 산정 불가");
    }

    // ── 기간형(숙박) 규칙 (D-113) ──

    fn d(day: u32) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(2026, 8, day).unwrap()
    }

    #[test]
    fn stay_validation_boundaries() {
        // 정상: 1박·오늘 체크인 가능, 박수 계산
        assert_eq!(validate_stay(d(10), d(11), d(10), 30), Ok(1), "오늘 체크인 1박");
        assert_eq!(validate_stay(d(10), d(13), d(1), 30), Ok(3));
        // 역전/동일 날짜 = BadRange
        assert_eq!(validate_stay(d(10), d(10), d(1), 30), Err(StayError::BadRange));
        assert_eq!(validate_stay(d(10), d(9), d(1), 30), Err(StayError::BadRange));
        // 지난 날짜 체크인 = Past (Past가 BadRange보다 먼저 판정)
        assert_eq!(validate_stay(d(9), d(8), d(10), 30), Err(StayError::Past));
        // 최대 박수 초과
        assert_eq!(validate_stay(d(1), d(31), d(1), 30), Ok(30), "정확히 상한은 허용");
        assert_eq!(validate_stay(d(1), d(31), d(1), 29), Err(StayError::TooLong));
    }

    #[test]
    fn stay_overlap_is_half_open() {
        // 반개구간: 겹침
        assert!(ranges_overlap(d(10), d(13), d(12), d(15)));
        assert!(ranges_overlap(d(10), d(13), d(9), d(11)));
        assert!(ranges_overlap(d(10), d(13), d(10), d(13)), "동일 구간");
        assert!(ranges_overlap(d(10), d(13), d(11), d(12)), "포함 구간");
        // 백투백: 체크아웃 날 새 체크인은 겹치지 않음
        assert!(!ranges_overlap(d(10), d(13), d(13), d(15)), "13일 체크아웃+13일 체크인 OK");
        assert!(!ranges_overlap(d(13), d(15), d(10), d(13)));
        assert!(!ranges_overlap(d(10), d(11), d(12), d(13)), "떨어진 구간");
    }

    #[test]
    fn seat_grade_comes_from_prefix() {
        assert_eq!(seat_grade("VIP-03"), Some("VIP"));
        assert_eq!(seat_grade("S-12"), Some("S"));
        assert_eq!(seat_grade("A12"), None, "대시 없으면 등급 없음");
        assert_eq!(seat_grade("-7"), None, "빈 접두는 등급 아님");
    }

    #[test]
    fn seat_price_uses_grade_then_base() {
        let grades: std::collections::HashMap<String, i64> =
            [("VIP".to_string(), 180000_i64), ("R".to_string(), 120000)].into_iter().collect();
        assert_eq!(seat_price("VIP-01", &grades, 80000), 180000);
        assert_eq!(seat_price("R-08", &grades, 80000), 120000);
        assert_eq!(seat_price("S-02", &grades, 80000), 80000, "미등록 등급은 기본가");
        assert_eq!(seat_price("77", &grades, 80000), 80000, "무등급 좌석은 기본가");
        assert_eq!(seat_price("VIP-01", &Default::default(), 80000), 80000, "등급가 없는 회차 하위호환");
    }

    #[test]
    fn stay_room_capacity_is_strict() {
        assert!(stay_has_room(3, 0));
        assert!(stay_has_room(3, 2));
        assert!(!stay_has_room(3, 3), "객실 수만큼 겹치면 만실");
        assert!(!stay_has_room(0, 0), "객실 0 = 판매 불가");
    }

    #[test]
    fn booking_no_format() {
        let no = booking_no(t(12), "a1b2-c3d4e5");
        assert_eq!(no, "RSV-20260801-A1B2C3");
        assert!(booking_no(t(12), "xy").ends_with("-XY"), "엔트로피가 짧아도 형식 유지");
    }
}
