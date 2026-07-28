//! 테마/스킨 패키지 관리 테스트 (D-066 P2) — zip 설치 → 핫스왑(재시작 없이) → 삭제.

mod common;
use common::{uniq, TestApp};
use std::io::{Cursor, Write};

/// 스킨 패키지 zip을 메모리에서 만든다 — skin.toml + templates/board.html(고유 마커 포함).
fn make_skin_zip(id: &str, marker: &str) -> Vec<u8> {
    let mut zw = ondol_core::zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts: ondol_core::zip::write::FileOptions<()> = ondol_core::zip::write::FileOptions::default();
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
    ondol_core::sqlx::query("UPDATE boards SET skin = $1 WHERE slug = $2")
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
    let mut zw = ondol_core::zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts: ondol_core::zip::write::FileOptions<()> = ondol_core::zip::write::FileOptions::default();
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

// ── 인스턴스 간 설정 전파 (D-174) ──
//
// 단위 테스트로는 버전 비교(멱등·역행 금지)까지밖에 못 본다. **다른 인스턴스가 실제로 알게
// 되는가**는 LISTEN/NOTIFY 가 커넥션 경계를 넘는지의 문제라 실제 DB 가 있어야 검증된다.
// 여기서는 별도 커넥션의 리스너를 "다른 인스턴스"로 세운다.

/// 테마를 리로드하면 (1) 설정 버전이 오르고 (2) 다른 커넥션이 그 번호를 통지받는다.
///
/// **공개 경로(`reload_tera`)로 검증한다** — 알림이 `reload_tera` 안에 있다는 것이 이 설계의
/// 핵심이고(호출부가 잊지 못하게, D-144 의 교훈), 그게 빠지는 회귀를 잡는 것이 이 테스트의 목적이다.
#[tokio::test]
async fn reload_tera_notifies_other_instances() {
    let Some(app) = TestApp::spawn().await else { return };

    let mut listener = ondol_core::sqlx::postgres::PgListener::connect_with(&app.pool)
        .await
        .expect("리스너 연결");
    listener.listen("ondol_config").await.expect("LISTEN");

    let before: i64 = ondol_core::sqlx::query_scalar::<_, String>(
        "SELECT value FROM site_settings WHERE key = 'config_version'",
    )
    .fetch_optional(&app.pool)
    .await
    .expect("버전 조회")
    .and_then(|v| v.parse().ok())
    .unwrap_or(0);

    ondol_core::reload_tera(&app.state).await.expect("리로드");

    let notified = tokio::time::timeout(std::time::Duration::from_secs(5), listener.recv())
        .await
        .expect("5초 안에 통지가 와야 한다 — 안 오면 다른 인스턴스는 낡은 테마로 남는다")
        .expect("통지 수신");
    let version: i64 = notified.payload().parse().expect("payload 는 버전 번호다");

    assert!(
        version > before,
        "설정 버전이 올라야 한다 (before={before}, notified={version})"
    );

    let after: i64 = ondol_core::sqlx::query_scalar::<_, String>(
        "SELECT value FROM site_settings WHERE key = 'config_version'",
    )
    .fetch_one(&app.pool)
    .await
    .expect("버전 조회")
    .parse()
    .expect("정수");
    assert!(after >= version, "DB 에 기록된 버전이 통지된 번호 이상이어야 한다");
}
