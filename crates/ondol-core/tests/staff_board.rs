//! 관리자 전용(내부) 게시판 (D-246).
//!
//! 도메인 판정은 `domain::board_audience` 단위 테스트가 지키고, 여기서는 **노출면**을 지킨다 —
//! 내부 게시판이 공개 화면(홈·검색·RSS·사이트맵·공개 API·프로필) 중 하나에라도 새면
//! 판정이 아무리 옳아도 사고이기 때문이다.

mod common;

use common::{location, new_client, uniq, TestApp};
use ondol_core::serde_json::Value;

/// 내부 게시판 하나를 만들고 slug 반환. `cap`이 비면 스태프 전원.
async fn staff_board(app: &TestApp, cap: &str) -> String {
    let slug = app.create_board_levels(1, 1, 1).await;
    ondol_core::sqlx::query("UPDATE boards SET audience = 'staff', staff_cap = $1 WHERE slug = $2")
        .bind(cap)
        .bind(&slug)
        .execute(&app.pool)
        .await
        .expect("내부 게시판 전환 실패");
    slug
}

/// board:read 스코프의 API 액세스 토큰
async fn api_token(app: &TestApp) -> String {
    let secret = format!("rbs_{}", uniq());
    let client_id = format!("rbc_{}", uniq());
    let hash = ondol_core::bcrypt::hash(&secret, ondol_core::bcrypt::DEFAULT_COST).unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,$2,$3,$4,true)",
    )
    .bind(&client_id)
    .bind(&hash)
    .bind("내부게시판테스트")
    .bind("board:read")
    .execute(&app.pool)
    .await
    .unwrap();
    let res = new_client()
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[
            ("grant_type", "client_credentials"),
            ("client_id", client_id.as_str()),
            ("client_secret", secret.as_str()),
            ("scope", "board:read"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "토큰 발급 200");
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    j["access_token"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plain_member_cannot_open_a_staff_board_even_at_the_lowest_levels() {
    let Some(app) = TestApp::spawn().await else { return };
    // 등급은 전부 1(누구나)로 열어 둔다 — 그래도 막혀야 audience 축이 등급과 독립임이 드러난다.
    let slug = staff_board(&app, "").await;
    let member = app.register().await;

    let res = app.cget(&member.client, &format!("/board/{slug}")).await;
    assert_eq!(res.status(), 303, "내부 게시판은 일반 회원에게 없는 것으로 보인다");
    assert_eq!(location(&res), "/");

    let anon = app.get(&format!("/board/{slug}")).await;
    assert_eq!(anon.status(), 303, "비로그인도 마찬가지");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rank_ten_member_without_capability_is_still_refused() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = staff_board(&app, "").await;
    // 등급 10 = 관리자와 같은 순위지만 관리 권한은 없다. 이 구분이 D-246의 존재 이유다.
    let vip = app.register_level(10).await;

    let res = app.cget(&vip.client, &format!("/board/{slug}")).await;
    assert_eq!(res.status(), 303, "등급 10이어도 관리 권한이 없으면 못 들어간다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn staff_opens_it_inside_the_admin_chrome_and_can_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = staff_board(&app, "").await;
    let staff = app.register().await;
    app.grant_caps(&staff.username, &["faqs"]).await;

    let html = app.cget_text(&staff.client, &format!("/board/{slug}")).await;
    // 관리자 크롬으로 렌더된다 — 공개 헤더가 아니라 admin/_header.html
    assert!(html.contains("admin-header"), "내부 게시판은 관리 화면 안에서 열린다");
    // 관리 헤더의 내부 게시판 드롭다운이 유일한 진입점이다
    assert!(
        html.contains(&format!("href=\"/board/{slug}\"")),
        "내부 게시판 메뉴 링크가 있어야 한다"
    );

    // 게시판 기능은 그대로 재사용된다 — 글쓰기·보기 모두 동작
    let pid = app.write_post(&staff, &slug, "인수인계", "내부 메모").await;
    let view = app.cget_text(&staff.client, &format!("/post/{pid}")).await;
    assert!(view.contains("인수인계"));
    assert!(view.contains("admin-header"), "글 보기도 관리 화면 크롬");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn required_capability_narrows_it_to_one_team() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = staff_board(&app, "inquiries").await;

    let cs = app.register().await;
    app.grant_caps(&cs.username, &["inquiries"]).await;
    let shop = app.register().await;
    app.grant_caps(&shop.username, &["shop"]).await;

    assert_eq!(
        app.cget(&cs.client, &format!("/board/{slug}")).await.status(),
        200,
        "요구 권한 보유자는 들어간다"
    );
    assert_eq!(
        app.cget(&shop.client, &format!("/board/{slug}")).await.status(),
        303,
        "다른 권한만 가진 스태프는 못 들어간다"
    );
    // 들어갈 수 없는 게시판은 메뉴에도 없다 — "보이는 메뉴 = 쓸 수 있는 메뉴"(D-048)
    let other = app.cget_text(&shop.client, "/admin/shop/products").await;
    assert!(
        !other.contains(&format!("href=\"/board/{slug}\"")),
        "못 들어가는 내부 게시판이 메뉴에 보였다"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn superadmin_enters_any_staff_board() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = staff_board(&app, "inquiries").await;
    let admin = app.register_admin().await;
    assert_eq!(app.cget(&admin.client, &format!("/board/{slug}")).await.status(), 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn staff_board_posts_never_reach_the_public_surfaces() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = staff_board(&app, "").await;
    let admin = app.register_admin().await;
    let title = format!("내부메모{}", uniq());
    let pid = app.write_post(&admin, &slug, &title, "대외비 정산 메모").await;

    // ① 홈 — 관리자로 로그인한 상태에서도 공개 화면에 섞이면 안 된다
    let home = app.cget_text(&admin.client, "/").await;
    assert!(!home.contains(&title), "홈 최신글에 내부 글이 섞였다");
    assert!(
        !home.contains(&format!("href=\"/board/{slug}\"")),
        "홈 게시판 목록에 내부 게시판이 떴다"
    );

    // ② 검색 — 검색어 자체는 입력창에 되비쳐 나오므로, 결과 링크로 판정한다
    let search = app.cget_text(&admin.client, &format!("/search?q={title}")).await;
    assert!(!search.contains(&format!("/post/{pid}")), "검색 결과에 내부 글이 나왔다");

    // ③ RSS / 사이트맵 / llms.txt
    assert_eq!(app.get(&format!("/rss/{slug}")).await.status(), 404, "내부 게시판 RSS는 없다");
    let sitemap = app.get_text("/sitemap.xml").await;
    assert!(!sitemap.contains(&format!("/board/{slug}")));
    assert!(!sitemap.contains(&format!("/post/{pid}")));
    let llms = app.get_text("/llms.txt").await;
    assert!(!llms.contains(&format!("/board/{slug}")));

    // ④ 공개 API (D-057/D-112) — 토큰이 있어도 내부 게시판은 없는 것으로 보인다
    let tok = api_token(&app).await;
    let c = new_client();
    let boards = c
        .get(format!("{}/api/v1/boards", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!boards.contains(&slug), "공개 API 게시판 목록에 내부 게시판이 나왔다");
    let post = c
        .get(format!("{}/api/v1/posts/{pid}", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(post.status(), 404, "공개 API 글 조회로도 새면 안 된다");

    // ⑤ 작성자 프로필의 활동 목록
    let uid = app.user_id(&admin.username).await;
    let profile = app.cget_text(&admin.client, &format!("/user/{uid}")).await;
    assert!(!profile.contains(&title), "프로필 활동에 내부 글이 나왔다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_partial_edit_submit_does_not_publish_a_staff_board() {
    let Some(app) = TestApp::spawn().await else { return };
    // 공개 대상 필드를 담지 않은 폼 제출(다른 화면·구버전 폼)이 내부 게시판을 공개로 뒤집으면 안 된다.
    // 반대 방향(공개 → 내부)은 rbac::board_manager_can_moderate 가 지킨다.
    let slug = staff_board(&app, "").await;
    let (bid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let admin = app.register_admin().await;
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/boards/{bid}/edit"),
            &format!("/admin/boards/{bid}/edit"),
            &[("name", "내부게시판"), ("description", "")],
        )
        .await;
    assert_eq!(res.status(), 303);

    let (audience,): (String,) = ondol_core::sqlx::query_as("SELECT audience FROM boards WHERE id = $1")
        .bind(bid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(audience, "staff", "부분 폼 제출로 내부 게시판이 공개되면 안 된다");
    let member = app.register().await;
    assert_eq!(app.cget(&member.client, &format!("/board/{slug}")).await.status(), 303);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_board_flipped_back_to_site_becomes_public_again() {
    let Some(app) = TestApp::spawn().await else { return };
    // 되돌릴 수 있어야 운영이 성립한다 — 잘못 만든 게시판을 지우지 않고 고칠 수 있어야 한다.
    let slug = staff_board(&app, "").await;
    ondol_core::sqlx::query("UPDATE boards SET audience = 'site' WHERE slug = $1")
        .bind(&slug)
        .execute(&app.pool)
        .await
        .expect("공개 전환 실패");
    let member = app.register().await;
    assert_eq!(app.cget(&member.client, &format!("/board/{slug}")).await.status(), 200);
}

/// `/post/{id}.md` 는 게시판 접근 판정을 거치지 않는 기계 판독 경로다 (D-288).
/// 등급만 보던 시절에는 내부 게시판 글이 등급 1이면 비회원에게 그대로 나갔다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn staff_board_posts_never_reach_the_markdown_view() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = staff_board(&app, "").await;
    let marker = format!("내부메모{}", uniq());
    let id: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO posts (board_id, title, content) SELECT id, $2, $2 FROM boards WHERE slug = $1 RETURNING id",
    )
    .bind(&slug)
    .bind(&marker)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let res = new_client().get(format!("{}/post/{id}.md", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 404, "내부 게시판 글의 마크다운은 없는 글이다");
    assert!(!res.text().await.unwrap().contains(&marker), "본문이 새면 안 된다");
}
