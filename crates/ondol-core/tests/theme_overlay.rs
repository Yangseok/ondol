//! 테마 크롬 오버라이드 + 자산 서빙 테스트 (D-066).
//! 템플릿 오버라이드는 임시 테마 픽스처로 검증(예시 테마에 비의존), 자산은 내장 dark 테마로.

mod common;
use common::{uniq, TestApp};
use std::collections::HashMap;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn active_theme_overrides_core_footer() {
    let Some(app) = TestApp::spawn().await else { return };

    // 코어 partials/footer.html을 덮어쓰는 임시 테마 픽스처 생성(themes_dir만 임시로 교체)
    let root = std::env::temp_dir().join(format!("ondol-themetest-{}", uniq()));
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

    let mut ctx = ondol_core::tera::Context::new();
    ctx.insert("site", &HashMap::from([("footer", "FOOT")]));

    // 활성 테마 없음 → 코어 푸터(마커 없음)
    let core = ondol_core::build_tera(&cfg, None).expect("build_tera");
    let core_footer = core.render("partials/footer.html", &ctx).expect("render");
    assert!(!core_footer.contains("THEME_FOOTER_MARK"), "기본은 코어 푸터: {core_footer}");

    // 픽스처 테마 활성 → 코어 partials/footer.html을 테마 것이 덮어씀
    let themed = ondol_core::build_tera(&cfg, Some("ed")).expect("build_tera");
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

// ── D-144 회귀: 패키지 노출 범위 + 활성화 검증 ───────────────────────────────

/// 테마/스킨 패키지에서 `assets/` 밖은 공개되지 않는다.
///
/// 예전에는 패키지 루트를 통째로 서빙해 매니페스트·템플릿·빌드 소스·(개발용) node_modules 까지
/// 받아갈 수 있었다 — 내부 구조와 빌드 설정이 드러날 이유가 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn theme_package_exposes_only_assets() {
    let Some(app) = TestApp::spawn().await else { return };

    // 자산은 그대로 서빙된다(기존 동작 보존)
    let res = app.get("/themes/dark/assets/style.css").await;
    assert_eq!(res.status(), 200, "자산은 계속 열려 있어야 한다");

    // 매니페스트·템플릿·소스는 막힌다
    for path in [
        "/themes/dark/theme.toml",
        "/themes/blog/theme.toml",
        "/themes/blog/templates/board.html",
        "/themes/blog/src/input.css",
        "/themes/package.json",
        "/skins/photo/skin.toml",
    ] {
        let res = app.get(path).await;
        assert_ne!(res.status(), 200, "{path} 는 공개되면 안 된다");
    }
}

/// 조립할 수 없는 테마는 활성화되지 않는다 — 설정만 바뀌고 다음 재시작에서 기동이 실패하는
/// "조용한 시한폭탄"을 막는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn broken_theme_activation_is_refused_and_setting_unchanged() {
    // 활성 테마는 사이트에 하나뿐인 전역 행 — before/after 비교 사이에 남이 바꾸면 깨진다 (D-182).
    let _serialize = common::lock_shared(common::LOCK_ACTIVE_THEME).await;
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    let before: Option<String> =
        ondol_core::sqlx::query_scalar("SELECT value FROM site_settings WHERE key='theme'")
            .fetch_optional(&app.pool)
            .await
            .unwrap();

    // 설치되지 않은 테마 — 활성화 거부되고 설정이 그대로여야 한다
    let res = app
        .post_form(&admin.client, "/admin/appearance/activate", "/admin/appearance", &[("id", "nonexistent-theme")])
        .await;
    assert_eq!(res.status(), 303);
    let after: Option<String> =
        ondol_core::sqlx::query_scalar("SELECT value FROM site_settings WHERE key='theme'")
            .fetch_optional(&app.pool)
            .await
            .unwrap();
    assert_eq!(before, after, "거부된 활성화가 설정을 바꾸면 안 된다");
}
