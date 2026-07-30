//! 신고·차단 통합 테스트 (§11-3, D-171).
//!
//! 여기서 확인하는 핵심은 **스냅샷이 원본보다 오래 사는가**다. 그것이 이 기능의 존재 이유이고,
//! 단위 테스트로는(가짜 리포지토리라) 확인할 수 없다 — 실제 삭제가 실제 JSONB 를 건드리지
//! 않는지는 스키마와 함께 돌려 봐야 안다.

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
    .bind("조정앱")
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

/// 두 사람이 참여한 대화 + 메시지 몇 건. 신고 대상 메시지 id 를 함께 돌려준다.
struct Scene {
    me: i64,
    my_token: String,
    peer: i64,
    peer_token: String,
    conversation: i64,
    /// 가해자(peer)가 보낸 가운데 메시지
    target_message: i64,
}

async fn scene(app: &TestApp) -> Scene {
    let a = app.register().await;
    let b = app.register().await;
    let me = user_id_of(app, &a.username).await;
    let peer = user_id_of(app, &b.username).await;
    let my_token = user_token(app, me, SCOPES).await;
    let peer_token = user_token(app, peer, SCOPES).await;

    let (conversation,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_conversations (kind, title, created_by, direct_key)
         VALUES ('group', '테스트', $1, NULL) RETURNING id",
    )
    .bind(me)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    for (uid, role) in [(me, "owner"), (peer, "member")] {
        ondol_core::sqlx::query(
            "INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,$3)",
        )
        .bind(conversation)
        .bind(uid)
        .bind(role)
        .execute(&app.pool)
        .await
        .unwrap();
    }
    // 앞뒤 맥락이 있는 메시지 다섯 건 — 가운데(3번째)를 신고한다.
    let mut ids = Vec::new();
    for i in 1..=5 {
        let sender = if i == 3 { peer } else { me };
        let (id,): (i64,) = ondol_core::sqlx::query_as(
            "INSERT INTO chat_messages (conversation_id, sender_id, content) VALUES ($1,$2,$3) RETURNING id",
        )
        .bind(conversation)
        .bind(sender)
        .bind(format!("메시지 {i}"))
        .fetch_one(&app.pool)
        .await
        .unwrap();
        ids.push(id);
    }
    Scene { me, my_token, peer, peer_token, conversation, target_message: ids[2] }
}

async fn report(app: &TestApp, token: &str, body: Value) -> reqwest::Response {
    new_client()
        .post(format!("{}/api/v1/chat/reports", app.base))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_snapshot_outlives_the_original_message() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;

    let res = report(&app, &s.my_token, json!({ "message_id": s.target_message, "reason": "abuse" })).await;
    assert_eq!(res.status(), 200, "신고가 접수되어야 한다");

    // **원본을 지운다** — 가해자가 신고 직후 하는 바로 그 행동이다.
    ondol_core::sqlx::query("DELETE FROM chat_messages WHERE conversation_id = $1")
        .bind(s.conversation)
        .execute(&app.pool)
        .await
        .unwrap();

    // 신고와 스냅샷은 남아 있어야 한다. `message_id` 에 FK 가 있으면 여기서 신고가 함께 지워진다.
    let (snapshot, mid): (Value, Option<i64>) = ondol_core::sqlx::query_as(
        "SELECT snapshot, message_id FROM chat_reports WHERE reporter_id = $1",
    )
    .bind(s.me)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(mid, Some(s.target_message), "원본 삭제가 신고를 지우면 안 된다");

    let rows = snapshot.as_array().expect("스냅샷은 배열");
    assert_eq!(rows.len(), 5, "대상 ± 앞뒤가 박제돼야 한다: {snapshot}");
    assert!(
        rows.iter().any(|m| m["target"] == true && m["id"] == s.target_message),
        "대상 메시지가 표시돼야 한다: {snapshot}"
    );
    // 본문이 **값으로** 남아야 한다 — 참조였다면 원본 삭제와 함께 비었을 것이다.
    assert!(
        rows.iter().all(|m| m["content"].as_str().is_some_and(|c| c.starts_with("메시지"))),
        "본문이 사본으로 남아야 한다: {snapshot}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_decides_who_was_reported_ignoring_the_request_body() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    // 클라이언트가 **엉뚱한 사람**을 지목해 보낸다 — 믿으면 남을 신고할 수 있다.
    let res = report(
        &app,
        &s.my_token,
        json!({ "message_id": s.target_message, "reason": "spam", "reported_user_id": 999_999 }),
    )
    .await;
    assert_eq!(res.status(), 200);

    let (reported,): (Option<i64>,) =
        ondol_core::sqlx::query_as("SELECT reported_user_id FROM chat_reports WHERE reporter_id = $1")
            .bind(s.me)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(reported, Some(s.peer), "메시지의 실제 작성자여야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_non_participant_gets_404_not_403() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let outsider = app.register().await;
    let oid = user_id_of(&app, &outsider.username).await;
    let token = user_token(&app, oid, SCOPES).await;

    let res = report(&app, &token, json!({ "message_id": s.target_message, "reason": "spam" })).await;
    // 남의 대화를 신고하면 그 **사본이 관리자에게 전달된다** — 참여 확인 없이 열면 열람 수단이 된다.
    // 403 이면 "그 대화가 존재한다"를 알려 주는 것이므로 404 다.
    assert_eq!(res.status(), 404);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_found");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn you_cannot_report_your_own_message() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    // 1번 메시지는 내가 보낸 것이다.
    let (mine,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT id FROM chat_messages WHERE conversation_id = $1 AND sender_id = $2 ORDER BY id LIMIT 1",
    )
    .bind(s.conversation)
    .bind(s.me)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let res = report(&app, &s.my_token, json!({ "message_id": mine, "reason": "spam" })).await;
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_reportable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_reason_is_refused_by_the_schema_and_the_domain_alike() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let res = report(&app, &s.my_token, json!({ "message_id": s.target_message, "reason": "없는사유" })).await;
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unknown_reason");

    // 도메인이 막지만 DB 도 막는다 — 경로가 늘어도 사유 집합은 유지되어야 한다.
    let direct = ondol_core::sqlx::query(
        "INSERT INTO chat_reports (reporter_id, reason, snapshot) VALUES ($1, 'made_up', '[]'::jsonb)",
    )
    .bind(s.me)
    .execute(&app.pool)
    .await;
    assert!(direct.is_err(), "CHECK 제약이 모르는 사유를 막아야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reporting_the_same_message_twice_is_a_conflict() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let body = json!({ "message_id": s.target_message, "reason": "spam" });
    assert_eq!(report(&app, &s.my_token, body.clone()).await.status(), 200);

    // 조용히 성공시키면 사용자는 두 번째 신고가 접수된 줄 알고, 관리자 큐에는 하나만 있다.
    let res = report(&app, &s.my_token, body).await;
    assert_eq!(res.status(), 409);
    let err: Value = res.json().await.unwrap();
    assert_eq!(err["error"]["code"], "already_reported");

    let (n,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_reports WHERE reporter_id = $1")
            .bind(s.me)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_people_may_report_the_same_message() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    // 중복 방지는 (신고자, 메시지) 쌍이다 — 사람마다 막으면 여러 피해자의 신고가 하나로 뭉개진다.
    assert_eq!(
        report(&app, &s.my_token, json!({ "message_id": s.target_message, "reason": "spam" }))
            .await
            .status(),
        200
    );
    // 가해자 본인은 자기 메시지를 신고할 수 없으므로, 제3자를 넣는다.
    let third = app.register().await;
    let tid = user_id_of(&app, &third.username).await;
    ondol_core::sqlx::query(
        "INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,'member')",
    )
    .bind(s.conversation)
    .bind(tid)
    .execute(&app.pool)
    .await
    .unwrap();
    let t3 = user_token(&app, tid, SCOPES).await;
    assert_eq!(
        report(&app, &t3, json!({ "message_id": s.target_message, "reason": "abuse" }))
            .await
            .status(),
        200
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_level_report_takes_the_latest_messages_as_context() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let res = report(&app, &s.my_token, json!({ "conversation_id": s.conversation, "reason": "other" })).await;
    assert_eq!(res.status(), 200);

    let (snapshot, reported): (Value, Option<i64>) = ondol_core::sqlx::query_as(
        "SELECT snapshot, reported_user_id FROM chat_reports WHERE reporter_id = $1",
    )
    .bind(s.me)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(reported.is_none(), "메시지를 지목하지 않았으므로 대상 회원도 없다");
    let rows = snapshot.as_array().unwrap();
    assert_eq!(rows.len(), 5, "최근 메시지가 맥락이 된다");
    // 관리자 화면이 시간순으로 읽는다 — DESC 로 뽑았으면 되돌려야 한다.
    let ids: Vec<i64> = rows.iter().map(|m| m["id"].as_i64().unwrap()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "시간순이어야 한다: {ids:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocking_a_friend_ends_the_friendship() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    // 먼저 친구가 된다.
    let key = ondol_core::domain::chat::pair_key(s.me, s.peer);
    ondol_core::sqlx::query(
        "INSERT INTO chat_friends (requester_id, addressee_id, pair_key, status, responded_at)
         VALUES ($1,$2,$3,'accepted', now())",
    )
    .bind(s.me)
    .bind(s.peer)
    .bind(&key)
    .execute(&app.pool)
    .await
    .unwrap();

    let res = new_client()
        .post(format!("{}/api/v1/chat/blocks", app.base))
        .bearer_auth(&s.my_token)
        .json(&json!({ "user_id": s.peer }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    // 남겨 두면 "친구인데 메시지가 안 보이는" 모순이 화면에 남는다.
    let (friends,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_friends WHERE pair_key = $1")
            .bind(&key)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(friends, 0, "차단은 친구 관계를 해제한다");

    // 차단 목록에 나타난다.
    let res = new_client()
        .get(format!("{}/api/v1/chat/blocks", app.base))
        .bearer_auth(&s.my_token)
        .send()
        .await
        .unwrap();
    let body: Value = res.json().await.unwrap();
    let rows = body["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["user"]["id"], s.peer);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_blocked_side_never_learns_of_it() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    new_client()
        .post(format!("{}/api/v1/chat/blocks", app.base))
        .bearer_auth(&s.my_token)
        .json(&json!({ "user_id": s.peer }))
        .send()
        .await
        .unwrap();

    // 차단당한 쪽의 목록은 비어 있다 — 드러내면 우회 계정을 만드는 신호가 된다.
    let res = new_client()
        .get(format!("{}/api/v1/chat/blocks", app.base))
        .bearer_auth(&s.peer_token)
        .send()
        .await
        .unwrap();
    let body: Value = res.json().await.unwrap();
    assert!(
        body["data"].as_array().unwrap().is_empty(),
        "나를 차단한 사람은 보이지 않아야 한다: {body}"
    );

    // 알림도 만들지 않는다.
    let (n,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM notifications WHERE user_id = $1")
            .bind(s.peer)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(n, 0, "차단은 통지하지 않는다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unblocking_is_idempotent_and_does_not_restore_the_friendship() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let key = ondol_core::domain::chat::pair_key(s.me, s.peer);
    ondol_core::sqlx::query(
        "INSERT INTO chat_friends (requester_id, addressee_id, pair_key, status, responded_at)
         VALUES ($1,$2,$3,'accepted', now())",
    )
    .bind(s.me)
    .bind(s.peer)
    .bind(&key)
    .execute(&app.pool)
    .await
    .unwrap();
    new_client()
        .post(format!("{}/api/v1/chat/blocks", app.base))
        .bearer_auth(&s.my_token)
        .json(&json!({ "user_id": s.peer }))
        .send()
        .await
        .unwrap();

    let unblock = || {
        let base = app.base.clone();
        let token = s.my_token.clone();
        let peer = s.peer;
        async move {
            new_client()
                .delete(format!("{base}/api/v1/chat/blocks/{peer}"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .status()
        }
    };
    assert_eq!(unblock().await, 200);
    // 두 번 눌렀거나 다른 기기에서 이미 해제한 경우 — 404 면 화면이 "실패"를 그린다.
    assert_eq!(unblock().await, 200, "멱등해야 한다");

    // **친구 관계는 되살아나지 않는다** — 의도하지 않은 관계 부활이 더 나쁘다.
    let (friends,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_friends WHERE pair_key = $1")
            .bind(&key)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(friends, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn you_cannot_block_yourself() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let res = new_client()
        .post(format!("{}/api/v1/chat/blocks", app.base))
        .bearer_auth(&s.my_token)
        .json(&json!({ "user_id": s.me }))
        .send()
        .await
        .unwrap();
    // 막지 않으면 자기 메시지가 자기 화면에서 접힌다.
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "cannot_block_self");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_token_can_list_blocks_but_not_create_them() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let read_only = user_token(&app, s.me, "message:read").await;

    assert_eq!(
        new_client()
            .get(format!("{}/api/v1/chat/blocks", app.base))
            .bearer_auth(&read_only)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let res = new_client()
        .post(format!("{}/api/v1/chat/blocks", app.base))
        .bearer_auth(&read_only)
        .json(&json!({ "user_id": s.peer }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}
