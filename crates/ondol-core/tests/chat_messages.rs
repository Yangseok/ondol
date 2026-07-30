//! 대화방 기능 — 메시지 통합 테스트 (§11-4 2-1/2-2/2-4/2-8/2-11, D-171).
//!
//! 여기서 확인하는 것은 **경합과 스키마가 함께 있어야만 드러나는 것들**이다:
//! 멱등키 재시도가 두 행을 만들지 않는가, 삭제가 자리를 남기는가, 열람 범위가 실제로 자르는가.

mod common;
use common::{new_client, uniq, TestApp};
use ondol_core::serde_json::{json, Value};

const SCOPES: &str = "message:read message:write";

async fn user_token(app: &TestApp, user_id: i64, scopes: &str) -> String {
    let client_id = format!("rbc_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,'',$2,$3,true)",
    )
    .bind(&client_id)
    .bind("메시지앱")
    .bind(scopes)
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
    .bind(scopes)
    .execute(&app.pool)
    .await
    .unwrap();
    token
}

async fn user_id_of(app: &TestApp, username: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

struct Room {
    owner: i64,
    owner_token: String,
    member: i64,
    member_token: String,
    id: i64,
}

async fn room(app: &TestApp) -> Room {
    let a = app.register().await;
    let b = app.register().await;
    let owner = user_id_of(app, &a.username).await;
    let member = user_id_of(app, &b.username).await;
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_conversations (kind, title, created_by) VALUES ('group','방',$1) RETURNING id",
    )
    .bind(owner)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    for (uid, role) in [(owner, "owner"), (member, "member")] {
        ondol_core::sqlx::query(
            "INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,$3)",
        )
        .bind(id)
        .bind(uid)
        .bind(role)
        .execute(&app.pool)
        .await
        .unwrap();
    }
    Room {
        owner,
        owner_token: user_token(app, owner, SCOPES).await,
        member,
        member_token: user_token(app, member, SCOPES).await,
        id,
    }
}

async fn send(app: &TestApp, token: &str, conv: i64, body: Value) -> reqwest::Response {
    new_client()
        .post(format!("{}/api/v1/chat/conversations/{conv}/messages", app.base))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap()
}

async fn messages(app: &TestApp, token: &str, conv: i64) -> Vec<Value> {
    let res = new_client()
        .get(format!("{}/api/v1/chat/conversations/{conv}/messages", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    body["data"].as_array().cloned().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_idempotency_key_never_creates_a_second_message() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    let key = uuid::Uuid::new_v4().to_string();
    let body = json!({ "content": "한 번만", "client_message_id": key });

    let first = send(&app, &r.owner_token, r.id, body.clone()).await;
    assert_eq!(first.status(), 201, "처음 보낸 것은 201");
    let created: Value = first.json().await.unwrap();
    let id = created["data"]["id"].as_i64().unwrap();

    // 재시도 — 오류도 새 메시지도 아니고 **기존 메시지**를 200 으로 돌려준다.
    let retry = send(&app, &r.owner_token, r.id, body).await;
    assert_eq!(retry.status(), 200, "재시도는 200(이미 보냈다)");
    let same: Value = retry.json().await.unwrap();
    assert_eq!(same["data"]["id"].as_i64(), Some(id), "같은 메시지여야 한다");

    let (n,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM chat_messages WHERE conversation_id = $1",
    )
    .bind(r.id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n, 1, "같은 말이 두 번 남으면 안 된다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn different_keys_are_different_messages() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    for _ in 0..2 {
        let res = send(
            &app,
            &r.owner_token,
            r.id,
            json!({ "content": "안녕", "client_message_id": uuid::Uuid::new_v4().to_string() }),
        )
        .await;
        assert_eq!(res.status(), 201);
    }
    assert_eq!(messages(&app, &r.owner_token, r.id).await.len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_with_neither_body_nor_attachment_is_refused() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    // 스키마는 0자를 허용하므로(첨부만 있는 메시지) 이 규칙은 **도메인**이 지킨다.
    let res = send(&app, &r.owner_token, r.id, json!({ "content": "   " })).await;
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "empty_content");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_attachment_only_message_goes_through() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;

    // 1단계: 업로드
    let part = reqwest::multipart::Part::bytes(b"fake-jpeg-bytes".to_vec()).file_name("a.jpg");
    let form = reqwest::multipart::Form::new().part("file", part);
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{}/attachments", app.base, r.id))
        .bearer_auth(&r.owner_token)
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201, "업로드는 메시지보다 먼저 존재한다");
    let up: Value = res.json().await.unwrap();
    let att_id = up["data"]["id"].as_i64().unwrap();
    assert!(up["data"]["message_id"].is_null(), "아직 어떤 메시지에도 붙지 않았다");

    // 2단계: 본문 없이 첨부만 전송
    let res = send(&app, &r.owner_token, r.id, json!({ "attachment_ids": [att_id] })).await;
    assert_eq!(res.status(), 201);
    let sent: Value = res.json().await.unwrap();
    let atts = sent["data"]["attachments"].as_array().unwrap();
    assert_eq!(atts.len(), 1, "첨부가 붙어야 한다: {sent}");
    assert_eq!(atts[0]["id"].as_i64(), Some(att_id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn you_cannot_attach_someone_elses_upload() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    let part = reqwest::multipart::Part::bytes(b"x".to_vec()).file_name("a.jpg");
    let form = reqwest::multipart::Form::new().part("file", part);
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{}/attachments", app.base, r.id))
        .bearer_auth(&r.member_token)
        .multipart(form)
        .send()
        .await
        .unwrap();
    let up: Value = res.json().await.unwrap();
    let att_id = up["data"]["id"].as_i64().unwrap();

    // 방장이 **멤버의 업로드**를 자기 메시지에 붙이려 한다 — 되면 남이 올린 파일을
    // 내 이름으로 보낼 수 있다.
    let res = send(&app, &r.owner_token, r.id, json!({ "content": "내 것", "attachment_ids": [att_id] })).await;
    assert_eq!(res.status(), 201, "메시지 자체는 성립한다(본문이 있다)");
    let sent: Value = res.json().await.unwrap();
    assert!(
        sent["data"]["attachments"].as_array().unwrap().is_empty(),
        "남의 업로드는 붙지 않아야 한다: {sent}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_executable_attachment_is_refused() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    // 첨부는 URL 로 열린다 — `.svg` 가 통과하면 그 대화를 보는 모든 사람에게 스크립트가 실행된다.
    let part = reqwest::multipart::Part::bytes(b"<svg onload=alert(1)>".to_vec()).file_name("x.svg");
    let form = reqwest::multipart::Form::new().part("file", part);
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{}/attachments", app.base, r.id))
        .bearer_auth(&r.owner_token)
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "bad_type");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_non_participant_cannot_upload_and_gets_404() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    let outsider = app.register().await;
    let oid = user_id_of(&app, &outsider.username).await;
    let token = user_token(&app, oid, SCOPES).await;

    let part = reqwest::multipart::Part::bytes(b"x".to_vec()).file_name("a.jpg");
    let form = reqwest::multipart::Form::new().part("file", part);
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{}/attachments", app.base, r.id))
        .bearer_auth(&token)
        .multipart(form)
        .send()
        .await
        .unwrap();
    // 대화의 존재를 알려 주지 않는다.
    assert_eq!(res.status(), 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_message_leaves_the_slot_and_empties_the_body() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    let res = send(&app, &r.owner_token, r.id, json!({ "content": "지울 말" })).await;
    let sent: Value = res.json().await.unwrap();
    let mid = sent["data"]["id"].as_i64().unwrap();

    let res = new_client()
        .delete(format!("{}/api/v1/chat/messages/{mid}", app.base))
        .bearer_auth(&r.owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let deleted: Value = res.json().await.unwrap();
    assert_eq!(deleted["data"]["content"], "", "본문은 비워서 내려보낸다");
    assert!(!deleted["data"]["deleted_at"].is_null());

    // **자리는 남는다** — 흔적 없이 사라지면 대화가 어긋난 것처럼 읽힌다.
    let list = messages(&app, &r.member_token, r.id).await;
    assert_eq!(list.len(), 1, "행이 남아야 한다");
    assert_eq!(list[0]["content"], "", "어떤 조회 경로로도 본문이 새지 않는다");
    assert_eq!(list[0]["deleted_by"].as_i64(), Some(r.owner));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_cannot_delete_someone_elses_message_but_the_owner_can() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    let res = send(&app, &r.member_token, r.id, json!({ "content": "멤버의 말" })).await;
    let sent: Value = res.json().await.unwrap();
    let mid = sent["data"]["id"].as_i64().unwrap();

    // 다른 멤버를 하나 더 넣어 "남의 메시지"를 지우려 하게 한다.
    let third = app.register().await;
    let tid = user_id_of(&app, &third.username).await;
    ondol_core::sqlx::query(
        "INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,'member')",
    )
    .bind(r.id)
    .bind(tid)
    .execute(&app.pool)
    .await
    .unwrap();
    let t3 = user_token(&app, tid, SCOPES).await;

    let res = new_client()
        .delete(format!("{}/api/v1/chat/messages/{mid}", app.base))
        .bearer_auth(&t3)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);

    // 방장은 지울 수 있다.
    let res = new_client()
        .delete(format!("{}/api/v1/chat/messages/{mid}", app.base))
        .bearer_auth(&r.owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_twice_keeps_the_first_record_of_who_did_it() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    let res = send(&app, &r.member_token, r.id, json!({ "content": "말" })).await;
    let sent: Value = res.json().await.unwrap();
    let mid = sent["data"]["id"].as_i64().unwrap();

    // 작성자가 먼저 지운다.
    assert_eq!(
        new_client()
            .delete(format!("{}/api/v1/chat/messages/{mid}", app.base))
            .bearer_auth(&r.member_token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    // 방장이 다시 지우려 한다 — 두 번째 삭제가 `deleted_by` 를 덮으면 기록이 사라진다.
    assert_eq!(
        new_client()
            .delete(format!("{}/api/v1/chat/messages/{mid}", app.base))
            .bearer_auth(&r.owner_token)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let (by,): (Option<i64>,) =
        ondol_core::sqlx::query_as("SELECT deleted_by FROM chat_messages WHERE id = $1")
            .bind(mid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(by, Some(r.member), "처음 지운 사람이 남아야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_in_someone_elses_conversation_answers_404_not_403() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    let res = send(&app, &r.owner_token, r.id, json!({ "content": "비밀" })).await;
    let sent: Value = res.json().await.unwrap();
    let mid = sent["data"]["id"].as_i64().unwrap();

    let outsider = app.register().await;
    let oid = user_id_of(&app, &outsider.username).await;
    let token = user_token(&app, oid, SCOPES).await;
    let res = new_client()
        .delete(format!("{}/api/v1/chat/messages/{mid}", app.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    // 403 이면 "그 메시지가 있다"를 알려 주는 것이다 — id 를 넣어 보며 존재를 알아낼 수 없어야 한다.
    assert_eq!(res.status(), 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn since_join_hides_what_happened_before_i_arrived() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    // 멤버가 들어오기 **전**의 메시지를 만든다(참여 시각을 미래로 밀어 흉내 낸다).
    send(&app, &r.owner_token, r.id, json!({ "content": "가입 전 대화" })).await;
    ondol_core::sqlx::query(
        "UPDATE chat_participants SET joined_at = now() + interval '1 minute'
          WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(r.id)
    .bind(r.member)
    .execute(&app.pool)
    .await
    .unwrap();

    // 정책이 `all` 이면 여전히 보인다 — 사적 그룹의 기본값이다.
    assert_eq!(messages(&app, &r.member_token, r.id).await.len(), 1);

    // `since_join` 으로 바꾸면 잘린다.
    ondol_core::sqlx::query(
        "UPDATE chat_conversations SET history_visibility = 'since_join' WHERE id = $1",
    )
    .bind(r.id)
    .execute(&app.pool)
    .await
    .unwrap();
    assert!(
        messages(&app, &r.member_token, r.id).await.is_empty(),
        "가입 전 메시지는 보이지 않아야 한다"
    );
    // 방장은 처음부터 있었으므로 그대로 보인다.
    assert_eq!(messages(&app, &r.owner_token, r.id).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sending_too_fast_is_refused_but_a_retry_is_not_counted() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    // 창을 채운다(20건/10초). 카운터는 별도 저장소가 아니라 **메시지 그 자체**다.
    for i in 0..ondol_core::domain::chat::RATE_BURST.limit {
        let res = send(&app, &r.owner_token, r.id, json!({ "content": format!("{i}") })).await;
        assert_eq!(res.status(), 201, "{i}번째는 통과해야 한다");
    }
    let res = send(&app, &r.owner_token, r.id, json!({ "content": "하나 더" })).await;
    assert_eq!(res.status(), 429);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "rate_limited");

    // **재시도는 세지 않는다** — 멱등키가 있으면 이미 보낸 것을 다시 받는 것일 수 있고,
    // 그것을 도배로 세면 재시도가 잠금을 유발한다.
    let res = send(
        &app,
        &r.owner_token,
        r.id,
        json!({ "content": "재시도", "client_message_id": uuid::Uuid::new_v4().to_string() }),
    )
    .await;
    assert_eq!(res.status(), 201, "멱등키가 있는 전송은 창에 걸리지 않는다");

    // 다른 사람은 영향받지 않는다 — 창은 발신자별이다.
    let res = send(&app, &r.member_token, r.id, json!({ "content": "저는 처음" })).await;
    assert_eq!(res.status(), 201);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_message_keeps_its_attachments_row_but_not_its_body() {
    let Some(app) = TestApp::spawn().await else { return };
    let r = room(&app).await;
    let part = reqwest::multipart::Part::bytes(b"x".to_vec()).file_name("a.jpg");
    let form = reqwest::multipart::Form::new().part("file", part);
    let up: Value = new_client()
        .post(format!("{}/api/v1/chat/conversations/{}/attachments", app.base, r.id))
        .bearer_auth(&r.owner_token)
        .multipart(form)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let att_id = up["data"]["id"].as_i64().unwrap();
    let sent: Value = send(&app, &r.owner_token, r.id, json!({ "content": "사진", "attachment_ids": [att_id] }))
        .await
        .json()
        .await
        .unwrap();
    let mid = sent["data"]["id"].as_i64().unwrap();

    new_client()
        .delete(format!("{}/api/v1/chat/messages/{mid}", app.base))
        .bearer_auth(&r.owner_token)
        .send()
        .await
        .unwrap();

    // 첨부 행은 남는다(소프트 삭제이므로 CASCADE 가 돌지 않는다) — 신고 스냅샷과 같은 이유다.
    let (n,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_attachments WHERE message_id = $1")
            .bind(mid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(n, 1);
    let list = messages(&app, &r.owner_token, r.id).await;
    assert_eq!(list[0]["content"], "", "본문은 비어 있다");
}
