//! 관리자 목록 공통화 테스트 (D-043) — 키워드 검색 + 페이지네이션.

mod common;
use common::{location, uniq, TestApp};

/// 일괄 삭제(체크박스): 상품·FAQ 대표 검증.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bulk_delete_products_and_faqs() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    // 상품 3개 → 2개 선택 삭제
    let ptag = format!("bp{}", uniq());
    let mut pids = Vec::new();
    for i in 0..3 {
        let (id,): (i64,) = rboard_core::sqlx::query_as(
            "INSERT INTO shop_products (name, price, stock) VALUES ($1, 100, 1) RETURNING id",
        )
        .bind(format!("{ptag}-{i}")).fetch_one(&app.pool).await.unwrap();
        pids.push(id);
    }
    let (p0, p1) = (pids[0].to_string(), pids[1].to_string());
    let res = app.post_form(&admin.client, "/admin/shop/products/bulk-delete", "/admin/shop/products",
        &[("ids", p0.as_str()), ("ids", p1.as_str())]).await;
    assert_eq!(res.status(), 303);
    let (pc,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM shop_products WHERE name LIKE $1")
        .bind(format!("{ptag}-%")).fetch_one(&app.pool).await.unwrap();
    assert_eq!(pc, 1, "상품 2개 삭제, 1개 잔존");

    // FAQ 3개 → 2개 선택 삭제
    let ftag = format!("bf{}", uniq());
    let mut fids = Vec::new();
    for i in 0..3 {
        let (id,): (i64,) = rboard_core::sqlx::query_as(
            "INSERT INTO faqs (question, answer, sort_order) VALUES ($1, 'a', 0) RETURNING id",
        )
        .bind(format!("{ftag}-{i}")).fetch_one(&app.pool).await.unwrap();
        fids.push(id);
    }
    let (f0, f1) = (fids[0].to_string(), fids[1].to_string());
    let res = app.post_form(&admin.client, "/admin/faqs/bulk-delete", "/admin/faqs",
        &[("ids", f0.as_str()), ("ids", f1.as_str())]).await;
    assert_eq!(res.status(), 303);
    let (fc,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM faqs WHERE question LIKE $1")
        .bind(format!("{ftag}-%")).fetch_one(&app.pool).await.unwrap();
    assert_eq!(fc, 1, "FAQ 2개 삭제, 1개 잔존");

    // 정리
    rboard_core::sqlx::query("DELETE FROM shop_products WHERE name LIKE $1").bind(format!("{ptag}-%")).execute(&app.pool).await.unwrap();
    rboard_core::sqlx::query("DELETE FROM faqs WHERE question LIKE $1").bind(format!("{ftag}-%")).execute(&app.pool).await.unwrap();
}

/// 상품 목록(D-061): 상품명 검색으로 격리 + 30/쪽 분할 + 등록 페이지 분리.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn products_search_pagination_and_split_new_page() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let tag = format!("pl{}", uniq());
    for i in 0..35 {
        rboard_core::sqlx::query("INSERT INTO shop_products (name, price, stock) VALUES ($1, 1000, 5)")
            .bind(format!("{tag}item{i}"))
            .execute(&app.pool)
            .await
            .unwrap();
    }
    // 검색 → 태그로 격리, 35건이 30/쪽으로 2쪽 분할
    let p1 = app.cget_text(&admin.client, &format!("/admin/shop/products?q={tag}")).await;
    assert!(p1.contains("총 35건"), "검색이 태그 상품만 집계");
    assert!(p1.contains("/ 2 쪽"), "30/쪽 → 2쪽으로 분할");
    let p2 = app.cget_text(&admin.client, &format!("/admin/shop/products?q={tag}&page=2")).await;
    assert!(p2.contains(&format!("{tag}item")), "2쪽에도 검색 결과 유지");
    let none = app.cget_text(&admin.client, &format!("/admin/shop/products?q=zzz{}", uniq())).await;
    assert!(none.contains("검색 결과가 없습니다"));
    // 번호 페이지네이션(1,2,…) 노출
    assert!(p1.contains("page-num"), "번호 페이지 링크가 보여야 함");
    // 리스트엔 등록 폼이 없고, 등록은 분리된 /new 페이지
    assert!(!p1.contains("name=\"price\""), "목록에 상품 등록 폼이 없어야 함");
    let newp = app.cget_text(&admin.client, "/admin/shop/products/new").await;
    assert!(newp.contains("새 상품 등록") && newp.contains("name=\"price\""), "등록 폼은 /new에");
}

/// FAQ 등록/수정 페이지 분리(D-061): 신설된 수정 페이지가 동작하는지.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn faq_create_via_new_and_edit_page() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let q0 = format!("질문{}", uniq());
    // /new 로 등록
    let res = app
        .post_form(&admin.client, "/admin/faqs/new", "/admin/faqs/new",
            &[("question", q0.as_str()), ("answer", "답"), ("sort_order", "0")])
        .await;
    assert_eq!(res.status(), 303);
    // 목록에 노출 + 검색
    let list = app.cget_text(&admin.client, &format!("/admin/faqs?q={q0}")).await;
    assert!(list.contains(&q0));
    // id 추출 → 수정 페이지에서 질문 변경
    let fid: i64 = rboard_core::sqlx::query_scalar("SELECT id FROM faqs WHERE question = $1")
        .bind(&q0).fetch_one(&app.pool).await.unwrap();
    let q1 = format!("수정질문{}", uniq());
    let res = app
        .post_form(&admin.client, &format!("/admin/faqs/{fid}/edit"), &format!("/admin/faqs/{fid}/edit"),
            &[("question", q1.as_str()), ("answer", "답2"), ("sort_order", "1")])
        .await;
    assert_eq!(res.status(), 303);
    let after: String = rboard_core::sqlx::query_scalar("SELECT question FROM faqs WHERE id = $1")
        .bind(fid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(after, q1, "수정 페이지에서 질문이 변경되어야 함");
}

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

/// 관리자 목록들이 htmx 부분 갱신 마크업(#admin-list 영역 + 검색폼 hx-get + boost 페이저)을
/// 갖추고, 검색은 버튼/Enter로만 동작(즉시검색 없음)한다 (D-076). 여러 목록에 일관 적용됐는지 확인.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_lists_have_htmx_partial_markup() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    // 대표 목록들 — 모두 동일 패턴을 갖춰야 한다.
    for path in ["/admin/members", "/admin/boards", "/admin/faqs", "/admin/pages", "/admin/polls"] {
        let html = app.cget_text(&admin.client, path).await;
        assert!(html.contains("id=\"admin-list\""), "{path}: 목록 영역(#admin-list)");
        assert!(html.contains("hx-select=\"#admin-list\""), "{path}: 부분 갱신 hx-select");
        assert!(html.contains("htmx.min.js"), "{path}: htmx 로드");
        // 즉시검색(keyup 트리거) 흔적이 없어야 함 — 검색은 버튼/Enter로만.
        assert!(!html.contains("keyup"), "{path}: 즉시검색(keyup) 없음");
    }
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
