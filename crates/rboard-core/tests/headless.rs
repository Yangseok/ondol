//! 헤드리스 공개 API 테스트 (D-066 P3) — /api/site 부트스트랩(토큰 불필요, CORS).

mod common;
use common::TestApp;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_site_is_public_with_meta_nav_tokens() {
    let Some(app) = TestApp::spawn().await else { return };

    // 토큰 없이 접근 가능(공개) + Origin 동반 시 CORS 허용 헤더(브라우저 교차출처 허용)
    let res = app
        .client
        .get(format!("{}/api/site", app.base))
        .header("Origin", "http://example.com")
        .send()
        .await
        .expect("요청");
    assert_eq!(res.status(), 200, "공개 부트스트랩 200");
    assert!(
        res.headers().contains_key("access-control-allow-origin"),
        "CORS 허용 헤더"
    );
    let body = res.text().await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(v.get("site").is_some(), "사이트 메타 포함");
    assert!(v.get("menus").is_some(), "네비게이션(메뉴) 포함");
    assert!(v.get("tokens").is_some(), "디자인 토큰 포함");
    // render_mode 값은 형제 테스트가 전역 설정을 바꿀 수 있어 존재/유효값만 확인
    let rm = v["render_mode"].as_str().unwrap_or("");
    assert!(rm == "classic" || rm == "headless", "렌더 모드 노출: {rm}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_site_reflects_theme_tokens_and_render_mode() {
    let Some(app) = TestApp::spawn().await else { return };
    // editorial 테마 활성 → theme.toml [tokens]가 노출되고 render_mode 변경 반영
    app.set_setting("theme", "editorial").await;
    app.set_setting("render_mode", "headless").await;

    let v: serde_json::Value =
        serde_json::from_str(&app.get_text("/api/site").await).unwrap();
    assert_eq!(v["theme"], "editorial");
    assert_eq!(v["render_mode"], "headless");
    assert_eq!(v["tokens"]["c-primary"], "#17171c", "테마 디자인 토큰 노출");

    // 원복
    app.set_setting("theme", "default").await;
    app.set_setting("render_mode", "classic").await;
}
