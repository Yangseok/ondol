//! 초대 링크 웹 랜딩 통합 테스트 (§11-5, D-215) — `GET /chat/invite/{code}`.
//!
//! 이 화면은 `handlers/api/public/invites.rs::invite_url`이 만드는 **사람이 읽는 주소**의
//! 목적지다. API 미리보기(`/api/v1/chat/invites/{code}`)는 앱 전용 토큰이 있어야 하지만,
//! 여기는 문자·메신저로 링크만 받은 사람도 브라우저로 그냥 열 수 있어야 한다(로그인 불필요).

mod common;
use common::{new_client, uniq, TestApp};

async fn conversation(app: &TestApp, owner: i64, title: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_conversations (kind, title, created_by) VALUES ('group',$1,$2) RETURNING id",
    )
    .bind(title)
    .bind(owner)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query("INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,'owner')")
        .bind(id)
        .bind(owner)
        .execute(&app.pool)
        .await
        .unwrap();
    id
}

async fn invite(app: &TestApp, conv: i64, owner: i64, expires_in_days: i64, revoked: bool) -> String {
    let code = format!("code{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO chat_invites (conversation_id, code, created_by, expires_at, revoked_at)
         VALUES ($1, $2, $3, now() + ($4 || ' days')::interval, CASE WHEN $5 THEN now() ELSE NULL END)",
    )
    .bind(conv)
    .bind(&code)
    .bind(owner)
    .bind(expires_in_days.to_string())
    .bind(revoked)
    .execute(&app.pool)
    .await
    .unwrap();
    code
}

async fn user_id_of(app: &TestApp, username: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_usable_invite_shows_the_conversation_and_an_app_deep_link() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = app.register().await;
    let owner_id = user_id_of(&app, &owner.username).await;
    let conv = conversation(&app, owner_id, "초대웹테스트방").await;
    let code = invite(&app, conv, owner_id, 7, false).await;

    let res = new_client().get(format!("{}/chat/invite/{code}", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 200);
    let html = res.text().await.unwrap();
    assert!(html.contains("초대웹테스트방"), "대화명이 보여야 한다: {html}");
    assert!(html.contains(&format!("ondolchat://invite/{code}")), "앱 딥링크가 있어야 한다: {html}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_invite_shows_unusable_instead_of_a_join_link() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = app.register().await;
    let owner_id = user_id_of(&app, &owner.username).await;
    let conv = conversation(&app, owner_id, "폐기된초대방").await;
    let code = invite(&app, conv, owner_id, 7, true).await;

    let res = new_client().get(format!("{}/chat/invite/{code}", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 200, "폐기돼도 페이지 자체는 뜬다");
    let html = res.text().await.unwrap();
    assert!(html.contains("폐기된초대방"), "대화명은 여전히 보여야 한다(만료·폐기와 무관): {html}");
    assert!(!html.contains("ondolchat://invite/"), "쓸 수 없는 링크는 앱 열기 버튼을 주면 안 된다: {html}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_code_is_a_friendly_404_not_a_blank_one() {
    let Some(app) = TestApp::spawn().await else { return };
    let res = new_client()
        .get(format!("{}/chat/invite/{}", app.base, uniq()))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
    let html = res.text().await.unwrap();
    assert!(html.contains("초대"), "존재하지 않는 코드도 안내 문구가 있는 페이지를 줘야 한다: {html}");
}
