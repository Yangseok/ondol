//! 헤드리스 예약·예매 읽기 API (D-112, D-160 분해).
//!
//! 목록·좌석·일자별 점유를 **서버 렌더와 같은 소스**(`BookingService`)에서 뽑는다 —
//! 잔여 계산이 두 벌이면 트랙 A와 트랙 B가 다른 숫자를 보여준다.

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::AppState;
use super::super::*;

// ─────────────────────────────────────────────────────────────
// 헤드리스 읽기 API — reserve·books (D-112). 기존 도메인/애플리케이션 로직 재사용.
// ─────────────────────────────────────────────────────────────

/// 여행형 검색 파라미터 (D-118) — 트랙 A 목록과 동일 의미(filter_cards 공유).
#[derive(Deserialize)]
pub struct EventsQuery {
    #[serde(default)]
    pub q: String,
    pub date: Option<chrono::NaiveDate>,
    pub guests: Option<i64>,
}

/// GET /api/v1/reserve/events?q&date&guests — 활성 회차 목록(상태/잔여/총계).
/// 애플리케이션 계층 `reserve_booking::list_slots` 를 그대로 재사용(서버 렌더 목록과 동일 소스).
pub async fn reserve_events(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(f): Query<EventsQuery>,
) -> ApiResult {
    require_scope(&auth, "reserve:read")?;
    let cards = state.bookings().list_slots()
        .await
        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to list events."))?;
    let cards = crate::application::reserve_booking::filter_cards(
        cards,
        &f.q,
        f.date,
        f.guests.unwrap_or(1).max(1),
    );
    // 공개 응답은 **전용 DTO 로 좁힌다** (D-165).
    //
    // 예전에는 `SlotCard` 를 그대로 직렬화했는데, `#[serde(flatten)] slot: Slot` 이라
    // `queue_enabled`·`is_active` 같은 **내부 운영 필드까지 통째로** 나갔다. 더 나쁜 건
    // `Slot` 이 서버 렌더 템플릿과 공유하는 애플리케이션 타입이라는 점이다 —
    // 필드를 하나 추가하면 공개 API 응답이 **조용히 바뀐다**. 계약이 타입에 없었다.
    let data: Vec<serde_json::Value> = cards
        .iter()
        .map(|c| {
            json!({
                "id": c.slot.id,
                "title": c.slot.title,
                "venue": c.slot.venue,
                "kind": c.slot.kind,
                "starts_at": c.slot.starts_at,
                "price": c.slot.price,
                "capacity": c.slot.capacity,
                "state": c.state,
                "remaining": c.remaining,
                "total": c.total,
            })
        })
        .collect();
    Ok(Json(json!({ "data": data })).into_response())
}

/// GET /api/v1/reserve/events/{id}/seats — 좌석 목록 + 예매여부(공개 가용성).
/// 확정 예매(bookings.status='confirmed')만 booked=true. 세션/Redis 홀드는 공개 API에서 제외.
pub async fn reserve_seats(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "reserve:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct S {
        seat_no: String,
        booked: bool,
    }
    let rows = sqlx::query_as::<_, S>(
        "SELECT s.seat_no,
                EXISTS(SELECT 1 FROM bookings b
                       WHERE b.slot_id = s.slot_id AND b.seat_no = s.seat_no AND b.status='confirmed') AS booked
         FROM reservation_seats s WHERE s.slot_id = $1 ORDER BY s.seat_no",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    // 등급별 가격 (D-118, 가산 확장) — 좌석별 price + 등급 맵. 등급가 없으면 기본가/빈 맵.
    let base: i64 = sqlx::query_scalar("SELECT price FROM reservation_slots WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await
        .map_err(db_500)?
        .unwrap_or(0);
    let grades: std::collections::HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT grade, price FROM reservation_grades WHERE slot_id = $1",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?
    .into_iter()
    .collect();
    let data: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|s| {
            json!({
                "seat_no": s.seat_no,
                "booked": s.booked,
                "price": crate::domain::reservation::seat_price(&s.seat_no, &grades, base),
            })
        })
        .collect();
    Ok(Json(json!({ "data": data, "grades": grades, "base_price": base })).into_response())
}

/// GET /api/v1/reserve/events/{id}/days?from&to — 기간형(숙박) 일자별 점유 (D-113).
/// 헤드리스 달력용. 범위는 최대 92일로 제한(과도 조회 방지).
#[derive(Deserialize)]
pub struct DaysQuery {
    pub from: Option<chrono::NaiveDate>,
    pub to: Option<chrono::NaiveDate>,
}

pub async fn reserve_days(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Query(q): Query<DaysQuery>,
) -> ApiResult {
    require_scope(&auth, "reserve:read")?;
    let Some(slot) = state.bookings().slot(id)
        .await
        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to load event."))?
    else {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Event not found."));
    };
    let from = q.from.unwrap_or_else(|| state.bookings().today());
    let to = q.to.unwrap_or(from + chrono::Duration::days(60));
    if to < from || (to - from).num_days() > 92 {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Range must be within 92 days."));
    }
    let days = state.bookings().stay_days(slot.id, from, to)
        .await
        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to load days."))?;
    Ok(Json(json!({ "data": days, "capacity": slot.capacity, "kind": slot.kind })).into_response())
}
