//! 권한/레벨 기능 테스트 (D-034) — 관리자 게이트·쓰기/읽기 레벨·부관리자·차단 회원.

mod common;
use common::{location, new_client, TestApp, PW};

async fn user_id(app: &TestApp, username: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anonymous_is_redirected_from_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let res = app.get("/admin").await;
    assert_eq!(res.status(), 303);
    // 비로그인은 홈이 아니라 로그인 화면으로, 돌아갈 곳은 주소에 담는다 (D-289, D-295)
    assert_eq!(location(&res), "/login?next=%2Fadmin");
}

/// 로그인 화면을 거치면 열려던 관리자 화면으로 돌아간다 (D-289).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_returns_to_the_admin_page_that_was_requested() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let c = new_client();
    let res = app.cget(&c, "/admin/boards?page=2").await;
    let login = location(&res);
    assert_eq!(login, "/login?next=%2Fadmin%2Fboards%3Fpage%3D2");
    // 로그인 폼이 next 를 실어 보낸다
    // (값은 HTML 이스케이프된다 — 주소창에서 온 값이라 그대로 넣으면 속성을 깰 수 있다)
    assert!(app.cget_text(&c, &login).await.contains(r#"name="next" value="&#x2F;admin&#x2F;boards?page=2""#));
    let res = app
        .post_form(&c, "/login", &login, &[("username", admin.username.as_str()), ("password", PW), ("next", "/admin/boards?page=2")])
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/admin/boards?page=2");
    // 한 번 쓰면 사라진다 — 다음 로그인은 홈으로.
    app.cget(&c, "/logout").await;
    let res = app
        .post_form(&c, "/login", "/login", &[("username", admin.username.as_str()), ("password", PW)])
        .await;
    assert_eq!(location(&res), "/");
}

/// 탭 여러 개 (D-295): 한 탭에서 로그인하면, 로그인 화면에 머물던 다른 탭은 새로고침만 해도 **자기** 목적지로 간다.
/// 돌아갈 곳을 세션 한 칸에 두면 탭끼리 덮어써서 먼저 로그인한 탭이 가져가 버린다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_tab_keeps_its_own_destination_and_logged_in_login_page_moves_on() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let c = new_client();
    let tab_a = location(&app.cget(&c, "/admin/posts").await);
    let tab_b = location(&app.cget(&c, "/admin/tags").await);
    let res = app
        .post_form(&c, "/login", &tab_a, &[("username", admin.username.as_str()), ("password", PW), ("next", "/admin/posts")])
        .await;
    assert_eq!(location(&res), "/admin/posts");
    // 탭 B 새로고침: 이미 로그인했으니 폼 대신 자기 목적지로
    let res = app.cget(&c, &tab_b).await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/admin/tags");
    // next 가 없거나 바깥 주소면 홈으로
    assert_eq!(location(&app.cget(&c, "/login").await), "/");
    assert_eq!(location(&app.cget(&c, "/login?next=%2F%2Fevil.com").await), "/");
}

/// 로그인했지만 권한이 없는 회원은 지금처럼 홈으로 (로그인 화면을 또 띄우면 반복된다).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn member_without_rights_still_goes_home() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let res = app.cget(&u.client, "/admin").await;
    assert_eq!(location(&res), "/");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_can_open_dashboard() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app.cget(&admin.client, "/admin").await;
    assert_eq!(res.status(), 200, "관리자는 대시보드 접근 가능");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn low_level_user_cannot_write() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board_levels(5, 1, 1).await; // write_level 5
    let user = app.register().await; // 레벨 2
    // 글쓰기 폼 접근 자체가 게시판으로 리다이렉트됨
    let res = app.cget(&user.client, &format!("/board/{slug}/write")).await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains(&format!("/board/{slug}")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_level_gate_blocks_low_level() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board_levels(1, 5, 1).await; // read_level 5, write_level 1
    let admin = app.register_admin().await;
    let pid = app.write_post(&admin, &slug, "고급글", "본문").await;

    // 레벨 2 회원은 읽기 불가 → 목록으로 안내
    let user = app.register().await;
    let res = app.cget(&user.client, &format!("/post/{pid}")).await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("error=read"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn board_manager_can_delete_others_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board().await;
    let author = app.register().await;
    let pid = app.write_post(&author, &slug, "관리대상", "본문").await;

    // 게시판 관리자 지정 (board_managers, D-049) — 전체 관리자가 아니어도 해당 게시판 글 관리 가능
    let manager = app.register().await;
    let mid = user_id(&app, &manager.username).await;
    ondol_core::sqlx::query(
        "INSERT INTO board_managers (board_id, user_id) SELECT id, $1 FROM boards WHERE slug = $2",
    )
    .bind(mid)
    .bind(&slug)
    .execute(&app.pool)
    .await
    .unwrap();

    let res = app
        .post_form(&manager.client, &format!("/post/{pid}/delete"), &format!("/post/{pid}"), &[])
        .await;
    assert_eq!(res.status(), 303);
    // 글이 삭제됨
    let res = app.cget(&app.client, &format!("/post/{pid}")).await;
    assert_eq!(location(&res), "/");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocked_user_cannot_login() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    ondol_core::sqlx::query("UPDATE users SET is_blocked = true WHERE username = $1")
        .bind(&u.username)
        .execute(&app.pool)
        .await
        .unwrap();

    let c = new_client();
    let res = app
        .post_form(&c, "/login", "/login", &[("username", u.username.as_str()), ("password", PW)])
        .await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("차단"));
}
