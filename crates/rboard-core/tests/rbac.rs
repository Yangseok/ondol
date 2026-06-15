//! 통합 그룹 권한(RBAC) 테스트 (D-048) — 직무별 스코프 관리자, 침범 없음.

mod common;
use common::{location, uniq, TestApp};

/// 상점 권한만 가진 스태프는 상점 관리에는 들어가지만 위키/회원 관리는 막힌다(침범 없음).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scoped_staff_only_sees_its_area() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 일반 회원
    app.grant_caps(&u.username, &["shop"]).await;

    // 상점 관리 접근 가능
    assert_eq!(app.cget(&u.client, "/admin/shop/products").await.status(), 200);
    // 스태프이므로 대시보드 접근 가능
    assert_eq!(app.cget(&u.client, "/admin").await.status(), 200);
    // 다른 영역은 차단(홈으로)
    let wiki = app.cget(&u.client, "/admin/wiki").await;
    assert_eq!(wiki.status(), 303);
    assert_eq!(location(&wiki), "/");
    let members = app.cget(&u.client, "/admin/members").await;
    assert_eq!(members.status(), 303);
    // 네비에 상점만 보이고 위키/회원은 안 보임
    let dash = app.cget_text(&u.client, "/admin").await;
    assert!(dash.contains("/admin/shop/products"), "상점 메뉴 노출");
    assert!(!dash.contains("/admin/members"), "회원 메뉴 비노출");
}

/// 상점 권한 스태프는 남의 주문 상세도 볼 수 있다(관리 정합성, D-048).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shop_staff_can_view_any_order() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(5000, 5).await;
    let buyer = app.register().await;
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
            &[("orderer_name", "구매자"), ("phone", "010-0000-0000"), ("address", "서울")],
        )
        .await;
    let oid: i64 = location(&res).trim_start_matches("/shop/order/").parse().unwrap();

    // 상점 권한 스태프 → 남의 주문도 열람 가능
    let staff = app.register().await;
    app.grant_caps(&staff.username, &["shop"]).await;
    assert_eq!(app.cget(&staff.client, &format!("/shop/order/{oid}")).await.status(), 200);

    // 무관한 일반 회원 → 차단(자기 주문 목록으로)
    let other = app.register().await;
    let blocked = app.cget(&other.client, &format!("/shop/order/{oid}")).await;
    assert_eq!(blocked.status(), 303);
    assert!(location(&blocked).starts_with("/shop/orders"));
}

/// 게시판 관리자(다중)는 그 게시판 글을 모더레이션할 수 있다 (D-049).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn board_manager_can_moderate() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = app.create_board().await;
    let (bid,): (i64,) = rboard_core::sqlx::query_as("SELECT id FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let author = app.register().await;
    let pid = app.write_post(&author, &slug, &format!("글{}", uniq()), "본문").await;
    let mgr = app.register().await;

    // 배정 전: 일반 회원은 남의 글 삭제 불가 → 글 유지
    app.post_form(&mgr.client, &format!("/post/{pid}/delete"), &format!("/post/{pid}"), &[]).await;
    let (before,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(before, 1, "배정 전엔 삭제 불가");

    // 관리자가 mgr를 게시판 관리자로 임명
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/boards/{bid}/edit"),
            &format!("/admin/boards/{bid}/edit"),
            &[("name", "테스트게시판"), ("description", ""), ("manager", mgr.username.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);

    // 배정 후: 게시판 관리자는 남의 글 삭제 가능
    app.post_form(&mgr.client, &format!("/post/{pid}/delete"), &format!("/post/{pid}"), &[]).await;
    let (after,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(after, 0, "게시판 관리자는 모더레이션 가능");
}

/// 게시판 권한 드롭다운은 그룹에 없는 순위값도 보존한다(폴백, D-048 #2).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn board_perm_dropdown_preserves_custom_rank() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = app.create_board().await;
    let (bid,): (i64,) = rboard_core::sqlx::query_as("SELECT id FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    // 그룹 순위(1/2/5/8/10)에 없는 값 3으로 설정
    rboard_core::sqlx::query("UPDATE boards SET write_level = 3 WHERE id = $1")
        .bind(bid)
        .execute(&app.pool)
        .await
        .unwrap();

    let html = app.cget_text(&admin.client, &format!("/admin/boards/{bid}/edit")).await;
    assert!(html.contains("(사용자 지정)"), "비그룹 순위는 폴백 옵션으로 보존");
    assert!(html.contains(r#"value="3" selected"#), "값 3이 선택 유지");
}

/// 가입하면 기본 '회원' 그룹에 자동 배정된다 (D-048 후속).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signup_assigns_member_group() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid = app.user_id(&u.username).await;
    let (cnt,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM user_groups ug JOIN member_groups g ON g.id = ug.group_id WHERE ug.user_id = $1 AND g.name = '회원'",
    )
    .bind(uid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(cnt, 1, "신규 회원은 '회원' 그룹에 배정");
}

/// 권한 없는 일반 회원은 관리 영역에 전혀 못 들어간다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plain_member_has_no_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    assert_eq!(location(&app.cget(&u.client, "/admin").await), "/");
    assert_eq!(location(&app.cget(&u.client, "/admin/shop/products").await), "/");
}

/// 그룹/권한 관리는 'roles' 권한(또는 슈퍼관리자)만.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn roles_page_requires_roles_cap() {
    let Some(app) = TestApp::spawn().await else { return };
    let staff = app.register().await;
    app.grant_caps(&staff.username, &["shop"]).await;
    assert_eq!(location(&app.cget(&staff.client, "/admin/roles").await), "/", "상점 스태프는 그룹관리 불가");

    let admin = app.register_admin().await;
    assert_eq!(app.cget(&admin.client, "/admin/roles").await.status(), 200, "관리자는 그룹관리 가능");
}

/// 관리자가 그룹을 만들고 회원을 배정하면 그 회원이 해당 관리 권한을 얻는다(UI 경로).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_creates_group_and_assigns_member() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let member = app.register().await;
    let mid = app.user_id(&member.username).await;
    let gname = format!("위키팀{}", uniq());

    // 위키 권한 그룹 생성
    let res = app
        .post_form(
            &admin.client,
            "/admin/roles",
            "/admin/roles",
            &[("name", gname.as_str()), ("rank", "8"), ("caps", "wiki")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (gid,): (i64,) = rboard_core::sqlx::query_as("SELECT id FROM member_groups WHERE name = $1")
        .bind(&gname)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    // 배정 전에는 위키 관리 불가
    assert_eq!(location(&app.cget(&member.client, "/admin/wiki").await), "/");

    // 회원을 그룹에 배정 (관리자가)
    let assign = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{mid}/groups"),
            &format!("/admin/members/{mid}"),
            &[("groups", gid.to_string().as_str())],
        )
        .await;
    assert_eq!(assign.status(), 303);

    // 배정 후 위키 관리 가능
    assert_eq!(app.cget(&member.client, "/admin/wiki").await.status(), 200, "배정으로 권한 획득");
}
