//! 예약 원장 리포지토리 sqlx 구현 (D-159) — 포트 [`BookingRepository`]의 어댑터.
//!
//! `application/reserve_booking.rs`에 흩어져 있던 23개 SQL이 이리로 모였다.
//! 트랜잭션·advisory lock 같은 **영속 계층의 원자성 수단**도 여기 산다 —
//! 유스케이스는 "정원을 넘으면 안 된다"만 알고, 그걸 지키는 방법(잠금)은 몰라도 된다.
//! 다만 넘었는지 **판정**은 도메인 순수 함수(`dom::stay_has_room`)를 그대로 부른다.

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use sqlx::PgPool;

use crate::application::reserve_booking::{
    BookingRepository, CanceledBooking, MyBooking, SeatBooking, Slot, StayDay,
};
use crate::domain::reservation as dom;

/// slot 단위 직렬화에 쓰는 advisory lock 네임스페이스 — 정원형·기간형이 같은 키를 공유해야
/// 서로를 막는다(한 회차에 두 형태가 섞이는 일은 없지만, 키가 갈리면 방어가 갈린다).
const SLOT_LOCK_NS: i32 = 4113;

pub struct SqlxBookingRepository {
    pool: PgPool,
}

impl SqlxBookingRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// 회차 행 — `Slot`이 스키마를 따라다니지 않도록 매핑 전용 타입을 둔다.
#[derive(sqlx::FromRow)]
struct SlotRow {
    id: i64,
    title: String,
    description: String,
    venue: String,
    starts_at: Option<DateTime<Utc>>,
    open_at: DateTime<Utc>,
    close_at: Option<DateTime<Utc>>,
    capacity: Option<i64>,
    price: i64,
    queue_enabled: bool,
    is_active: bool,
    kind: String,
}

impl From<SlotRow> for Slot {
    fn from(r: SlotRow) -> Self {
        Slot {
            id: r.id,
            title: r.title,
            description: r.description,
            venue: r.venue,
            starts_at: r.starts_at,
            open_at: r.open_at,
            close_at: r.close_at,
            capacity: r.capacity,
            price: r.price,
            queue_enabled: r.queue_enabled,
            is_active: r.is_active,
            kind: r.kind,
        }
    }
}

#[derive(sqlx::FromRow)]
struct StayDayRow {
    day: NaiveDate,
    dnum: i32,
    booked: i64,
}

#[derive(sqlx::FromRow)]
struct MyBookingRow {
    id: i64,
    booking_no: String,
    slot_id: i64,
    title: String,
    starts_at: Option<DateTime<Utc>>,
    seat_no: Option<String>,
    qty: i64,
    price: i64,
    status: String,
    created_at: DateTime<Utc>,
    check_in: Option<NaiveDate>,
    check_out: Option<NaiveDate>,
}

impl BookingRepository for SqlxBookingRepository {
    async fn find_slot(&self, id: i64) -> anyhow::Result<Option<Slot>> {
        let row: Option<SlotRow> = sqlx::query_as("SELECT * FROM reservation_slots WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(Slot::from))
    }

    async fn active_slots(&self) -> anyhow::Result<Vec<Slot>> {
        let rows: Vec<SlotRow> = sqlx::query_as(
            "SELECT * FROM reservation_slots WHERE is_active ORDER BY open_at DESC, id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Slot::from).collect())
    }

    async fn all_slots(&self, limit: i64, offset: i64) -> anyhow::Result<Vec<Slot>> {
        let rows: Vec<SlotRow> = sqlx::query_as(
            "SELECT * FROM reservation_slots ORDER BY open_at DESC, id DESC LIMIT $1 OFFSET $2",
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Slot::from).collect())
    }

    async fn count_slots(&self) -> anyhow::Result<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM reservation_slots")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    async fn stay_occupied_on(&self, slot_id: i64, day: NaiveDate) -> anyhow::Result<i64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM bookings
             WHERE slot_id = $1 AND status = 'confirmed'
               AND check_in <= $2 AND $2 < check_out",
        )
        .bind(slot_id)
        .bind(day)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    async fn qty_sold(&self, slot_id: i64) -> anyhow::Result<i64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COALESCE(SUM(qty), 0)::BIGINT FROM bookings
             WHERE slot_id = $1 AND status = 'confirmed'",
        )
        .bind(slot_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    async fn seat_totals(&self, slot_id: i64) -> anyhow::Result<(i64, i64)> {
        let (total,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM reservation_seats WHERE slot_id = $1")
                .bind(slot_id)
                .fetch_one(&self.pool)
                .await?;
        let (sold,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM bookings WHERE slot_id = $1 AND status = 'confirmed'",
        )
        .bind(slot_id)
        .fetch_one(&self.pool)
        .await?;
        Ok((total, sold))
    }

    async fn seat_exists(&self, slot_id: i64, seat: &str) -> anyhow::Result<bool> {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT seat_no FROM reservation_seats WHERE slot_id = $1 AND seat_no = $2",
        )
        .bind(slot_id)
        .bind(seat)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.is_some())
    }

    async fn seat_is_booked(&self, slot_id: i64, seat: &str) -> anyhow::Result<bool> {
        let row: Option<(i64,)> = sqlx::query_as(
            "SELECT id FROM bookings WHERE slot_id = $1 AND seat_no = $2 AND status = 'confirmed'",
        )
        .bind(slot_id)
        .bind(seat)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.is_some())
    }

    async fn seat_numbers(&self, slot_id: i64) -> anyhow::Result<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT seat_no FROM reservation_seats WHERE slot_id = $1 ORDER BY seat_no",
        )
        .bind(slot_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|(s,)| s).collect())
    }

    async fn booked_seat_numbers(&self, slot_id: i64) -> anyhow::Result<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT seat_no FROM bookings WHERE slot_id = $1 AND seat_no IS NOT NULL AND status = 'confirmed'",
        )
        .bind(slot_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|(s,)| s).collect())
    }

    async fn grade_prices(&self, slot_id: i64) -> anyhow::Result<HashMap<String, i64>> {
        let rows: Vec<(String, i64)> =
            sqlx::query_as("SELECT grade, price FROM reservation_grades WHERE slot_id = $1")
                .bind(slot_id)
                .fetch_all(&self.pool)
                .await?;
        Ok(rows.into_iter().collect())
    }

    async fn insert_seat_bookings(
        &self,
        slot_id: i64,
        user_id: i64,
        rows: &[SeatBooking],
    ) -> anyhow::Result<Result<(), String>> {
        let mut tx = self.pool.begin().await?;
        for r in rows {
            let inserted = sqlx::query(
                "INSERT INTO bookings (slot_id, seat_no, qty, user_id, booking_no, price) VALUES ($1, $2, 1, $3, $4, $5)",
            )
            .bind(slot_id)
            .bind(&r.seat_no)
            .bind(user_id)
            .bind(&r.booking_no)
            .bind(r.price)
            .execute(&mut *tx)
            .await;
            match inserted {
                Ok(_) => {}
                Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                    tx.rollback().await?;
                    return Ok(Err(r.seat_no.clone()));
                }
                Err(e) => return Err(e.into()),
            }
        }
        tx.commit().await?;
        Ok(Ok(()))
    }

    async fn insert_qty_booking(
        &self,
        slot_id: i64,
        capacity: i64,
        qty: i64,
        user_id: i64,
        booking_no: &str,
        price: i64,
    ) -> anyhow::Result<bool> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(SLOT_LOCK_NS)
            .bind(slot_id as i32)
            .execute(&mut *tx)
            .await?;
        let (sold,): (i64,) = sqlx::query_as(
            "SELECT COALESCE(SUM(qty), 0)::BIGINT FROM bookings
             WHERE slot_id = $1 AND status = 'confirmed'",
        )
        .bind(slot_id)
        .fetch_one(&mut *tx)
        .await?;
        if sold + qty > capacity {
            return Ok(false); // tx drop = rollback (락 해제)
        }
        sqlx::query(
            "INSERT INTO bookings (slot_id, seat_no, qty, user_id, booking_no, price) VALUES ($1, NULL, $2, $3, $4, $5)",
        )
        .bind(slot_id)
        .bind(qty)
        .bind(user_id)
        .bind(booking_no)
        .bind(price)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn insert_stay_booking(
        &self,
        slot_id: i64,
        capacity: i64,
        check_in: NaiveDate,
        check_out: NaiveDate,
        user_id: i64,
        booking_no: &str,
        price: i64,
    ) -> anyhow::Result<bool> {
        let mut tx = self.pool.begin().await?;
        // slot 단위 직렬화 — 같은 기간을 두 요청이 동시에 통과해 정원을 넘는 것을 차단
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(SLOT_LOCK_NS)
            .bind(slot_id as i32)
            .execute(&mut *tx)
            .await?;
        let (overlapping,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM bookings
             WHERE slot_id = $1 AND status = 'confirmed'
               AND check_in < $3 AND $2 < check_out",
        )
        .bind(slot_id)
        .bind(check_in)
        .bind(check_out)
        .fetch_one(&mut *tx)
        .await?;
        if !dom::stay_has_room(capacity, overlapping) {
            return Ok(false); // tx drop = rollback (락 해제)
        }
        sqlx::query(
            "INSERT INTO bookings (slot_id, seat_no, qty, user_id, booking_no, check_in, check_out, price)
             VALUES ($1, NULL, 1, $2, $3, $4, $5, $6)",
        )
        .bind(slot_id)
        .bind(user_id)
        .bind(booking_no)
        .bind(check_in)
        .bind(check_out)
        .bind(price)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn stay_days(
        &self,
        slot_id: i64,
        from: NaiveDate,
        to: NaiveDate,
    ) -> anyhow::Result<Vec<StayDay>> {
        let rows: Vec<StayDayRow> = sqlx::query_as(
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
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| StayDay { day: r.day, dnum: r.dnum, booked: r.booked })
            .collect())
    }

    async fn my_bookings(&self, user_id: i64) -> anyhow::Result<Vec<MyBooking>> {
        let rows: Vec<MyBookingRow> = sqlx::query_as(
            "SELECT b.id, b.booking_no, b.slot_id, s.title, s.starts_at, b.seat_no, b.qty,
                    COALESCE(NULLIF(b.price, 0), s.price) AS price, b.status, b.created_at, b.check_in, b.check_out
             FROM bookings b JOIN reservation_slots s ON s.id = b.slot_id
             WHERE b.user_id = $1 ORDER BY b.id DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| MyBooking {
                id: r.id,
                booking_no: r.booking_no,
                slot_id: r.slot_id,
                title: r.title,
                starts_at: r.starts_at,
                seat_no: r.seat_no,
                qty: r.qty,
                price: r.price,
                status: r.status,
                created_at: r.created_at,
                check_in: r.check_in,
                check_out: r.check_out,
            })
            .collect())
    }

    async fn cancel_booking(
        &self,
        booking_id: i64,
        user_id: i64,
    ) -> anyhow::Result<Option<CanceledBooking>> {
        let row: Option<(i64, Option<String>, i64)> = sqlx::query_as(
            "UPDATE bookings SET status = 'canceled', canceled_at = now()
             WHERE id = $1 AND user_id = $2 AND status = 'confirmed'
             RETURNING slot_id, seat_no, qty",
        )
        .bind(booking_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(slot_id, seat_no, qty)| CanceledBooking { slot_id, seat_no, qty }))
    }

    async fn slot_capacity_kind(
        &self,
        slot_id: i64,
    ) -> anyhow::Result<Option<(Option<i64>, String)>> {
        Ok(
            sqlx::query_as("SELECT capacity, kind FROM reservation_slots WHERE id = $1")
                .bind(slot_id)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    async fn notify(&self, user_id: i64, message: &str) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO notifications (user_id, message, post_id, is_read) VALUES ($1, $2, NULL, false)",
        )
        .bind(user_id)
        .bind(message)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
