//! 테마 크롬 오버라이드 + 자산 서빙 테스트 (D-066).
//! 템플릿 오버라이드는 임시 테마 픽스처로 검증(예시 테마에 비의존), 자산은 내장 dark 테마로.

mod common;
use common::{uniq, TestApp};
use std::collections::HashMap;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn active_theme_overrides_core_footer() {
    let Some(app) = TestApp::spawn().await else { return };

    // 코어 partials/footer.html을 덮어쓰는 임시 테마 픽스처 생성(themes_dir만 임시로 교체)
    let root = std::env::temp_dir().join(format!("rboard-themetest-{}", uniq()));
    let tdir = root.join("ed").join("templates").join("partials");
    std::fs::create_dir_all(&tdir).unwrap();
    std::fs::write(root.join("ed").join("theme.toml"), "id = \"ed\"\nname = \"Ed\"\n").unwrap();
    std::fs::write(
        tdir.join("footer.html"),
        "<footer class=\"site-footer\">THEME_FOOTER_MARK {{ site.footer }}</footer>",
    )
    .unwrap();

    let mut cfg = app.state.config.clone();
    cfg.themes_dir = root.to_string_lossy().to_string();

    let mut ctx = rboard_core::tera::Context::new();
    ctx.insert("site", &HashMap::from([("footer", "FOOT")]));

    // 활성 테마 없음 → 코어 푸터(마커 없음)
    let core = rboard_core::build_tera(&cfg, None).expect("build_tera");
    let core_footer = core.render("partials/footer.html", &ctx).expect("render");
    assert!(!core_footer.contains("THEME_FOOTER_MARK"), "기본은 코어 푸터: {core_footer}");

    // 픽스처 테마 활성 → 코어 partials/footer.html을 테마 것이 덮어씀
    let themed = rboard_core::build_tera(&cfg, Some("ed")).expect("build_tera");
    let themed_footer = themed.render("partials/footer.html", &ctx).expect("render");
    assert!(themed_footer.contains("THEME_FOOTER_MARK"), "활성 테마가 푸터 오버라이드: {themed_footer}");
    assert!(themed_footer.contains("FOOT"), "테마도 site.footer를 사용");

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn theme_assets_served_and_linked() {
    let Some(app) = TestApp::spawn().await else { return };

    // 패키지 테마 자산이 /themes/<id>/assets/* 로 서빙된다(내장 dark 테마 자산)
    let res = app.get("/themes/dark/assets/style.css").await;
    assert_eq!(res.status(), 200, "테마 자산 서빙");
    assert!(res.text().await.unwrap().contains("c-bg"), "자산 내용 확인");

    // 활성 테마면 base.html이 그 자산 CSS를 링크
    app.set_setting("theme", "dark").await;
    let home = app.get_text("/").await;
    assert!(home.contains("/themes/dark/assets/style.css"), "패키지 테마 자산 CSS 링크");
    // 전역 설정 원복(다른 테스트 영향 최소화)
    app.set_setting("theme", "default").await;
}
