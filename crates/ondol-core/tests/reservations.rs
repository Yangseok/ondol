//! `reserve` 기능이 켜져 있을 때만 도는 테스트 (D-163).
#![cfg(feature = "reserve")]

//! 예약·예매 통합 테스트 (D-104) — 회차 생성 → 대기열 → 선점 → 확정 → 취소 전 흐름.
//! InMemory 스토어(공유 TestApp)로 검증한다. Redis 스토어의 Lua 의미는
//! `TEST_REDIS_URL` 설정 시에만 도는 redis_* 테스트가 별도 검증(미설정 시 조용히 skip).

mod common;
use common::{uniq, TestApp};

/// 응답 본문을 JSON으로 (dev-dep reqwest에 json feature가 없어 text 경유).
async fn json<T: ondol_core::serde::de::DeserializeOwned>(res: reqwest::Response) -> T {
    ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap()
}

/// 관리자 UI로 회차 생성 후 id 반환.
async fn create_slot(app: &TestApp, admin: &common::User, seated: bool, queue: bool) -> i64 {
    let title = format!("E2E회차 {}", uniq());
    let mut fields: Vec<(&str, String)> = vec![
        ("title", title.clone()),
        ("venue", "테스트홀".into()),
        ("open_at", "2020-01-01T00:00".into()), // 과거 = 즉시 판매중
        ("kind", if seated { "seated" } else { "capacity" }.into()),
        ("price", "1000".into()),
    ];
    if seated {
        fields.push(("seat_rows", "A,B".into()));
        fields.push(("seat_cols", "3".into())); // A-01..B-03 = 6석
    } else {
        fields.push(("capacity", "5".into()));
    }
    if queue {
        fields.push(("queue_enabled", "on".into()));
    }
    let refs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let res = app
        .post_form(&admin.client, "/admin/reservations", "/admin/reservations", &refs)
        .await;
    assert_eq!(res.status(), 303, "회차 생성 리다이렉트");
    let (id,): (i64,) =
        ondol_core::sqlx::query_as("SELECT id FROM reservation_slots WHERE title = $1")
            .bind(&title)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seated_flow_hold_wins_once_then_checkout_and_cancel() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slot = create_slot(&app, &admin, true, false).await;

    let alice = app.register().await;
    let bob = app.register().await;

    // 좌석맵 페이지 도달
    let page = alice.client.get(format!("{}/reserve/{slot}", app.base)).send().await.unwrap();
    assert_eq!(page.status(), 200);

    // 선점 승부: alice 성공, bob은 같은 좌석 실패
    let r1 = app
        .post_form(&alice.client, &format!("/reserve/{slot}/hold"), "/profile", &[("seat", "A-01")])
        .await;
    let j1: ondol_core::serde_json::Value = json(r1).await;
    assert_eq!(j1["ok"], true, "첫 선점 성공");
    let r2 = app
        .post_form(&bob.client, &format!("/reserve/{slot}/hold"), "/profile", &[("seat", "A-01")])
        .await;
    let j2: ondol_core::serde_json::Value = json(r2).await;
    assert_eq!(j2["ok"], false, "동일 좌석 재선점은 거부");

    // bob이 좌석맵을 보면 A-01은 held
    let seats: Vec<(String, String)> = json(
        bob.client.get(format!("{}/reserve/{slot}/seats", app.base)).send().await.unwrap(),
    )
    .await;
    let a01 = seats.iter().find(|(s, _)| s == "A-01").unwrap();
    assert_eq!(a01.1, "held");

    // alice 확정 → 원장 기록 + 내 예매 노출
    let res = app
        .post_form(
            &alice.client,
            &format!("/reserve/{slot}/checkout"),
            "/profile",
            &[("seats", "A-01")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (cnt,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM bookings WHERE slot_id = $1 AND seat_no = 'A-01' AND status = 'confirmed'",
    )
    .bind(slot)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(cnt, 1, "확정 예매 1건");

    // 확정 후 bob이 다시 선점 시도 → 기판매라 거부
    let r3 = app
        .post_form(&bob.client, &format!("/reserve/{slot}/hold"), "/profile", &[("seat", "A-01")])
        .await;
    let j3: ondol_core::serde_json::Value = json(r3).await;
    assert_eq!(j3["ok"], false, "판매 완료 좌석 선점 불가");

    // 취소 → 좌석 재판매 가능 (부분 유니크가 canceled 제외)
    let (bid,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT id FROM bookings WHERE slot_id = $1 AND seat_no = 'A-01'",
    )
    .bind(slot)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let res = app
        .post_form(&alice.client, &format!("/reserve/booking/{bid}/cancel"), "/profile", &[])
        .await;
    assert_eq!(res.status(), 303);
    let r4 = app
        .post_form(&bob.client, &format!("/reserve/{slot}/hold"), "/profile", &[("seat", "A-01")])
        .await;
    let j4: ondol_core::serde_json::Value = json(r4).await;
    assert_eq!(j4["ok"], true, "취소된 좌석은 다시 선점 가능");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capacity_flow_decrements_and_sells_out() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slot = create_slot(&app, &admin, false, false).await; // 정원 5

    let buyer = app.register().await;
    // 4매 신청 성공
    let res = app
        .post_form(&buyer.client, &format!("/reserve/{slot}/book"), "/profile", &[("qty", "4")])
        .await;
    assert_eq!(res.status(), 303);
    assert!(res.headers()["location"].to_str().unwrap().contains("done"), "확정 완료로 이동");
    // 잔여 1 — 2매 신청은 매진 거부
    let res = app
        .post_form(&buyer.client, &format!("/reserve/{slot}/book"), "/profile", &[("qty", "2")])
        .await;
    assert!(res.headers()["location"].to_str().unwrap().contains("err=rsv.err_soldout"));
    // 1매는 성공 → 정원 소진
    let res = app
        .post_form(&buyer.client, &format!("/reserve/{slot}/book"), "/profile", &[("qty", "1")])
        .await;
    assert!(res.headers()["location"].to_str().unwrap().contains("done"));
    let (sold,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COALESCE(SUM(qty),0)::BIGINT FROM bookings WHERE slot_id = $1 AND status='confirmed'",
    )
    .bind(slot)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(sold, 5, "정원 5 정확히 소진 (초과 판매 없음)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queue_gates_seat_access_until_admitted() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slot = create_slot(&app, &admin, true, true).await; // 대기열 운영

    let user = app.register().await;
    // 진입 → 대기실 렌더 (아직 입장 전)
    let page = user.client.get(format!("{}/reserve/{slot}", app.base)).send().await.unwrap();
    let html = page.text().await.unwrap();
    assert!(html.contains("rsv-ahead"), "대기실 화면");

    // 입장 전 선점 시도는 거부 (대기열 우회 차단)
    let r = app
        .post_form(&user.client, &format!("/reserve/{slot}/hold"), "/profile", &[("seat", "A-01")])
        .await;
    let j: ondol_core::serde_json::Value = json(r).await;
    assert_eq!(j["ok"], false, "입장권 없이 선점 불가");

    // 대기 현황 JSON — 대기 중
    let st: ondol_core::serde_json::Value = json(
        user.client.get(format!("{}/reserve/{slot}/queue", app.base)).send().await.unwrap(),
    )
    .await;
    assert_eq!(st["admitted"], false);

    // 입장 처리 (워커 1틱과 동일 경로)
    ondol_core::reserve::admission_tick(&app.state).await.unwrap();

    let st: ondol_core::serde_json::Value = json(
        user.client.get(format!("{}/reserve/{slot}/queue", app.base)).send().await.unwrap(),
    )
    .await;
    assert_eq!(st["admitted"], true, "admission 후 입장");

    // 이제 선점 가능
    let r = app
        .post_form(&user.client, &format!("/reserve/{slot}/hold"), "/profile", &[("seat", "A-01")])
        .await;
    let j: ondol_core::serde_json::Value = json(r).await;
    assert_eq!(j["ok"], true);
}

// ── Redis 스토어 의미 검증 (TEST_REDIS_URL 설정 시에만) ─────────────────────
// InMemory와 같은 계약을 Lua 구현이 지키는지 — 선점 1승자/상한/재고/대기열 순번.
// Redis 스토어는 `redis` 기능이 켜져 있을 때만 존재한다 (D-104/D-163).
#[cfg(feature = "redis")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn redis_store_honors_same_contract() {
    let Ok(url) = std::env::var("TEST_REDIS_URL") else {
        eprintln!("[redis 테스트 skip] TEST_REDIS_URL 미설정");
        return;
    };
    use ondol_core::reserve::{HoldOutcome, ReservationStore, StockOutcome};
    let store = match ondol_core::reserve::RedisReservationStore::connect(&url).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[redis 테스트 skip] 접속 불가({url}): {e}");
            return;
        }
    };
    // 테스트 간 충돌 방지: 슬롯 id를 시각 기반으로
    let slot = chrono::Utc::now().timestamp_millis();

    // 대기열: NX 재진입 순번 유지 + ZRANK/ZCARD + ZPOPMIN 입장
    store.enter_queue(slot, "1").await.unwrap();
    store.enter_queue(slot, "2").await.unwrap();
    store.enter_queue(slot, "1").await.unwrap();
    let p = store.queue_position(slot, "1").await.unwrap().unwrap();
    assert_eq!((p.ahead, p.total), (0, 2));
    assert_eq!(store.admit_batch(slot, 1, 60).await.unwrap(), 1);
    assert!(store.is_admitted(slot, "1").await.unwrap());
    assert!(!store.is_admitted(slot, "2").await.unwrap());

    // 선점: SET NX 1승자 + 소유 검증 해제/확정(Lua check-and-del)
    assert_eq!(store.hold_seat(slot, "A-1", "me", 60, 2).await.unwrap(), HoldOutcome::Acquired);
    assert_eq!(store.hold_seat(slot, "A-1", "rival", 60, 2).await.unwrap(), HoldOutcome::Taken);
    assert!(!store.release_hold(slot, "A-1", "rival").await.unwrap(), "타인 해제 무효");
    assert!(store.confirm_hold(slot, "A-1", "me", 30).await.unwrap());
    // 1인 상한 (mine ZSet 원자 검사)
    assert_eq!(store.hold_seat(slot, "A-2", "me", 60, 2).await.unwrap(), HoldOutcome::Acquired);
    assert_eq!(store.hold_seat(slot, "A-3", "me", 60, 2).await.unwrap(), HoldOutcome::CapExceeded);
    // 좌석맵 인덱스
    let helds = store.held_seats(slot).await.unwrap();
    assert_eq!(helds.len(), 2);

    // 확정(유예 연장)이 **파생 인덱스도 함께 옮기는지** (D-154).
    // 예전에는 hold 키 TTL 만 연장하고 1인 상한용 mine ZSet·좌석맵 helds 는 그대로 둬,
    // 원래 TTL 이 지나면 확정 유예 중인 좌석이 상한 계산에서 사라져 우회가 가능했다.
    let cslot = slot + 1;
    assert_eq!(store.hold_seat(cslot, "B-1", "me", 1, 1).await.unwrap(), HoldOutcome::Acquired);
    // 상한 1 — 확정 유예 중에는 다른 좌석을 더 잡을 수 없어야 한다.
    assert!(store.confirm_hold(cslot, "B-1", "me", 60).await.unwrap());
    ondol_core::tokio::time::sleep(std::time::Duration::from_millis(1500)).await; // 원래 TTL(1초) 경과
    assert_eq!(
        store.hold_seat(cslot, "B-2", "me", 60, 1).await.unwrap(),
        HoldOutcome::CapExceeded,
        "확정 유예 중인 좌석이 1인 상한에 계속 잡혀야 한다"
    );
    // 좌석맵에서도 사라지지 않는다(깜빡임 없음).
    let helds = store.held_seats(cslot).await.unwrap();
    assert!(helds.iter().any(|(seat, h)| seat == "B-1" && h == "me"), "확정 유예 좌석이 좌석맵에 유지: {helds:?}");

    // 재고: 시드 NX + 원자 차감/부족 거부/상한 복원 (Lua stock_decr/restore)
    store.ensure_stock(slot, 5).await.unwrap();
    store.ensure_stock(slot, 999).await.unwrap();
    assert_eq!(store.remaining(slot).await.unwrap(), Some(5));
    assert_eq!(store.decr_stock(slot, 3).await.unwrap(), StockOutcome::Decremented(2));
    assert_eq!(store.decr_stock(slot, 3).await.unwrap(), StockOutcome::SoldOut);
    assert_eq!(store.restore_stock(slot, 100, 5).await.unwrap(), 5);
}

/// 기간형(숙박) 예약 (D-113) — 반개구간 재고·백투백·만실·취소 복원 전 흐름.
/// 회차는 SQL로 직접 시드(관리자 UI는 stay 미지원 — 파생 시드/D-113 후속 소관).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stay_flow_overlap_capacity_and_cancel() {
    let Some(app) = TestApp::spawn().await else { return };
    let title = format!("스테이 {}", uniq());
    // 객실 1개짜리 숙박 회차 — 겹침이 곧 만실이라 규칙 검증이 또렷하다
    let slot: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO reservation_slots(title, venue, open_at, price, capacity, kind)
         VALUES($1, '성산', now() - interval '1 hour', 100000, 1, 'stay') RETURNING id",
    )
    .bind(&title)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let alice = app.register().await;
    let bob = app.register().await;

    // 진입: stay 페이지(체크인/아웃 폼 + 60일 현황)
    let page = alice.client.get(format!("{}/reserve/{slot}", app.base)).send().await.unwrap();
    assert_eq!(page.status(), 200);
    let html = page.text().await.unwrap();
    assert!(html.contains(r#"name="check_in""#), "체크인 입력 노출");

    // 내일부터 2박 예약 성공
    let today = ondol_core::application::reserve_booking::today_in(ondol_core::chrono_tz::Asia::Seoul);
    let d = |off: i64| (today + ondol_core::chrono::Duration::days(off)).to_string();
    let r = app
        .post_form(&alice.client, &format!("/reserve/{slot}/stay"), "/profile",
            &[("check_in", d(1).as_str()), ("check_out", d(3).as_str())])
        .await;
    assert_eq!(r.status(), 303);
    assert!(r.headers()["location"].to_str().unwrap().contains("done=1"), "예약 확정 리다이렉트");

    // 겹치는 기간(2일차~4일차)은 만실 거부
    let r = app
        .post_form(&bob.client, &format!("/reserve/{slot}/stay"), "/profile",
            &[("check_in", d(2).as_str()), ("check_out", d(4).as_str())])
        .await;
    assert!(r.headers()["location"].to_str().unwrap().contains("rsv.err_full"), "겹침 = 만실");

    // 백투백(체크아웃 날 체크인)은 허용
    let r = app
        .post_form(&bob.client, &format!("/reserve/{slot}/stay"), "/profile",
            &[("check_in", d(3).as_str()), ("check_out", d(4).as_str())])
        .await;
    assert!(r.headers()["location"].to_str().unwrap().contains("done=1"), "백투백 체크인 허용");

    // 날짜 역전은 검증 거부
    let r = app
        .post_form(&bob.client, &format!("/reserve/{slot}/stay"), "/profile",
            &[("check_in", d(6).as_str()), ("check_out", d(5).as_str())])
        .await;
    assert!(r.headers()["location"].to_str().unwrap().contains("rsv.err_baddates"), "역전 날짜 거부");

    // alice 취소 → 같은 기간이 다시 열린다 (overlap에서 즉시 제외)
    let (bid,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT id FROM bookings WHERE slot_id=$1 AND status='confirmed' AND check_in=$2",
    )
    .bind(slot)
    .bind(today + ondol_core::chrono::Duration::days(1))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let r = app
        .post_form(&alice.client, &format!("/reserve/booking/{bid}/cancel"), "/profile", &[])
        .await;
    assert_eq!(r.status(), 303);
    let r = app
        .post_form(&bob.client, &format!("/reserve/{slot}/stay"), "/profile",
            &[("check_in", d(1).as_str()), ("check_out", d(2).as_str())])
        .await;
    assert!(r.headers()["location"].to_str().unwrap().contains("done=1"), "취소된 기간 재판매");

    // 내 예매 목록에 날짜 표기
    let html = app.cget_text(&bob.client, "/reserve/my").await;
    assert!(html.contains(&d(3)), "숙박 예약은 체크인~아웃 날짜로 표기");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grade_prices_snapshot_and_api_exposure() {
    // D-118: 등급가(A=2000)가 예매 가격 스냅샷·좌석맵 페이지·트랙 A 렌더에 반영되는지.
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slot = create_slot(&app, &admin, true, false).await; // A-01..B-03, 기본가 1000

    // A 등급에만 차등가 — B 등급은 기본가 폴백
    ondol_core::sqlx::query(
        "INSERT INTO reservation_grades (slot_id, grade, price) VALUES ($1, 'A', 2000)",
    )
    .bind(slot)
    .execute(&app.pool)
    .await
    .unwrap();

    let buyer = app.register().await;
    // 좌석맵 페이지에 등급가 범례·JS 맵이 실린다
    let html = app.cget_text(&buyer.client, &format!("/reserve/{slot}")).await;
    assert!(html.contains("2000"), "등급가 노출");

    // A-01(등급가)·B-01(기본가) 예매 → bookings.price 스냅샷 검증
    for seat in ["A-01", "B-01"] {
        let r = app
            .post_form(&buyer.client, &format!("/reserve/{slot}/hold"), "/profile", &[("seat", seat)])
            .await;
        assert_eq!(r.status(), 200, "hold {seat}");
    }
    let res = app
        .post_form(
            &buyer.client,
            &format!("/reserve/{slot}/checkout"),
            &format!("/reserve/{slot}"),
            &[("seats", "A-01"), ("seats", "B-01")],
        )
        .await;
    assert_eq!(res.status(), 303, "checkout");
    let prices: Vec<(String, i64)> = ondol_core::sqlx::query_as(
        "SELECT seat_no, price FROM bookings WHERE slot_id = $1 AND status='confirmed' ORDER BY seat_no",
    )
    .bind(slot)
    .fetch_all(&app.pool)
    .await
    .unwrap();
    assert_eq!(prices, vec![("A-01".to_string(), 2000), ("B-01".to_string(), 1000)],
        "등급가 스냅샷 + 미등록 등급 기본가 폴백");
}

/// D-138 회귀: 정원형에 **DB 최종 방어선**이 있는가.
///
/// 예전에는 정원을 카운터(Redis 또는 인스턴스별 InMemory)만으로 지켰다. `uq_bookings_seat`은
/// `seat_no IS NOT NULL` 부분 유니크라 정원형은 커버하지 않는다. 그래서 REDIS_URL 미설정(기본)
/// + 다중 인스턴스면 인스턴스마다 카운터가 따로 놀아 N배 초과 판매가 가능했다.
///
/// 다른 인스턴스가 판 것처럼 원장에만 예매를 넣어 **카운터와 원장을 어긋나게** 만든 뒤,
/// 카운터가 "여유 있다"고 판단해도 원장이 거절하는지 확인한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capacity_ledger_blocks_oversell_when_counter_drifts() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slot = create_slot(&app, &admin, false, false).await; // 정원 5

    let buyer = app.register().await;
    let other = app.register().await;
    let other_id = app.user_id(&other.username).await;

    // 카운터를 거치지 않고 원장에만 5매 기록 = "다른 인스턴스가 이미 다 팔았다"
    ondol_core::sqlx::query(
        "INSERT INTO bookings (slot_id, seat_no, qty, user_id, booking_no, status)
         VALUES ($1, NULL, 5, $2, $3, 'confirmed')",
    )
    .bind(slot)
    .bind(other_id)
    .bind(format!("DRIFT{}", common::uniq()))
    .execute(&app.pool)
    .await
    .unwrap();

    // 이 인스턴스의 카운터는 아직 5장 남았다고 믿는다 → 원장이 막아야 한다
    let res = app
        .post_form(&buyer.client, &format!("/reserve/{slot}/book"), "/profile", &[("qty", "1")])
        .await;
    let loc = res.headers()["location"].to_str().unwrap().to_string();
    assert!(loc.contains("err=rsv.err_soldout"), "원장 기준 초과는 거절돼야 한다: {loc}");

    let (sold,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COALESCE(SUM(qty),0)::BIGINT FROM bookings WHERE slot_id = $1 AND status='confirmed'",
    )
    .bind(slot)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(sold, 5, "정원을 넘겨 팔리면 안 된다");
}
