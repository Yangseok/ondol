//! `shop` 기능이 켜져 있을 때만 도는 테스트 (D-163).
#![cfg(feature = "shop")]

//! PG 결제 통합 테스트 (D-117) — 모의 게이트웨이(PAY_MOCK=1)로 리턴 라우트의
//! 금액 대조·멱등(tx_id)·상태 전이를 실제 DB·HTTP로 검증한다.
//! 실 PG(토스/포트원) confirm 은 외부 API라 여기서 다루지 않는다(어댑터는 수동/샌드박스 검증).

mod common;

use common::*;

/// pending 주문을 직접 심는다 (PG 리턴 검증에 체크아웃 전 과정은 불필요).
async fn seed_order(app: &TestApp, username: &str, total: i64, method: &str) -> (i64, String) {
    let (user_id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username=$1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let order_no = format!("PAYT-{}", uniq());
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO shop_orders (order_no, user_id, orderer_name, phone, address, memo, total,
                                  ship_fee, depositor_name, payment_method)
         VALUES ($1, $2, '테스터', '010', '주소', '', $3, 0, '', $4) RETURNING id",
    )
    .bind(&order_no)
    .bind(user_id)
    .bind(total)
    .bind(method)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    (id, order_no)
}

async fn order_status(app: &TestApp, id: i64) -> String {
    ondol_core::sqlx::query_scalar("SELECT status FROM shop_orders WHERE id=$1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

async fn enable_mock(app: &TestApp) {
    // bank 는 유지(다른 테스트 파일의 체크아웃이 의존) + mock 추가
    ondol_core::sqlx::query(
        "INSERT INTO site_settings (key, value) VALUES ('pay_enabled', 'bank,mock')
         ON CONFLICT (key) DO UPDATE SET value = 'bank,mock'",
    )
    .execute(&app.pool)
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pg_return_confirms_amount_and_is_idempotent() {
    std::env::set_var("PAY_MOCK", "1");
    let _serial = lock_shared(LOCK_PAY_SETTINGS).await; // 전역 pay_* 설정 (D-182)
    let Some(app) = TestApp::spawn().await else { return };
    enable_mock(&app).await;
    let buyer = app.register().await;
    let (oid, order_no) = seed_order(&app, &buyer.username, 5000, "mock").await;

    // ① 금액 불일치 — paid 전환 금지 + 결제 페이지로 오류 리다이렉트 + 관리자 경고 알림
    let res = app
        .cget(&buyer.client, &format!("/shop/pay/mock/return?order_no={order_no}&tx={order_no}-t1&amount=999"))
        .await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("err=pay.err_amount"), "{}", location(&res));
    assert_eq!(order_status(&app, oid).await, "pending", "금액 불일치는 pending 유지");
    let alerts: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE message LIKE 'nt.pay_amount_alert%' AND message LIKE $1",
    )
    .bind(format!("%{order_no}%"))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(alerts >= 1, "관리자 금액 불일치 알림");

    // ② 정확한 금액 — paid 전환 + 거래 1행 기록
    let res = app
        .cget(&buyer.client, &format!("/shop/pay/mock/return?order_no={order_no}&tx={order_no}-t2&amount=5000"))
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), format!("/shop/order/{oid}"));
    assert_eq!(order_status(&app, oid).await, "paid");

    // ③ 같은 거래 중복 콜백 — 멱등(추가 행 없음, paid 유지)
    let res = app
        .cget(&buyer.client, &format!("/shop/pay/mock/return?order_no={order_no}&tx={order_no}-t2&amount=5000"))
        .await;
    assert_eq!(res.status(), 303);
    // ④ 다른 tx 로 또 승인 시도 — 이미 paid(WrongState) → 기록도 전환도 없음
    let _ = app
        .cget(&buyer.client, &format!("/shop/pay/mock/return?order_no={order_no}&tx={order_no}-t3&amount=5000"))
        .await;
    let tx_count: i64 =
        ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM shop_payments WHERE order_id=$1")
            .bind(oid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(tx_count, 1, "거래 기록은 승인 1건뿐");
    assert_eq!(order_status(&app, oid).await, "paid");
}

/// D-138 회귀: 결제는 기록됐는데 주문이 pending 에 멈춘 상태(전환 직전 프로세스 중단·DB 순단)를
/// 재현하고, 리턴 URL 재진입이 스스로 복구하는지 확인한다.
///
/// 예전에는 ①의 confirm 이 "이미 처리됨"으로 실패하거나 ③의 `inserted == 0` 조기 반환에 걸려
/// **복구 경로가 구조적으로 막혀** 있었다 — 돈은 빠져나갔는데 주문은 영구 pending.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stuck_pending_order_with_recorded_payment_self_heals() {
    std::env::set_var("PAY_MOCK", "1");
    let _serial = lock_shared(LOCK_PAY_SETTINGS).await; // 전역 pay_* 설정 (D-182)
    let Some(app) = TestApp::spawn().await else { return };
    enable_mock(&app).await;
    let buyer = app.register().await;
    let (oid, order_no) = seed_order(&app, &buyer.username, 5000, "mock").await;

    // 거래 기록만 남기고 주문은 pending 으로 둔다 = 전환 직전에 끊긴 상태
    ondol_core::sqlx::query(
        "INSERT INTO shop_payments (order_id, gateway, tx_id, amount, raw) VALUES ($1,'mock',$2,5000,'{}')",
    )
    .bind(oid)
    .bind(format!("{order_no}-stuck"))
    .execute(&app.pool)
    .await
    .unwrap();
    assert_eq!(order_status(&app, oid).await, "pending", "전제: 주문은 아직 pending");

    // 사용자가 리턴 URL 로 다시 들어온다(새로고침) → 확정을 건너뛰고 전환만 재시도
    let res = app
        .cget(&buyer.client, &format!("/shop/pay/mock/return?order_no={order_no}&tx={order_no}-stuck&amount=5000"))
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), format!("/shop/order/{oid}"));
    assert_eq!(order_status(&app, oid).await, "paid", "복구되어 paid 로 전환돼야 한다");

    // 거래 기록은 늘지 않는다(복구는 전환만 수행)
    let tx_count: i64 =
        ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM shop_payments WHERE order_id=$1")
            .bind(oid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(tx_count, 1, "복구가 거래를 중복 기록하면 안 된다");

    // 적립 스냅샷이 1회분만 기록됐는지 — 재진입해도 이중 적립이 없어야 한다
    let earned: i64 =
        ondol_core::sqlx::query_scalar("SELECT points_earned FROM shop_orders WHERE id=$1")
            .bind(oid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    let _ = app
        .cget(&buyer.client, &format!("/shop/pay/mock/return?order_no={order_no}&tx={order_no}-stuck&amount=5000"))
        .await;
    let earned_after: i64 =
        ondol_core::sqlx::query_scalar("SELECT points_earned FROM shop_orders WHERE id=$1")
            .bind(oid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(earned, earned_after, "재진입해도 적립은 늘지 않는다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_payments_page_lists_gateways_and_saves() {
    let _serial = lock_shared(LOCK_PAY_SETTINGS).await; // 전역 pay_* 설정 (D-182)
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    // 화면: 레지스트리 게이트웨이가 자동 나열된다 (mock 은 비노출)
    let html = app.cget_text(&admin.client, "/admin/payments").await;
    assert!(html.contains("토스페이먼츠"), "토스 노출");
    assert!(html.contains("포트원"), "포트원 노출");
    assert!(html.contains("key_toss_secret_key"), "키 입력란 자동 생성");
    assert!(!html.contains("Mock PG"), "mock 은 관리자 비노출");

    // 저장: 토스 활성 + 공개 키 저장(비밀 키는 빈 값 → 유지). bank 도 함께 유지.
    let res = app
        .post_form(
            &admin.client,
            "/admin/payments",
            "/admin/payments",
            &[
                ("enabled_bank", "1"),
                ("enabled_toss", "1"),
                ("key_toss_client_key", "test_ck_demo"),
                ("key_toss_secret_key", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let enabled: String =
        ondol_core::sqlx::query_scalar("SELECT value FROM site_settings WHERE key='pay_enabled'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(enabled, "bank,toss");
    let ck: String = ondol_core::sqlx::query_scalar(
        "SELECT value FROM site_settings WHERE key='pay_toss_client_key'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(ck, "test_ck_demo");

    // 뒷정리 — 다른 테스트(체크아웃)가 기본 활성 구성에 의존하므로 원복
    ondol_core::sqlx::query("UPDATE site_settings SET value='bank,mock' WHERE key='pay_enabled'")
        .execute(&app.pool)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn checkout_rejects_disabled_method_and_snapshots_choice() {
    std::env::set_var("PAY_MOCK", "1");
    let _serial = lock_shared(LOCK_PAY_SETTINGS).await; // 전역 pay_* 설정 (D-182)
    let Some(app) = TestApp::spawn().await else { return };
    enable_mock(&app).await;
    let admin = app.register_admin().await;
    let buyer = app.register().await;

    // 판매 상품 준비 (관리자)
    let csrf = app.csrf(&admin.client, "/admin/shop/products/new").await;
    let form = reqwest::multipart::Form::new()
        .text("name", format!("결제상품{}", uniq()))
        .text("price", "7000")
        .text("stock", "5")
        .text("summary", "")
        .text("content", "")
        .text("is_active", "1");
    let res = admin
        .client
        .post(format!("{}/admin/shop/products/new?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .expect("상품 생성 POST");
    assert_eq!(res.status(), 303);
    let (pid,): (i64,) =
        ondol_core::sqlx::query_as("SELECT id FROM shop_products ORDER BY id DESC LIMIT 1")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    // 장바구니 담기
    let res = app
        .post_form(
            &buyer.client,
            "/shop/cart",
            &format!("/shop/item/{pid}"),
            &[("product_id", &pid.to_string()), ("qty", "1")],
        )
        .await;
    assert_eq!(res.status(), 303);

    // ① 비활성 수단(toss 미설정) 위조 제출 — 주문 생성 없이 체크아웃으로 반려
    let before: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM shop_orders")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let res = app
        .post_form(
            &buyer.client,
            "/shop/checkout",
            "/shop/checkout",
            &[
                ("orderer_name", "홍길동"),
                ("phone", "010-0000-0000"),
                ("address", "서울"),
                ("payment_method", "toss"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/shop/checkout", "비활성 수단은 무통장 강등 없이 반려");
    let after: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM shop_orders")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(before, after, "주문 미생성");

    // ② 활성 PG(mock) 선택 — 주문 생성 + 수단 스냅샷 + 결제 페이지로 이동
    let res = app
        .post_form(
            &buyer.client,
            "/shop/checkout",
            "/shop/checkout",
            &[
                ("orderer_name", "홍길동"),
                ("phone", "010-0000-0000"),
                ("address", "서울"),
                ("payment_method", "mock"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let loc = location(&res);
    assert!(loc.starts_with("/shop/pay/"), "PG는 결제 페이지로: {loc}");
    let oid: i64 = loc.trim_start_matches("/shop/pay/").parse().unwrap();
    let method: String =
        ondol_core::sqlx::query_scalar("SELECT payment_method FROM shop_orders WHERE id=$1")
            .bind(oid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(method, "mock", "수단 스냅샷");

    // ③ 결제 페이지 렌더 (소유자) — mock 분기 스크립트 포함
    let html = app.cget_text(&buyer.client, &loc).await;
    assert!(html.contains("/shop/pay/mock/return"), "결제 페이지 렌더");
}

// ── D-139: PG 환불 경로 ───────────────────────────────────────────────────────
// 예전에는 취소/환불 API 가 트레이트에 **아예 없어서**, paid 주문을 취소하면 재고·포인트만
// 원복되고 **돈은 PG 에 그대로 남았다**. 이제 환불이 성공해야만 취소가 성립한다.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_paid_order_refunds_and_records_ledger() {
    std::env::set_var("PAY_MOCK", "1");
    let _serial = lock_shared(LOCK_PAY_SETTINGS).await; // 전역 pay_* 설정 (D-182)
    let Some(app) = TestApp::spawn().await else { return };
    enable_mock(&app).await;
    let admin = app.register_admin().await;
    let buyer = app.register().await;
    let (oid, order_no) = seed_order(&app, &buyer.username, 5000, "mock").await;

    // 결제 완료
    let res = app
        .cget(&buyer.client, &format!("/shop/pay/mock/return?order_no={order_no}&tx={order_no}-ok&amount=5000"))
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(order_status(&app, oid).await, "paid");

    // 관리자가 취소 → 환불이 일어나고 원장에 취소 행이 남아야 한다
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/shop/orders/{oid}/status"),
            "/admin/shop/orders",
            &[("status", "cancelled")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(order_status(&app, oid).await, "cancelled", "환불 성공 시 취소 성립");

    let canceled: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM shop_payments WHERE order_id=$1 AND status='canceled'",
    )
    .bind(oid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(canceled, 2, "환불 행 1건 + 승인 행이 canceled 로 전환 = 2");
}

/// 환불이 실패하면 취소가 성립하면 안 된다 — 돈은 PG 에 남고 주문만 취소되는 상태 방지.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_is_blocked_when_gateway_refund_fails() {
    std::env::set_var("PAY_MOCK", "1");
    let _serial = lock_shared(LOCK_PAY_SETTINGS).await; // 전역 pay_* 설정 (D-182)
    let Some(app) = TestApp::spawn().await else { return };
    enable_mock(&app).await;
    let admin = app.register_admin().await;
    let buyer = app.register().await;
    let (oid, order_no) = seed_order(&app, &buyer.username, 5000, "mock").await;

    // mock 게이트웨이는 tx_id 에 'nocancel' 이 있으면 취소 실패를 흉내낸다
    let res = app
        .cget(&buyer.client, &format!("/shop/pay/mock/return?order_no={order_no}&tx={order_no}-nocancel&amount=5000"))
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(order_status(&app, oid).await, "paid");

    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/shop/orders/{oid}/status"),
            "/admin/shop/orders",
            &[("status", "cancelled")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(order_status(&app, oid).await, "paid", "환불 실패 시 주문은 paid 로 남아야 한다");

    let canceled: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM shop_payments WHERE order_id=$1 AND status='canceled'",
    )
    .bind(oid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(canceled, 0, "환불이 실패했으므로 원장에 취소 기록이 없어야 한다");
}
