//! 예약·예매 핸들러 (D-104) — 얇은 컨트롤러: 폼/쿼리 ↔ `application::reserve_booking` 위임.
//!
//! 좌석 선점/해제/좌석맵은 폴링 JS가 쓰는 JSON 엔드포인트(본문은 urlencoded — 전역 CSRF
//! 미들웨어(D-016)를 그대로 통과하기 위해 JSON 본문 대신 폼 인코딩을 쓴다).
//! 대기열 페이지(GET)는 진입이 멱등(ZADD NX)이라 자동 등록해도 안전하다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::application::reserve_booking as app;
use crate::auth::current_user;
use crate::error::Result;
use crate::handlers::guard::{self, caps, RequireCap};
use crate::handlers::{page_context, render, ui_lang};
use crate::i18n::translate;
use crate::AppState;

// ═══════════════ 공개(회원) 화면 ═══════════════

/// 회차 목록 — 비로그인도 열람 가능(예매 버튼이 로그인 유도).
/// 여행형 검색 (D-118) — 목적지·날짜·인원. 값이 없으면 전체 목록(현행).
#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub q: String,
    pub date: Option<chrono::NaiveDate>,
    pub guests: Option<i64>,
}

pub async fn list(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(f): axum::extract::Query<ListQuery>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let guests = f.guests.unwrap_or(1).max(1);
    let cards = app::filter_cards(state.bookings().list_slots().await?, &f.q, f.date, guests);
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("slots", &cards);
    ctx.insert("f_q", &f.q);
    ctx.insert("f_date", &f.date);
    ctx.insert("f_guests", &guests);
    ctx.insert("filtered", &(!f.q.is_empty() || f.date.is_some() || guests > 1));
    // canonical (D-042/D-119) — 필터·페이지와 무관한 정리 URL
    ctx.insert("og_url", &format!("{}/reserve", state.config.site_url));
    Ok(render(&state, "reserve/list.html", &ctx)?.into_response())
}

/// 예매 진입 — 대기열 게이트를 거쳐 대기실/좌석맵/수량 화면으로 분기.
#[derive(Deserialize)]
pub struct EnterQuery {
    /// 예약 실패 리다이렉트의 i18n 키 (rsv.err_*만 수용 — 임의 키 번역 차단)
    pub err: Option<String>,
    /// 기간형 날짜 프리필 (트랙 B 달력 → 서버 flow 핸드오프, D-113)
    #[serde(rename = "in")]
    pub check_in: Option<chrono::NaiveDate>,
    #[serde(rename = "out")]
    pub check_out: Option<chrono::NaiveDate>,
}

pub async fn enter(
    State(state): State<AppState>,
    session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    axum::extract::Query(q): axum::extract::Query<EnterQuery>,
) -> Result<Response> {
    let Some(slot) = state.bookings().slot(id).await? else {
        return Ok(Redirect::to("/reserve").into_response());
    };
    if slot.status(chrono::Utc::now()) != crate::domain::reservation::SaleStatus::Open {
        return Ok(Redirect::to("/reserve").into_response());
    }
    let mut ctx = page_context(&state, &session, &Some(user.clone())).await?;
    ctx.insert("slot", &slot);
    // 예약 실패 후 재표시 안내 (qty/stay 공용) — rsv.err_* 키만 번역해 노출
    if let Some(err) = q.err.as_deref().filter(|e| e.starts_with("rsv.err_")) {
        let lang = ui_lang(&state, &session).await;
        ctx.insert("err_msg", &translate(&lang, err));
    }
    if state.bookings().gate(&slot, user.id).await? == app::Gate::Wait {
        let pos = state.bookings().queue_status(&slot, user.id).await?;
        ctx.insert("pos", &pos);
        ctx.insert("admit_per_sec", &state.config.reserve_admit_per_sec);
        return Ok(render(&state, "reserve/wait.html", &ctx)?.into_response());
    }
    if slot.is_stay() {
        // 기간형(숙박, D-113): 체크인/체크아웃 선택 + 이달 점유 달력
        let today = state.bookings().today();
        let until = today + chrono::Duration::days(60);
        let days = state.bookings().stay_days(slot.id, today, until).await?;
        let (rooms_today, total) = state.bookings().availability(&slot).await?;
        ctx.insert("days", &days);
        ctx.insert("today", &today);
        ctx.insert("prefill_in", &q.check_in.unwrap_or(today));
        ctx.insert("prefill_out", &q.check_out);
        ctx.insert("rooms_today", &rooms_today);
        ctx.insert("total_rooms", &total);
        ctx.insert("max_nights_str", &app::MAX_STAY_NIGHTS.to_string());
        return Ok(render(&state, "reserve/stay.html", &ctx)?.into_response());
    }
    if slot.is_seated() {
        let seats = state.bookings().seat_map(&slot, user.id).await?;
        ctx.insert("seats", &seats);
        // 등급별 가격 (D-118) — 좌석맵 범례·선택 합계 표시용 (없으면 빈 맵 = 단일가)
        ctx.insert("grades", &state.bookings().grade_prices(slot.id).await?);
        ctx.insert("hold_ttl", &state.config.reserve_hold_ttl_secs);
        ctx.insert("max_holds", &state.config.reserve_max_holds_per_user);
        Ok(render(&state, "reserve/seats.html", &ctx)?.into_response())
    } else {
        let (remaining, total) = state.bookings().availability(&slot).await?;
        // 카운터가 시드돼 있으면(다른 인스턴스 판매 반영) 그 값을 우선
        let remaining = state.reserve.remaining(slot.id).await?.unwrap_or(remaining);
        ctx.insert("remaining", &remaining);
        ctx.insert("total", &total);
        ctx.insert("max_qty", &state.config.reserve_max_holds_per_user);
        Ok(render(&state, "reserve/qty.html", &ctx)?.into_response())
    }
}

#[derive(Serialize)]
pub struct QueueStatus {
    admitted: bool,
    ahead: u64,
    total: u64,
    eta_secs: Option<u64>,
}

/// 대기 현황 폴링 (JSON) — admitted=true면 프런트가 본 화면으로 이동한다.
pub async fn queue_status(
    State(state): State<AppState>,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(slot) = state.bookings().slot(id).await? else {
        return Ok(Redirect::to("/reserve").into_response());
    };
    let body = match state.bookings().queue_status(&slot, user.id).await? {
        None => QueueStatus { admitted: true, ahead: 0, total: 0, eta_secs: Some(0) },
        Some(p) => QueueStatus {
            admitted: false,
            ahead: p.ahead,
            total: p.total,
            eta_secs: p.eta_secs(state.config.reserve_admit_per_sec),
        },
    };
    Ok(Json(body).into_response())
}

/// 좌석맵 상태 폴링 (JSON) — [(seat, "free|mine|held|booked")].
pub async fn seats_json(
    State(state): State<AppState>,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(slot) = state.bookings().slot(id).await? else {
        return Ok(Json(Vec::<(String, String)>::new()).into_response());
    };
    let seats = state.bookings().seat_map(&slot, user.id).await?;
    Ok(Json(seats).into_response())
}

#[derive(Deserialize)]
pub struct SeatForm {
    pub seat: String,
    /// CSRF 미들웨어가 소비하는 필드 — 역직렬화만 하고 사용하지 않는다
    #[allow(dead_code)]
    pub csrf_token: Option<String>,
}

#[derive(Serialize)]
struct ActionReply {
    ok: bool,
    /// 실패 시 사용자 안내 문구 (요청 언어로 번역됨)
    message: Option<String>,
}

fn hold_error_key(e: &app::HoldError) -> &'static str {
    match e {
        app::HoldError::Closed => "rsv.err_closed",
        app::HoldError::NotAdmitted => "rsv.err_not_admitted",
        app::HoldError::UnknownSeat => "rsv.err_unknown_seat",
        app::HoldError::AlreadyBooked => "rsv.err_taken",
        app::HoldError::Taken => "rsv.err_taken",
        app::HoldError::CapExceeded => "rsv.err_cap",
    }
}

/// 좌석 선점 (JSON) — 성공한 1명만 ok=true.
pub async fn hold(
    State(state): State<AppState>,
    session: Session,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<SeatForm>,
) -> Result<Response> {
    let Some(slot) = state.bookings().slot(id).await? else {
        return Ok(Json(ActionReply { ok: false, message: None }).into_response());
    };
    let lang = ui_lang(&state, &session).await;
    let reply = match state.bookings().try_hold(&slot, form.seat.trim(), user.id).await? {
        Ok(()) => ActionReply { ok: true, message: None },
        Err(e) => ActionReply { ok: false, message: Some(translate(&lang, hold_error_key(&e))) },
    };
    Ok(Json(reply).into_response())
}

/// 좌석 선점 해제 (JSON) — 본인 것만.
pub async fn release(
    State(state): State<AppState>,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<SeatForm>,
) -> Result<Response> {
    let ok = state.bookings().release(id, form.seat.trim(), user.id).await?;
    Ok(Json(ActionReply { ok, message: None }).into_response())
}

#[derive(Deserialize)]
pub struct CheckoutForm {
    /// 선점해 둔 좌석들 — `seats=A-01&seats=A-02` (axum_extra Form이 Vec 수집)
    #[serde(default)]
    pub seats: Vec<String>,
    #[allow(dead_code)]
    pub csrf_token: Option<String>,
}

/// 지정석 확정 — 성공 시 내 예매로, 실패 시 좌석 화면으로 사유와 함께.
pub async fn checkout(
    State(state): State<AppState>,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<CheckoutForm>,
) -> Result<Redirect> {
    let Some(slot) = state.bookings().slot(id).await? else {
        return Ok(Redirect::to("/reserve"));
    };
    match state.bookings().confirm_seats(&slot, &form.seats, user.id).await? {
        Ok(nos) => Ok(Redirect::to(&format!("/reserve/my?done={}", nos.len()))),
        Err(e) => {
            let key = match e {
                app::ConfirmError::Closed => "rsv.err_closed",
                app::ConfirmError::Empty => "rsv.err_empty",
                app::ConfirmError::HoldExpired(_) => "rsv.err_hold_expired",
                app::ConfirmError::Conflict(_) => "rsv.err_conflict",
            };
            Ok(Redirect::to(&format!("/reserve/{id}?err={key}")))
        }
    }
}

#[derive(Deserialize)]
pub struct QtyForm {
    pub qty: i64,
    #[allow(dead_code)]
    pub csrf_token: Option<String>,
}

/// 정원형 신청 확정.
pub async fn book_qty(
    State(state): State<AppState>,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<QtyForm>,
) -> Result<Redirect> {
    let Some(slot) = state.bookings().slot(id).await? else {
        return Ok(Redirect::to("/reserve"));
    };
    match state.bookings().book_qty(&slot, form.qty, user.id).await? {
        Ok(_no) => Ok(Redirect::to("/reserve/my?done=1")),
        Err(e) => {
            let key = match e {
                app::QtyError::Closed => "rsv.err_closed",
                app::QtyError::BadQty => "rsv.err_badqty",
                app::QtyError::SoldOut => "rsv.err_soldout",
            };
            Ok(Redirect::to(&format!("/reserve/{id}?err={key}")))
        }
    }
}

#[derive(Deserialize)]
pub struct StayForm {
    pub check_in: chrono::NaiveDate,
    pub check_out: chrono::NaiveDate,
    /// CSRF 미들웨어가 소비하는 필드 — 역직렬화만 하고 사용하지 않는다
    #[allow(dead_code)]
    pub csrf_token: Option<String>,
}

/// 기간형(숙박) 예약 확정 (D-113) — 검증/재고는 application::book_stay가 담당.
pub async fn book_stay(
    State(state): State<AppState>,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<StayForm>,
) -> Result<Redirect> {
    let Some(slot) = state.bookings().slot(id).await? else {
        return Ok(Redirect::to("/reserve"));
    };
    match state.bookings().book_stay(&slot, form.check_in, form.check_out, user.id).await? {
        Ok(_no) => Ok(Redirect::to("/reserve/my?done=1")),
        Err(e) => {
            let key = match e {
                crate::domain::reservation::StayError::BadRange => "rsv.err_baddates",
                crate::domain::reservation::StayError::Past => "rsv.err_baddates",
                crate::domain::reservation::StayError::TooLong => "rsv.err_toolong",
                crate::domain::reservation::StayError::Full => "rsv.err_full",
            };
            Ok(Redirect::to(&format!("/reserve/{id}?err={key}")))
        }
    }
}

/// 내 예매 목록의 쿼리 — 완료 배너용 건수뿐이다.
///
/// `err` 필드가 있었지만 **읽는 곳이 없었다** (D-161). 예약 실패는 전부
/// `/reserve/{id}?err=` (진입 화면)로 돌아가고 여기로 오지 않는다 — 남아 있던 잔재라 지운다.
/// 모듈이 `pub` 이던 시절엔 dead_code 가 이 필드를 짚어 주지 못했다.
#[derive(Deserialize)]
pub struct MyQuery {
    pub done: Option<u32>,
}

/// 내 예매 목록 (+ 완료 배너).
pub async fn my_bookings(
    State(state): State<AppState>,
    session: Session,
    guard::Member(user): guard::Member,
    axum::extract::Query(q): axum::extract::Query<MyQuery>,
) -> Result<Response> {
    let rows = state.bookings().my_bookings(user.id).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("bookings", &rows);
    ctx.insert("done", &q.done);
    Ok(render(&state, "reserve/my.html", &ctx)?.into_response())
}

/// 예매 취소 (본인).
pub async fn cancel(
    State(state): State<AppState>,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    state.bookings().cancel(id, user.id).await?;
    Ok(Redirect::to("/reserve/my"))
}

// ═══════════════ 관리자 ═══════════════

#[derive(Serialize)]
struct AdminSlotRow {
    #[serde(flatten)]
    slot: app::Slot,
    remaining: i64,
    total: i64,
    queue_len: u64,
}

/// 회차 관리 — 목록 + 실시간 지표(대기 길이는 ZCARD).
pub async fn admin_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reservations>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    // 예전에는 `LIMIT 200` 고정이라 201번째 회차부터 **조용히 안 보였다** (D-165).
    let total = state.bookings().count_slots().await?;
    let pager = crate::handlers::paginate(
        params.page.unwrap_or(1),
        total,
        crate::handlers::ADMIN_PER_PAGE,
    );
    let slots = state.bookings().all_slots(pager.per_page, pager.offset).await?;
    let mut rows = Vec::with_capacity(slots.len());
    for s in slots {
        let (remaining, total) = state.bookings().availability(&s).await?;
        let queue_len = if s.queue_enabled { state.reserve.queue_len(s.id).await? } else { 0 };
        rows.push(AdminSlotRow { slot: s, remaining, total, queue_len });
    }
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("rows", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("admit_per_sec", &state.config.reserve_admit_per_sec);
    ctx.insert("hold_ttl", &state.config.reserve_hold_ttl_secs);
    Ok(render(&state, "admin/reservations.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct NewSlotForm {
    pub title: String,
    #[serde(default)]
    pub venue: String,
    #[serde(default)]
    pub description: String,
    pub starts_at: Option<String>,
    pub open_at: String,
    pub close_at: Option<String>,
    /// "seated" | "capacity"
    pub kind: String,
    pub capacity: Option<i64>,
    #[serde(default)]
    pub price: i64,
    pub queue_enabled: Option<String>,
    /// 지정석: 행 라벨 CSV ("A,B,C") × 열 수 → "A-01".."C-12"
    #[serde(default)]
    pub seat_rows: String,
    pub seat_cols: Option<i64>,
    #[allow(dead_code)]
    pub csrf_token: Option<String>,
}

/// `datetime-local` 값("2026-07-25T20:00")을 **사이트 시간대**로 해석해 UTC로 저장한다 (D-006/D-146).
/// 관리자가 입력하는 값은 화면에 보이는 시간대 기준이므로, 저장 해석도 같은 시간대여야 한다.
fn parse_local(s: &str, tz: chrono_tz::Tz) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::TimeZone;
    let naive = chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%dT%H:%M").ok()?;
    Some(tz.from_local_datetime(&naive).single()?.with_timezone(&chrono::Utc))
}

/// 새 회차 등록 (+ 지정석이면 좌석 일괄 생성).
pub async fn admin_create(
    State(state): State<AppState>,
    _: RequireCap<caps::Reservations>,
    axum::Form(f): axum::Form<NewSlotForm>,
) -> Result<Redirect> {
    let title = f.title.trim();
    let Some(open_at) = parse_local(&f.open_at, state.config.timezone()) else {
        return Ok(Redirect::to("/admin/reservations"));
    };
    if title.is_empty() {
        return Ok(Redirect::to("/admin/reservations"));
    }
    let seated = f.kind == "seated";
    let capacity = if seated { None } else { f.capacity.filter(|c| *c > 0) };
    if !seated && capacity.is_none() {
        return Ok(Redirect::to("/admin/reservations"));
    }
    let (slot_id,): (i64,) = sqlx::query_as(
        "INSERT INTO reservation_slots
           (title, description, venue, starts_at, open_at, close_at, capacity, price, queue_enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(title)
    .bind(f.description.trim())
    .bind(f.venue.trim())
    .bind(f.starts_at.as_deref().and_then(|v| parse_local(v, state.config.timezone())))
    .bind(open_at)
    .bind(f.close_at.as_deref().and_then(|v| parse_local(v, state.config.timezone())))
    .bind(capacity)
    .bind(f.price.max(0))
    .bind(f.queue_enabled.is_some())
    .fetch_one(&state.pool)
    .await?;
    if seated {
        let cols = f.seat_cols.unwrap_or(0).clamp(1, 200);
        for row in f.seat_rows.split(',').map(str::trim).filter(|r| !r.is_empty()).take(100) {
            for c in 1..=cols {
                sqlx::query(
                    "INSERT INTO reservation_seats (slot_id, seat_no) VALUES ($1, $2)
                     ON CONFLICT DO NOTHING",
                )
                .bind(slot_id)
                .bind(format!("{row}-{c:02}"))
                .execute(&state.pool)
                .await?;
            }
        }
    }
    Ok(Redirect::to("/admin/reservations"))
}

#[derive(Deserialize)]
pub struct ToggleForm {
    /// "active" | "queue"
    pub field: String,
    #[allow(dead_code)]
    pub csrf_token: Option<String>,
}

/// 판매 활성/대기열 토글.
pub async fn admin_toggle(
    State(state): State<AppState>,
    _: RequireCap<caps::Reservations>,
    Path(id): Path<i64>,
    axum::Form(f): axum::Form<ToggleForm>,
) -> Result<Redirect> {
    match f.field.as_str() {
        "queue" => {
            sqlx::query("UPDATE reservation_slots SET queue_enabled = NOT queue_enabled WHERE id = $1")
                .bind(id)
                .execute(&state.pool)
                .await?;
        }
        _ => {
            sqlx::query("UPDATE reservation_slots SET is_active = NOT is_active WHERE id = $1")
                .bind(id)
                .execute(&state.pool)
                .await?;
        }
    }
    Ok(Redirect::to("/admin/reservations"))
}

/// 예약·예매 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/reserve", get(list))
        .route("/reserve/my", get(my_bookings))
        .route("/reserve/{id}", get(enter))
        .route("/reserve/{id}/queue", get(queue_status))
        .route("/reserve/{id}/seats", get(seats_json))
        .route("/reserve/{id}/hold", post(hold))
        .route("/reserve/{id}/release", post(release))
        .route("/reserve/{id}/checkout", post(checkout))
        .route("/reserve/{id}/book", post(book_qty))
        .route("/reserve/{id}/stay", post(book_stay))
        .route("/reserve/booking/{id}/cancel", post(cancel))
        .route("/admin/reservations", get(admin_page).post(admin_create))
        .route("/admin/reservations/{id}/toggle", post(admin_toggle))
        // 회차 수정 (D-165) — 판매 구조(정원·좌석)는 제외한 안전한 필드만
        .route("/admin/reservations/{id}/edit", post(admin_slot_edit))
}

/// 회차 수정 폼 (D-165) — **판매 구조를 바꾸는 필드는 없다.**
///
/// `kind`·`capacity`·좌석 구성은 일부러 뺐다. 이미 팔린 예매가 있는 회차의 정원을 줄이면
/// "정원 초과 판매"가 소급해서 생기고, 좌석 배치를 바꾸면 발권된 좌석이 사라진다 —
/// 수정 화면에서 조용히 일어나면 안 되는 종류다. 그런 변경은 새 회차를 여는 게 맞다.
#[derive(Deserialize)]
pub struct EditSlotForm {
    pub title: String,
    #[serde(default)]
    pub venue: String,
    #[serde(default)]
    pub description: String,
    pub close_at: Option<String>,
    #[serde(default)]
    pub price: i64,
    pub queue_enabled: Option<String>,
    pub is_active: Option<String>,
    #[allow(dead_code)]
    pub csrf_token: Option<String>,
}

/// POST /admin/reservations/{id}/edit — 회차 수정 (D-165).
/// 예전에는 수정 라우트가 없어 오타 하나에도 회차를 지우고 다시 만들어야 했다 —
/// 그러면 그 회차의 예매 이력이 CASCADE 로 함께 사라진다.
pub async fn admin_slot_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Reservations>,
    Path(id): Path<i64>,
    axum::Form(form): axum::Form<EditSlotForm>,
) -> Result<Redirect> {
    let title = form.title.trim();
    if title.is_empty() {
        return Ok(Redirect::to("/admin/reservations"));
    }
    let close_at = form
        .close_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|v| parse_local(v, state.config.timezone()));
    sqlx::query(
        "UPDATE reservation_slots
            SET title = $2, venue = $3, description = $4, close_at = $5,
                price = $6, queue_enabled = $7, is_active = $8
          WHERE id = $1",
    )
    .bind(id)
    .bind(title)
    .bind(form.venue.trim())
    .bind(form.description.trim())
    .bind(close_at)
    .bind(form.price.max(0))
    .bind(form.queue_enabled.is_some())
    .bind(form.is_active.is_some())
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/reservations"))
}
