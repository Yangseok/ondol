//! 친구 API 통합 테스트 (§11-2, D-171) — 승인제·방향·유예·경합.
//!
//! 판정 규칙은 `domain::chat` 단위 테스트가, 적용 순서는 `application::friends` 가짜 리포지토리
//! 테스트가 지킨다. 여기서 확인하는 것은 **그것이 실제 스키마와 HTTP 경로를 통과해도 그대로인가**다.
//!
//! 특히 중요한 것: 관계가 **행 하나**이므로 방향 해석(`outgoing`)이 SQL 에 있다.
//! 그 계산이 틀리면 요청함에 내가 보낸 요청이 섞여 보이고, 그건 단위 테스트로는 잡히지 않는다.

mod common;
use common::{new_client, uniq, TestApp};
use ondol_core::serde_json::{json, Value};

const SCOPES: &str = "message:read message:write";

/// 사용자 위임 토큰을 직접 만든다 (chat.rs 와 같은 방식).
async fn user_token(app: &TestApp, user_id: i64, scopes: &str) -> String {
    let client_id = format!("rbc_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,'',$2,$3,true)",
    )
    .bind(&client_id)
    .bind("친구앱")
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

/// 회원 둘을 만들고 각자의 토큰을 돌려준다.
async fn two_members(app: &TestApp) -> ((i64, String), (i64, String)) {
    let a = app.register().await;
    let b = app.register().await;
    let ida = user_id_of(app, &a.username).await;
    let idb = user_id_of(app, &b.username).await;
    let ta = user_token(app, ida, SCOPES).await;
    let tb = user_token(app, idb, SCOPES).await;
    ((ida, ta), (idb, tb))
}

async fn user_id_of(app: &TestApp, username: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

async fn request(app: &TestApp, token: &str, target: i64) -> String {
    let res = new_client()
        .post(format!("{}/api/v1/chat/friends", app.base))
        .bearer_auth(token)
        .json(&json!({ "user_id": target }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "요청 결과는 오류가 아니라 값이다");
    let body: Value = res.json().await.unwrap();
    body["data"]["outcome"].as_str().unwrap().to_string()
}

async fn list(app: &TestApp, token: &str, status: &str) -> Vec<Value> {
    let res = new_client()
        .get(format!("{}/api/v1/chat/friends?status={status}", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    body["data"].as_array().cloned().unwrap_or_default()
}

async fn respond(app: &TestApp, token: &str, target: i64, action: &str) -> reqwest::StatusCode {
    new_client()
        .post(format!("{}/api/v1/chat/friends/{target}/{action}", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_lands_in_the_receivers_inbox_not_the_senders() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;

    assert_eq!(request(&app, &ta, idb).await, "requested");

    // 보낸 쪽에서는 `outgoing`, 받은 쪽에서는 `incoming` 이다.
    // 방향 계산이 틀리면 요청함에 내가 보낸 요청이 섞여 보인다.
    let mine_out = list(&app, &ta, "outgoing").await;
    assert_eq!(mine_out.len(), 1, "보낸 요청함에 있어야 한다");
    assert_eq!(mine_out[0]["user"]["id"], idb);
    assert_eq!(mine_out[0]["outgoing"], true);

    assert!(list(&app, &ta, "incoming").await.is_empty(), "내 요청이 내 받은함에 오면 안 된다");

    let theirs_in = list(&app, &tb, "incoming").await;
    assert_eq!(theirs_in.len(), 1);
    assert_eq!(theirs_in[0]["user"]["id"], ida);
    assert_eq!(theirs_in[0]["outgoing"], false, "받은 쪽에서는 outgoing 이 아니다");

    // 배지 숫자는 목록과 **같은 조건**이어야 한다 — 어긋나면 배지에 1인데 요청함이 빈다.
    let res = new_client()
        .get(format!("{}/api/v1/chat/friends/pending_count", app.base))
        .bearer_auth(&tb)
        .send()
        .await
        .unwrap();
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["data"]["pending"], 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn crossing_requests_settle_on_the_spot_with_a_single_row() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;

    assert_eq!(request(&app, &ta, idb).await, "requested");
    // B 가 A 에게 요청 — 이미 A→B 요청이 있으므로 즉시 성립해야 한다.
    // 아니면 서로 요청해 놓고 둘 다 상대의 수락을 기다린다.
    assert_eq!(request(&app, &tb, ida).await, "accepted");

    // **행이 하나여야 한다** — 두 행이면 한쪽은 친구이고 한쪽은 아닌 상태가 만들어진다.
    let (rows,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM chat_friends WHERE pair_key = $1",
    )
    .bind(ondol_core::domain::chat::pair_key(ida, idb))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(rows, 1, "관계는 행 하나다");

    // 양쪽 모두에게 친구로 보인다.
    assert_eq!(list(&app, &ta, "accepted").await.len(), 1);
    assert_eq!(list(&app, &tb, "accepted").await.len(), 1);
    // 그리고 요청함은 비어 있다 — 성립했으므로 응답할 것이 없다.
    assert!(list(&app, &tb, "incoming").await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_receiver_can_accept() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;
    request(&app, &ta, idb).await;

    // 보낸 사람이 자기 요청을 수락 — 되면 상대의 동의 없이 친구가 되고 승인제가 무의미해진다.
    assert_eq!(respond(&app, &ta, idb, "accept").await, 409);
    assert!(list(&app, &ta, "accepted").await.is_empty(), "친구가 되지 않아야 한다");

    // 받은 사람이 수락 — 성립한다.
    assert_eq!(respond(&app, &tb, ida, "accept").await, 200);
    assert_eq!(list(&app, &ta, "accepted").await.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_single_rejection_lets_you_ask_again_right_away() {
    // D-226: 실수로 한 번 거절했을 수도 있다 — 곧장 7일을 막으면 사용자는 자기가 뭘
    // 잘못했는지도 모른 채 갇힌다. 연속 3번(FRIEND_REJECT_STRIKES) 전까지는 유예가 없다.
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;
    request(&app, &ta, idb).await;
    assert_eq!(respond(&app, &tb, ida, "reject").await, 200);

    assert_eq!(request(&app, &ta, idb).await, "requested");
    let inbox = list(&app, &tb, "incoming").await;
    assert_eq!(inbox.len(), 1, "받은함에 다시 나타나야 한다");
    // 되살릴 때 `responded_at` 을 비운다 — 남아 있으면 새 요청이 옛 응답 시각으로 판정된다.
    assert!(inbox[0]["responded_at"].is_null(), "실제 값: {}", inbox[0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_consecutive_rejections_trigger_the_cooldown() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;

    // 1번째: 거절 → 곧장 재요청 가능.
    request(&app, &ta, idb).await;
    assert_eq!(respond(&app, &tb, ida, "reject").await, 200);
    assert_eq!(request(&app, &ta, idb).await, "requested");

    // 2번째: 거절 → 아직도 곧장 재요청 가능(연속 2번은 "패턴"이 아니다).
    assert_eq!(respond(&app, &tb, ida, "reject").await, 200);
    assert_eq!(request(&app, &ta, idb).await, "requested");

    // 3번째: 거절 → 이제부터 진짜로 막힌다. 행을 지웠다면 즉시 재요청이 가능해
    // 거절이 무의미해진다.
    assert_eq!(respond(&app, &tb, ida, "reject").await, 200);
    assert_eq!(request(&app, &ta, idb).await, "rejected_recently");

    // 유예를 인위적으로 지나게 한다(시간을 기다릴 수는 없다).
    ondol_core::sqlx::query(
        "UPDATE chat_friends SET responded_at = now() - interval '8 days' WHERE pair_key = $1",
    )
    .bind(ondol_core::domain::chat::pair_key(ida, idb))
    .execute(&app.pool)
    .await
    .unwrap();

    // 유예가 지나면 다시 요청할 수 있고, **실제로 pending 이 되어야 한다** —
    // "요청됨"이라고 답하고 아무 일도 일어나지 않으면 사용자는 영원히 기다린다.
    assert_eq!(request(&app, &ta, idb).await, "requested");
    let inbox = list(&app, &tb, "incoming").await;
    assert_eq!(inbox.len(), 1, "받은함에 다시 나타나야 한다");
    assert!(inbox[0]["responded_at"].is_null(), "실제 값: {}", inbox[0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rejecting_side_may_ask_without_waiting() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;
    request(&app, &ta, idb).await;
    respond(&app, &tb, ida, "reject").await;

    // 거절한 쪽(B)이 먼저 요청하는 경우 — 마음이 바뀐 것이므로 유예가 없다.
    assert_eq!(request(&app, &tb, ida).await, "requested");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unfriending_deletes_the_row_and_is_idempotent() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;
    request(&app, &ta, idb).await;
    respond(&app, &tb, ida, "accept").await;
    assert_eq!(list(&app, &ta, "accepted").await.len(), 1);

    let del = |token: String| {
        let base = app.base.clone();
        async move {
            new_client()
                .delete(format!("{base}/api/v1/chat/friends/{idb}"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .status()
        }
    };
    assert_eq!(del(ta.clone()).await, 200);
    assert!(list(&app, &ta, "accepted").await.is_empty());
    assert!(list(&app, &tb, "accepted").await.is_empty(), "양쪽에서 사라진다");

    // 두 번 눌렀거나 다른 기기에서 이미 끊은 경우 — 404 를 주면 화면이 "실패"를 그리는데
    // 실제로는 이미 친구가 아니다.
    assert_eq!(del(ta.clone()).await, 200, "멱등해야 한다");

    // 거절과 달리 **행이 남지 않는다** — 다시 친구가 되는 것을 막을 이유가 없다.
    assert_eq!(request(&app, &ta, idb).await, "requested");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_block_stops_a_friend_request_in_both_directions() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;
    // B 가 A 를 차단한다. 차단한 쪽만 막으면 **차단당한 쪽이 계속 말을 걸 수 있다.**
    ondol_core::sqlx::query("INSERT INTO chat_blocks (blocker_id, blocked_id) VALUES ($1, $2)")
        .bind(idb)
        .bind(ida)
        .execute(&app.pool)
        .await
        .unwrap();

    assert_eq!(request(&app, &ta, idb).await, "blocked", "차단당한 쪽도 막힌다");
    assert_eq!(request(&app, &tb, ida).await, "blocked", "차단한 쪽도 막힌다");

    // 아무 행도 만들어지지 않았다 — 차단이면 쓰지 않는다.
    let (rows,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_friends WHERE pair_key = $1")
            .bind(ondol_core::domain::chat::pair_key(ida, idb))
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_member_answers_exactly_like_a_blocked_one() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((_ida, ta), (_idb, _tb)) = two_members(&app).await;
    // 구분해 답하면 id 를 하나씩 넣어 보며 **회원의 존재 여부**를 알아낼 수 있다.
    assert_eq!(request(&app, &ta, 999_999_999).await, "blocked");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn you_cannot_befriend_yourself_and_the_database_agrees() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), _) = two_members(&app).await;
    assert_eq!(request(&app, &ta, ida).await, "self");

    // 도메인이 막지만 DB 도 막는다 — 경로가 늘어도 유지되어야 하는 불변식이다.
    let key = ondol_core::domain::chat::pair_key(ida, ida);
    let res = ondol_core::sqlx::query(
        "INSERT INTO chat_friends (requester_id, addressee_id, pair_key) VALUES ($1, $1, $2)",
    )
    .bind(ida)
    .bind(&key)
    .execute(&app.pool)
    .await;
    assert!(res.is_err(), "CHECK 제약이 자기 자신 관계를 막아야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resending_the_same_request_does_not_create_a_second_row() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, _tb)) = two_members(&app).await;
    assert_eq!(request(&app, &ta, idb).await, "requested");
    assert_eq!(request(&app, &ta, idb).await, "requested", "멱등");

    let (rows,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_friends WHERE pair_key = $1")
            .bind(ondol_core::domain::chat::pair_key(ida, idb))
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn already_friends_is_reported_separately_from_a_fresh_acceptance() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;
    request(&app, &ta, idb).await;
    respond(&app, &tb, ida, "accept").await;
    // 둘 다 성공이지만 화면 문구가 다르다 — 방금 친구가 된 것과 원래 친구였던 것.
    assert_eq!(request(&app, &ta, idb).await, "already_friends");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_token_cannot_send_a_friend_request() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let ida = user_id_of(&app, &a.username).await;
    let idb = user_id_of(&app, &b.username).await;
    let read_only = user_token(&app, ida, "message:read").await;

    let res = new_client()
        .post(format!("{}/api/v1/chat/friends", app.base))
        .bearer_auth(&read_only)
        .json(&json!({ "user_id": idb }))
        .send()
        .await
        .unwrap();
    // 요청은 상대에게 알림이 가는 행위다 — 읽기 토큰으로 남에게 알림을 보낼 수 있으면
    // 스코프 구분의 뜻이 없어진다.
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "forbidden_scope");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_token_without_a_user_has_no_friends_to_speak_of() {
    let Some(app) = TestApp::spawn().await else { return };
    let client_id = format!("rbc_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes) VALUES($1,'',$2,$3)",
    )
    .bind(&client_id)
    .bind("앱토큰")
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
         VALUES($1,$2,NULL,$3, now() + interval '1 hour')",
    )
    .bind(ondol_core::handlers::api::sha256_hex(&token))
    .bind(cdb)
    .bind(SCOPES)
    .execute(&app.pool)
    .await
    .unwrap();

    let res = new_client()
        .get(format!("{}/api/v1/chat/friends", app.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "user_token_required");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_filter_shows_my_friends_not_someone_elses_requests() {
    let Some(app) = TestApp::spawn().await else { return };
    let ((ida, ta), (idb, tb)) = two_members(&app).await;
    request(&app, &ta, idb).await;
    respond(&app, &tb, ida, "accept").await;

    // 목록 조회가 400 으로 죽는 것보다 낫고, 잘못된 값으로 요청함이 열리는 일도 없어야 한다.
    let rows = list(&app, &ta, "없는값").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["status"], "accepted");
}
