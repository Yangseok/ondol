//! UI 언어 전환 (D-093) — 세션 기반 한/영/일 전환, 얼럿 번역, 오픈 리다이렉트 차단.
//!
//! 언어는 **세션 단위**라 전역 설정을 건드리지 않는다(직렬화 불필요).

mod common;
use common::{extract_csrf, new_client, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lang_switch_translates_ui_and_alerts() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();

    // 기본은 ko
    let html = c.get(format!("{}/login", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(html.contains("로그인"), "기본 언어는 한국어");
    assert!(html.contains(r#"href="/lang/en""#), "헤더에 언어 전환기 노출");

    // /lang/en → 같은 세션의 페이지가 영어로
    let res = c.get(format!("{}/lang/en", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 303);
    let html = c.get(format!("{}/login", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(html.contains("Log in"), "영어 UI: {}", &html[..200.min(html.len())]);
    assert!(html.contains("Forgot password"), "본문 문구도 번역");

    // 핸들러 얼럿도 번역된다 — 캡차 오답 가입 시도 → 영어 에러
    let reg = c.get(format!("{}/register", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(reg.contains("Anti-bot check"), "가입 폼 영어 렌더");
    let csrf = extract_csrf(&reg);
    let res = c
        .post(format!("{}/register", app.base))
        .form(&[
            ("csrf_token", csrf.as_str()),
            ("username", "langtestuser"),
            ("password", "secret123"),
            ("password2", "secret123"),
            ("nickname", "langtest"),
            ("email", ""),
            ("captcha", "999"), // 오답
            ("agree_terms", "on"),
            ("agree_privacy", "on"),
        ])
        .send()
        .await
        .unwrap();
    let body = res.text().await.unwrap();
    assert!(body.contains("The anti-bot answer is incorrect."), "얼럿 메시지 번역");

    // 홈 화면도 번역된다 (D-093 후속 — 홈/게시판 목록 추출)
    let home = c.get(format!("{}/", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(home.contains("Recent posts"), "홈 최근 게시물 헤딩 번역");
    assert!(home.contains("Boards"), "홈 게시판 헤딩 번역");

    // /lang/ja → 일본어
    c.get(format!("{}/lang/ja", app.base)).send().await.unwrap();
    let html = c.get(format!("{}/login", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(html.contains("ログイン"), "일본어 UI");
    let home = c.get(format!("{}/", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(home.contains("最近の投稿"), "홈 일본어 번역");

    // 미지원 코드는 무시(마지막 선택 유지)
    c.get(format!("{}/lang/xx", app.base)).send().await.unwrap();
    let html = c.get(format!("{}/login", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(html.contains("ログイン"), "미지원 언어 코드는 무시");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lang_switch_blocks_open_redirect() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();

    // 같은 사이트 Referer면 그 경로로 복귀
    let res = c
        .get(format!("{}/lang/en", app.base))
        .header("referer", format!("{}/search?q=hello", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(res.headers()["location"], "/search?q=hello");

    // 외부 절대 URL Referer는 경로만 취한다(호스트 무시), 프로토콜 상대는 홈으로
    let res = c
        .get(format!("{}/lang/en", app.base))
        .header("referer", "https://evil.example/phish")
        .send()
        .await
        .unwrap();
    assert_eq!(res.headers()["location"], "/phish", "호스트는 버리고 우리 서버 경로로만");
    let res = c
        .get(format!("{}/lang/en", app.base))
        .header("referer", "//evil.example/phish")
        .send()
        .await
        .unwrap();
    assert_eq!(res.headers()["location"], "/", "프로토콜 상대 URL은 홈으로");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accept_language_sets_initial_language_on_first_visit() {
    // 첫 방문 Accept-Language 자동 감지 (D-096) — 세션 없으면 브라우저 선호 언어로.
    let Some(app) = TestApp::spawn().await else { return };

    // 기본(ko)과 다른 지원 언어(ja) 선호 → 첫 화면 일본어
    let c = new_client();
    let html = c
        .get(format!("{}/login", app.base))
        .header("accept-language", "ja,en-US;q=0.9,en;q=0.8")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("ログイン"), "Accept-Language ja → 일본어 첫 화면");

    // 기본과 같은 언어(ko) 선호 → 기본 한국어 유지
    //
    // 헤더는 **실제 크롬이 보내는 그대로** 쓴다 (D-242). 예전에는 `ko-KR,ko;q=0.9` 로
    // 잘라 썼는데, 진짜 브라우저는 뒤에 `en-US;q=0.8,en;q=0.7` 을 붙인다. 그 en 때문에
    // "기본과 다른 최우선"을 고르던 구현이 ko 를 지나쳐 en 을 세션에 박았고,
    // 잘라 쓴 헤더에는 en 이 없어서 **이 테스트가 통과했다.**
    let c2 = new_client();
    let html = c2
        .get(format!("{}/login", app.base))
        .header("accept-language", "ko-KR,ko;q=0.9,en-US;q=0.8,en;q=0.7")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("로그인"), "Accept-Language ko → 기본 한국어");
    assert!(!html.contains("Log in"), "en 이 뒤따라와도 en 으로 넘어가면 안 된다");

    // 수동 전환(/lang/en)이 Accept-Language(ja)보다 우선 — 세션 선택 고정
    let c3 = new_client();
    c3.get(format!("{}/lang/en", app.base))
        .header("accept-language", "ja")
        .send()
        .await
        .unwrap();
    let html = c3
        .get(format!("{}/login", app.base))
        .header("accept-language", "ja")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("Log in"), "수동 선택(en)이 Accept-Language(ja)보다 우선");
}

/// 시드 법정 페이지는 **사이트 기본 언어**로 만들어진다 (D-155).
///
/// 예전에는 한국어 고정이라 `DEFAULT_LANG=en` 으로 띄운 파생 사이트도 가입 화면의
/// 약관 링크가 한국어 문서로 갔다 — 뼈대(D-026)로서는 갭이다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seeded_legal_pages_follow_default_lang() {
    let Some(app) = TestApp::spawn().await else { return };
    // 하네스는 'ko' 로 시드한다(공유 DB, 최초 1회) — 그 결과가 카탈로그 값과 같아야 한다.
    let (title,): (String,) =
        ondol_core::sqlx::query_as("SELECT title FROM pages WHERE slug = 'terms'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(title, ondol_core::i18n::translate("ko", "seed.terms.title"));
    // 카탈로그 키가 없으면 translate 가 키 원문을 돌려준다 — 그 상태를 통과시키지 않는다.
    assert!(!title.starts_with("seed."), "카탈로그 키 누락: {title}");

    // 세 언어 모두 값이 있고 서로 다르다(파리티 테스트가 존재만 보므로 내용도 확인).
    for slug in ["terms", "privacy"] {
        let ko = ondol_core::i18n::translate("ko", &format!("seed.{slug}.title"));
        let en = ondol_core::i18n::translate("en", &format!("seed.{slug}.title"));
        let ja = ondol_core::i18n::translate("ja", &format!("seed.{slug}.title"));
        assert!(!ko.is_empty() && !en.is_empty() && !ja.is_empty());
        assert_ne!(ko, en, "{slug}: 언어별로 달라야 한다");
        assert_ne!(en, ja, "{slug}: 언어별로 달라야 한다");
    }
}
