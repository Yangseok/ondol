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

// ───────────────────── 관리자 신고 큐 (§16-2, D-171 스냅샷 위에 배선) ─────────────────────

async fn report_and_get_id(app: &TestApp, s: &Scene) -> i64 {
    let res = report(app, &s.my_token, json!({ "message_id": s.target_message, "reason": "abuse" })).await;
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    body["data"]["id"].as_i64().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_lists_and_views_the_report_snapshot() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let rid = report_and_get_id(&app, &s).await;

    let admin = app.register_admin().await;
    let list_html = app.cget_text(&admin.client, "/admin/chat/reports").await;
    assert!(list_html.contains("abuse"), "목록에 신고 사유가 보여야 한다");

    let detail_html = app.cget_text(&admin.client, &format!("/admin/chat/reports/{rid}")).await;
    assert!(detail_html.contains("메시지 3"), "신고 대상 메시지 본문이 스냅샷에 보여야 한다: {detail_html}");
    assert!(detail_html.contains("메시지 1"), "앞뒤 맥락도 함께 보여야 한다");
    // 대화 전체가 아니라 신고 시점 스냅샷(5건)만 — 그 이상은 새지 않는다.
    assert!(!detail_html.contains("메시지 6"), "박제되지 않은 메시지가 새면 안 된다");
    // 신고 상세에서 그 대화의 첨부 파일 관리로도 넘어갈 수 있어야 한다.
    assert!(
        detail_html.contains(&format!("/admin/uploads?tab=chat&conversation_id={}", s.conversation)),
        "신고 상세에 첨부 파일 관리 링크가 있어야 한다: {detail_html}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resolving_as_spam_records_a_moderation_label_and_an_audit_entry() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let rid = report_and_get_id(&app, &s).await;
    let admin = app.register_admin().await;

    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/chat/reports/{rid}/resolve"),
            &format!("/admin/chat/reports/{rid}"),
            &[("verdict", "spam")],
        )
        .await;
    assert_eq!(res.status(), 303);

    let (status, handled_by): (String, Option<i64>) =
        ondol_core::sqlx::query_as("SELECT status, handled_by FROM chat_reports WHERE id = $1")
            .bind(rid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(status, "actioned");
    let admin_id = user_id_of(&app, &admin.username).await;
    assert_eq!(handled_by, Some(admin_id));

    // 학습 라벨(D-136) — 대상 메시지 본문이 조정 이벤트로 남는다.
    let (action, body): (String, String) = ondol_core::sqlx::query_as(
        "SELECT action, body FROM moderation_events WHERE target_kind = 'chat_message' AND target_id = $1",
    )
    .bind(s.target_message)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(action, "report_spam");
    assert_eq!(body, "메시지 3", "신고 대상 그 메시지의 본문이어야 한다");

    // 스냅샷 열람 조작이라 누가 처리했는지 감사 로그에 남아야 한다.
    let (audit_action,): (String,) = ondol_core::sqlx::query_as(
        "SELECT action FROM admin_audit_log WHERE target_kind = 'chat_report' AND target_id = $1",
    )
    .bind(rid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(audit_action, "chat_report_resolve");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dismissing_a_report_does_not_create_a_spam_label() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let rid = report_and_get_id(&app, &s).await;
    let admin = app.register_admin().await;

    app.post_form(
        &admin.client,
        &format!("/admin/chat/reports/{rid}/resolve"),
        &format!("/admin/chat/reports/{rid}"),
        &[("verdict", "dismiss")],
    )
    .await;

    let (status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM chat_reports WHERE id = $1")
        .bind(rid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(status, "dismissed");

    let (n,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM moderation_events WHERE target_kind = 'chat_message' AND target_id = $1",
    )
    .bind(s.target_message)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n, 0, "기각은 부정 라벨을 남기지 않는다");
}

/// 재제출은 라벨을 두 번 남기지 않는다 — 관리자가 같은 화면에서 실수로 두 번 눌러도 안전.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resolving_an_already_handled_report_is_a_noop() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let rid = report_and_get_id(&app, &s).await;
    let admin = app.register_admin().await;

    // 두 번째 제출 시점엔 이미 처리돼 화면에서 처리 폼 자체가 사라진다(status != open) —
    // 그래서 토큰은 한 번만 받아 재사용한다(세션 토큰이라 재사용 가능, D-016).
    let token = app.csrf(&admin.client, &format!("/admin/chat/reports/{rid}")).await;
    for _ in 0..2 {
        admin
            .client
            .post(format!("{}/admin/chat/reports/{rid}/resolve", app.base))
            .form(&[("csrf_token", token.as_str()), ("verdict", "spam")])
            .send()
            .await
            .unwrap();
    }

    let (n,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM moderation_events WHERE target_kind = 'chat_message' AND target_id = $1",
    )
    .bind(s.target_message)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n, 1, "두 번째 제출은 이미 처리된 신고라 무시돼야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_member_cannot_view_or_resolve_chat_reports() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let rid = report_and_get_id(&app, &s).await;

    let plain = app.register().await;
    let list_html = app.cget_text(&plain.client, "/admin/chat/reports").await;
    assert!(!list_html.contains("abuse"), "권한 없으면 신고 목록 미노출");

    app.post_form(
        &plain.client,
        &format!("/admin/chat/reports/{rid}/resolve"),
        "/",
        &[("verdict", "spam")],
    )
    .await;
    let (status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM chat_reports WHERE id = $1")
        .bind(rid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(status, "open", "권한 없는 처리 시도는 무시되어 open 유지");
}

// ───────────────────── D-136 연결: 스팸 판정 → 신고 큐 자동 등재 (§16-2) ─────────────────────
//
// 실제 판정 경로(`classify_method=hashing|embedding|llm`)는 모델 로딩·외부 프리셋이 필요해
// 결정적인 통합 테스트로 재현하기 어렵다 — 이 저장소의 게시판 판정(`classify_and_record`)도
// 같은 이유로 라이브 경로는 테스트하지 않고, 판정 자체는 `domain::classify` 단위 테스트가
// 지킨다. 여기서 확인하는 것은 그 둘레다: 기본(off)일 때 아무 일도 안 일어나는가, 그리고
// 시스템이 등재한 신고(사람 신고자가 없는)를 관리자 화면이 실제로 보여주는가.

/// 기본값(`classify_method=off`)에서는 전송이 신고 큐를 조용히 건드리지 않아야 한다 —
/// Phase 0 의 "기본은 기록만, 그마저도 꺼져 있으면 아무 일도 없다"는 전제.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sending_a_message_does_not_auto_report_when_classification_is_off() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;

    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{}/messages", app.base, s.conversation))
        .bearer_auth(&s.my_token)
        .json(&json!({ "content": "평범한 메시지" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let body: Value = res.json().await.unwrap();
    let mid = body["data"]["id"].as_i64().unwrap();

    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_reports WHERE message_id = $1")
        .bind(mid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 0, "classify_method=off 이면 신고가 자동 등재되면 안 된다");
}

/// 관리자 큐는 **사람 신고자가 없는** 시스템 등재 신고도 보여줘야 한다 — `reporter_id`가
/// NULL 이라고 목록/상세에서 그 행이 사라지면(원래 INNER JOIN 이었다면 그랬을 것이다)
/// 자동 등재 기능 자체가 있으나 마나가 된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_queue_shows_a_system_flagged_report_with_no_human_reporter() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;

    // `flag_chat_message`(D-136 연결)가 실제로 만드는 행과 같은 모양 — 사람 신고와 유일하게
    // 다른 점은 reporter_id 가 없다는 것.
    let snapshot = json!([{
        "id": s.target_message, "sender_id": s.peer, "sender_name": "피신고자",
        "content": "메시지 3", "created_at": "2026-01-01T00:00:00Z", "target": true
    }]);
    let (rid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_reports (reporter_id, reported_user_id, conversation_id, message_id, reason, detail, snapshot)
         VALUES (NULL, $1, $2, $3, 'spam', 'hashing score=0.90', $4) RETURNING id",
    )
    .bind(s.peer)
    .bind(s.conversation)
    .bind(s.target_message)
    .bind(snapshot)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let admin = app.register_admin().await;
    let list_html = app.cget_text(&admin.client, "/admin/chat/reports").await;
    assert!(list_html.contains("시스템(AI 판정)"), "사람 신고자가 없으면 시스템으로 표시: {list_html}");

    let detail_html = app.cget_text(&admin.client, &format!("/admin/chat/reports/{rid}")).await;
    assert!(detail_html.contains("시스템(AI 판정)"), "상세에서도 동일: {detail_html}");
    assert!(detail_html.contains("메시지 3"), "스냅샷 내용도 그대로 렌더돼야 한다");

    // 처리도 사람 신고와 같은 경로로 동작해야 한다.
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/chat/reports/{rid}/resolve"),
            &format!("/admin/chat/reports/{rid}"),
            &[("verdict", "spam")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM chat_reports WHERE id = $1")
        .bind(rid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(status, "actioned");
}

// ───────────────────── 관리자 채팅 내역 열람 (D-213, D-198 번복) ─────────────────────
//
// D-198 은 "관리자는 대화 전체를 열람하지 않는다"를 프라이버시 경계로 세웠었다. D-213 이 그
// 경계를 뒤집었으므로, 신고 스냅샷과 달리 여기서는 **신고되지 않은 메시지까지 전부** 보여야
// 한다 — 그것이 신고 스냅샷과의 차이점이자 이 기능의 존재 이유다.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_views_the_full_conversation_beyond_the_report_snapshot() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let admin = app.register_admin().await;

    let list_html = app.cget_text(&admin.client, "/admin/chat/conversations").await;
    assert!(list_html.contains("테스트"), "목록에 대화 제목이 보여야 한다: {list_html}");

    let detail_html =
        app.cget_text(&admin.client, &format!("/admin/chat/conversations/{}", s.conversation)).await;
    // 신고 스냅샷(§16-2)은 신고 대상 구간만 보여주지만, 여기는 대화 전체다 — 다섯 건 모두 보여야 한다.
    for i in 1..=5 {
        assert!(detail_html.contains(&format!("메시지 {i}")), "메시지 {i}가 보여야 한다: {detail_html}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_message_shows_blank_content_even_in_the_full_view() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    // 대화의 첫 메시지("메시지 1")를 소프트 삭제(§11-4 2-2)한다.
    let (deleted_id,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT id FROM chat_messages WHERE conversation_id = $1 ORDER BY id LIMIT 1",
    )
    .bind(s.conversation)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query("UPDATE chat_messages SET deleted_at = now(), deleted_by = $2 WHERE id = $1")
        .bind(deleted_id)
        .bind(s.me)
        .execute(&app.pool)
        .await
        .unwrap();

    let admin = app.register_admin().await;
    let detail_html =
        app.cget_text(&admin.client, &format!("/admin/chat/conversations/{}", s.conversation)).await;
    assert!(!detail_html.contains("메시지 1"), "삭제된 메시지의 본문은 새면 안 된다: {detail_html}");
    assert!(detail_html.contains("삭제된 메시지입니다"), "삭제 표식이 보여야 한다");
    // 삭제되지 않은 메시지는 그대로 보인다 — 대화 맥락은 남아야 한다(D-199).
    assert!(detail_html.contains("메시지 2"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn viewing_a_conversation_is_recorded_in_the_audit_log() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    let admin = app.register_admin().await;

    app.cget_text(&admin.client, &format!("/admin/chat/conversations/{}", s.conversation)).await;

    let (action,): (String,) = ondol_core::sqlx::query_as(
        "SELECT action FROM admin_audit_log WHERE target_kind = 'chat_conversation' AND target_id = $1",
    )
    .bind(s.conversation)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(action, "chat_conversation_view", "되돌린 프라이버시 경계라 열람 자체가 남아야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_conversation_detail_shows_the_avatar_and_links_to_filtered_uploads_and_reports() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    ondol_core::sqlx::query("UPDATE chat_conversations SET avatar = $2 WHERE id = $1")
        .bind(s.conversation)
        .bind("/uploads/chat/avatar/room.jpg")
        .execute(&app.pool)
        .await
        .unwrap();

    let admin = app.register_admin().await;
    let detail_html =
        app.cget_text(&admin.client, &format!("/admin/chat/conversations/{}", s.conversation)).await;
    // Tera 자동 이스케이프가 속성값의 `/`를 `&#x2F;`로 바꾸므로 슬래시 없는 고유 부분만 확인한다.
    assert!(detail_html.contains("avatar-lg") && detail_html.contains("room.jpg"), "대화 아바타가 보여야 한다: {detail_html}");
    assert!(
        detail_html.contains(&format!("/admin/uploads?tab=chat&conversation_id={}", s.conversation)),
        "첨부 파일 관리로 가는 링크가 있어야 한다: {detail_html}"
    );
    assert!(
        detail_html.contains(&format!("/admin/chat/reports?conversation_id={}", s.conversation)),
        "신고 내역으로 가는 링크가 있어야 한다: {detail_html}"
    );

    let list_html = app.cget_text(&admin.client, "/admin/chat/conversations").await;
    assert!(list_html.contains("room.jpg"), "목록에서도 아바타가 보여야 한다: {list_html}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uploads_chat_tab_can_be_filtered_to_one_conversation() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = scene(&app).await;
    let b = scene(&app).await;
    ondol_core::sqlx::query(
        "INSERT INTO chat_attachments (message_id, uploader_id, path, mime, size) VALUES ($1,$2,$3,'image/png',10)",
    )
    .bind(a.target_message)
    .bind(a.me)
    .bind("/uploads/chat/a-only.png")
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO chat_attachments (message_id, uploader_id, path, mime, size) VALUES ($1,$2,$3,'image/png',10)",
    )
    .bind(b.target_message)
    .bind(b.me)
    .bind("/uploads/chat/b-only.png")
    .execute(&app.pool)
    .await
    .unwrap();

    let admin = app.register_admin().await;
    let filtered = app
        .cget_text(&admin.client, &format!("/admin/uploads?tab=chat&conversation_id={}", a.conversation))
        .await;
    assert!(filtered.contains("a-only.png"), "필터링된 대화의 첨부는 보여야 한다: {filtered}");
    assert!(!filtered.contains("b-only.png"), "다른 대화의 첨부는 새면 안 된다: {filtered}");
    // 첨부에 메시지가 붙어 있으면 대화방뿐 아니라 그 메시지로 바로 가는 링크도 있어야 한다.
    assert!(
        filtered.contains(&format!("/admin/chat/conversations/{}?message_id={}#msg-{}", a.conversation, a.target_message, a.target_message)),
        "채팅글로 바로 가는 링크가 있어야 한다: {filtered}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_reports_list_can_be_filtered_to_one_conversation() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = scene(&app).await;
    let b = scene(&app).await;
    let rid_a = report_and_get_id(&app, &a).await;
    let res_b = report(&app, &b.my_token, ondol_core::serde_json::json!({ "message_id": b.target_message, "reason": "abuse" }))
        .await;
    assert_eq!(res_b.status(), 200);

    let admin = app.register_admin().await;
    let filtered = app
        .cget_text(&admin.client, &format!("/admin/chat/reports?conversation_id={}", a.conversation))
        .await;
    assert!(filtered.contains(&format!("/admin/chat/reports/{rid_a}")), "필터링된 대화의 신고는 보여야 한다: {filtered}");
    // b 대화의 신고 id는 다른 페이지에 있으므로, 적어도 "테스트" 대화명이 두 번 나열되지 않는지로 간접 확인.
    let unfiltered_count = filtered.matches("href=\"/admin/chat/reports/").count();
    assert_eq!(unfiltered_count, 1, "conversation_id 필터가 걸리면 그 대화의 신고만 나와야 한다: {filtered}");
}

/// 업로드 관리에서 "채팅글로 이동"을 누르면 `message_id`가 붙는데, 그 메시지가 1쪽(최신
/// 30건)보다 뒤에 있으면 페이지 계산이 틀려서 엉뚱한 쪽을 보여줄 수 있다 — 그 자리를
/// 정확히 잡는지 여러 쪽에 걸친 대화로 확인한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jumping_to_a_message_lands_on_the_page_that_actually_contains_it() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;
    // scene()이 이미 5건("메시지 1".."메시지 5")을 만들어 뒀다 — 그 뒤로 30건을 더 보내
    // 1쪽(ADMIN_PER_PAGE=30, 최신순)을 채우면, 원래 5건은 전부 2쪽으로 밀려난다.
    for i in 0..30 {
        ondol_core::sqlx::query(
            "INSERT INTO chat_messages (conversation_id, sender_id, content) VALUES ($1,$2,$3)",
        )
        .bind(s.conversation)
        .bind(s.me)
        .bind(format!("새메시지 {i}"))
        .execute(&app.pool)
        .await
        .unwrap();
    }
    // 신고 대상이었던 "메시지 3"(scene의 세 번째)을 목표로 — 이제 2쪽에 있다.
    let target = s.target_message;

    let admin = app.register_admin().await;
    let html = app
        .cget_text(&admin.client, &format!("/admin/chat/conversations/{}?message_id={target}", s.conversation))
        .await;
    assert!(html.contains("메시지 3"), "그 메시지가 있는 2쪽으로 바로 가야 한다: {html}");
    assert!(html.contains(&format!("id=\"msg-{target}\"")), "프래그먼트로 스크롤할 앵커가 있어야 한다");
    assert!(!html.contains("새메시지 29"), "1쪽(최신 30건)의 내용이 섞이면 안 된다: {html}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_member_cannot_view_chat_history() {
    let Some(app) = TestApp::spawn().await else { return };
    let s = scene(&app).await;

    let plain = app.register().await;
    let list_html = app.cget_text(&plain.client, "/admin/chat/conversations").await;
    assert!(!list_html.contains("테스트"), "권한 없으면 대화방 목록 미노출");

    let detail_html =
        app.cget_text(&plain.client, &format!("/admin/chat/conversations/{}", s.conversation)).await;
    assert!(!detail_html.contains("메시지 1"), "권한 없으면 대화 내용 미노출: {detail_html}");
}
