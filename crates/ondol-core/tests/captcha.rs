//! 캡차 프로바이더 (D-091) — 이미지 캡차 전환/렌더/검증, turnstile fail-safe 폴백.
//!
//! 전역 `site_settings.captcha_provider`를 바꾸므로 **바이너리 안에서 직렬화**한다(GATE).
//! cargo는 테스트 바이너리를 순차 실행하므로 다른 파일과는 겹치지 않고,
//! 각 테스트는 끝에서 arithmetic으로 복원한다.

mod common;
use common::{extract_csrf, lock_shared, new_client, sql_set, uniq, TestApp, LOCK_CAPTCHA_PROVIDER, PW};
use ondol_core::tokio::sync::Mutex;

static GATE: Mutex<()> = Mutex::const_new(());

/// SVG의 `<text>` 글리프에서 코드를 복원한다 (렌더는 좌→우 순서로 삽입).
fn code_from_svg(svg: &str) -> String {
    let mut code = String::new();
    for seg in svg.split("</text>") {
        if let Some(pos) = seg.rfind('>') {
            code.push_str(&seg[pos + 1..]);
        }
    }
    code
}

fn register_form<'a>(
    csrf: &'a str,
    username: &'a str,
    captcha: &'a str,
) -> Vec<(&'static str, &'a str)> {
    vec![
        ("csrf_token", csrf),
        ("username", username),
        ("password", PW),
        ("password2", PW),
        ("nickname", username),
        ("email", ""),
        ("captcha", captcha),
        ("agree_terms", "on"),
        ("agree_privacy", "on"),
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn image_captcha_register_flow() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    // 프로세스 안(GATE)만으로는 부족하다 — cargo 는 테스트 파일마다 별도 프로세스를 병렬로 돌린다.
    // 배타 잠금으로 다른 파일의 회원가입(공유 잠금)과 갈라 놓는다.
    let _global = lock_shared(LOCK_CAPTCHA_PROVIDER).await;
    sql_set(&app.pool, "captcha_provider", "image").await;

    // 폼이 이미지 캡차로 렌더된다
    let c = new_client();
    let html = c
        .get(format!("{}/register", app.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("/captcha/image"), "이미지 캡차 폼이 렌더돼야 함");
    let csrf = extract_csrf(&html);

    // 이미지 엔드포인트가 세션의 코드를 SVG로 렌더한다
    let res = c.get(format!("{}/captcha/image", app.base)).send().await.unwrap();
    assert!(
        res.headers()["content-type"].to_str().unwrap().contains("image/svg+xml"),
        "SVG 콘텐츠 타입"
    );
    let code = code_from_svg(&res.text().await.unwrap());
    assert_eq!(code.len(), 5, "5자리 코드: {code}");

    // 오답은 가입 거부(폼 재렌더) — 1회용이라 코드는 소거된다
    let username = format!("cap{}", uniq());
    let res = c
        .post(format!("{}/register", app.base))
        .form(&register_form(&csrf, &username, "WRONG"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "오답이면 303이 아니라 오류 폼 재렌더");

    // 재렌더 폼의 새 챌린지로 정답 제출 → 가입 성공 (소문자 입력도 허용)
    let html2 = res.text().await.unwrap();
    let csrf2 = extract_csrf(&html2);
    let svg2 = c
        .get(format!("{}/captcha/image", app.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let code2 = code_from_svg(&svg2).to_lowercase();
    let res2 = c
        .post(format!("{}/register", app.base))
        .form(&register_form(&csrf2, &username, &code2))
        .send()
        .await
        .unwrap();
    assert_eq!(res2.status(), 303, "정답이면 가입 성공 리다이렉트");

    sql_set(&app.pool, "captcha_provider", "arithmetic").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turnstile_without_keys_falls_back_to_arithmetic() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    // 프로세스 안(GATE)만으로는 부족하다 — cargo 는 테스트 파일마다 별도 프로세스를 병렬로 돌린다.
    // 배타 잠금으로 다른 파일의 회원가입(공유 잠금)과 갈라 놓는다.
    let _global = lock_shared(LOCK_CAPTCHA_PROVIDER).await;
    // 키(.env) 없이 설정만 turnstile이면 fail-safe로 산술 캡차가 나와야 한다
    sql_set(&app.pool, "captcha_provider", "turnstile").await;

    let c = new_client();
    let html = c
        .get(format!("{}/register", app.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        html.contains("자동등록 방지: <strong>"),
        "키 미설정 turnstile은 arithmetic으로 폴백"
    );
    assert!(!html.contains("cf-turnstile"), "위젯은 렌더되지 않아야 함");

    sql_set(&app.pool, "captcha_provider", "arithmetic").await;
}
