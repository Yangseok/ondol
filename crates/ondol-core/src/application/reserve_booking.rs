//! 유스케이스: 예약·예매 (D-104) — 대기열 게이트·선점·확정·취소 오케스트레이션.
//!
//! 원자적 승부(선점/재고)는 `state.reserve`(ReservationStore 포트)가, 순수 판정(판매 창·
//! 상한·좌석 표시)은 `domain::reservation`이 담당한다. 여기는 그 둘과 PG 원장(bookings)을
//! 잇는 조율만 한다 — merge/promote와 같은 AppState 직결 서비스(경계 확정 문서 참고).
//! 인프라 오류는 `Err`(→500), 도메인 거부는 `Ok(Err(..))`.

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::domain::reservation as dom;
use crate::error::Result;
use crate::reserve::{HoldOutcome, QueuePos, StockOutcome};
use crate::AppState;

/// 회차(판매 단위) 스냅샷.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Slot {
    pub id: i64,
    pub title: String,
    pub description: String,
    pub venue: String,
    pub starts_at: Option<DateTime<Utc>>,
    pub open_at: DateTime<Utc>,
    pub close_at: Option<DateTime<Utc>>,
    pub capacity: Option<i64>,
    pub price: i64,
    pub queue_enabled: bool,
    pub is_active: bool,
    /// 'event'(공연/정원형) | 'stay'(기간형 숙박 — capacity=객실 수, D-113)
    pub kind: String,
}

impl Slot {
    pub fn is_seated(&self) -> bool {
        self.capacity.is_none()
    }
    /// 기간형(숙박) 회차 — 날짜 범위로 예약하고 가격은 1박 기준 (D-113)
    pub fn is_stay(&self) -> bool {
        self.kind == "stay"
    }
    pub fn status(&self, now: DateTime<Utc>) -> dom::SaleStatus {
        dom::sale_status(now, self.open_at, self.close_at, self.is_active)
    }
}

/// 기간형 최대 박수 (D-113) — 파생 사이트가 조정하려면 이 상수를 바꾼다.
pub const MAX_STAY_NIGHTS: i64 = 30;

/// 사이트 시간대 기준 오늘 날짜 — 체크인 "오늘부터" 판정용 (D-006 표시 시간대와 일치).
///
/// 예전에는 KST(+9h)로 **고정**돼 있어, 다른 시간대의 파생 사이트에서 하루가 밀렸다.
/// 표시만이 아니라 **업무일 판정**이라 틀리면 예약 가능일이 어긋난다 (D-146).
/// DST 가 있는 지역도 있으므로 고정 오프셋이 아니라 IANA 시간대로 계산한다.
pub fn today_in(tz: chrono_tz::Tz) -> chrono::NaiveDate {
    Utc::now().with_timezone(&tz).date_naive()
}

/// 목록 표시용 — 잔여/판매 집계를 곁들인 회차.
#[derive(Debug, Serialize)]
pub struct SlotCard {
    #[serde(flatten)]
    pub slot: Slot,
    /// 정원형: 잔여 수량 / 지정석형: 남은 좌석 수
    pub remaining: i64,
    pub total: i64,
    /// "open" | "upcoming" | "closed" | "soldout" — 템플릿 배지 분기용
    pub state: &'static str,
}

pub async fn slot(state: &AppState, id: i64) -> Result<Option<Slot>> {
    Ok(sqlx::query_as("SELECT * FROM reservation_slots WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?)
}

/// 여행형 검색 필터 (D-118) — 목적지(제목/장소 부분일치)·날짜(그날 이후 시작, 숙박은 상시)·
/// 인원(잔여 이상). 목록이 작아 카드 산출 후 순수 필터로 처리한다(3형태 공통 의미 보장).
pub fn filter_cards(
    cards: Vec<SlotCard>,
    q: &str,
    date: Option<chrono::NaiveDate>,
    guests: i64,
) -> Vec<SlotCard> {
    let ql = q.trim().to_lowercase();
    cards
        .into_iter()
        .filter(|c| {
            if !ql.is_empty()
                && !c.slot.title.to_lowercase().contains(&ql)
                && !c.slot.venue.to_lowercase().contains(&ql)
            {
                return false;
            }
            if let Some(d) = date {
                // 숙박은 상시 판매(달력에서 날짜 선택) — 날짜 필터에서 제외하지 않는다
                if !c.slot.is_stay() {
                    match c.slot.starts_at {
                        Some(st) => {
                            // KST 표시 규약(D-006)과 일치: UTC+9 고정 오프셋 날짜로 비교
                            let kst = (st + chrono::Duration::hours(9)).date_naive();
                            if kst < d {
                                return false;
                            }
                        }
                        None => return false,
                    }
                }
            }
            if guests > 1 && c.remaining < guests {
                return false;
            }
            true
        })
        .collect()
}

/// 공개 목록 — 활성 회차 전부(마감 포함: 매진/마감 표시도 정보다).
pub async fn list_slots(state: &AppState) -> Result<Vec<SlotCard>> {
    let slots: Vec<Slot> = sqlx::query_as(
        "SELECT * FROM reservation_slots WHERE is_active ORDER BY open_at DESC, id DESC",
    )
    .fetch_all(&state.pool)
    .await?;
    let now = Utc::now();
    let mut cards = Vec::with_capacity(slots.len());
    for s in slots {
        let (remaining, total) = availability(state, &s).await?;
        let st = match s.status(now) {
            dom::SaleStatus::Upcoming => "upcoming",
            dom::SaleStatus::Closed => "closed",
            dom::SaleStatus::Open if remaining <= 0 => "soldout",
            dom::SaleStatus::Open => "open",
        };
        cards.push(SlotCard { slot: s, remaining, total, state: st });
    }
    Ok(cards)
}

/// (잔여, 총량) — 지정석형은 좌석 수 대비 확정 예매 수, 정원형은 capacity 대비 확정 수량 합.
pub async fn availability(state: &AppState, slot: &Slot) -> Result<(i64, i64)> {
    // 기간형(숙박, D-113): "잔여"는 누적 판매가 아니라 **오늘 밤 빈 객실 수**.
    // (기간 재고는 날짜마다 다르므로 목록 카드에는 오늘 기준을 보여준다)
    if slot.is_stay() {
        let cap = slot.capacity.unwrap_or(0);
        let today = today_in(state.config.timezone());
        let (occupied,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM bookings
             WHERE slot_id = $1 AND status = 'confirmed'
               AND check_in <= $2 AND $2 < check_out",
        )
        .bind(slot.id)
        .bind(today)
        .fetch_one(&state.pool)
        .await?;
        return Ok(((cap - occupied).max(0), cap));
    }
    if let Some(cap) = slot.capacity {
        let (sold,): (i64,) = sqlx::query_as(
            "SELECT COALESCE(SUM(qty), 0)::BIGINT FROM bookings
             WHERE slot_id = $1 AND status = 'confirmed'",
        )
        .bind(slot.id)
        .fetch_one(&state.pool)
        .await?;
        Ok(((cap - sold).max(0), cap))
    } else {
        let (total,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM reservation_seats WHERE slot_id = $1")
                .bind(slot.id)
                .fetch_one(&state.pool)
                .await?;
        let (sold,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM bookings WHERE slot_id = $1 AND status = 'confirmed'",
        )
        .bind(slot.id)
        .fetch_one(&state.pool)
        .await?;
        Ok(((total - sold).max(0), total))
    }
}

/// 대기열/입장권의 사용자 키 — 1인 1자리(재진입 순번 유지)가 되도록 user id 그대로 쓴다.
pub fn user_key(user_id: i64) -> String {
    user_id.to_string()
}

/// 예매 진입 게이트 판정 결과.
#[derive(Debug, PartialEq, Eq)]
pub enum Gate {
    /// 입장 — 좌석/수량 화면으로
    Enter,
    /// 대기열로 — 방금 진입했거나 이미 대기 중
    Wait,
}

/// 진입 게이트: 대기열 미운영 슬롯은 바로 입장, 운영 슬롯은 입장권이 있어야 입장.
/// 입장권이 없으면 대기열에 넣는다(이미 있으면 NX라 순번 유지) — 멱등이라 GET에서 호출해도 안전.
pub async fn gate(state: &AppState, slot: &Slot, user_id: i64) -> Result<Gate> {
    if !slot.queue_enabled {
        return Ok(Gate::Enter);
    }
    let key = user_key(user_id);
    if state.reserve.is_admitted(slot.id, &key).await? {
        return Ok(Gate::Enter);
    }
    state.reserve.enter_queue(slot.id, &key).await?;
    Ok(Gate::Wait)
}

/// 대기 현황 — 입장됐으면 Ok(None) (프런트는 새로고침해 입장).
pub async fn queue_status(state: &AppState, slot: &Slot, user_id: i64) -> Result<Option<QueuePos>> {
    let key = user_key(user_id);
    if state.reserve.is_admitted(slot.id, &key).await? {
        return Ok(None);
    }
    // 대기열에 없으면(이탈/유실) 다시 세운다 — 폴링이 곧 heartbeat
    match state.reserve.queue_position(slot.id, &key).await? {
        Some(p) => Ok(Some(p)),
        None => {
            state.reserve.enter_queue(slot.id, &key).await?;
            Ok(state.reserve.queue_position(slot.id, &key).await?)
        }
    }
}

/// 선점 거부 사유 — 표현 층이 i18n 키로 변환한다.
#[derive(Debug, PartialEq, Eq)]
pub enum HoldError {
    Closed,
    NotAdmitted,
    UnknownSeat,
    AlreadyBooked,
    Taken,
    CapExceeded,
}

/// 좌석 선점 시도 — 판매 창·입장권·좌석 실재·기판매를 거른 뒤 스토어의 원자 승부로.
pub async fn try_hold(
    state: &AppState,
    slot: &Slot,
    seat: &str,
    user_id: i64,
) -> Result<std::result::Result<(), HoldError>> {
    if slot.status(Utc::now()) != dom::SaleStatus::Open {
        return Ok(Err(HoldError::Closed));
    }
    let key = user_key(user_id);
    if slot.queue_enabled && !state.reserve.is_admitted(slot.id, &key).await? {
        return Ok(Err(HoldError::NotAdmitted));
    }
    let exists: Option<(String,)> = sqlx::query_as(
        "SELECT seat_no FROM reservation_seats WHERE slot_id = $1 AND seat_no = $2",
    )
    .bind(slot.id)
    .bind(seat)
    .fetch_optional(&state.pool)
    .await?;
    if exists.is_none() {
        return Ok(Err(HoldError::UnknownSeat));
    }
    let booked: Option<(i64,)> = sqlx::query_as(
        "SELECT id FROM bookings WHERE slot_id = $1 AND seat_no = $2 AND status = 'confirmed'",
    )
    .bind(slot.id)
    .bind(seat)
    .fetch_optional(&state.pool)
    .await?;
    if booked.is_some() {
        return Ok(Err(HoldError::AlreadyBooked));
    }
    let out = state
        .reserve
        .hold_seat(
            slot.id,
            seat,
            &key,
            state.config.reserve_hold_ttl_secs,
            state.config.reserve_max_holds_per_user,
        )
        .await?;
    Ok(match out {
        HoldOutcome::Acquired => Ok(()),
        HoldOutcome::Taken => Err(HoldError::Taken),
        HoldOutcome::CapExceeded => Err(HoldError::CapExceeded),
    })
}

/// 선점 해제 (본인 것만) — 좌석 선택 취소 버튼.
pub async fn release(state: &AppState, slot_id: i64, seat: &str, user_id: i64) -> Result<bool> {
    Ok(state.reserve.release_hold(slot_id, seat, &user_key(user_id)).await?)
}

/// 좌석맵 렌더 데이터 — (seat_no, 상태). 좌석은 행 정렬로 반환.
pub async fn seat_map(
    state: &AppState,
    slot: &Slot,
    user_id: i64,
) -> Result<Vec<(String, dom::SeatView)>> {
    let seats: Vec<(String,)> = sqlx::query_as(
        "SELECT seat_no FROM reservation_seats WHERE slot_id = $1 ORDER BY seat_no",
    )
    .bind(slot.id)
    .fetch_all(&state.pool)
    .await?;
    let booked: Vec<(String,)> = sqlx::query_as(
        "SELECT seat_no FROM bookings WHERE slot_id = $1 AND seat_no IS NOT NULL AND status = 'confirmed'",
    )
    .bind(slot.id)
    .fetch_all(&state.pool)
    .await?;
    let booked: std::collections::HashSet<String> = booked.into_iter().map(|(s,)| s).collect();
    let held: std::collections::HashMap<String, String> =
        state.reserve.held_seats(slot.id).await?.into_iter().collect();
    let me = user_key(user_id);
    Ok(seats
        .into_iter()
        .map(|(no,)| {
            let view = dom::seat_view(booked.contains(&no), held.get(&no).map(String::as_str), &me);
            (no, view)
        })
        .collect())
}

/// 확정 거부 사유.
#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmError {
    Closed,
    Empty,
    /// 선점이 만료됐거나 내 것이 아님 — 해당 좌석부터 다시
    HoldExpired(String),
    /// PG UNIQUE 최종 방어에 걸림(비정상 경로) — 해당 좌석 재선택 안내
    Conflict(String),
}

/// 지정석 확정 — hold_confirm(Lua/InMemory)으로 소유·유효를 원자 검증한 뒤 원장에 기록.
/// 전 좌석이 한 트랜잭션: 하나라도 실패하면 아무것도 예매되지 않는다.
/// 결제(D-092 PaymentGateway) 연동 시 이 함수 앞에 결제 승인 단계가 끼어든다 — 현재는 즉시 확정.
/// 회차의 등급별 가격 (D-118) — 없으면 빈 맵(전 좌석 기본가).
pub async fn grade_prices(
    state: &AppState,
    slot_id: i64,
) -> Result<std::collections::HashMap<String, i64>> {
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT grade, price FROM reservation_grades WHERE slot_id = $1")
            .bind(slot_id)
            .fetch_all(&state.pool)
            .await?;
    Ok(rows.into_iter().collect())
}

pub async fn confirm_seats(
    state: &AppState,
    slot: &Slot,
    seats: &[String],
    user_id: i64,
) -> Result<std::result::Result<Vec<String>, ConfirmError>> {
    if slot.status(Utc::now()) != dom::SaleStatus::Open {
        return Ok(Err(ConfirmError::Closed));
    }
    let mut uniq: Vec<String> = seats.to_vec();
    uniq.sort();
    uniq.dedup();
    if uniq.is_empty() {
        return Ok(Err(ConfirmError::Empty));
    }
    let key = user_key(user_id);
    // 1) 전 좌석 소유·유효 검증 + PG 기록 동안 만료되지 않게 유예 연장
    for seat in &uniq {
        if !state.reserve.confirm_hold(slot.id, seat, &key, 60).await? {
            return Ok(Err(ConfirmError::HoldExpired(seat.clone())));
        }
    }
    // 2) 원장 기록 — UNIQUE (slot,seat) WHERE confirmed 가 최종 방어선.
    //    가격은 등급가(D-118)를 예매 시점에 스냅샷한다(이후 가격 개정과 무관).
    let grades = grade_prices(state, slot.id).await?;
    let mut tx = state.pool.begin().await?;
    let mut nos = Vec::with_capacity(uniq.len());
    for seat in &uniq {
        let no = dom::booking_no(Utc::now(), &uuid::Uuid::new_v4().simple().to_string());
        let inserted = sqlx::query(
            "INSERT INTO bookings (slot_id, seat_no, qty, user_id, booking_no, price) VALUES ($1, $2, 1, $3, $4, $5)",
        )
        .bind(slot.id)
        .bind(seat)
        .bind(user_id)
        .bind(&no)
        .bind(dom::seat_price(seat, &grades, slot.price))
        .execute(&mut *tx)
        .await;
        match inserted {
            Ok(_) => nos.push(no),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                tx.rollback().await?;
                return Ok(Err(ConfirmError::Conflict(seat.clone())));
            }
            Err(e) => return Err(e.into()),
        }
    }
    tx.commit().await?;
    // 3) 선점 정리 + 알림 — 확정 뒤의 best-effort (실패해도 예매는 성립, 로그만 D-101)
    for seat in &uniq {
        if let Err(e) = state.reserve.release_hold(slot.id, seat, &key).await {
            tracing::warn!("[reserve] 확정 후 선점 해제 실패({seat}) — TTL이 정리: {e}");
        }
    }
    notify(state, user_id, &format!("nt.rsv_confirmed\u{1f}{}", slot.title)).await;
    Ok(Ok(nos))
}

/// 정원형 신청 거부 사유.
#[derive(Debug, PartialEq, Eq)]
pub enum QtyError {
    Closed,
    BadQty,
    SoldOut,
}

/// 정원형(수량) 예매 — stock_decr(원자)로 정원을 지키고 원장에 기록.
pub async fn book_qty(
    state: &AppState,
    slot: &Slot,
    qty: i64,
    user_id: i64,
) -> Result<std::result::Result<String, QtyError>> {
    let Some(capacity) = slot.capacity else {
        return Ok(Err(QtyError::BadQty)); // 지정석 슬롯에 수량 신청
    };
    if slot.is_stay() {
        return Ok(Err(QtyError::BadQty)); // 기간형(D-113)은 book_stay로만
    }
    if slot.status(Utc::now()) != dom::SaleStatus::Open {
        return Ok(Err(QtyError::Closed));
    }
    if qty < 1 || qty > state.config.reserve_max_holds_per_user as i64 {
        return Ok(Err(QtyError::BadQty));
    }
    // 재고 카운터 시드(최초 1회) — 확정 판매분을 뺀 잔여로. 이후는 카운터가 진실을 앞서간다.
    let (remaining, _) = availability(state, slot).await?;
    state.reserve.ensure_stock(slot.id, remaining).await?;
    match state.reserve.decr_stock(slot.id, qty).await? {
        StockOutcome::SoldOut => return Ok(Err(QtyError::SoldOut)),
        StockOutcome::Decremented(_) => {}
    }
    let no = dom::booking_no(Utc::now(), &uuid::Uuid::new_v4().simple().to_string());

    // 원장 기록 — **PG가 최종 방어선** (D-138).
    //
    // 위 카운터(`decr_stock`)는 빠른 거절용이고, 배포에 따라 진실이 갈린다:
    // `REDIS_URL` 미설정(기본)이면 인스턴스마다 InMemory 카운터라 다중 인스턴스에서 N배 초과 판매가 된다.
    // 지정석형은 `uq_bookings_seat` 부분 유니크가 막지만 그 인덱스는 `seat_no IS NOT NULL` 조건이라
    // **정원형은 DB 방어선이 아예 없었다**. 숙박형(`book_stay`)이 쓰는 것과 같은 slot 단위
    // advisory xact lock 으로 확인과 기록을 원자화해, 카운터 구현과 무관하게 정원을 지킨다.
    let insert_result = async {
        let mut tx = state.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(4113, $1)")
            .bind(slot.id as i32)
            .execute(&mut *tx)
            .await?;
        let (sold,): (i64,) = sqlx::query_as(
            "SELECT COALESCE(SUM(qty), 0)::BIGINT FROM bookings
             WHERE slot_id = $1 AND status = 'confirmed'",
        )
        .bind(slot.id)
        .fetch_one(&mut *tx)
        .await?;
        if sold + qty > capacity {
            return Ok(false); // tx drop = rollback (락 해제)
        }
        sqlx::query(
            "INSERT INTO bookings (slot_id, seat_no, qty, user_id, booking_no, price) VALUES ($1, NULL, $2, $3, $4, $5)",
        )
        .bind(slot.id)
        .bind(qty)
        .bind(user_id)
        .bind(&no)
        .bind(slot.price)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok::<bool, sqlx::Error>(true)
    }
    .await;

    match insert_result {
        Ok(true) => {}
        Ok(false) => {
            // 카운터는 통과했지만 원장이 정원 초과라고 판정 — 카운터가 앞서간 것이므로 되돌린다
            tracing::warn!(
                slot = slot.id,
                qty,
                capacity,
                "정원형 예매 거절 — 카운터는 통과했으나 원장 기준 초과(카운터 드리프트)"
            );
            if let Err(re) = state.reserve.restore_stock(slot.id, qty, capacity).await {
                tracing::error!("[reserve] 초과 거절 후 재고 복원 실패(slot {}): {re} — 대사 워커가 보정", slot.id);
            }
            return Ok(Err(QtyError::SoldOut));
        }
        Err(e) => {
            // 원장 기록 실패 → 차감분 복원(보상) 후 오류 전파 — 재고가 증발하면 안 된다
            if let Err(re) = state.reserve.restore_stock(slot.id, qty, capacity).await {
                tracing::error!("[reserve] 기록 실패 후 재고 복원도 실패(slot {}): {re} — 대사 워커가 보정", slot.id);
            }
            return Err(e.into());
        }
    }
    notify(state, user_id, &format!("nt.rsv_confirmed\u{1f}{}", slot.title)).await;
    Ok(Ok(no))
}

/// 기간형(숙박) 예약 (D-113) — 반개구간 [check_in, check_out), 재고는 overlap 카운트.
/// 동시 예약 경합은 slot별 advisory xact lock으로 직렬화한다(단일 PG 전제 — D-024 정신,
/// 좌석형의 Redis 선점과 달리 숙박은 초단위 경합이 드물어 DB 잠금으로 충분).
pub async fn book_stay(
    state: &AppState,
    slot: &Slot,
    check_in: chrono::NaiveDate,
    check_out: chrono::NaiveDate,
    user_id: i64,
) -> Result<std::result::Result<String, dom::StayError>> {
    let Some(capacity) = slot.capacity else {
        return Ok(Err(dom::StayError::BadRange)); // stay 슬롯은 capacity=객실 수가 필수
    };
    if !slot.is_stay() || slot.status(Utc::now()) != dom::SaleStatus::Open {
        return Ok(Err(dom::StayError::Full)); // 비판매 창구 — 폼에서 진입 불가하나 방어
    }
    if let Err(e) = dom::validate_stay(check_in, check_out, today_in(state.config.timezone()), MAX_STAY_NIGHTS) {
        return Ok(Err(e));
    }

    let mut tx = state.pool.begin().await?;
    // slot 단위 직렬화 — 같은 기간을 두 요청이 동시에 통과해 정원을 넘는 것을 차단
    sqlx::query("SELECT pg_advisory_xact_lock(4113, $1)")
        .bind(slot.id as i32)
        .execute(&mut *tx)
        .await?;
    let (overlapping,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM bookings
         WHERE slot_id = $1 AND status = 'confirmed'
           AND check_in < $3 AND $2 < check_out",
    )
    .bind(slot.id)
    .bind(check_in)
    .bind(check_out)
    .fetch_one(&mut *tx)
    .await?;
    if !dom::stay_has_room(capacity, overlapping) {
        return Ok(Err(dom::StayError::Full)); // tx drop = rollback (락 해제)
    }
    let no = dom::booking_no(Utc::now(), &uuid::Uuid::new_v4().simple().to_string());
    sqlx::query(
        "INSERT INTO bookings (slot_id, seat_no, qty, user_id, booking_no, check_in, check_out, price)
         VALUES ($1, NULL, 1, $2, $3, $4, $5, $6)",
    )
    .bind(slot.id)
    .bind(user_id)
    .bind(&no)
    .bind(check_in)
    .bind(check_out)
    .bind(slot.price)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    notify(state, user_id, &format!("nt.rsv_confirmed\u{1f}{}", slot.title)).await;
    Ok(Ok(no))
}

/// 일자별 점유 현황 (D-113) — 달력 표시용. [from, to] 각 날짜의 confirmed 점유 수.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct StayDay {
    pub day: chrono::NaiveDate,
    /// 달력 셀 표기용 일(1~31) — 템플릿에서 date 필터 없이 쓰도록 SQL에서 뽑는다
    pub dnum: i32,
    pub booked: i64,
}

pub async fn stay_days(
    state: &AppState,
    slot_id: i64,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Result<Vec<StayDay>> {
    Ok(sqlx::query_as(
        "SELECT d::date AS day, EXTRACT(DAY FROM d)::int AS dnum,
                (SELECT COUNT(*) FROM bookings b
                 WHERE b.slot_id = $1 AND b.status = 'confirmed'
                   AND b.check_in <= d::date AND d::date < b.check_out) AS booked
         FROM generate_series($2::date, $3::date, interval '1 day') d
         ORDER BY 1",
    )
    .bind(slot_id)
    .bind(from)
    .bind(to)
    .fetch_all(&state.pool)
    .await?)
}

/// 내 예매 목록 행.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct MyBooking {
    pub id: i64,
    pub booking_no: String,
    pub slot_id: i64,
    pub title: String,
    pub starts_at: Option<DateTime<Utc>>,
    pub seat_no: Option<String>,
    pub qty: i64,
    pub price: i64,
    pub status: String,
    pub created_at: DateTime<Utc>,
    /// 기간형(숙박)일 때만 값이 있다 (D-113)
    pub check_in: Option<chrono::NaiveDate>,
    pub check_out: Option<chrono::NaiveDate>,
}

pub async fn my_bookings(state: &AppState, user_id: i64) -> Result<Vec<MyBooking>> {
    Ok(sqlx::query_as(
        "SELECT b.id, b.booking_no, b.slot_id, s.title, s.starts_at, b.seat_no, b.qty,
                COALESCE(NULLIF(b.price, 0), s.price) AS price, b.status, b.created_at, b.check_in, b.check_out
         FROM bookings b JOIN reservation_slots s ON s.id = b.slot_id
         WHERE b.user_id = $1 ORDER BY b.id DESC",
    )
    .bind(user_id)
    .fetch_all(&state.pool)
    .await?)
}

/// 예매 취소 (본인 것, confirmed만) — 정원형은 재고 복원. 좌석형은 부분 유니크가
/// canceled를 제외하므로 취소 즉시 그 좌석이 재판매 가능해진다.
pub async fn cancel(state: &AppState, booking_id: i64, user_id: i64) -> Result<bool> {
    let row: Option<(i64, Option<String>, i64)> = sqlx::query_as(
        "UPDATE bookings SET status = 'canceled', canceled_at = now()
         WHERE id = $1 AND user_id = $2 AND status = 'confirmed'
         RETURNING slot_id, seat_no, qty",
    )
    .bind(booking_id)
    .bind(user_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((slot_id, seat_no, qty)) = row else {
        return Ok(false);
    };
    if seat_no.is_none() {
        // 정원형: 카운터가 시드돼 있으면 복원 (시드 전이면 availability가 이미 반영).
        // 기간형(stay, D-113)은 카운터를 쓰지 않으므로 제외 — 취소 즉시 overlap에서 빠진다.
        let cap: Option<(Option<i64>, String)> =
            sqlx::query_as("SELECT capacity, kind FROM reservation_slots WHERE id = $1")
                .bind(slot_id)
                .fetch_optional(&state.pool)
                .await?;
        if let Some((Some(capacity), kind)) = cap {
            if kind != "stay" && state.reserve.remaining(slot_id).await?.is_some() {
                state.reserve.restore_stock(slot_id, qty, capacity).await?;
            }
        }
    }
    Ok(true)
}

/// 알림 발행 — best-effort (실패는 로그만, 예매 성립과 무관. D-101)
async fn notify(state: &AppState, user_id: i64, message: &str) {
    if let Err(e) = sqlx::query(
        "INSERT INTO notifications (user_id, message, post_id, is_read) VALUES ($1, $2, NULL, false)",
    )
    .bind(user_id)
    .bind(message)
    .execute(&state.pool)
    .await
    {
        tracing::warn!("[reserve] 예매 확정 알림 기록 실패: {e}");
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;
    use chrono::TimeZone;

    fn card(title: &str, venue: &str, kind: &str, starts_kst_day: Option<u32>, remaining: i64) -> SlotCard {
        let starts_at = starts_kst_day.map(|d| {
            // KST d일 10:00 = UTC 01:00
            chrono::Utc.with_ymd_and_hms(2026, 8, d, 1, 0, 0).unwrap()
        });
        SlotCard {
            slot: Slot {
                id: 1,
                title: title.into(),
                description: String::new(),
                venue: venue.into(),
                starts_at,
                open_at: chrono::Utc::now(),
                close_at: None,
                capacity: Some(20),
                price: 10000,
                queue_enabled: false,
                is_active: true,
                kind: kind.into(),
            },
            remaining,
            total: 20,
            state: "open",
        }
    }

    fn d(day: u32) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(2026, 8, day).unwrap()
    }

    #[test]
    fn destination_matches_title_or_venue_case_insensitive() {
        let cards = vec![card("제주 미식 투어", "제주", "event", Some(10), 20),
                         card("여름밤 오케스트라", "예술의전당", "event", Some(10), 20)];
        let out = filter_cards(cards, "제주", None, 1);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].slot.title, "제주 미식 투어");
        let cards = vec![card("Summer Gala", "Seoul Arts Center", "event", Some(10), 20)];
        assert_eq!(filter_cards(cards, "seoul", None, 1).len(), 1, "대소문자 무시·장소 매칭");
    }

    #[test]
    fn date_keeps_departures_on_or_after_and_always_keeps_stays() {
        let cards = vec![
            card("이전 출발", "제주", "event", Some(5), 20),
            card("당일 출발", "제주", "event", Some(10), 20),
            card("이후 출발", "제주", "event", Some(15), 20),
            card("바다뷰 스테이", "성산", "stay", Some(5), 3),
        ];
        let out = filter_cards(cards, "", Some(d(10)), 1);
        let titles: Vec<_> = out.iter().map(|c| c.slot.title.as_str()).collect();
        assert_eq!(titles, ["당일 출발", "이후 출발", "바다뷰 스테이"], "지난 출발 제외, 숙박은 상시");
    }

    #[test]
    fn guests_filter_requires_remaining_capacity() {
        let cards = vec![card("소진 임박", "제주", "event", Some(10), 2),
                         card("여유", "제주", "event", Some(10), 10)];
        let out = filter_cards(cards, "", None, 4);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].slot.title, "여유");
        // 1명(기본)은 잔여 0이어도 목록에서 숨기지 않는다(매진 표시도 정보)
        let cards = vec![card("매진", "제주", "event", Some(10), 0)];
        assert_eq!(filter_cards(cards, "", None, 1).len(), 1);
    }
}
