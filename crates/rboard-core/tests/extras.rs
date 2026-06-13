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
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM notifications WHERE user_id = $1")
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
