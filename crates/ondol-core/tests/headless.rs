//! 헤드리스 공개 API 테스트 (D-066 P3) — /api/site 부트스트랩(토큰 불필요, CORS).

mod common;
use common::TestApp;

/// 전역 `site_settings.theme`를 바꾸고 정확값을 단언하는 테스트들을 직렬화한다.
/// (같은 바이너리에서 병렬 실행되며 공유 DB 설정을 건드려 레이스가 나므로 set→assert→reset 구간을 보호)
static THEME_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    let _guard = THEME_LOCK.lock().await; // 전역 theme 변경 구간 직렬화
    // dark 테마 활성 → theme.toml [tokens]가 노출되고 render_mode 변경 반영
    app.set_setting("theme", "dark").await;
    app.set_setting("render_mode", "headless").await;

    let v: serde_json::Value =
        serde_json::from_str(&app.get_text("/api/site").await).unwrap();
    assert_eq!(v["theme"], "dark");
    assert_eq!(v["render_mode"], "headless");
    assert_eq!(v["tokens"]["c-primary"], "#f1f1f6", "테마 디자인 토큰 노출");

    // 원복
    app.set_setting("theme", "default").await;
    app.set_setting("render_mode", "classic").await;
}

/// 활성 테마 설정이 설치돼 있지 않은 테마(외부 제거/DB만 복제 등)를 가리키면 default로 정규화한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_active_theme_falls_back_to_default() {
    let Some(app) = TestApp::spawn().await else { return };
    let _guard = THEME_LOCK.lock().await; // 전역 theme 변경 구간 직렬화(형제와 상호배제)
    let ghost = "ghost-not-installed";
    app.set_setting("theme", ghost).await;

    // 헤드리스 API: 유령 테마는 결코 노출되지 않고 토큰은 항상 존재
    let v: serde_json::Value =
        serde_json::from_str(&app.get_text("/api/site").await).unwrap();
    assert_ne!(v["theme"].as_str(), Some(ghost), "설치 안 된 테마는 노출 금지");
    assert!(v["tokens"].get("c-primary").is_some(), "유효 토큰 노출(폴백 포함)");

    // 서버 렌더 홈: 유령 테마 자산을 링크하지 않음
    let home = app.get_text("/").await;
    assert!(!home.contains(ghost), "유령 테마 미노출");

    app.set_setting("theme", "default").await; // 원복
}
