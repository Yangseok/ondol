//! 업로드 용량 한도 (D-098) — 한도는 .env(MAX_UPLOAD_MB) 그대로, 초과는 제출 전 가드로 안내.

mod common;
use common::{location, TestApp};
use reqwest::multipart::{Form, Part};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn multi_attachment_within_limit_succeeds_and_guard_wired() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let csrf = app.csrf(&author.client, &format!("/board/{slug}/write")).await;

    // 8MB × 2 = 16MB — 한도(테스트 config 20MB) 안이라 정상 저장.
    let blob = vec![0u8; 8 * 1024 * 1024];
    let form = Form::new()
        .text("title", "photo album")
        .text("content", "<p>note</p>")
        .text("category", "")
        .part("files", Part::bytes(blob.clone()).file_name("a.jpg").mime_str("image/jpeg").unwrap())
        .part("files", Part::bytes(blob).file_name("b.jpg").mime_str("image/jpeg").unwrap());
    let res = author
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303, "16MB 다중 첨부가 한도(20MB) 안이라 성공");

    let pid: i64 = location(&res).trim_start_matches("/post/").parse().unwrap();
    let (cnt,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM attachments WHERE post_id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 2, "첨부 2장 저장됨");

    // 전역 업로드 가드(base.html)가 .env 한도로 모든 페이지에 배선돼 있어야 한다(연결 리셋 대신 안내).
    let html = app.cget_text(&author.client, &format!("/board/{slug}/write")).await;
    assert!(html.contains("data-upload-max=\"20\""), ".env 한도(MAX_UPLOAD_MB) 전역 노출");
    assert!(html.contains("upload-guard-msg"), "전역 가드 스크립트");
}
