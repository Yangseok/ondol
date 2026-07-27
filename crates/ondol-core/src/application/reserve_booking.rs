//! 유스케이스: 예약·예매 (D-104) — 대기열 게이트·선점·확정·취소 오케스트레이션.
//!
//! 원자적 승부(선점/재고)는 [`ReservationStore`] 포트가, 순수 판정(판매 창·상한·좌석 표시)은
//! [`crate::domain::reservation`]이, 영속화는 [`BookingRepository`] 포트가 담당한다.
//! 여기는 그 셋을 잇는 조율만 한다 — **sqlx도 AppState도 모른다** (D-159).
//! 인프라 오류는 `Err`(→500), 도메인 거부는 `Ok(Err(..))`.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

use crate::domain::reservation as dom;
use crate::error::Result;
use crate::reserve::{HoldOutcome, QueuePos, ReservationStore, StockOutcome};

/// 회차(판매 단위) 스냅샷.
///
/// `Serialize`는 템플릿/JSON 응답용으로 남긴다. `sqlx::FromRow`는 **뗐다** — 행 매핑은
/// 인프라 어댑터의 몫이고, 이 타입이 컬럼 구성을 따라다니면 유스케이스가 스키마에 묶인다.
#[derive(Debug, Clone, Serialize)]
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
pub fn today_in(tz: chrono_tz::Tz) -> NaiveDate {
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

/// 일자별 점유 현황 (D-113) — 달력 표시용. [from, to] 각 날짜의 confirmed 점유 수.
#[derive(Debug, Serialize)]
pub struct StayDay {
    pub day: NaiveDate,
    /// 달력 셀 표기용 일(1~31) — 템플릿에서 date 필터 없이 쓰도록 SQL에서 뽑는다
    pub dnum: i32,
    pub booked: i64,
}

/// 내 예매 목록 행.
#[derive(Debug, Serialize)]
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
    pub check_in: Option<NaiveDate>,
    pub check_out: Option<NaiveDate>,
}

/// 확정 원장에 쓸 좌석 한 줄 — 번호와 가격은 **예매 시점 스냅샷**이다 (D-118).
pub struct SeatBooking {
    pub seat_no: String,
    pub booking_no: String,
    pub price: i64,
}

/// 취소된 예매의 재고 복원에 필요한 최소 정보.
pub struct CanceledBooking {
    pub slot_id: i64,
    pub seat_no: Option<String>,
    pub qty: i64,
}

/// 예약 원장(PG) 포트 — 도메인이 정의하고 인프라가 구현한다.
///
/// 경합 중재(선점·대기열·재고 카운터)는 [`ReservationStore`]가 따로 맡는다. 이 포트는
/// **확정된 사실**(bookings/reservation_slots/seats/grades)만 다룬다.
pub trait BookingRepository: Send + Sync {
    fn find_slot(&self, id: i64) -> impl Future<Output = anyhow::Result<Option<Slot>>> + Send;
    fn active_slots(&self) -> impl Future<Output = anyhow::Result<Vec<Slot>>> + Send;
    /// 관리자 목록 — 비활성 포함(최근순 `limit`건, `offset`부터).
    fn all_slots(
        &self,
        limit: i64,
        offset: i64,
    ) -> impl Future<Output = anyhow::Result<Vec<Slot>>> + Send;
    /// 관리자 목록 총 건수 — 페이저 계산용.
    fn count_slots(&self) -> impl Future<Output = anyhow::Result<i64>> + Send;

    /// 그날 밤 점유 객실 수 (기간형 잔여 산출, D-113)
    fn stay_occupied_on(
        &self,
        slot_id: i64,
        day: NaiveDate,
    ) -> impl Future<Output = anyhow::Result<i64>> + Send;
    /// 확정 수량 합 (정원형)
    fn qty_sold(&self, slot_id: i64) -> impl Future<Output = anyhow::Result<i64>> + Send;
    /// 등록 좌석 수 / 확정 좌석 수 (지정석형)
    fn seat_totals(&self, slot_id: i64) -> impl Future<Output = anyhow::Result<(i64, i64)>> + Send;

    fn seat_exists(
        &self,
        slot_id: i64,
        seat: &str,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;
    fn seat_is_booked(
        &self,
        slot_id: i64,
        seat: &str,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;
    /// 좌석 번호 전체(정렬)와 확정된 좌석 번호 집합
    fn seat_numbers(
        &self,
        slot_id: i64,
    ) -> impl Future<Output = anyhow::Result<Vec<String>>> + Send;
    fn booked_seat_numbers(
        &self,
        slot_id: i64,
    ) -> impl Future<Output = anyhow::Result<Vec<String>>> + Send;

    fn grade_prices(
        &self,
        slot_id: i64,
    ) -> impl Future<Output = anyhow::Result<HashMap<String, i64>>> + Send;

    /// 좌석 확정 — **전 좌석이 한 트랜잭션**. UNIQUE 충돌 시 `Ok(Err(좌석번호))`로 롤백을 알린다.
    fn insert_seat_bookings(
        &self,
        slot_id: i64,
        user_id: i64,
        rows: &[SeatBooking],
    ) -> impl Future<Output = anyhow::Result<std::result::Result<(), String>>> + Send;

    /// 정원형 확정 — slot 단위 advisory lock 안에서 확인+기록. 정원 초과면 `Ok(false)`(롤백).
    #[allow(clippy::too_many_arguments)]
    fn insert_qty_booking(
        &self,
        slot_id: i64,
        capacity: i64,
        qty: i64,
        user_id: i64,
        booking_no: &str,
        price: i64,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 기간형 확정 — 같은 잠금 안에서 overlap 확인+기록. 만실이면 `Ok(false)`(롤백).
    #[allow(clippy::too_many_arguments)]
    fn insert_stay_booking(
        &self,
        slot_id: i64,
        capacity: i64,
        check_in: NaiveDate,
        check_out: NaiveDate,
        user_id: i64,
        booking_no: &str,
        price: i64,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    fn stay_days(
        &self,
        slot_id: i64,
        from: NaiveDate,
        to: NaiveDate,
    ) -> impl Future<Output = anyhow::Result<Vec<StayDay>>> + Send;

    fn my_bookings(
        &self,
        user_id: i64,
    ) -> impl Future<Output = anyhow::Result<Vec<MyBooking>>> + Send;

    /// 본인의 confirmed 예매를 취소로 전이. 대상이 없으면 `Ok(None)`.
    fn cancel_booking(
        &self,
        booking_id: i64,
        user_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<CanceledBooking>>> + Send;

    /// (정원, kind) — 취소 후 재고 복원 판단용
    fn slot_capacity_kind(
        &self,
        slot_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<(Option<i64>, String)>>> + Send;

    /// 알림 적재 — best-effort 호출자가 실패를 삼킨다 (D-101).
    fn notify(
        &self,
        user_id: i64,
        message: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// 유스케이스가 필요로 하는 설정값 — `Config` 전체가 아니라 **쓰는 것만** 받는다.
#[derive(Debug, Clone, Copy)]
pub struct BookingPolicy {
    pub hold_ttl_secs: u64,
    pub max_holds_per_user: u32,
    pub timezone: chrono_tz::Tz,
}

/// 여행형 검색 필터 (D-118) — 목적지(제목/장소 부분일치)·날짜(그날 이후 시작, 숙박은 상시)·
/// 인원(잔여 이상). 목록이 작아 카드 산출 후 순수 필터로 처리한다(3형태 공통 의미 보장).
pub fn filter_cards(
    cards: Vec<SlotCard>,
    q: &str,
    date: Option<NaiveDate>,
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

/// 정원형 신청 거부 사유.
#[derive(Debug, PartialEq, Eq)]
pub enum QtyError {
    Closed,
    BadQty,
    SoldOut,
}

/// 예약·예매 유스케이스. 원장 리포지토리·경합 스토어·정책을 주입받는다.
pub struct BookingService<R> {
    repo: R,
    store: Arc<dyn ReservationStore>,
    policy: BookingPolicy,
}

impl<R: BookingRepository> BookingService<R> {
    pub fn new(repo: R, store: Arc<dyn ReservationStore>, policy: BookingPolicy) -> Self {
        Self { repo, store, policy }
    }

    pub fn today(&self) -> NaiveDate {
        today_in(self.policy.timezone)
    }

    pub async fn slot(&self, id: i64) -> Result<Option<Slot>> {
        Ok(self.repo.find_slot(id).await?)
    }

    /// 관리자 회차 목록 — 비활성/마감 포함(운영 화면은 전부 보여야 한다).
    pub async fn all_slots(&self, limit: i64, offset: i64) -> Result<Vec<Slot>> {
        Ok(self.repo.all_slots(limit, offset).await?)
    }

    /// 관리자 목록 총 건수 (D-165) — 예전엔 `LIMIT 200` 고정이라 201번째부터
    /// **에러도 없이 화면에서 사라졌다**. 무페이지네이션보다 나쁜 실패 모드다.
    pub async fn count_slots(&self) -> Result<i64> {
        Ok(self.repo.count_slots().await?)
    }

    /// 공개 목록 — 활성 회차 전부(마감 포함: 매진/마감 표시도 정보다).
    pub async fn list_slots(&self) -> Result<Vec<SlotCard>> {
        let slots = self.repo.active_slots().await?;
        let now = Utc::now();
        let mut cards = Vec::with_capacity(slots.len());
        for s in slots {
            let (remaining, total) = self.availability(&s).await?;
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
    pub async fn availability(&self, slot: &Slot) -> Result<(i64, i64)> {
        // 기간형(숙박, D-113): "잔여"는 누적 판매가 아니라 **오늘 밤 빈 객실 수**.
        // (기간 재고는 날짜마다 다르므로 목록 카드에는 오늘 기준을 보여준다)
        if slot.is_stay() {
            let cap = slot.capacity.unwrap_or(0);
            let occupied = self.repo.stay_occupied_on(slot.id, self.today()).await?;
            return Ok(((cap - occupied).max(0), cap));
        }
        if let Some(cap) = slot.capacity {
            let sold = self.repo.qty_sold(slot.id).await?;
            Ok(((cap - sold).max(0), cap))
        } else {
            let (total, sold) = self.repo.seat_totals(slot.id).await?;
            Ok(((total - sold).max(0), total))
        }
    }

    /// 진입 게이트: 대기열 미운영 슬롯은 바로 입장, 운영 슬롯은 입장권이 있어야 입장.
    /// 입장권이 없으면 대기열에 넣는다(이미 있으면 NX라 순번 유지) — 멱등이라 GET에서 호출해도 안전.
    pub async fn gate(&self, slot: &Slot, user_id: i64) -> Result<Gate> {
        if !slot.queue_enabled {
            return Ok(Gate::Enter);
        }
        let key = user_key(user_id);
        if self.store.is_admitted(slot.id, &key).await? {
            return Ok(Gate::Enter);
        }
        self.store.enter_queue(slot.id, &key).await?;
        Ok(Gate::Wait)
    }

    /// 대기 현황 — 입장됐으면 Ok(None) (프런트는 새로고침해 입장).
    pub async fn queue_status(&self, slot: &Slot, user_id: i64) -> Result<Option<QueuePos>> {
        let key = user_key(user_id);
        if self.store.is_admitted(slot.id, &key).await? {
            return Ok(None);
        }
        // 대기열에 없으면(이탈/유실) 다시 세운다 — 폴링이 곧 heartbeat
        match self.store.queue_position(slot.id, &key).await? {
            Some(p) => Ok(Some(p)),
            None => {
                self.store.enter_queue(slot.id, &key).await?;
                Ok(self.store.queue_position(slot.id, &key).await?)
            }
        }
    }

    /// 좌석 선점 시도 — 판매 창·입장권·좌석 실재·기판매를 거른 뒤 스토어의 원자 승부로.
    pub async fn try_hold(
        &self,
        slot: &Slot,
        seat: &str,
        user_id: i64,
    ) -> Result<std::result::Result<(), HoldError>> {
        if slot.status(Utc::now()) != dom::SaleStatus::Open {
            return Ok(Err(HoldError::Closed));
        }
        let key = user_key(user_id);
        if slot.queue_enabled && !self.store.is_admitted(slot.id, &key).await? {
            return Ok(Err(HoldError::NotAdmitted));
        }
        if !self.repo.seat_exists(slot.id, seat).await? {
            return Ok(Err(HoldError::UnknownSeat));
        }
        if self.repo.seat_is_booked(slot.id, seat).await? {
            return Ok(Err(HoldError::AlreadyBooked));
        }
        let out = self
            .store
            .hold_seat(
                slot.id,
                seat,
                &key,
                self.policy.hold_ttl_secs,
                self.policy.max_holds_per_user,
            )
            .await?;
        Ok(match out {
            HoldOutcome::Acquired => Ok(()),
            HoldOutcome::Taken => Err(HoldError::Taken),
            HoldOutcome::CapExceeded => Err(HoldError::CapExceeded),
        })
    }

    /// 선점 해제 (본인 것만) — 좌석 선택 취소 버튼.
    pub async fn release(&self, slot_id: i64, seat: &str, user_id: i64) -> Result<bool> {
        Ok(self.store.release_hold(slot_id, seat, &user_key(user_id)).await?)
    }

    /// 좌석맵 렌더 데이터 — (seat_no, 상태). 좌석은 행 정렬로 반환.
    pub async fn seat_map(
        &self,
        slot: &Slot,
        user_id: i64,
    ) -> Result<Vec<(String, dom::SeatView)>> {
        let seats = self.repo.seat_numbers(slot.id).await?;
        let booked: std::collections::HashSet<String> =
            self.repo.booked_seat_numbers(slot.id).await?.into_iter().collect();
        let held: HashMap<String, String> =
            self.store.held_seats(slot.id).await?.into_iter().collect();
        let me = user_key(user_id);
        Ok(seats
            .into_iter()
            .map(|no| {
                let view =
                    dom::seat_view(booked.contains(&no), held.get(&no).map(String::as_str), &me);
                (no, view)
            })
            .collect())
    }

    /// 회차의 등급별 가격 (D-118) — 없으면 빈 맵(전 좌석 기본가).
    pub async fn grade_prices(&self, slot_id: i64) -> Result<HashMap<String, i64>> {
        Ok(self.repo.grade_prices(slot_id).await?)
    }

    /// 지정석 확정 — hold_confirm(Lua/InMemory)으로 소유·유효를 원자 검증한 뒤 원장에 기록.
    /// 전 좌석이 한 트랜잭션: 하나라도 실패하면 아무것도 예매되지 않는다.
    /// 결제(D-092 PaymentGateway) 연동 시 이 함수 앞에 결제 승인 단계가 끼어든다 — 현재는 즉시 확정.
    pub async fn confirm_seats(
        &self,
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
            if !self.store.confirm_hold(slot.id, seat, &key, 60).await? {
                return Ok(Err(ConfirmError::HoldExpired(seat.clone())));
            }
        }
        // 2) 원장 기록 — UNIQUE (slot,seat) WHERE confirmed 가 최종 방어선.
        //    가격은 등급가(D-118)를 예매 시점에 스냅샷한다(이후 가격 개정과 무관).
        let grades = self.repo.grade_prices(slot.id).await?;
        let rows: Vec<SeatBooking> = uniq
            .iter()
            .map(|seat| SeatBooking {
                seat_no: seat.clone(),
                booking_no: dom::booking_no(
                    Utc::now(),
                    &uuid::Uuid::new_v4().simple().to_string(),
                ),
                price: dom::seat_price(seat, &grades, slot.price),
            })
            .collect();
        if let Err(seat) = self.repo.insert_seat_bookings(slot.id, user_id, &rows).await? {
            return Ok(Err(ConfirmError::Conflict(seat)));
        }
        // 3) 선점 정리 + 알림 — 확정 뒤의 best-effort (실패해도 예매는 성립, 로그만 D-101)
        for seat in &uniq {
            if let Err(e) = self.store.release_hold(slot.id, seat, &key).await {
                tracing::warn!("[reserve] 확정 후 선점 해제 실패({seat}) — TTL이 정리: {e}");
            }
        }
        self.notify(user_id, &format!("nt.rsv_confirmed\u{1f}{}", slot.title)).await;
        Ok(Ok(rows.into_iter().map(|r| r.booking_no).collect()))
    }

    /// 정원형(수량) 예매 — stock_decr(원자)로 정원을 지키고 원장에 기록.
    pub async fn book_qty(
        &self,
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
        if qty < 1 || qty > self.policy.max_holds_per_user as i64 {
            return Ok(Err(QtyError::BadQty));
        }
        // 재고 카운터 시드(최초 1회) — 확정 판매분을 뺀 잔여로. 이후는 카운터가 진실을 앞서간다.
        let (remaining, _) = self.availability(slot).await?;
        self.store.ensure_stock(slot.id, remaining).await?;
        match self.store.decr_stock(slot.id, qty).await? {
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
        match self
            .repo
            .insert_qty_booking(slot.id, capacity, qty, user_id, &no, slot.price)
            .await
        {
            Ok(true) => {}
            Ok(false) => {
                // 카운터는 통과했지만 원장이 정원 초과라고 판정 — 카운터가 앞서간 것이므로 되돌린다
                tracing::warn!(
                    slot = slot.id,
                    qty,
                    capacity,
                    "정원형 예매 거절 — 카운터는 통과했으나 원장 기준 초과(카운터 드리프트)"
                );
                self.restore_stock(slot.id, qty, capacity, "원장 기준 초과 거절").await;
                return Ok(Err(QtyError::SoldOut));
            }
            Err(e) => {
                // 원장 기록 실패 → 차감분 복원(보상) 후 오류 전파 — 재고가 증발하면 안 된다
                self.restore_stock(slot.id, qty, capacity, "원장 기록 실패").await;
                return Err(e.into());
            }
        }
        self.notify(user_id, &format!("nt.rsv_confirmed\u{1f}{}", slot.title)).await;
        Ok(Ok(no))
    }

    /// 기간형(숙박) 예약 (D-113) — 반개구간 [check_in, check_out), 재고는 overlap 카운트.
    /// 동시 예약 경합은 slot별 advisory xact lock으로 직렬화한다(단일 PG 전제 — D-024 정신,
    /// 좌석형의 Redis 선점과 달리 숙박은 초단위 경합이 드물어 DB 잠금으로 충분).
    pub async fn book_stay(
        &self,
        slot: &Slot,
        check_in: NaiveDate,
        check_out: NaiveDate,
        user_id: i64,
    ) -> Result<std::result::Result<String, dom::StayError>> {
        let Some(capacity) = slot.capacity else {
            return Ok(Err(dom::StayError::BadRange)); // stay 슬롯은 capacity=객실 수가 필수
        };
        if !slot.is_stay() || slot.status(Utc::now()) != dom::SaleStatus::Open {
            return Ok(Err(dom::StayError::Full)); // 비판매 창구 — 폼에서 진입 불가하나 방어
        }
        if let Err(e) = dom::validate_stay(check_in, check_out, self.today(), MAX_STAY_NIGHTS) {
            return Ok(Err(e));
        }
        let no = dom::booking_no(Utc::now(), &uuid::Uuid::new_v4().simple().to_string());
        if !self
            .repo
            .insert_stay_booking(
                slot.id, capacity, check_in, check_out, user_id, &no, slot.price,
            )
            .await?
        {
            return Ok(Err(dom::StayError::Full));
        }
        self.notify(user_id, &format!("nt.rsv_confirmed\u{1f}{}", slot.title)).await;
        Ok(Ok(no))
    }

    pub async fn stay_days(
        &self,
        slot_id: i64,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<StayDay>> {
        Ok(self.repo.stay_days(slot_id, from, to).await?)
    }

    pub async fn my_bookings(&self, user_id: i64) -> Result<Vec<MyBooking>> {
        Ok(self.repo.my_bookings(user_id).await?)
    }

    /// 예매 취소 (본인 것, confirmed만) — 정원형은 재고 복원. 좌석형은 부분 유니크가
    /// canceled를 제외하므로 취소 즉시 그 좌석이 재판매 가능해진다.
    pub async fn cancel(&self, booking_id: i64, user_id: i64) -> Result<bool> {
        let Some(b) = self.repo.cancel_booking(booking_id, user_id).await? else {
            return Ok(false);
        };
        if b.seat_no.is_none() {
            // 정원형: 카운터가 시드돼 있으면 복원 (시드 전이면 availability가 이미 반영).
            // 기간형(stay, D-113)은 카운터를 쓰지 않으므로 제외 — 취소 즉시 overlap에서 빠진다.
            if let Some((Some(capacity), kind)) = self.repo.slot_capacity_kind(b.slot_id).await? {
                if kind != "stay" && self.store.remaining(b.slot_id).await?.is_some() {
                    self.store.restore_stock(b.slot_id, b.qty, capacity).await?;
                }
            }
        }
        Ok(true)
    }

    /// 재고 복원 보상 — 실패해도 예매 흐름은 진행하고 로그만 남긴다(대사 워커가 보정).
    /// `cause`는 **왜 되돌리는지**(카운터 드리프트인지 기록 실패인지)를 로그에 남긴다 —
    /// 둘은 원인도 대응도 다른데 같은 문장으로 나가면 사후 추적에서 구분되지 않는다.
    async fn restore_stock(&self, slot_id: i64, qty: i64, capacity: i64, cause: &str) {
        if let Err(e) = self.store.restore_stock(slot_id, qty, capacity).await {
            tracing::error!(
                "[reserve] {cause} 후 재고 복원도 실패(slot {slot_id}): {e} — 대사 워커가 보정"
            );
        }
    }

    /// 알림 발행 — best-effort (실패는 로그만, 예매 성립과 무관. D-101)
    async fn notify(&self, user_id: i64, message: &str) {
        if let Err(e) = self.repo.notify(user_id, message).await {
            tracing::warn!("[reserve] 예매 확정 알림 기록 실패: {e}");
        }
    }
}

#[cfg(test)]
mod service_tests {
    //! 유스케이스 단위 테스트 — **DB도 Redis도 없이** 돈다 (D-159).
    //!
    //! 예전에는 `AppState`가 있어야 이 파일의 한 줄도 실행할 수 없어서, 아래 규칙들은
    //! 전부 통합 테스트(실 PostgreSQL)로만 지켜졌다. 포트를 세우고 나니 가짜 원장 하나로
    //! **보상 로직**(카운터를 되돌리는가)과 **분기**(취소 시 어떤 형태가 복원 대상인가)를
    //! 직접 겨눌 수 있다.

    use super::*;
    use crate::reserve::InMemoryReservationStore;
    use std::sync::Mutex;

    /// 가짜 원장 — 실패를 **주문할 수 있는** 리포지토리.
    #[derive(Default)]
    struct FakeRepo {
        capacity_kind: Option<(Option<i64>, String)>,
        canceled: Option<(i64, Option<String>, i64)>,
        /// 정원형 기록 결과를 지정한다(false = 원장 기준 초과 → 카운터 드리프트)
        qty_insert: Option<bool>,
        grades: HashMap<String, i64>,
        /// 원장에 실제로 들어간 좌석 (번호, 가격)
        seat_rows: Mutex<Vec<(String, i64)>>,
        notified: Mutex<Vec<String>>,
    }

    impl BookingRepository for FakeRepo {
        async fn find_slot(&self, _id: i64) -> anyhow::Result<Option<Slot>> {
            Ok(None)
        }
        async fn active_slots(&self) -> anyhow::Result<Vec<Slot>> {
            Ok(vec![])
        }
        async fn all_slots(&self, _limit: i64, _offset: i64) -> anyhow::Result<Vec<Slot>> {
            Ok(vec![])
        }
        async fn count_slots(&self) -> anyhow::Result<i64> {
            Ok(0)
        }
        async fn stay_occupied_on(&self, _s: i64, _d: NaiveDate) -> anyhow::Result<i64> {
            Ok(0)
        }
        async fn qty_sold(&self, _s: i64) -> anyhow::Result<i64> {
            Ok(0)
        }
        async fn seat_totals(&self, _s: i64) -> anyhow::Result<(i64, i64)> {
            Ok((0, 0))
        }
        async fn seat_exists(&self, _s: i64, _seat: &str) -> anyhow::Result<bool> {
            Ok(true)
        }
        async fn seat_is_booked(&self, _s: i64, _seat: &str) -> anyhow::Result<bool> {
            Ok(false)
        }
        async fn seat_numbers(&self, _s: i64) -> anyhow::Result<Vec<String>> {
            Ok(vec![])
        }
        async fn booked_seat_numbers(&self, _s: i64) -> anyhow::Result<Vec<String>> {
            Ok(vec![])
        }
        async fn grade_prices(&self, _s: i64) -> anyhow::Result<HashMap<String, i64>> {
            Ok(self.grades.clone())
        }
        async fn insert_seat_bookings(
            &self,
            _slot: i64,
            _user: i64,
            rows: &[SeatBooking],
        ) -> anyhow::Result<std::result::Result<(), String>> {
            let mut got = self.seat_rows.lock().unwrap();
            for r in rows {
                got.push((r.seat_no.clone(), r.price));
            }
            Ok(Ok(()))
        }
        async fn insert_qty_booking(
            &self,
            _slot: i64,
            _cap: i64,
            _qty: i64,
            _user: i64,
            _no: &str,
            _price: i64,
        ) -> anyhow::Result<bool> {
            Ok(self.qty_insert.unwrap_or(true))
        }
        async fn insert_stay_booking(
            &self,
            _slot: i64,
            _cap: i64,
            _ci: NaiveDate,
            _co: NaiveDate,
            _user: i64,
            _no: &str,
            _price: i64,
        ) -> anyhow::Result<bool> {
            Ok(true)
        }
        async fn stay_days(
            &self,
            _s: i64,
            _f: NaiveDate,
            _t: NaiveDate,
        ) -> anyhow::Result<Vec<StayDay>> {
            Ok(vec![])
        }
        async fn my_bookings(&self, _u: i64) -> anyhow::Result<Vec<MyBooking>> {
            Ok(vec![])
        }
        async fn cancel_booking(
            &self,
            _id: i64,
            _u: i64,
        ) -> anyhow::Result<Option<CanceledBooking>> {
            Ok(self.canceled.clone().map(|(slot_id, seat_no, qty)| CanceledBooking {
                slot_id,
                seat_no,
                qty,
            }))
        }
        async fn slot_capacity_kind(
            &self,
            _s: i64,
        ) -> anyhow::Result<Option<(Option<i64>, String)>> {
            Ok(self.capacity_kind.clone())
        }
        async fn notify(&self, _u: i64, message: &str) -> anyhow::Result<()> {
            self.notified.lock().unwrap().push(message.to_string());
            Ok(())
        }
    }

    fn svc(repo: FakeRepo) -> BookingService<FakeRepo> {
        BookingService::new(
            repo,
            Arc::new(InMemoryReservationStore::new()),
            BookingPolicy {
                hold_ttl_secs: 120,
                max_holds_per_user: 4,
                timezone: chrono_tz::UTC,
            },
        )
    }

    fn slot(kind: &str, capacity: Option<i64>) -> Slot {
        Slot {
            id: 7,
            title: "테스트 회차".into(),
            description: String::new(),
            venue: String::new(),
            starts_at: None,
            open_at: Utc::now() - chrono::Duration::hours(1),
            close_at: None,
            capacity,
            price: 10_000,
            queue_enabled: false,
            is_active: true,
            kind: kind.into(),
        }
    }

    #[tokio::test]
    async fn ledger_rejection_gives_the_counter_back() {
        // 카운터는 통과시켰는데 원장이 정원 초과라고 판정한 경우(드리프트).
        // 차감분을 되돌리지 않으면 그 수량만큼 재고가 **영구 증발**한다.
        let s = svc(FakeRepo { qty_insert: Some(false), ..Default::default() });
        let slot = slot("event", Some(10));

        let out = s.book_qty(&slot, 3, 1).await.unwrap();

        assert_eq!(out, Err(QtyError::SoldOut));
        assert_eq!(
            s.store.remaining(7).await.unwrap(),
            Some(10),
            "거절된 3석이 카운터로 돌아와야 한다"
        );
    }

    #[tokio::test]
    async fn successful_qty_booking_keeps_the_decrement() {
        let s = svc(FakeRepo { qty_insert: Some(true), ..Default::default() });
        let slot = slot("event", Some(10));

        let out = s.book_qty(&slot, 3, 1).await.unwrap();

        assert!(out.is_ok());
        assert_eq!(s.store.remaining(7).await.unwrap(), Some(7), "성공분은 되돌리지 않는다");
    }

    #[tokio::test]
    async fn qty_over_per_user_cap_is_rejected_before_touching_the_counter() {
        let s = svc(FakeRepo::default());
        let slot = slot("event", Some(100));

        // 정책 상한 4를 넘는 신청
        assert_eq!(s.book_qty(&slot, 5, 1).await.unwrap(), Err(QtyError::BadQty));
        assert_eq!(s.store.remaining(7).await.unwrap(), None, "카운터를 건드리지 않았다");
    }

    #[tokio::test]
    async fn cancel_restores_stock_for_capacity_slots_but_not_for_stays() {
        // 기간형은 카운터를 쓰지 않는다 — 취소가 곧 overlap 에서 빠지는 것이라
        // 여기서 복원까지 하면 **없는 재고를 만들어낸다**.
        for (kind, expect) in [("event", 8), ("stay", 5)] {
            let s = svc(FakeRepo {
                canceled: Some((7, None, 3)),
                capacity_kind: Some((Some(10), kind.into())),
                ..Default::default()
            });
            s.store.ensure_stock(7, 5).await.unwrap();

            assert!(s.cancel(1, 1).await.unwrap());
            assert_eq!(
                s.store.remaining(7).await.unwrap(),
                Some(expect),
                "{kind}: 재고 복원 판단이 형태별로 갈려야 한다"
            );
        }
    }

    #[tokio::test]
    async fn confirmed_seat_price_is_snapshotted_from_the_grade_table() {
        // 등급가는 **예매 시점**에 원장으로 복사된다 — 이후 가격 개정이 과거 예매를 바꾸면 안 된다.
        let mut grades = HashMap::new();
        grades.insert("R".to_string(), 50_000);
        let s = svc(FakeRepo { grades, ..Default::default() });
        let slot = slot("event", None);
        // 좌석 선점이 있어야 확정이 통과한다
        for seat in ["R-01", "S-01"] {
            s.store.hold_seat(7, seat, "1", 120, 4).await.unwrap();
        }

        let out = s
            .confirm_seats(&slot, &["R-01".into(), "S-01".into()], 1)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(out.len(), 2);
        let mut rows = s.repo.seat_rows.lock().unwrap().clone();
        rows.sort();
        assert_eq!(
            rows,
            vec![("R-01".to_string(), 50_000), ("S-01".to_string(), 10_000)],
            "등급이 있으면 등급가, 없으면 기본가"
        );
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

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 8, day).unwrap()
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
