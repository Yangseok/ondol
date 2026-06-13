//! 전역 설정/스팸 방어 기능 테스트 (D-034) — 환경설정 반영·금지어·도배 방지.
//!
//! 이 테스트들은 공유 `site_settings`(전역 싱글톤)를 바꾸므로 **바이너리 안에서 직렬화**한다
//! (GATE 뮤텍스). cargo는 테스트 바이너리를 순차 실행하므로 다른 파일과는 겹치지 않는다.

mod common;
use common::{location, uniq, TestApp};
use rboard_core::tokio::sync::Mutex;

static GATE: Mutex<()> = Mutex::const_new(());

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_update_changes_site_name() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let admin = app.register_admin().await;
    let name = format!("테스트사이트{}", uniq());

    let res = app
        .post_form(
            &admin.client,
            "/admin/settings",
            "/admin/settings",
            &[
                ("theme", "default"),
                ("site_name", name.as_str()),
                ("write_interval_sec", "0"), // 테스트 친화 상태 유지
                ("banned_words", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(app.get_text("/").await.contains(&name), "환경설정의 사이트명이 화면에 반영");

    // 원상복구(개발 DB 보호)
    app.set_setting("site_name", "rBoard").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn banned_word_blocks_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let word = format!("금칙어{}", uniq()); // 다른 테스트 본문과 겹치지 않게 고유
    app.set_setting("banned_words", &word).await;

    let user = app.register().await;
    let slug = app.create_board().await;
    let title = format!("{word} 포함 제목");
    let csrf = app.csrf(&user.client, &format!("/board/{slug}/write")).await;
    let form = reqwest::multipart::Form::new()
        .text("title", title.clone())
        .text("content", "본문")
        .text("category", "");
    let res = user
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("banned"), "금지어 글은 작성 폼으로 되돌려보냄");

    let (cnt,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE title = $1")
        .bind(&title)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 0, "금지어 글은 저장되지 않아야 함");

    app.set_setting("banned_words", "").await; // 복구
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_interval_blocks_rapid_posts() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    app.set_setting("write_interval_sec", "30").await;

    let user = app.register().await;
    let slug = app.create_board().await;
    // 첫 글은 성공
    app.write_post(&user, &slug, &format!("첫글{}", uniq()), "본문").await;

    // 같은 세션에서 곧바로 두 번째 글 → 도배 방지로 차단(작성 폼으로 되돌림)
    let csrf = app.csrf(&user.client, &format!("/board/{slug}/write")).await;
    let form = reqwest::multipart::Form::new()
        .text("title", format!("둘째글{}", uniq()))
        .text("content", "본문")
        .text("category", "");
    let res = user
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    let loc = location(&res);
    assert!(loc.contains("interval"), "연속 작성은 도배 방지로 차단: {loc}");
    assert!(!loc.starts_with("/post/"), "두 번째 글은 작성되면 안 됨");

    app.set_setting("write_interval_sec", "0").await; // 복구
}
