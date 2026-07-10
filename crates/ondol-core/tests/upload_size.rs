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

/// 유효한 PNG를 지정 크기로 생성(그라디언트) — 큰 픽셀·비압축이라 축소 효과가 확실히 드러난다.
fn big_png(w: u32, h: u32) -> Vec<u8> {
    use image::{DynamicImage, RgbImage};
    let mut img = RgbImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8]);
    }
    let mut buf = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .unwrap();
    buf
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversize_pixel_image_is_shrunk_server_side_on_attach() {
    // 서버측 정규화 백스톱 (D-099) — 클라 축소를 우회한(직접 multipart) 큰 이미지도
    // 저장 시 긴 변 2048px·JPEG로 줄어들어야 한다.
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let csrf = app.csrf(&author.client, &format!("/board/{slug}/write")).await;

    let src = big_png(4000, 2500);
    let orig_len = src.len();
    let form = Form::new()
        .text("title", "shot")
        .text("content", "<p>note</p>")
        .text("category", "")
        .part("files", Part::bytes(src).file_name("shot.png").mime_str("image/png").unwrap());
    let res = author
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303, "한도 내 단일 이미지는 정상 저장");

    let pid: i64 = location(&res).trim_start_matches("/post/").parse().unwrap();
    let (stored, size): (String, i64) =
        ondol_core::sqlx::query_as("SELECT stored_name, size FROM attachments WHERE post_id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(stored.ends_with(".jpg"), "재인코딩되어 .jpg로 저장 (stored={stored})");
    assert!((size as usize) < orig_len, "저장 용량이 원본보다 작아야 함 ({size} < {orig_len})");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversize_upload_gets_graceful_413_not_connection_reset() {
    // 서버측 전역 가드(D-098) — 한도 초과 업로드를 삼켜(drain) 연결 리셋 대신 친절한 413을 준다.
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let csrf = app.csrf(&author.client, &format!("/board/{slug}/write")).await;

    // 25MB — 한도(테스트 20MB) 초과, 드레인 창(2배=40MB) 이내 → 서버가 삼키고 413 안내.
    let blob = vec![0u8; 25 * 1024 * 1024];
    let form = Form::new()
        .text("title", "x")
        .text("content", "<p>x</p>")
        .text("category", "")
        .part("files", Part::bytes(blob).file_name("big.jpg").mime_str("image/jpeg").unwrap());
    let res = author
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .expect("연결 리셋(Err)이 아니라 응답을 받아야 한다");
    assert_eq!(res.status(), 413, "초과 업로드는 리셋 대신 친절한 413");
    let body = res.text().await.unwrap();
    assert!(body.contains("20"), "한도(20MB) 안내가 담긴 에러 페이지");
}
