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
    let (bid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let author = app.register().await;
    let pid = app.write_post(&author, &slug, &format!("글{}", uniq()), "본문").await;
    let mgr = app.register().await;

    // 배정 전: 일반 회원은 남의 글 삭제 불가 → 글 유지
    app.post_form(&mgr.client, &format!("/post/{pid}/delete"), &format!("/post/{pid}"), &[]).await;
    let (before,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id = $1")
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
    let (after,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id = $1")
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
    let (bid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    // 그룹 순위(1/2/5/8/10)에 없는 값 3으로 설정
    ondol_core::sqlx::query("UPDATE boards SET write_level = 3 WHERE id = $1")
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
    let (cnt,): (i64,) = ondol_core::sqlx::query_as(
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
    let (gid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM member_groups WHERE name = $1")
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

// ── D-138 회귀: 위임 관리 권한으로 슈퍼관리자 승격 ────────────────────────────
// 그룹 *배정*은 `actor_may_grant_group`이 권한상승을 정확히 막고 있었는데,
// (1) is_admin 토글/수정, (2) 그룹 *정의*(권한 기록), (3) 관리자 계정 삭제 세 경로가 비어 있었다.
// is_admin 은 Access::build 를 통해 모든 Capability 를 함의하므로 곧 슈퍼관리자다.

/// "회원관리" 권한만 가진 스태프는 남을 관리자로 올릴 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn members_staff_cannot_promote_to_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let staff = app.register().await;
    app.grant_caps(&staff.username, &["members"]).await;
    let victim = app.register().await; // 스태프가 만든 부계정 역할
    let vid = app.user_id(&victim.username).await;

    // 토글 경로
    let res = app
        .post_form(&staff.client, &format!("/admin/members/{vid}/toggle-admin"), &format!("/admin/members/{vid}"), &[])
        .await;
    assert_eq!(res.status(), 303);
    let is_admin: bool = ondol_core::sqlx::query_scalar("SELECT is_admin FROM users WHERE id = $1")
        .bind(vid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(!is_admin, "회원관리 권한만으로 관리자 승격이 되면 안 된다");

    // 수정 폼 경로 (is_admin 체크박스)
    let res = app
        .post_form(
            &staff.client,
            &format!("/admin/members/{vid}"),
            &format!("/admin/members/{vid}"),
            &[("nickname", "닉"), ("email", "a@b.c"), ("is_admin", "on")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let is_admin: bool = ondol_core::sqlx::query_scalar("SELECT is_admin FROM users WHERE id = $1")
        .bind(vid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(!is_admin, "수정 폼으로도 관리자 승격이 되면 안 된다");
}

/// 슈퍼관리자는 여전히 승격할 수 있다(기능 보존).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn superadmin_can_still_promote() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let member = app.register().await;
    let mid = app.user_id(&member.username).await;

    let res = app
        .post_form(&admin.client, &format!("/admin/members/{mid}/toggle-admin"), &format!("/admin/members/{mid}"), &[])
        .await;
    assert_eq!(res.status(), 303);
    let is_admin: bool = ondol_core::sqlx::query_scalar("SELECT is_admin FROM users WHERE id = $1")
        .bind(mid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(is_admin, "슈퍼관리자는 승격 가능해야 한다");
}

/// "역할관리" 권한만 가진 스태프는 자신에게 없는 권한을 그룹에 심을 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn roles_staff_cannot_grant_caps_it_lacks() {
    let Some(app) = TestApp::spawn().await else { return };
    let staff = app.register().await;
    app.grant_caps(&staff.username, &["roles"]).await;

    let gname = format!("승격그룹{}", common::uniq());
    let res = app
        .post_form(
            &staff.client,
            "/admin/roles",
            "/admin/roles",
            &[("name", gname.as_str()), ("rank", "9"), ("caps", "superadmin"), ("caps", "roles")],
        )
        .await;
    assert_eq!(res.status(), 303);

    let caps: Vec<String> = ondol_core::sqlx::query_scalar(
        "SELECT capability FROM member_group_caps c
         JOIN member_groups g ON g.id = c.group_id WHERE g.name = $1",
    )
    .bind(&gname)
    .fetch_all(&app.pool)
    .await
    .unwrap();
    assert!(!caps.iter().any(|c| c == "superadmin"), "보유하지 않은 superadmin 이 기록되면 안 된다: {caps:?}");
    assert!(caps.iter().any(|c| c == "roles"), "보유한 권한은 정상 기록: {caps:?}");
}

/// "회원관리" 권한만으로 관리자 계정을 삭제할 수 없다(권한상승의 반대 방향).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn members_staff_cannot_delete_admin_account() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let staff = app.register().await;
    app.grant_caps(&staff.username, &["members"]).await;
    let aid = app.user_id(&admin.username).await;

    let res = app
        .post_form(&staff.client, &format!("/admin/members/{aid}/delete"), &format!("/admin/members/{aid}"), &[])
        .await;
    assert_eq!(res.status(), 303);
    let still: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE id = $1")
        .bind(aid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(still, 1, "관리자 계정이 삭제되면 안 된다");
}

// ── D-138 감사 로그: 권한·금전 조작의 행위자 추적 ────────────────────────────
// 권한 경계 수선이 "막는 층"이라면 감사 로그는 "사고 후 규명하는 층"이다.
// 막았어도 누가 무엇을 했는지는 남아야 한다.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_grant_and_point_adjust_are_audited() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let member = app.register().await;
    let mid = app.user_id(&member.username).await;

    // 관리자 승격 → admin_grant 기록
    let res = app
        .post_form(&admin.client, &format!("/admin/members/{mid}/toggle-admin"), &format!("/admin/members/{mid}"), &[])
        .await;
    assert_eq!(res.status(), 303);

    // 포인트 수동 조정 → point_adjust 기록
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{mid}/point"),
            &format!("/admin/members/{mid}"),
            &[("amount", "500"), ("reason", "이벤트 보상")],
        )
        .await;
    assert_eq!(res.status(), 303);

    let rows: Vec<(String, String, Option<i64>)> = ondol_core::sqlx::query_as(
        "SELECT action, detail, target_id FROM admin_audit_log WHERE target_id = $1 ORDER BY id",
    )
    .bind(mid)
    .fetch_all(&app.pool)
    .await
    .unwrap();
    let actions: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert!(actions.contains(&"admin_grant"), "관리자 승격이 기록돼야 한다: {actions:?}");
    assert!(actions.contains(&"point_adjust"), "포인트 조정이 기록돼야 한다: {actions:?}");
    let point_row = rows.iter().find(|r| r.0 == "point_adjust").unwrap();
    assert!(point_row.1.contains("500"), "금액이 상세에 남아야 한다: {}", point_row.1);
    assert!(point_row.1.contains("이벤트 보상"), "사유가 상세에 남아야 한다: {}", point_row.1);

    // 조회 화면에서 실제로 보인다(기록만 있고 못 보면 감사가 아니다)
    let html = app.cget_text(&admin.client, "/admin/audit").await;
    assert!(html.contains("이벤트 보상"), "감사 화면에 기록이 보여야 한다");
}

/// 감사 로그 열람은 'roles' 권한자만.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn audit_log_requires_roles_cap() {
    let Some(app) = TestApp::spawn().await else { return };
    let staff = app.register().await;
    app.grant_caps(&staff.username, &["members"]).await;
    assert_eq!(location(&app.cget(&staff.client, "/admin/audit").await), "/", "회원관리 권한만으로는 열람 불가");

    let admin = app.register_admin().await;
    assert_eq!(app.cget(&admin.client, "/admin/audit").await.status(), 200);
}

/// D-138: 감사 로그가 한 페이지를 넘어도 렌더된다.
///
/// `partials/pager.html`은 `pager.total_pages > 1`일 때만 `base_url`을 참조하므로,
/// **기록이 한 페이지를 넘기 전까지는 base_url 누락이 드러나지 않는다**(데이터가 쌓인 뒤에야 500이 났다).
/// 페이저가 실제로 그려지는 조건을 만들어 그 사각지대를 고정한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn audit_log_renders_with_pagination() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let aid = app.user_id(&admin.username).await;

    // 한 페이지(ADMIN_PER_PAGE=30)를 넘기도록 채운다 — 페이저가 실제로 그려지는 조건
    for i in 0..35 {
        ondol_core::sqlx::query(
            "INSERT INTO admin_audit_log (actor_id, actor_name, action, target_kind, target_id, target_name, detail, ip)
             VALUES ($1, 'tester', 'point_adjust', 'member', $2, 'someone', $3, '127.0.0.1')",
        )
        .bind(aid)
        .bind(aid)
        .bind(format!("페이저 테스트 {i}"))
        .execute(&app.pool)
        .await
        .unwrap();
    }

    let res = app.cget(&admin.client, "/admin/audit").await;
    assert_eq!(res.status(), 200, "페이저가 그려지는 상태에서도 200 이어야 한다");
    let html = res.text().await.unwrap();
    // Tera 자동 이스케이프가 '/' 를 &#x2F; 로 바꾸므로 슬래시 없는 조각으로 확인한다
    assert!(
        html.contains("audit?action="),
        "페이저 링크가 base_url 로 생성돼야 한다(base_url 누락 시 링크가 숫자만 남는다)"
    );

    // 필터를 건 상태에서도(다른 쿼리 조합) 렌더된다
    let res = app.cget(&admin.client, "/admin/audit?action=point_adjust").await;
    assert_eq!(res.status(), 200);
}
