//! 테마 크롬 오버라이드 테스트 (D-066) — 활성 테마가 코어 partials를 덮어쓰는지.
//! build_tera(config, active_theme)를 직접 호출해 검증(렌더 컨텍스트만 최소 구성).

mod common;
use common::TestApp;
use std::collections::HashMap;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn active_theme_overrides_core_footer() {
    // 경로가 채워진 config를 얻기 위해 앱을 띄운다(DB 없으면 스킵).
    let Some(app) = TestApp::spawn().await else { return };

    let mut ctx = rboard_core::tera::Context::new();
    ctx.insert("site", &HashMap::from([("footer", "FOOT")]));

    // 활성 테마 없음 → 코어 푸터(마커 없음)
    let core = rboard_core::build_tera(&app.state.config, None).expect("build_tera");
    let core_footer = core.render("partials/footer.html", &ctx).expect("render");
    assert!(!core_footer.contains("Editorial"), "기본은 코어 푸터: {core_footer}");

    // editorial 테마 활성 → 코어 partials/footer.html을 테마 것이 덮어씀
    let themed = rboard_core::build_tera(&app.state.config, Some("editorial")).expect("build_tera");
    let themed_footer = themed.render("partials/footer.html", &ctx).expect("render");
    assert!(themed_footer.contains("Editorial"), "활성 테마가 푸터 오버라이드: {themed_footer}");
    assert!(themed_footer.contains("FOOT"), "테마도 site.footer를 사용");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn theme_assets_served_and_linked() {
    let Some(app) = TestApp::spawn().await else { return };

    // 패키지 테마 자산이 /themes/<id>/assets/* 로 서빙된다
    let res = app.get("/themes/editorial/assets/style.css").await;
    assert_eq!(res.status(), 200, "테마 자산 서빙");
    assert!(res.text().await.unwrap().contains("editorial"), "자산 내용 확인");

    // 활성 테마가 패키지면 base.html이 그 자산 CSS를 링크 (없으면 /static/themes/<id>.css)
    app.set_setting("theme", "editorial").await;
    let home = app.get_text("/").await;
    assert!(
        home.contains("/themes/editorial/assets/style.css"),
        "패키지 테마 자산 CSS 링크"
    );
    // 전역 설정 원복(다른 테스트 영향 최소화)
    app.set_setting("theme", "default").await;
}
