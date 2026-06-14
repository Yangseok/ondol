//! 관리자 목록 공통화 테스트 (D-043) — 키워드 검색 + 페이지네이션.

mod common;
use common::{location, uniq, TestApp};

/// 회원 목록: 검색으로 격리하고 30/쪽으로 분할되는지.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn members_search_and_pagination() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let tag = format!("ml{}", uniq());
    // 35명 직접 삽입(검색 태그로 다른 테스트와 격리). 필수 컬럼 외 전부 기본값.
    for i in 0..35 {
        rboard_core::sqlx::query("INSERT INTO users (username, password_hash, nickname) VALUES ($1, 'x', $2)")
            .bind(format!("{tag}u{i}"))
            .bind(format!("{tag}nick{i}"))
            .execute(&app.pool)
            .await
            .unwrap();
    }

    // 검색 결과 정확히 35건 → 30/쪽 → 2쪽
    let p1 = app.cget_text(&admin.client, &format!("/admin/members?q={tag}")).await;
    assert!(p1.contains("총 35건"), "검색 총계 표시");
    assert!(p1.contains("/ 2 쪽"), "30건/쪽으로 2쪽 분할");
    assert!(p1.contains(&format!("{tag}u0")), "1쪽에 첫 사용자");
    assert!(!p1.contains(&format!("{tag}u34")), "마지막 사용자는 1쪽에 없음");

    // 2쪽에 나머지(31~35번째)
    let p2 = app.cget_text(&admin.client, &format!("/admin/members?q={tag}&page=2")).await;
    assert!(p2.contains(&format!("{tag}u34")), "마지막 사용자는 2쪽에");

    // 무관한 검색어 → 0건
    let none = app.cget_text(&admin.client, &format!("/admin/members?q=zzz{}", uniq())).await;
    assert!(none.contains("검색 결과가 없습니다"), "결과 없음 표시");
}

/// 비관리자는 회원 목록 접근 불가(공통 require_admin 회귀).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_admin_cannot_list_members() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let res = app.cget(&u.client, "/admin/members").await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/");
}

/// 주문 목록: 주문자명 검색이 동작한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orders_search_by_orderer() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let pid = app.create_product(5000, 10).await;
    let buyer = app.register().await;
    let name = format!("주문자{}", uniq());

    app.post_form(
        &buyer.client,
        "/shop/cart",
        &format!("/shop/item/{pid}"),
        &[("product_id", &pid.to_string()), ("qty", "1")],
    )
    .await;
    let res = app
        .post_form(
            &buyer.client,
            "/shop/checkout",
            "/shop/checkout",
            &[("orderer_name", name.as_str()), ("phone", "010-0000-0000"), ("address", "서울")],
        )
        .await;
    assert_eq!(res.status(), 303);

    // 주문자명으로 검색 → 해당 주문이 보인다
    let found = app.cget_text(&admin.client, &format!("/admin/shop/orders?q={name}")).await;
    assert!(found.contains(&name), "검색한 주문자가 목록에 표시");

    // 없는 주문자 → 빈 결과
    let empty = app.cget_text(&admin.client, &format!("/admin/shop/orders?q=없는사람{}", uniq())).await;
    assert!(empty.contains("주문이 없습니다"), "검색 결과 없음");
}
