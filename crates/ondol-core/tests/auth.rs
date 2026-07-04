//! 인증/회원 기능 테스트 (D-034) — 가입·로그인·로그아웃·프로필·비밀번호 찾기.

mod common;
use common::{extract_csrf, location, new_client, solve_captcha, TestApp, PW};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn register_succeeds_and_grants_signup_points() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    // 가입 포인트 1000 (D-012)
    assert_eq!(app.user_point(&u.username).await, 1000);
    // 로그인 상태 — 헤더에 로그아웃 링크
    let home = app.cget_text(&u.client, "/").await;
    assert!(home.contains("/logout"), "로그인 상태면 로그아웃 링크가 보여야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_username_is_rejected() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;

    // 같은 아이디로 다시 가입 시도 → 폼 유지(200) + 안내
    let c = new_client();
    let html = app.cget_text(&c, "/register").await;
    let csrf = extract_csrf(&html);
    let captcha = solve_captcha(&html);
    let res = c
        .post(format!("{}/register", app.base))
        .form(&[
            ("csrf_token", csrf.as_str()),
            ("username", u.username.as_str()),
            ("password", PW),
            ("password2", PW),
            ("nickname", &format!("dup{}", common::uniq())),
            ("email", ""),
            ("captcha", captcha.as_str()),
            ("agree_terms", "on"),
            ("agree_privacy", "on"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("이미 사용 중"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_captcha_is_rejected() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();
    let html = app.cget_text(&c, "/register").await;
    let csrf = extract_csrf(&html);
    let res = c
        .post(format!("{}/register", app.base))
        .form(&[
            ("csrf_token", csrf.as_str()),
            ("username", &format!("u{}", common::uniq())),
            ("password", PW),
            ("password2", PW),
            ("nickname", &format!("n{}", common::uniq())),
            ("email", ""),
            ("captcha", "999999"), // 오답
            ("agree_terms", "on"),
            ("agree_privacy", "on"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("자동등록 방지"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn post_without_csrf_is_forbidden() {
    let Some(app) = TestApp::spawn().await else { return };
    // CSRF 토큰 없는 POST는 403 (D-016)
    let c = new_client();
    // 먼저 GET으로 세션을 만든 뒤(토큰 발급), 토큰 없이 POST
    let _ = app.cget(&c, "/login").await;
    let res = c
        .post(format!("{}/login", app.base))
        .form(&[("username", "x"), ("password", "y")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_logout_roundtrip() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 가입과 동시에 로그인됨

    // 로그아웃 → 홈 리다이렉트, 이후 로그아웃 링크 사라짐
    let res = app.cget(&u.client, "/logout").await;
    assert_eq!(res.status(), 303);
    let home = app.cget_text(&u.client, "/").await;
    assert!(home.contains("/login"), "로그아웃 후엔 로그인 링크가 보여야 함");

    // 새 세션으로 정상 로그인
    let c = new_client();
    let res = app
        .post_form(
            &c,
            "/login",
            "/login",
            &[("username", u.username.as_str()), ("password", PW)],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_password_is_rejected() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let c = new_client();
    let res = app
        .post_form(
            &c,
            "/login",
            "/login",
            &[("username", u.username.as_str()), ("password", "WRONG")],
        )
        .await;
    assert_eq!(res.status(), 200, "틀린 비밀번호는 폼을 다시 보여줌");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_locks_after_repeated_failures() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let c = new_client();
    // 5회 실패 누적
    for _ in 0..5 {
        let res = app
            .post_form(&c, "/login", "/login", &[("username", u.username.as_str()), ("password", "WRONG")])
            .await;
        assert_eq!(res.status(), 200);
    }
    // 6번째는 올바른 비밀번호여도 잠금으로 거부(로그인 안 됨)
    let res = app
        .post_form(&c, "/login", "/login", &[("username", u.username.as_str()), ("password", PW)])
        .await;
    let body = res.text().await.unwrap_or_default();
    assert!(body.contains("시도가 너무 많습니다"), "임계 초과 시 잠금 안내가 보여야 함");
    assert!(!body.contains("로그아웃"), "잠금 상태에서는 로그인 성공 금지");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn profile_nickname_update() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let new_nick = format!("nick{}", common::uniq());
    let res = app
        .post_form(
            &u.client,
            "/profile",
            "/profile",
            &[
                ("nickname", new_nick.as_str()),
                ("email", ""),
                ("current_password", PW),
                ("new_password", ""),
                ("new_password2", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("수정되었습니다"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn withdraw_soft_deletes_account() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    // 탈퇴 유예 기본 7일 → 소프트 삭제(deleted_at 설정)
    let res = app
        .post_form(&u.client, "/profile/delete", "/profile", &[("password", PW)])
        .await;
    assert_eq!(res.status(), 303);
    let (soft,): (bool,) =
        ondol_core::sqlx::query_as("SELECT deleted_at IS NOT NULL FROM users WHERE username = $1")
            .bind(&u.username)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(soft, "유예 탈퇴는 소프트 삭제여야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn withdraw_wrong_password_keeps_account() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let res = app
        .post_form(&u.client, "/profile/delete", "/profile", &[("password", "WRONG")])
        .await;
    assert_eq!(res.status(), 200, "비밀번호 틀리면 프로필 화면 유지");
    let (soft,): (bool,) =
        ondol_core::sqlx::query_as("SELECT deleted_at IS NOT NULL FROM users WHERE username = $1")
            .bind(&u.username)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(!soft, "비밀번호 틀리면 탈퇴되지 않아야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn find_password_disabled_without_smtp() {
    let Some(app) = TestApp::spawn().await else { return };
    // 테스트 환경은 SMTP 미설정 → LogMailer.is_enabled()=false → 기능 비활성 안내 (PSA, D-034)
    let c = new_client();
    let res = app
        .post_form(
            &c,
            "/find-password",
            "/find-password",
            &[("username", "whoever"), ("email", "x@example.com")],
        )
        .await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("설정되지 않아"));
}

/// 소셜 로그인 (D-087): 제공자 미설정이면 버튼이 노출되지 않고, 진입/콜백은
/// 오류 안내와 함께 로그인으로 돌려보낸다(500 아님).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn social_login_hidden_and_guarded_when_unconfigured() {
    let Some(app) = TestApp::spawn().await else { return };
    // 버튼 미노출 (테스트 하네스는 OAUTH_* 미설정)
    let html = app.get_text("/login").await;
    assert!(!html.contains("/auth/kakao") && !html.contains("소셜 계정으로"), "미설정 제공자 버튼 없음");
    // 미설정 제공자 진입 → 로그인으로 안내
    let res = app.get("/auth/kakao").await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/login?error=social_unavailable");
    // 알 수 없는 제공자도 동일
    let res2 = app.get("/auth/github").await;
    assert_eq!(location(&res2), "/login?error=social_unavailable");
    // state 없이 콜백 직행(위조) → 오류 안내
    let res3 = app.get("/auth/kakao/callback?code=x&state=y").await;
    assert_eq!(res3.status(), 303);
    assert_eq!(location(&res3), "/login?error=social");
}
