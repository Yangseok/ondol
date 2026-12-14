//! 이메일 변경 확인 대기 (D-306) — 새 주소는 확인 링크를 눌러야 실제 email 이 된다.
//!
//! 확인 메일 본문은 테스트에서 읽을 수 없다(LogMailer 는 본문을 남기지 않고, DB 에는 sha256 만 있다).
//! 그래서 대기 토큰의 해시를 **테스트가 아는 원본의 해시**로 바꿔 끼운 뒤 그 원본으로 링크를 연다 —
//! 저장 형식(sha256 hex)과 링크 처리 경로는 실제와 같다.

mod common;
use common::{location, uniq, TestApp, User, PW};

async fn set_email(app: &TestApp, username: &str, email: &str) {
    ondol_core::sqlx::query("UPDATE users SET email = $1 WHERE username = $2")
        .bind(email)
        .bind(username)
        .execute(&app.pool)
        .await
        .unwrap();
}

async fn email_of(app: &TestApp, username: &str) -> (String, bool) {
    ondol_core::sqlx::query_as("SELECT email, email_verified FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

/// 프로필 폼으로 이메일을 바꾼다 (닉네임은 그대로).
async fn request_change(app: &TestApp, u: &User, email: &str) -> String {
    let res = app
        .post_form(
            &u.client,
            "/profile",
            "/profile",
            &[
                ("nickname", u.nickname.as_str()),
                ("email", email),
                ("current_password", PW),
                ("new_password", ""),
                ("new_password2", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 200);
    res.text().await.unwrap()
}

/// 대기 토큰을 테스트가 아는 원본으로 바꿔 끼우고 원본을 돌려준다.
async fn known_token(app: &TestApp, username: &str) -> String {
    let raw = format!("t{}", uniq());
    let n = ondol_core::sqlx::query(
        "UPDATE email_tokens SET token = encode(sha256(convert_to($1, 'UTF8')), 'hex')
          WHERE user_id = (SELECT id FROM users WHERE username = $2) AND new_email IS NOT NULL AND NOT used",
    )
    .bind(&raw)
    .bind(username)
    .execute(&app.pool)
    .await
    .unwrap()
    .rows_affected();
    assert_eq!(n, 1, "대기 토큰은 하나뿐");
    raw
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_email_waits_for_confirmation_then_replaces_old_one() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let old = format!("{}@old.example", u.username);
    let new = format!("{}@new.example", u.username);
    set_email(&app, &u.username, &old).await;

    let page = request_change(&app, &u, &new).await;
    assert!(page.contains("확인 메일을 보냈습니다"), "대기 안내");
    assert_eq!(email_of(&app, &u.username).await, (old.clone(), true), "확인 전에는 기존 이메일·인증 상태 그대로");

    // 프로필에 대기 표시 + 다시 보내기/취소
    let page = app.cget_text(&u.client, "/profile").await;
    assert!(page.contains(&format!("확인 대기 중: {new}")), "대기 표시");
    assert!(page.contains("/profile/email/resend") && page.contains("/profile/email/cancel"));

    // 가입 인증 경로로는 변경 토큰을 쓸 수 없다
    let raw = known_token(&app, &u.username).await;
    let html = app.get_text(&format!("/verify-email?token={raw}")).await;
    assert!(html.contains("유효하지 않거나"), "가입 인증 경로는 변경 토큰을 거부");
    assert_eq!(email_of(&app, &u.username).await.0, old);

    // 본인 세션에서 링크 → 바뀌고 프로필로
    let res = app.cget(&u.client, &format!("/profile/email/confirm?token={raw}")).await;
    assert_eq!(location(&res), "/profile?msg=email_changed");
    assert_eq!(email_of(&app, &u.username).await, (new.clone(), true));
    assert!(!app.cget_text(&u.client, "/profile").await.contains("확인 대기 중"), "대기 해제");

    // 같은 링크 두 번은 안 된다
    let html = app.get_text(&format!("/profile/email/confirm?token={raw}")).await;
    assert!(html.contains("이메일 변경 링크가 유효하지 않거나"), "재사용 거부");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn taken_email_is_rejected_at_request_and_at_confirmation() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let b_mail = format!("{}@b.example", b.username);
    set_email(&app, &b.username, &b_mail).await;

    // 요청 시점: 대소문자만 다른 남의 주소도 거부, 대기도 만들지 않는다
    let page = request_change(&app, &a, &b_mail.to_uppercase()).await;
    assert!(page.contains("다른 회원이 이미 사용 중인 이메일"), "중복 거부");
    let (pending,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM email_tokens WHERE user_id = (SELECT id FROM users WHERE username=$1) AND new_email IS NOT NULL",
    )
    .bind(&a.username)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(pending, 0);

    // 확인 시점: 요청 땐 비어 있던 주소를 그 사이 B 가 가져갔다 → 링크를 눌러도 바뀌지 않는다
    let free = format!("{}@race.example", a.username);
    request_change(&app, &a, &free).await;
    let raw = known_token(&app, &a.username).await;
    set_email(&app, &b.username, &free).await;
    let html = app.get_text(&format!("/profile/email/confirm?token={raw}")).await;
    assert!(html.contains("그 사이 다른 계정이"), "확인 시점 재검사");
    assert_eq!(email_of(&app, &a.username).await.0, "", "A 의 이메일은 그대로(빈 값)");

    // 형식이 틀린 주소
    let page = request_change(&app, &a, "not-an-email").await;
    assert!(page.contains("올바른 이메일 주소"), "형식 거부");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pending_change_can_be_cancelled_resend_is_throttled_and_links_expire() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let new = format!("{}@p.example", u.username);
    request_change(&app, &u, &new).await;

    // 방금 보냈으므로 다시 보내기는 1분 뒤
    let res = app.post_form(&u.client, "/profile/email/resend", "/profile", &[]).await;
    assert_eq!(location(&res), "/profile?error=email_wait");
    // 1분 지난 것으로 만들면 다시 보낸다(새 토큰 — 앞 링크는 무효)
    let old_raw = known_token(&app, &u.username).await;
    ondol_core::sqlx::query("UPDATE email_tokens SET created_at = now() - interval '2 minutes' WHERE new_email = $1")
        .bind(&new)
        .execute(&app.pool)
        .await
        .unwrap();
    let res = app.post_form(&u.client, "/profile/email/resend", "/profile", &[]).await;
    assert_eq!(location(&res), "/profile?msg=email_resent");
    let html = app.get_text(&format!("/profile/email/confirm?token={old_raw}")).await;
    assert!(html.contains("이메일 변경 링크가 유효하지 않거나"), "다시 보내면 앞 링크는 무효");

    // 만료된 링크
    let raw = known_token(&app, &u.username).await;
    ondol_core::sqlx::query("UPDATE email_tokens SET expires_at = now() - interval '1 second' WHERE new_email = $1")
        .bind(&new)
        .execute(&app.pool)
        .await
        .unwrap();
    let html = app.get_text(&format!("/profile/email/confirm?token={raw}")).await;
    assert!(html.contains("이메일 변경 링크가 유효하지 않거나"), "만료");
    assert_eq!(email_of(&app, &u.username).await.0, "");

    // 취소
    request_change(&app, &u, &new).await;
    let raw = known_token(&app, &u.username).await;
    let res = app.post_form(&u.client, "/profile/email/cancel", "/profile", &[]).await;
    assert_eq!(location(&res), "/profile?msg=email_cancelled");
    let html = app.get_text(&format!("/profile/email/confirm?token={raw}")).await;
    assert!(html.contains("이메일 변경 링크가 유효하지 않거나"), "취소하면 링크도 무효");
    let res = app.post_form(&u.client, "/profile/email/resend", "/profile", &[]).await;
    assert_eq!(location(&res), "/profile?error=email_no_pending");
}

/// 비우기는 바로 반영된다 — 빈 이메일은 userinfo 에서 빠지므로 사칭 수단이 아니다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clearing_email_applies_immediately() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    set_email(&app, &u.username, &format!("{}@c.example", u.username)).await;
    request_change(&app, &u, "").await;
    assert_eq!(email_of(&app, &u.username).await.0, "");
}

/// 관리자 경로 (D-306): 남의 이메일은 즉시 바꾸고 감사 로그를 남긴다. 자기 이메일은 못 바꾼다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_changes_member_email_immediately_but_not_their_own() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let m = app.register().await;
    let mid = app.user_id(&m.username).await;
    let aid = app.user_id(&admin.username).await;

    // 회원이 걸어 둔 대기는 관리자 변경으로 사라진다
    request_change(&app, &m, &format!("{}@pending.example", m.username)).await;
    let fixed = format!("{}@admin.example", m.username);
    let res = app
        .post_form(&admin.client, &format!("/admin/members/{mid}"), &format!("/admin/members/{mid}"), &[
            ("nickname", m.nickname.as_str()),
            ("email", fixed.as_str()),
        ])
        .await;
    assert_eq!(location(&res), format!("/admin/members/{mid}"));
    assert_eq!(email_of(&app, &m.username).await, (fixed.clone(), true));
    let (pending,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM email_tokens WHERE user_id = $1 AND new_email IS NOT NULL")
            .bind(mid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(pending, 0, "관리자 변경 뒤 회원의 옛 대기 링크는 무효");
    let (cnt,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM admin_audit_log WHERE action = 'member_email_change' AND target_id = $1 AND actor_id = $2",
    )
    .bind(mid)
    .bind(aid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(cnt, 1, "감사 로그");

    // 자기 이메일은 관리 화면에서 못 바꾼다
    let res = app
        .post_form(&admin.client, &format!("/admin/members/{aid}"), &format!("/admin/members/{aid}"), &[
            ("nickname", admin.nickname.as_str()),
            ("email", format!("{}@self.example", admin.username).as_str()),
        ])
        .await;
    assert_eq!(location(&res), format!("/admin/members/{aid}?error=email_self"));
    assert_eq!(email_of(&app, &admin.username).await.0, "");
}
