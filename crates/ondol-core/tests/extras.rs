//! 부가 기능 테스트 (D-034) — 헬스체크·사이트맵·RSS·알림·쪽지·1:1 문의.

mod common;
use common::{uniq, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn health_reports_ok() {
    let Some(app) = TestApp::spawn().await else { return };
    let res = app.get("/health").await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("ok"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sitemap_is_served() {
    let Some(app) = TestApp::spawn().await else { return };
    let res = app.get("/sitemap.xml").await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("<urlset"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rss_lists_board_posts() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let title = format!("RSS글{}", uniq());
    app.write_post(&author, &slug, &title, "본문").await;

    let body = app.get_text(&format!("/rss/{slug}")).await;
    assert!(body.contains("<rss"), "RSS 형식이어야 함");
    assert!(body.contains(&title), "RSS에 글 제목이 포함되어야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn comment_notifies_post_author() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "알림글", "본문").await;
    let aid = app.user_id(&author.username).await;

    // 다른 회원이 댓글 → 글 작성자에게 알림
    let commenter = app.register().await;
    app.post_form(
        &commenter.client,
        &format!("/post/{pid}/comment"),
        &format!("/post/{pid}"),
        &[("content", "댓글 알림 테스트")],
    )
    .await;

    let (cnt,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM notifications WHERE user_id = $1")
            .bind(aid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(cnt >= 1, "글 작성자에게 알림이 생겨야 함");

    // 알림 목록 페이지도 정상 노출
    assert_eq!(app.cget(&author.client, "/notifications").await.status(), 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn message_send_and_receive() {
    let Some(app) = TestApp::spawn().await else { return };
    let sender = app.register().await;
    let receiver = app.register().await;
    let body = format!("쪽지내용{}", uniq());

    let res = app
        .post_form(
            &sender.client,
            "/messages",
            "/messages",
            &[("to", receiver.username.as_str()), ("content", body.as_str())],
        )
        .await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("보냈습니다"));

    // 수신자 받은 쪽지함에 노출
    assert!(app.cget_text(&receiver.client, "/messages").await.contains(&body));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn member_creates_inquiry() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let title = format!("문의{}", uniq());
    let res = app
        .post_form(
            &user.client,
            "/inquiry",
            "/inquiry",
            &[("title", title.as_str()), ("content", "문의 내용입니다")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(app.cget_text(&user.client, "/inquiry").await.contains(&title));
}

/// 회원이 1:1 문의 N건을 만들고 그 id들을 돌려준다(관리자 삭제 테스트용).
async fn make_inquiries(app: &TestApp, n: usize) -> Vec<i64> {
    let user = app.register().await;
    let tag = uniq();
    for i in 0..n {
        app.post_form(
            &user.client,
            "/inquiry",
            "/inquiry",
            &[("title", format!("{tag}-{i}").as_str()), ("content", "내용")],
        )
        .await;
    }
    let rows: Vec<(i64,)> = ondol_core::sqlx::query_as(
        "SELECT id FROM inquiries WHERE title LIKE $1 ORDER BY id",
    )
    .bind(format!("{tag}-%"))
    .fetch_all(&app.pool)
    .await
    .unwrap();
    rows.into_iter().map(|(id,)| id).collect()
}

async fn inquiry_exists(app: &TestApp, id: i64) -> bool {
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM inquiries WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    n == 1
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_deletes_single_inquiry() {
    let Some(app) = TestApp::spawn().await else { return };
    let ids = make_inquiries(&app, 1).await;
    let admin = app.register_admin().await;
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/inquiries/{}/delete", ids[0]),
            "/admin/inquiries",
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(!inquiry_exists(&app, ids[0]).await, "단일 삭제로 문의 제거");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_bulk_deletes_inquiries() {
    let Some(app) = TestApp::spawn().await else { return };
    let ids = make_inquiries(&app, 3).await;
    let admin = app.register_admin().await;
    // 앞 2건만 선택 삭제
    let (a, b) = (ids[0].to_string(), ids[1].to_string());
    let res = app
        .post_form(
            &admin.client,
            "/admin/inquiries/bulk-delete",
            "/admin/inquiries",
            &[("ids", a.as_str()), ("ids", b.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(!inquiry_exists(&app, ids[0]).await, "선택 1 삭제");
    assert!(!inquiry_exists(&app, ids[1]).await, "선택 2 삭제");
    assert!(inquiry_exists(&app, ids[2]).await, "미선택 1건 잔존");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_cap_member_cannot_delete_inquiry() {
    let Some(app) = TestApp::spawn().await else { return };
    let ids = make_inquiries(&app, 1).await;
    // 권한 없는 일반 회원의 삭제 시도 → 무시(홈 리다이렉트), 문의 잔존
    let plain = app.register().await;
    app.post_form(
        &plain.client,
        &format!("/admin/inquiries/{}/delete", ids[0]),
        "/",
        &[],
    )
    .await;
    assert!(inquiry_exists(&app, ids[0]).await, "권한 없으면 삭제되지 않음");
}

// 공개 회원 프로필 (D-133) — /user/{id} 가 작성자의 공개 글을 모으고 비밀/등급/임시를 숨긴다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_profile_lists_authors_visible_posts() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let uid = app.user_id(&author.username).await;

    // 공개 게시판에 글 2건
    let slug = app.create_board().await; // write=2, read=1, list=1 (공개)
    app.write_post(&author, &slug, "프로필공개글하나", "본문1").await;
    app.write_post(&author, &slug, "프로필공개글둘", "본문2").await;

    // 등급 5 게시판(비로그인 목록 불가)에 글 1건 — 익명 방문자 프로필엔 숨겨져야 함
    let hi = app.create_board_levels(5, 5, 5).await;
    // 작성자를 등급 5로 올려 글 작성 가능하게
    ondol_core::sqlx::query("UPDATE users SET level = 5 WHERE username = $1")
        .bind(&author.username)
        .execute(&app.pool)
        .await
        .unwrap();
    app.write_post(&author, &hi, "등급제한글", "비공개영역").await;

    // 익명 방문자가 본 프로필: 공개 글 2건만, 등급 제한 글은 숨김
    let html = app.get_text(&format!("/user/{uid}")).await;
    assert!(html.contains(&author.nickname), "닉네임 표시");
    assert!(html.contains("프로필공개글하나"), "공개 글1 노출");
    assert!(html.contains("프로필공개글둘"), "공개 글2 노출");
    assert!(!html.contains("등급제한글"), "등급 제한 게시판 글은 익명에게 숨김");

    // 존재하지 않는 회원 → 404
    let res = app.get("/user/99999999").await;
    assert_eq!(res.status(), 404, "없는 회원은 404");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_profile_hides_secret_and_draft() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let uid = app.user_id(&author.username).await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "곧비밀글이될글", "본문").await;
    // 비밀글로 전환
    ondol_core::sqlx::query("UPDATE posts SET is_secret = true WHERE id = $1")
        .bind(pid)
        .execute(&app.pool)
        .await
        .unwrap();
    let html = app.get_text(&format!("/user/{uid}")).await;
    assert!(!html.contains("곧비밀글이될글"), "비밀글은 프로필에서 숨김");
}
