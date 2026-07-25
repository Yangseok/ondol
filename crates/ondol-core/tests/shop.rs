//! 상점 기능 테스트 (D-034) — 상품 등록·장바구니·주문(재고 차감)·취소(재고 복원)·
//! 입금확인(포인트 적립)·구매 후기.

mod common;
use common::{location, uniq, TestApp};

async fn stock_of(app: &TestApp, pid: i64) -> i64 {
    let (s,): (i64,) = ondol_core::sqlx::query_as("SELECT stock FROM shop_products WHERE id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    s
}

fn order_id_from(res: &reqwest::Response) -> i64 {
    location(res)
        .trim_start_matches("/shop/order/")
        .parse()
        .expect("order_id 파싱")
}

/// 장바구니 담기 → 주문서 작성까지 한 번에. order_id 반환.
async fn checkout_one(app: &TestApp, buyer: &common::User, pid: i64) -> i64 {
    let res = app
        .post_form(
            &buyer.client,
            "/shop/cart",
            &format!("/shop/item/{pid}"),
            &[("product_id", &pid.to_string()), ("qty", "1")],
        )
        .await;
    assert_eq!(res.status(), 303, "장바구니 담기");

    let res = app
        .post_form(
            &buyer.client,
            "/shop/checkout",
            "/shop/checkout",
            &[
                ("orderer_name", "홍길동"),
                ("phone", "010-0000-0000"),
                ("address", "서울시 테스트구"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303, "주문 생성");
    let loc = location(&res);
    assert!(loc.starts_with("/shop/order/"), "주문 상세로 이동: {loc}");
    order_id_from(&res)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_creates_product_shown_on_shop() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let name = format!("관리상품{}", uniq());

    let csrf = app.csrf(&admin.client, "/admin/shop/products/new").await;
    let form = reqwest::multipart::Form::new()
        .text("name", name.clone())
        .text("price", "12000")
        .text("stock", "7")
        .text("summary", "요약")
        .text("content", "설명")
        .text("is_active", "1");
    let res = admin
        .client
        .post(format!("{}/admin/shop/products/new?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    // 상점 목록에 노출
    assert!(app.get_text("/shop").await.contains(&name));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn product_detail_has_og_meta() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(10000, 5).await;
    let view = app.get_text(&format!("/shop/item/{pid}")).await;
    assert!(view.contains("og:title"), "상품 상세에 OpenGraph 메타");
    assert!(view.contains(r#"og:type" content="product""#), "og:type=product");
    assert!(view.contains("rel=\"canonical\""), "canonical 링크");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn checkout_decrements_stock_and_empties_cart() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(10000, 5).await;
    let buyer = app.register().await;

    let oid = checkout_one(&app, &buyer, pid).await;
    assert_eq!(stock_of(&app, pid).await, 4, "주문 1개 → 재고 5→4");

    // 장바구니 비워짐
    let uid = app.user_id(&buyer.username).await;
    let (cart,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM shop_cart WHERE owner_key = $1")
            .bind(format!("u:{uid}"))
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cart, 0, "주문 후 장바구니 비움");

    // 주문 상세 열람 가능
    assert_eq!(app.cget(&buyer.client, &format!("/shop/order/{oid}")).await.status(), 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn order_complete_queues_buyer_mail() {
    // 주문 완료 시 구매자 이메일로 'order_complete' 메일이 큐에 적재된다 (D-068).
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(10000, 5).await;
    let buyer = app.register().await;
    // 가입 시 이메일은 비어 있으므로 발송 대상 이메일을 부여한다.
    let email = format!("{}@example.com", buyer.username);
    ondol_core::sqlx::query("UPDATE users SET email = $1 WHERE username = $2")
        .bind(&email)
        .bind(&buyer.username)
        .execute(&app.pool)
        .await
        .unwrap();

    let _oid = checkout_one(&app, &buyer, pid).await;

    // 큐에 구매자 메일이 1건 적재되고, 본문에 주문번호가 치환돼 들어간다.
    let (subject, body): (String, String) = ondol_core::sqlx::query_as(
        "SELECT subject, body FROM mail_queue WHERE to_email = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(&email)
    .fetch_one(&app.pool)
    .await
    .expect("주문 완료 메일이 큐에 적재되어야 함");
    assert!(subject.contains("주문이 완료"), "제목: {subject}");
    assert!(body.contains("주문번호:") && body.contains("/shop/order/"), "본문: {body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn user_cancel_restores_stock() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(10000, 5).await;
    let buyer = app.register().await;
    let oid = checkout_one(&app, &buyer, pid).await;
    assert_eq!(stock_of(&app, pid).await, 4);

    // 입금대기 상태에서 사용자 취소 → 재고 복원
    let res = app
        .post_form(
            &buyer.client,
            &format!("/shop/order/{oid}/cancel"),
            &format!("/shop/order/{oid}"),
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(stock_of(&app, pid).await, 5, "취소 시 재고 복원");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn payment_confirmation_accrues_points() {
    let Some(app) = TestApp::spawn().await else { return };
    app.set_setting("shop_point_rate", "1").await; // 적립률 1%
    let pid = app.create_product(10000, 5).await;
    let buyer = app.register().await;
    let admin = app.register_admin().await;
    let oid = checkout_one(&app, &buyer, pid).await;

    // 관리자가 입금확인(paid) → 구매 포인트 적립 (배송비 제외 상품금액의 1%)
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/shop/orders/{oid}/status"),
            "/admin/shop/orders",
            &[("status", "paid")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(app.user_point(&buyer.username).await, 1100, "가입1000 + 구매적립 100(10000의 1%)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn purchaser_can_write_review() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(10000, 5).await;
    let buyer = app.register().await;
    let admin = app.register_admin().await;
    let oid = checkout_one(&app, &buyer, pid).await;

    // 결제완료로 전환(후기 작성 자격 = 구매 확정)
    app.post_form(
        &admin.client,
        &format!("/admin/shop/orders/{oid}/status"),
        "/admin/shop/orders",
        &[("status", "paid")],
    )
    .await;

    let res = app
        .post_form(
            &buyer.client,
            &format!("/shop/item/{pid}/review"),
            &format!("/shop/item/{pid}"),
            &[("rating", "5"), ("content", "아주 좋아요")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (cnt,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM shop_reviews WHERE product_id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cnt, 1, "구매자는 후기를 남길 수 있어야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_stock_checkout_is_rejected() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(10000, 1).await;
    let buyer = app.register().await;

    // 장바구니에 2개(재고 1) 담고 주문 → 재고 부족으로 롤백, 장바구니로 안내
    app.post_form(
        &buyer.client,
        "/shop/cart",
        &format!("/shop/item/{pid}"),
        &[("product_id", &pid.to_string()), ("qty", "2")],
    )
    .await;
    let res = app
        .post_form(
            &buyer.client,
            "/shop/checkout",
            "/shop/checkout",
            &[("orderer_name", "홍"), ("phone", "010"), ("address", "주소")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("error=stock"), "재고 부족 시 안내");
    assert_eq!(stock_of(&app, pid).await, 1, "재고는 그대로(롤백)");
}

// ── D-138 회귀: 주문 불가 품목 차단 ────────────────────────────────────────────
// 장바구니에 담아둔 사이 상품이 판매중지되거나 옵션이 생기면, 예전에는 웹 체크아웃이
// 그대로 주문을 성립시켰다(외부 API는 막고 있어 웹/API 규칙이 갈라져 있었다).
// 옵션이 생긴 상품을 옵션 없이 주문하면 쓰이지 않는 `shop_products.stock`(유령 컬럼)에서
// 차감돼, 상세 화면은 품절인데 주문만 성립하는 상태가 됐다.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deactivated_product_cannot_be_ordered_from_cart() {
    let Some(app) = TestApp::spawn().await else { return };
    let buyer = app.register().await;
    let pid = app.create_product(10000, 5).await;

    // 장바구니에 담은 뒤 관리자가 판매중지
    let res = app
        .post_form(
            &buyer.client,
            "/shop/cart",
            &format!("/shop/item/{pid}"),
            &[("product_id", &pid.to_string()), ("qty", "1")],
        )
        .await;
    assert_eq!(res.status(), 303);
    ondol_core::sqlx::query("UPDATE shop_products SET is_active = false WHERE id = $1")
        .bind(pid)
        .execute(&app.pool)
        .await
        .unwrap();

    let before = stock_of(&app, pid).await;
    let res = app
        .post_form(
            &buyer.client,
            "/shop/checkout",
            "/shop/checkout",
            &[
                ("orderer_name", "홍길동"),
                ("phone", "010-0000-0000"),
                ("address", "서울시 테스트구"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/shop/cart?error=unavailable", "판매중지는 주문 거부");
    assert_eq!(stock_of(&app, pid).await, before, "재고가 차감되면 안 된다");

    let orders: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM shop_order_items WHERE product_id = $1",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(orders, 0, "주문이 성립하면 안 된다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn option_added_after_cart_blocks_ghost_stock_deduction() {
    let Some(app) = TestApp::spawn().await else { return };
    let buyer = app.register().await;
    let pid = app.create_product(10000, 5).await;

    // 옵션 없이 담는다
    let res = app
        .post_form(
            &buyer.client,
            "/shop/cart",
            &format!("/shop/item/{pid}"),
            &[("product_id", &pid.to_string()), ("qty", "1")],
        )
        .await;
    assert_eq!(res.status(), 303);

    // 그 사이 관리자가 옵션을 추가 — 이제 재고의 진실은 옵션 쪽에 있다
    ondol_core::sqlx::query(
        "INSERT INTO shop_product_options (product_id, name, extra_price, stock) VALUES ($1,'L',0,3)",
    )
    .bind(pid)
    .execute(&app.pool)
    .await
    .unwrap();

    let before = stock_of(&app, pid).await;
    let res = app
        .post_form(
            &buyer.client,
            "/shop/checkout",
            "/shop/checkout",
            &[
                ("orderer_name", "홍길동"),
                ("phone", "010-0000-0000"),
                ("address", "서울시 테스트구"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/shop/cart?error=unavailable", "옵션 미선택은 주문 거부");
    assert_eq!(stock_of(&app, pid).await, before, "유령 컬럼에서 차감되면 안 된다");
}
