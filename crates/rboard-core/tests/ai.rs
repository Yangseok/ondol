//! AI 글쓰기 보조 엔드포인트 테스트 (D-064 Step 0).
//! 테스트 환경엔 AI_API_KEY가 없어 DisabledWriter 경로 — 게이팅(권한/비활성)을 검증한다.

mod common;
use common::{new_client, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn assist_requires_login() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client(); // 비로그인
    let res = app
        .post_form(&c, "/ai/assist", "/login", &[("task", "draft"), ("instruction", "테스트 주제")])
        .await;
    assert_eq!(res.status(), 401, "비로그인은 401");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn assist_disabled_without_key() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 로그인 회원
    let res = app
        .post_form(&u.client, "/ai/assist", "/profile", &[("task", "draft"), ("instruction", "테스트 주제")])
        .await;
    // 키 미설정 → AI 비활성 → 503
    assert_eq!(res.status(), 503, "AI 미설정이면 503");
    assert!(res.text().await.unwrap().contains("설정되지 않"), "비활성 안내 메시지");
}
