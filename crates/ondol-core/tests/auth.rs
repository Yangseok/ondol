//! 인증/회원 기능 테스트 (D-034) — 가입·로그인·로그아웃·프로필·비밀번호 찾기.

mod common;
use common::{extract_csrf, location, new_client, solve_captcha, uniq, TestApp, PW};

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

/// 소셜 가입 확인 화면 (D-087 #1): 대기 프로필 없이 직행하면 로그인으로 안내.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn social_confirm_requires_pending_profile() {
    let Some(app) = TestApp::spawn().await else { return };
    let res = app.get("/auth/confirm").await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/login?error=social");
}

/// 소셜 연결 관리 (D-087 #3): 프로필에 연결 목록이 보이고 해제할 수 있다.
/// 단, 이메일 없는 계정의 마지막 연결은 해제 불가(복구 수단 상실 방지).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn social_unlink_from_profile_with_last_method_guard() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 이메일 없이 가입
    let uid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(&u.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO user_identities (user_id, provider, provider_uid) VALUES ($1, 'kakao', $2)",
    )
    .bind(uid)
    .bind(format!("uid{}", uniq()))
    .execute(&app.pool)
    .await
    .unwrap();

    // 프로필에 연결 목록 + 해제 버튼 노출
    let html = app.cget_text(&u.client, "/profile").await;
    assert!(html.contains("소셜 로그인 연결") && html.contains("kakao"), "연결 목록 표시");
    assert!(html.contains("/auth/kakao/unlink"), "해제 버튼");

    // 이메일 없는 계정의 마지막 연결 → 해제 거부
    let res = app.post_form(&u.client, "/auth/kakao/unlink", "/profile", &[]).await;
    assert_eq!(location(&res), "/profile?error=social_last");
    let (left,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM user_identities WHERE user_id = $1")
            .bind(uid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(left, 1, "연결이 남아 있어야 함");

    // 이메일을 등록하면(복구 수단 확보) 해제 가능
    ondol_core::sqlx::query("UPDATE users SET email = $2 WHERE id = $1")
        .bind(uid)
        .bind(format!("s{}@example.com", uniq()))
        .execute(&app.pool)
        .await
        .unwrap();
    let res2 = app.post_form(&u.client, "/auth/kakao/unlink", "/profile", &[]).await;
    assert_eq!(location(&res2), "/profile?msg=social_unlinked");
    let (left2,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM user_identities WHERE user_id = $1")
            .bind(uid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(left2, 0, "연결 해제됨");
}

/// D-147 회귀: 같은 이메일로 두 번 가입할 수 없다.
///
/// 이메일은 비밀번호 재설정·알림의 계정 식별자다. 예전에는 UNIQUE 도 중복 확인 코드도 없어
/// 한 주소로 계정을 무한히 만들 수 있었고, 재설정 메일이 어느 계정 것인지 모호했다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_email_registration_is_rejected() {
    let Some(app) = TestApp::spawn().await else { return };
    let email = format!("dup{}@example.com", uniq());

    assert!(app.register_with_email(&email).await, "첫 가입은 성공해야 한다");
    // 같은 주소(대소문자만 다르게) 재가입 → 거부
    assert!(
        !app.register_with_email(&email.to_uppercase()).await,
        "같은 이메일(대소문자 무시)로는 재가입할 수 없다"
    );

    let (n,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM users WHERE lower(email) = lower($1)")
            .bind(&email)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(n, 1, "계정이 하나만 남아야 한다");
}

/// 이메일은 선택 항목이다 — 빈 값으로는 여러 명이 가입할 수 있어야 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn empty_email_still_allows_multiple_signups() {
    let Some(app) = TestApp::spawn().await else { return };
    assert!(app.register_with_email("").await);
    assert!(app.register_with_email("").await, "빈 이메일은 유일성 대상이 아니다");
}

// ── 재인증 일반화 · 탈퇴 철회 (D-175) ──

/// 소셜 전용 계정(로컬 비밀번호 없음)은 **비밀번호 칸을 보지 않고** 소셜 재인증으로 탈퇴한다.
///
/// 예전에는 탈퇴 폼이 비밀번호만 받았고, 소셜 가입 회원에게는 무작위 비밀번호가 들어가 있어
/// 그들은 **탈퇴할 방법이 아예 없었다**. Apple 로그인이 들어오면 App Store 5.1.1(v)를 막는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn social_only_member_sees_reauth_instead_of_password_on_withdraw() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(&u.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    // 소셜 가입 회원의 상태를 만든다: 연결된 제공자 + 로컬 비밀번호 없음.
    ondol_core::sqlx::query(
        "INSERT INTO user_identities (user_id, provider, provider_uid) VALUES ($1, 'kakao', $2)",
    )
    .bind(uid)
    .bind(format!("uid{}", uniq()))
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query("UPDATE users SET password_set_at = NULL WHERE id = $1")
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();

    let html = app.cget_text(&u.client, "/profile").await;
    assert!(
        html.contains("/auth/kakao?purpose=reauth"),
        "소셜 재인증 버튼이 있어야 한다 — 없으면 이 회원은 탈퇴할 수단이 없다"
    );
    assert!(
        !html.contains(r#"<input type="password" name="password" required>"#),
        "가질 수 없는 비밀번호를 요구하면 안 된다"
    );

    // 재인증 표식 없이 소셜 증빙을 주장하면 거부된다 — 계정은 그대로.
    app.post_form(&u.client, "/profile/delete", "/profile", &[("method", "social")]).await;
    let (deleted,): (Option<chrono::DateTime<chrono::Utc>>,) =
        ondol_core::sqlx::query_as("SELECT deleted_at FROM users WHERE id = $1")
            .bind(uid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(deleted.is_none(), "소유 확인 없는 소셜 증빙으로는 계정이 지워지면 안 된다");
}

/// 탈퇴 유예 중 로그인은 **복구를 묻는다** — 조용히 되살리지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_during_grace_asks_before_restoring() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(&u.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    // 탈퇴(유예) 상태로 만든다
    ondol_core::sqlx::query("UPDATE users SET deleted_at = now() WHERE id = $1")
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();

    // 새 브라우저로 로그인 — 자격은 맞지만 로그인되지 않고 확인 화면으로 간다
    let c = new_client();
    let form = app.cget_text(&c, "/login").await;
    let csrf = extract_csrf(&form);
    let res = c
        .post(format!("{}/login", app.base))
        .form(&[
            ("username", u.username.as_str()),
            ("password", PW),
            ("csrf_token", csrf.as_str()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(location(&res), "/account/restore", "복구 의사를 먼저 물어야 한다");

    let (still_deleted,): (Option<chrono::DateTime<chrono::Utc>>,) =
        ondol_core::sqlx::query_as("SELECT deleted_at FROM users WHERE id = $1")
            .bind(uid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(
        still_deleted.is_some(),
        "묻기 전에 계정이 되살아나면 사용자가 누른 '삭제'가 삭제가 아니게 된다"
    );

    // 확인 화면에서 복구를 눌러야 비로소 되살아난다
    let page = app.cget_text(&c, "/account/restore").await;
    let csrf2 = extract_csrf(&page);
    c.post(format!("{}/account/restore", app.base))
        .form(&[("csrf_token", csrf2.as_str())])
        .send()
        .await
        .unwrap();
    let (restored,): (Option<chrono::DateTime<chrono::Utc>>,) =
        ondol_core::sqlx::query_as("SELECT deleted_at FROM users WHERE id = $1")
            .bind(uid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(restored.is_none(), "명시적 복구 후에는 되살아나야 한다");
}

/// 재인증 표식은 **소비 시점의 서버 상태**로 다시 검증된다 (D-176).
///
/// 표식을 세션에 넣어 두는 것만으로는 부족하다: 다른 기기에서 연결을 끊거나 비밀번호를 바꿔도
/// 이 세션의 표식이 살아 있으면, 이미 근거가 사라진 확인으로 계정을 지울 수 있다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reauth_ticket_dies_when_its_provider_is_unlinked() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(&u.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    // 소셜 전용 계정 + 이메일 있음(마지막 연결 해제 가드를 통과하려면 복구 수단이 필요하다)
    ondol_core::sqlx::query(
        "INSERT INTO user_identities (user_id, provider, provider_uid) VALUES ($1, 'kakao', $2)",
    )
    .bind(uid)
    .bind(format!("uid{}", uniq()))
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "UPDATE users SET password_set_at = NULL, email = $2 WHERE id = $1",
    )
    .bind(uid)
    .bind(format!("u{}@example.com", uniq()))
    .execute(&app.pool)
    .await
    .unwrap();

    // 연결을 끊는다 — 이 회원이 카카오로 받아 뒀을 재인증의 근거가 사라진다.
    let res = app.post_form(&u.client, "/auth/kakao/unlink", "/profile", &[]).await;
    assert_eq!(location(&res), "/profile?msg=social_unlinked");

    // 이제 소셜 증빙으로 탈퇴를 시도해도 계정은 남아야 한다.
    app.post_form(&u.client, "/profile/delete", "/profile", &[("method", "social")]).await;
    let (deleted,): (Option<chrono::DateTime<chrono::Utc>>,) =
        ondol_core::sqlx::query_as("SELECT deleted_at FROM users WHERE id = $1")
            .bind(uid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(
        deleted.is_none(),
        "연결이 끊긴 뒤에는 그 제공자로 받은 재인증이 통하면 안 된다"
    );
}

/// 재인증 표식이 묻는 "그 연결이 아직 있는가"는 **계정 식별자까지** 맞춰 찾아야 한다 (D-177).
///
/// 앞선 시도는 표식을 실제로 발급하지 않아 어떤 구현이든 통과하는 **silent-green** 이었다
/// (D-147). 그래서 조회를 영속 계층(`reauth_state`)으로 내리고 **그것을 직접** 검증한다 —
/// `provider` 만 비교하는 구현이면 마지막 단언이 깨진다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reauth_state_matches_the_exact_linked_account_not_just_the_provider() {
    use ondol_core::application::manage_member::MemberAccountRepository;

    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(&u.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let account_a = format!("kakao-A-{}", uniq());
    let account_b = format!("kakao-B-{}", uniq());

    let repo = ondol_core::application::manage_member::account_repository(app.state.db.clone());

    // 계정 A 를 연결한 상태 — A 로 받은 표식은 유효하다.
    ondol_core::sqlx::query(
        "INSERT INTO user_identities (user_id, provider, provider_uid) VALUES ($1, 'kakao', $2)",
    )
    .bind(uid)
    .bind(&account_a)
    .execute(&app.pool)
    .await
    .unwrap();
    let st = repo.reauth_state(uid, "kakao", &account_a).await.unwrap();
    assert!(st.identity_still_linked, "연결된 그 계정은 살아 있어야 한다");
    assert!(st.password_changed_at.is_some(), "가입 시 설정한 비밀번호 시각이 있어야 한다");

    // A 를 떼고 **같은 제공자의 다른 계정** B 를 붙인다.
    ondol_core::sqlx::query("DELETE FROM user_identities WHERE user_id = $1 AND provider_uid = $2")
        .bind(uid)
        .bind(&account_a)
        .execute(&app.pool)
        .await
        .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO user_identities (user_id, provider, provider_uid) VALUES ($1, 'kakao', $2)",
    )
    .bind(uid)
    .bind(&account_b)
    .execute(&app.pool)
    .await
    .unwrap();

    let st_b = repo.reauth_state(uid, "kakao", &account_b).await.unwrap();
    assert!(st_b.identity_still_linked, "새로 붙인 계정은 그 계정으로 확인하면 살아 있다");

    let st_a = repo.reauth_state(uid, "kakao", &account_a).await.unwrap();
    assert!(
        !st_a.identity_still_linked,
        "제공자만 같고 계정이 다르면 '그 연결'이 아니다 — provider 만 비교하면 여기서 통과해 버린다"
    );
}

/// 비밀번호 변경 시각은 표식 무효화의 근거다 — 다른 기기에서 바꿔도 이 값으로 잡힌다 (D-176).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reauth_state_reports_password_change_time() {
    use ondol_core::application::manage_member::MemberAccountRepository;

    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(&u.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let repo = ondol_core::application::manage_member::account_repository(app.state.db.clone());

    // 소셜 전용 계정처럼 비밀번호가 없으면 비교할 사건 자체가 없다.
    ondol_core::sqlx::query("UPDATE users SET password_set_at = NULL WHERE id = $1")
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    let st = repo.reauth_state(uid, "kakao", "any").await.unwrap();
    assert_eq!(st.password_changed_at, None);

    // 비밀번호를 설정하면 그 시각이 나온다 → 그보다 먼저 발급된 표식은 죽는다.
    ondol_core::sqlx::query("UPDATE users SET password_set_at = now() WHERE id = $1")
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    let st2 = repo.reauth_state(uid, "kakao", "any").await.unwrap();
    assert!(st2.password_changed_at.is_some(), "변경 시각을 보고해야 표식을 무효화할 수 있다");
}

// ── 가입 경로 (D-172) ──

/// 웹 가입은 채널·제공자·User-Agent 를 **그 순간에** 남긴다.
///
/// 가입 경로는 소급이 안 되는 데이터다 — 나중에 붙이면 그때까지 가입한 회원이 웹으로 왔는지
/// 앱으로 왔는지 영영 알 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn web_signup_records_its_provenance() {
    let Some(app) = TestApp::spawn().await else { return };

    // UA 를 **실제로 실어 보내** 서버가 그것을 읽는지 본다.
    // (기본 테스트 클라이언트는 User-Agent 를 보내지 않으므로 여기서는 직접 붙인다.)
    const UA: &str = "OndolTestAgent/9.9 (provenance)";
    let c = reqwest::Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(UA)
        .build()
        .unwrap();
    let username = format!("u{}", uniq());
    let html = app.cget_text(&c, "/register").await;
    let csrf = extract_csrf(&html);
    let captcha = solve_captcha(&html);
    let res = c
        .post(format!("{}/register", app.base))
        .form(&[
            ("csrf_token", csrf.as_str()),
            ("username", username.as_str()),
            ("password", PW),
            ("password2", PW),
            ("nickname", username.as_str()),
            ("email", ""),
            ("captcha", captcha.as_str()),
            ("agree_terms", "on"),
            ("agree_privacy", "on"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303, "가입 성공");

    #[derive(sqlx::FromRow)]
    struct Row {
        signup_channel: String,
        signup_provider: String,
        signup_user_agent: String,
        signup_client_id: Option<i64>,
    }
    let row: Row = ondol_core::sqlx::query_as::<_, Row>(
        "SELECT signup_channel, signup_provider, signup_user_agent, signup_client_id
           FROM users WHERE username = $1",
    )
    .bind(&username)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    assert_eq!(row.signup_channel, "web");
    assert_eq!(row.signup_provider, "local", "소셜을 거치지 않은 가입은 local 이다");
    assert_eq!(row.signup_user_agent, UA, "보낸 UA 를 그대로 남겨야 조사에 쓸 수 있다");
    assert_eq!(row.signup_client_id, None, "웹 가입은 클라이언트가 없다");
}

/// 관리자 회원 목록이 가입 경로로 걸러진다 — 기록만 하고 볼 수 없으면 없는 것과 같다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_member_list_filters_by_signup_channel() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    // 앱으로 가입한 회원을 하나 만든다(앱 로그인 경로는 아직 없으므로 상태를 직접 세운다).
    let app_user = app.register().await;
    let uid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(&app_user.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    ondol_core::sqlx::query("UPDATE users SET signup_channel = 'app' WHERE id = $1")
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();

    // **상세 링크**로 판정한다 — 검색어는 입력창에 그대로 되비치므로 아이디 문자열의 존재는
    // 목록에 있다는 뜻이 아니다(이 함정에 한 번 걸렸다).
    let row_link = format!("/admin/members/{uid}\"");
    let q = format!("/admin/members?q={}", app_user.username);

    let found = app.cget_text(&admin.client, &q).await;
    assert!(found.contains(&row_link), "검색으로는 목록에 나와야 한다");

    let wrong = app.cget_text(&admin.client, &format!("{q}&channel=web")).await;
    assert!(
        !wrong.contains(&row_link),
        "앱 가입자가 'web' 필터에 남으면 필터가 아무 일도 안 하는 것이다"
    );

    let right = app.cget_text(&admin.client, &format!("{q}&channel=app")).await;
    assert!(right.contains(&row_link), "맞는 채널에서는 보여야 한다");

    // 제공자 필터도 같은 방식으로 동작한다(이 회원은 local 이다).
    let by_provider = app.cget_text(&admin.client, &format!("{q}&provider=kakao")).await;
    assert!(!by_provider.contains(&row_link), "제공자가 다르면 걸러져야 한다");
}

// ── 로그인 잠금 카운터 공유 (D-179) ──

/// 두 인스턴스가 **같은 카운터를 본다** — 이것이 공유화의 전부다.
///
/// 인메모리였을 때는 인스턴스가 N 대면 공격자가 라운드로빈으로 **임계의 N 배**를 시도할 수
/// 있었다. 여기서는 같은 풀 위에 스로틀을 둘 만들어 서로 다른 인스턴스를 흉내 낸다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_throttle_is_shared_across_instances() {
    use ondol_core::domain::throttle::MAX_FAILS;
    use ondol_core::security::LoginThrottle;

    let Some(app) = TestApp::spawn().await else { return };
    let instance_a = LoginThrottle::new(app.pool.clone());
    let instance_b = LoginThrottle::new(app.pool.clone());
    let key = format!("203.0.113.7|victim{}", uniq());

    // 공격자가 두 인스턴스에 **번갈아** 시도한다.
    for i in 0..MAX_FAILS {
        assert!(
            !instance_a.is_locked(&key).await,
            "임계 전에는 잠기지 않는다 (i={i})"
        );
        if i % 2 == 0 {
            instance_a.note_failure(&key).await;
        } else {
            instance_b.note_failure(&key).await;
        }
    }

    assert!(
        instance_a.is_locked(&key).await,
        "A 에서 잠겨야 한다 — 실패는 두 인스턴스에 나뉘어 있었다"
    );
    assert!(
        instance_b.is_locked(&key).await,
        "B 에서도 잠겨야 한다 — 인메모리였다면 여기가 뚫린다"
    );

    // 성공하면 어느 인스턴스에서 풀든 모두에서 풀린다.
    instance_b.reset(&key).await;
    assert!(!instance_a.is_locked(&key).await);
    assert!(!instance_b.is_locked(&key).await);
}

/// 다른 키는 서로를 잠그지 않는다 — 아이디만으로 좁히면 남의 계정을 잠그는 DoS 가 된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_throttle_keys_are_independent() {
    use ondol_core::domain::throttle::MAX_FAILS;
    use ondol_core::security::LoginThrottle;

    let Some(app) = TestApp::spawn().await else { return };
    let t = LoginThrottle::new(app.pool.clone());
    let victim = format!("203.0.113.8|alice{}", uniq());
    let other_ip = victim.replace("203.0.113.8", "198.51.100.8");

    for _ in 0..MAX_FAILS {
        t.note_failure(&victim).await;
    }
    assert!(t.is_locked(&victim).await);
    assert!(!t.is_locked(&other_ip).await, "IP 가 다르면 별개 — 아니면 계정 하나를 통째로 잠글 수 있다");
}
