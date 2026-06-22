//! 테마/스킨 패키지 관리 테스트 (D-066 P2) — zip 설치 → 핫스왑(재시작 없이) → 삭제.

mod common;
use common::{uniq, TestApp};
use std::io::{Cursor, Write};

/// 스킨 패키지 zip을 메모리에서 만든다 — skin.toml + templates/board.html(고유 마커 포함).
fn make_skin_zip(id: &str, marker: &str) -> Vec<u8> {
    let mut zw = rboard_core::zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts: rboard_core::zip::write::FileOptions<()> = rboard_core::zip::write::FileOptions::default();
    zw.start_file("skin.toml", opts).unwrap();
    write!(zw, "id = \"{id}\"\nname = \"Test Skin\"\n").unwrap();
    zw.start_file("templates/board.html", opts).unwrap();
    write!(
        zw,
        "{{% extends \"base.html\" %}}{{% block content %}}<div class=\"{marker}\">{marker}</div>{{% endblock content %}}"
    )
    .unwrap();
    zw.finish().unwrap().into_inner()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_activate_and_delete_skin_package() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let id = format!("ts{}", uniq()).to_lowercase();
    let marker = format!("skinmark{}", uniq()).to_lowercase();
    let zip = make_skin_zip(&id, &marker);

    // 관리자 화면 CSRF 토큰
    let csrf = app.csrf(&admin.client, "/admin/appearance").await;
    let form = reqwest::multipart::Form::new().part(
        "package",
        reqwest::multipart::Part::bytes(zip).file_name("pkg.zip"),
    );
    let res = admin
        .client
        .post(format!("{}/admin/appearance/install?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .expect("설치 요청");
    assert_eq!(res.status(), 303, "설치 성공 리다이렉트");

    // 핫스왑(재시작 없이) 적용 확인: 게시판을 이 스킨으로 두면 즉시 그 템플릿이 쓰여야 함
    let slug = app.create_board().await;
    rboard_core::sqlx::query("UPDATE boards SET skin = $1 WHERE slug = $2")
        .bind(&id)
        .bind(&slug)
        .execute(&app.pool)
        .await
        .unwrap();
    let html = app.cget_text(&admin.client, &format!("/board/{slug}")).await;
    assert!(html.contains(&marker), "설치 직후(재시작 없이) 스킨 템플릿이 적용돼야 함");

    // 목록에 노출
    let page = app.cget_text(&admin.client, "/admin/appearance").await;
    assert!(page.contains(&id), "관리 목록에 설치된 스킨 노출");

    // 삭제 → 핫스왑으로 폴백
    let dres = app
        .post_form(
            &admin.client,
            &format!("/admin/appearance/skin/{id}/delete"),
            "/admin/appearance",
            &[],
        )
        .await;
    assert_eq!(dres.status(), 303);
    let html2 = app.cget_text(&admin.client, &format!("/board/{slug}")).await;
    assert!(!html2.contains(&marker), "삭제 후엔 코어 폴백(마커 없음)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_rejects_zip_without_manifest() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    // 매니페스트 없는 zip
    let mut zw = rboard_core::zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts: rboard_core::zip::write::FileOptions<()> = rboard_core::zip::write::FileOptions::default();
    zw.start_file("random.txt", opts).unwrap();
    write!(zw, "no manifest").unwrap();
    let zip = zw.finish().unwrap().into_inner();

    let csrf = app.csrf(&admin.client, "/admin/appearance").await;
    let form = reqwest::multipart::Form::new()
        .part("package", reqwest::multipart::Part::bytes(zip).file_name("x.zip"));
    let res = admin
        .client
        .post(format!("{}/admin/appearance/install?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert!(
        common::location(&res).contains("err=invalid"),
        "매니페스트 없으면 설치 거부"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_url_blocks_internal_address() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    // 내부망 주소 → SSRF 차단(err=url)
    let res = app
        .post_form(
            &admin.client,
            "/admin/appearance/install-url",
            "/admin/appearance",
            &[("url", "http://127.0.0.1:9/evil.zip")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(common::location(&res).contains("err=url"), "내부망 URL은 차단");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn appearance_requires_settings_cap() {
    let Some(app) = TestApp::spawn().await else { return };
    let plain = app.register().await; // 권한 없는 일반 회원
    let html = app.cget_text(&plain.client, "/admin/appearance").await;
    assert!(!html.contains("테마 · 스킨 관리"), "권한 없으면 미노출");
}
