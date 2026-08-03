//! 채팅 푸시 발송 워커 통합 테스트 (§5-E, D-137, M5).
//!
//! Expo 실 발송(네트워크 왕복)은 여기서 검증하지 않는다 — 웹훅 전송 워커와 같은 취급이다
//! (자동 테스트로 닫히지 않는 구간). 대신 이 워커가 **네트워크를 부르기 전에** 옳게 걸러내는가
//! (안읽음·뮤트·삭제·탈퇴 발신자)와, 그 경로들에서 실제로 네트워크를 부르지 않고
//! `delivered`로 끝나는가를 확인한다.

mod common;
use common::{new_client, uniq, TestApp};

const SCOPES: &str = "message:read message:write";

async fn insert_user(app: &TestApp) -> i64 {
    let name = format!("push{}", uniq());
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO users (username, password_hash, nickname) VALUES ($1, 'x', $1) RETURNING id",
    )
    .bind(&name)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    id
}

async fn user_token(app: &TestApp, user_id: i64) -> String {
    let client_id = format!("rbc_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,'',$2,$3,true)",
    )
    .bind(&client_id)
    .bind("푸시앱")
    .bind(SCOPES)
    .execute(&app.pool)
    .await
    .unwrap();
    let (cdb,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM api_clients WHERE client_id=$1")
        .bind(&client_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let token = format!("rbt_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_tokens(token_hash, client_id, user_id, scopes, expires_at)
         VALUES($1,$2,$3,$4, now() + interval '1 hour')",
    )
    .bind(ondol_core::handlers::api::sha256_hex(&token))
    .bind(cdb)
    .bind(user_id)
    .bind(SCOPES)
    .execute(&app.pool)
    .await
    .unwrap();
    token
}

/// 대화 하나 + 참여자들. 반환값은 conversation_id.
async fn conversation(app: &TestApp, participants: &[(i64, &str)]) -> i64 {
    let (cid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_conversations (kind, title, created_by) VALUES ('group', '푸시테스트', $1) RETURNING id",
    )
    .bind(participants[0].0)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    for (uid, role) in participants {
        ondol_core::sqlx::query("INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,$3)")
            .bind(cid)
            .bind(uid)
            .bind(role)
            .execute(&app.pool)
            .await
            .unwrap();
    }
    cid
}

async fn insert_message(app: &TestApp, cid: i64, sender: Option<i64>, content: &str, deleted: bool) -> i64 {
    let (mid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_messages (conversation_id, sender_id, content, deleted_at)
         VALUES ($1, $2, $3, CASE WHEN $4 THEN now() ELSE NULL END) RETURNING id",
    )
    .bind(cid)
    .bind(sender)
    .bind(content)
    .bind(deleted)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    mid
}

async fn set_last_read(app: &TestApp, cid: i64, uid: i64, last_read: i64) {
    ondol_core::sqlx::query(
        "UPDATE chat_participants SET last_read_message_id = $3 WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(cid)
    .bind(uid)
    .bind(last_read)
    .execute(&app.pool)
    .await
    .unwrap();
}

async fn mute(app: &TestApp, cid: i64, uid: i64, until_secs_from_now: i64) {
    ondol_core::sqlx::query(
        "UPDATE chat_participants SET muted_until = now() + ($3 || ' seconds')::interval
         WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(cid)
    .bind(uid)
    .bind(until_secs_from_now.to_string())
    .execute(&app.pool)
    .await
    .unwrap();
}

async fn register_push_token(app: &TestApp, uid: i64) -> String {
    let token = format!("ExponentPushToken[{}]", uniq());
    ondol_core::sqlx::query("INSERT INTO chat_push_tokens (user_id, token) VALUES ($1, $2)")
        .bind(uid)
        .bind(&token)
        .execute(&app.pool)
        .await
        .unwrap();
    token
}

async fn delivery_status(app: &TestApp, message_id: i64) -> String {
    let (status,): (String,) =
        ondol_core::sqlx::query_as("SELECT status FROM chat_push_deliveries WHERE message_id = $1")
            .bind(message_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    status
}

async fn delivery_id_of(app: &TestApp, message_id: i64) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM chat_push_deliveries WHERE message_id = $1")
        .bind(message_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

/// 메시지 전송 API가 큐에 실제로 한 행을 적재하는가(배선 확인) — 발송 자체는 다른 테스트가 본다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sending_a_message_enqueues_a_push_delivery() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let owner_id = {
        let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
            .bind(&a.username)
            .fetch_one(&app.pool)
            .await
            .unwrap();
        id
    };
    let member_id = insert_user(&app).await;
    let cid = conversation(&app, &[(owner_id, "owner"), (member_id, "member")]).await;
    let token = user_token(&app, owner_id).await;

    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{cid}/messages", app.base))
        .bearer_auth(&token)
        .json(&ondol_core::serde_json::json!({ "content": "안녕하세요" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let body: ondol_core::serde_json::Value = res.json().await.unwrap();
    let message_id = body["data"]["id"].as_i64().unwrap();

    assert_eq!(delivery_status(&app, message_id).await, "pending");
}

/// 이미 삭제된 메시지는 보낼 본문이 없다 — 네트워크를 부르지 않고 바로 완료 처리해야 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleted_message_is_marked_delivered_without_calling_out() {
    let Some(app) = TestApp::spawn().await else { return };
    let sender = insert_user(&app).await;
    let other = insert_user(&app).await;
    let cid = conversation(&app, &[(sender, "owner"), (other, "member")]).await;
    // 안읽음+토큰까지 다 갖췄어도 삭제됐으면 걸러져야 한다(네트워크를 부르면 이 테스트는 타임아웃/에러로 실패한다).
    register_push_token(&app, other).await;
    let mid = insert_message(&app, cid, Some(sender), "지워질 메시지", true).await;
    ondol_core::chat_push::enqueue(&app.pool, mid).await.unwrap();
    let delivery_id = delivery_id_of(&app, mid).await;

    // 다른 병렬 테스트가 대기열에 적재한 무관한 행이 몰려 있어도(§공용 테스트 DB) 이 배송
    // 하나만 콕 집어 처리한다 — `deliver_pending`의 LIMIT 20 배치 선택과는 독립적으로 검증.
    ondol_core::chat_push::deliver_one_delivery(&app.state, &app.state.http, delivery_id).await;

    assert_eq!(delivery_status(&app, mid).await, "delivered");
}

/// 탈퇴한 발신자(sender_id NULL)는 알림에 붙일 이름이 없다 — 조용히 완료 처리한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn message_with_no_sender_is_marked_delivered_without_calling_out() {
    let Some(app) = TestApp::spawn().await else { return };
    let other = insert_user(&app).await;
    let cid = conversation(&app, &[(other, "owner")]).await;
    register_push_token(&app, other).await;
    let mid = insert_message(&app, cid, None, "탈퇴한 사람의 메시지", false).await;
    ondol_core::chat_push::enqueue(&app.pool, mid).await.unwrap();
    let delivery_id = delivery_id_of(&app, mid).await;

    ondol_core::chat_push::deliver_one_delivery(&app.state, &app.state.http, delivery_id).await;

    assert_eq!(delivery_status(&app, mid).await, "delivered");
}

/// 안읽은 참여자가 있어도 등록된 기기가 없으면 보낼 곳이 없다 — 네트워크를 부르지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recipient_without_a_push_token_is_marked_delivered_without_calling_out() {
    let Some(app) = TestApp::spawn().await else { return };
    let sender = insert_user(&app).await;
    let other = insert_user(&app).await; // 토큰 등록 안 함
    let cid = conversation(&app, &[(sender, "owner"), (other, "member")]).await;
    let mid = insert_message(&app, cid, Some(sender), "본문", false).await;
    ondol_core::chat_push::enqueue(&app.pool, mid).await.unwrap();
    let delivery_id = delivery_id_of(&app, mid).await;

    ondol_core::chat_push::deliver_one_delivery(&app.state, &app.state.http, delivery_id).await;

    assert_eq!(delivery_status(&app, mid).await, "delivered");
}

/// 수신자 계산의 실제 DB 판정 — 발신자 본인·이미 읽은 사람·뮤트한 사람은 제외되고,
/// 안읽었고 알림이 켜진 사람의 토큰만 돌아와야 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recipients_with_tokens_filters_sender_read_and_muted() {
    let Some(app) = TestApp::spawn().await else { return };
    let sender = insert_user(&app).await;
    let already_read = insert_user(&app).await;
    let muted = insert_user(&app).await;
    let eligible = insert_user(&app).await;
    let cid = conversation(
        &app,
        &[(sender, "owner"), (already_read, "member"), (muted, "member"), (eligible, "member")],
    )
    .await;

    let sender_token = register_push_token(&app, sender).await;
    let _already_read_token = register_push_token(&app, already_read).await;
    let _muted_token = register_push_token(&app, muted).await;
    let eligible_token = register_push_token(&app, eligible).await;

    let mid = insert_message(&app, cid, Some(sender), "본문", false).await;
    set_last_read(&app, cid, already_read, mid).await; // 이미 읽음
    mute(&app, cid, muted, 3600).await; // 1시간 뮤트

    let recipients = ondol_core::chat_push::recipients_with_tokens(&app.state, cid, mid, sender)
        .await
        .unwrap();
    let tokens: Vec<String> = recipients.into_iter().map(|(_, t)| t).collect();

    assert!(tokens.contains(&eligible_token), "안읽었고 알림이 켜진 사람은 포함돼야 한다");
    assert!(!tokens.contains(&sender_token), "발신자 본인은 제외돼야 한다");
    assert_eq!(tokens.len(), 1, "이미 읽은 사람과 뮤트한 사람은 제외돼야 한다");
}
