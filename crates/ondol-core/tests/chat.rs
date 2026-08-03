//! 채팅 공개 API 통합 테스트 (D-169) — 권한 경계·direct 중복·읽음·방장 승계.
//!
//! 도메인 규칙 자체는 `domain::chat` 단위 테스트가 지킨다. 여기서 확인하는 것은
//! **그 규칙이 실제 HTTP 경로와 스키마를 통과해도 그대로인가**다.

mod common;
use common::{new_client, uniq, TestApp};
use ondol_core::serde_json::Value;

/// 사용자 위임 토큰(authorization_code 로 받은 것과 동형)을 직접 만든다.
async fn user_token(app: &TestApp, user_id: Option<i64>, scopes: &str) -> String {
    let client_id = format!("rbc_{}", uniq());
    let hash = ondol_core::bcrypt::hash("secret", ondol_core::bcrypt::DEFAULT_COST).unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,$2,$3,$4,true)",
    )
    .bind(&client_id)
    .bind(&hash)
    .bind("채팅앱")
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

const SCOPES: &str = "message:read message:write";

async fn get(app: &TestApp, tok: &str, path: &str) -> (u16, Value) {
    let res = new_client()
        .get(format!("{}{path}", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    let body = res.text().await.unwrap();
    (status, ondol_core::serde_json::from_str(&body).unwrap_or(Value::Null))
}

async fn post(app: &TestApp, tok: &str, path: &str, body: Value) -> (u16, Value) {
    let res = new_client()
        .post(format!("{}{path}", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    let text = res.text().await.unwrap();
    (status, ondol_core::serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn delete(app: &TestApp, tok: &str, path: &str) -> (u16, Value) {
    let res = new_client()
        .delete(format!("{}{path}", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    let text = res.text().await.unwrap();
    (status, ondol_core::serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// 앱 토큰(client_credentials)에는 "나"가 없다 — 채팅의 주체가 될 수 없어야 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_token_without_user_cannot_use_chat() {
    let Some(app) = TestApp::spawn().await else { return };
    let tok = user_token(&app, None, SCOPES).await;
    let (status, body) = get(&app, &tok, "/api/v1/chat/conversations").await;
    assert_eq!(status, 403, "사용자 없는 토큰은 거부: {body}");
    assert_eq!(body["error"]["code"], "user_token_required");
}

/// 스코프가 없으면 403 — 토큰이 유효해도 범위 밖이다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_scope_is_rejected() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid = app.user_id(&u.username).await;
    let tok = user_token(&app, Some(uid), "board:read").await;
    let (status, body) = get(&app, &tok, "/api/v1/chat/conversations").await;
    assert_eq!(status, 403);
    assert_eq!(body["error"]["code"], "forbidden_scope");
}

/// 같은 두 사람의 direct 대화는 하나뿐 — 두 번째 생성은 **기존 대화를 돌려준다**.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_conversation_is_deduplicated() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let (aid, bid) = (app.user_id(&a.username).await, app.user_id(&b.username).await);
    let tok = user_token(&app, Some(aid), SCOPES).await;

    let body = ondol_core::serde_json::json!({ "kind": "direct", "participant_ids": [bid] });
    let (s1, first) = post(&app, &tok, "/api/v1/chat/conversations", body.clone()).await;
    assert_eq!(s1, 201, "새 대화: {first}");
    assert_eq!(first["data"]["created"], true);

    let (s2, second) = post(&app, &tok, "/api/v1/chat/conversations", body).await;
    assert_eq!(s2, 200, "이미 있는 대화는 200: {second}");
    assert_eq!(second["data"]["created"], false);
    assert_eq!(first["data"]["id"], second["data"]["id"], "같은 대화여야 한다");

    // 반대 방향(B가 A에게)도 같은 대화다 — 키가 정렬되므로 순서에 의존하지 않는다.
    let tok_b = user_token(&app, Some(bid), SCOPES).await;
    let (s3, third) = post(
        &app,
        &tok_b,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "direct", "participant_ids": [aid] }),
    )
    .await;
    assert_eq!(s3, 200, "반대 방향도 재사용: {third}");
    assert_eq!(first["data"]["id"], third["data"]["id"]);
}

/// 참여자가 아니면 조회도 전송도 안 된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn outsider_cannot_read_or_write() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let c = app.register().await;
    let (aid, bid, cid) = (
        app.user_id(&a.username).await,
        app.user_id(&b.username).await,
        app.user_id(&c.username).await,
    );
    let tok_a = user_token(&app, Some(aid), SCOPES).await;
    let tok_c = user_token(&app, Some(cid), SCOPES).await;

    let (_, conv) = post(
        &app,
        &tok_a,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "direct", "participant_ids": [bid] }),
    )
    .await;
    let id = conv["data"]["id"].as_i64().unwrap();

    let (s, body) = get(&app, &tok_c, &format!("/api/v1/chat/conversations/{id}")).await;
    assert_eq!(s, 403, "제3자 조회 거부: {body}");
    assert_eq!(body["error"]["code"], "not_participant");

    let (s, _) = post(
        &app,
        &tok_c,
        &format!("/api/v1/chat/conversations/{id}/messages"),
        ondol_core::serde_json::json!({ "content": "끼어들기" }),
    )
    .await;
    assert_eq!(s, 403, "제3자 전송 거부");
}

/// 전송 → 목록/안읽음 → 읽음 처리의 한 바퀴.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_then_unread_then_read() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let (aid, bid) = (app.user_id(&a.username).await, app.user_id(&b.username).await);
    let tok_a = user_token(&app, Some(aid), SCOPES).await;
    let tok_b = user_token(&app, Some(bid), SCOPES).await;

    let (_, conv) = post(
        &app,
        &tok_a,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "direct", "participant_ids": [bid] }),
    )
    .await;
    let id = conv["data"]["id"].as_i64().unwrap();

    let (s, sent) = post(
        &app,
        &tok_a,
        &format!("/api/v1/chat/conversations/{id}/messages"),
        ondol_core::serde_json::json!({ "content": "  첫 메시지  " }),
    )
    .await;
    assert_eq!(s, 201, "{sent}");
    assert_eq!(sent["data"]["content"], "첫 메시지", "본문은 트림된다");
    let msg_id = sent["data"]["id"].as_i64().unwrap();

    // 보낸 사람에게는 안읽음이 없다.
    let (_, mine) = get(&app, &tok_a, "/api/v1/chat/unread_count").await;
    assert_eq!(mine["data"]["unread"], 0, "내가 보낸 것은 안읽음이 아니다");

    let (_, theirs) = get(&app, &tok_b, "/api/v1/chat/unread_count").await;
    assert_eq!(theirs["data"]["unread"], 1);

    // 빈 본문은 거부.
    let (s, body) = post(
        &app,
        &tok_a,
        &format!("/api/v1/chat/conversations/{id}/messages"),
        ondol_core::serde_json::json!({ "content": "   " }),
    )
    .await;
    assert_eq!(s, 400, "{body}");
    assert_eq!(body["error"]["code"], "empty_content");

    // 읽음 처리 후 배지가 0.
    let (s, read) = post(
        &app,
        &tok_b,
        &format!("/api/v1/chat/conversations/{id}/read"),
        ondol_core::serde_json::json!({ "up_to_message_id": msg_id }),
    )
    .await;
    assert_eq!(s, 200, "{read}");
    let (_, after) = get(&app, &tok_b, "/api/v1/chat/unread_count").await;
    assert_eq!(after["data"]["unread"], 0);

    // 목록에 마지막 메시지와 참여자가 실려 온다.
    let (_, list) = get(&app, &tok_b, "/api/v1/chat/conversations").await;
    let first = &list["data"][0];
    assert_eq!(first["id"], id);
    assert_eq!(first["last_message"]["content"], "첫 메시지");
    assert_eq!(first["participants"].as_array().unwrap().len(), 2);
}

/// 읽음 커서는 **미래로 달아나지 않는다** — 큰 수를 보내도 존재하는 마지막 메시지까지만.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_cursor_cannot_skip_future_messages() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let (aid, bid) = (app.user_id(&a.username).await, app.user_id(&b.username).await);
    let tok_a = user_token(&app, Some(aid), SCOPES).await;
    let tok_b = user_token(&app, Some(bid), SCOPES).await;

    let (_, conv) = post(
        &app,
        &tok_a,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "direct", "participant_ids": [bid] }),
    )
    .await;
    let id = conv["data"]["id"].as_i64().unwrap();
    post(
        &app,
        &tok_a,
        &format!("/api/v1/chat/conversations/{id}/messages"),
        ondol_core::serde_json::json!({ "content": "하나" }),
    )
    .await;

    // 터무니없이 큰 커서를 시도한다.
    post(
        &app,
        &tok_b,
        &format!("/api/v1/chat/conversations/{id}/read"),
        ondol_core::serde_json::json!({ "up_to_message_id": i64::MAX }),
    )
    .await;
    // 그 뒤에 온 메시지는 여전히 안읽음이어야 한다.
    post(
        &app,
        &tok_a,
        &format!("/api/v1/chat/conversations/{id}/messages"),
        ondol_core::serde_json::json!({ "content": "둘" }),
    )
    .await;
    let (_, after) = get(&app, &tok_b, "/api/v1/chat/unread_count").await;
    assert_eq!(after["data"]["unread"], 1, "미리 읽음 처리되면 안 된다");
}

/// 그룹: 방장만 초대, 방장이 나가면 승계, 마지막이 나가면 대화 정리.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn group_invite_and_ownership_succession() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let c = app.register().await;
    let (aid, bid, cid) = (
        app.user_id(&a.username).await,
        app.user_id(&b.username).await,
        app.user_id(&c.username).await,
    );
    let tok_a = user_token(&app, Some(aid), SCOPES).await;
    let tok_b = user_token(&app, Some(bid), SCOPES).await;

    let (s, conv) = post(
        &app,
        &tok_a,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "group", "title": "스터디", "participant_ids": [bid] }),
    )
    .await;
    assert_eq!(s, 201, "{conv}");
    let id = conv["data"]["id"].as_i64().unwrap();
    assert_eq!(conv["data"]["my_role"], "owner", "생성자가 방장");

    // 멤버는 초대할 수 없다.
    let (s, body) = post(
        &app,
        &tok_b,
        &format!("/api/v1/chat/conversations/{id}/participants"),
        ondol_core::serde_json::json!({ "user_ids": [cid] }),
    )
    .await;
    assert_eq!(s, 403, "{body}");
    assert_eq!(body["error"]["code"], "not_owner");

    // 방장은 초대할 수 있고, 이미 있는 사람은 걸러진다.
    let (s, body) = post(
        &app,
        &tok_a,
        &format!("/api/v1/chat/conversations/{id}/participants"),
        ondol_core::serde_json::json!({ "user_ids": [cid, bid] }),
    )
    .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["data"]["added"], ondol_core::serde_json::json!([cid]));

    // 방장이 나가면 가장 먼저 들어온 남은 참여자(B)가 자리를 잇는다.
    let (s, body) = delete(&app, &tok_a, &format!("/api/v1/chat/conversations/{id}/participants/{aid}")).await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["data"]["new_owner"], bid);
    assert_eq!(body["data"]["conversation_deleted"], false);

    let (_, detail) = get(&app, &tok_b, &format!("/api/v1/chat/conversations/{id}")).await;
    assert_eq!(detail["data"]["my_role"], "owner", "승계가 조회에도 반영");

    // 남은 사람들이 모두 나가면 대화 자체가 정리된다.
    let tok_c = user_token(&app, Some(cid), SCOPES).await;
    delete(&app, &tok_c, &format!("/api/v1/chat/conversations/{id}/participants/{cid}")).await;
    let (s, body) = delete(&app, &tok_b, &format!("/api/v1/chat/conversations/{id}/participants/{bid}")).await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["data"]["conversation_deleted"], true);
    let (s, _) = get(&app, &tok_b, &format!("/api/v1/chat/conversations/{id}")).await;
    assert_eq!(s, 403, "정리된 대화는 접근 불가");
}

/// 1:1 은 참여자가 고정 — 상대를 뺄 수 없다(나가기는 가능).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_participants_are_fixed() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let (aid, bid) = (app.user_id(&a.username).await, app.user_id(&b.username).await);
    let tok_a = user_token(&app, Some(aid), SCOPES).await;

    let (_, conv) = post(
        &app,
        &tok_a,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "direct", "participant_ids": [bid] }),
    )
    .await;
    let id = conv["data"]["id"].as_i64().unwrap();

    let (s, body) = delete(&app, &tok_a, &format!("/api/v1/chat/conversations/{id}/participants/{bid}")).await;
    assert_eq!(s, 400, "{body}");
    assert_eq!(body["error"]["code"], "direct_fixed_participants");

    let (s, body) = post(
        &app,
        &tok_a,
        &format!("/api/v1/chat/conversations/{id}/participants"),
        ondol_core::serde_json::json!({ "user_ids": [bid] }),
    )
    .await;
    assert_eq!(s, 400, "1:1 에는 초대가 없다: {body}");
}

/// 메시지 목록은 커서 페이지네이션 — 최신순, `next_before` 로 과거를 잇는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn messages_paginate_backwards_with_cursor() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let (aid, bid) = (app.user_id(&a.username).await, app.user_id(&b.username).await);
    let tok_a = user_token(&app, Some(aid), SCOPES).await;

    let (_, conv) = post(
        &app,
        &tok_a,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "direct", "participant_ids": [bid] }),
    )
    .await;
    let id = conv["data"]["id"].as_i64().unwrap();
    for i in 1..=5 {
        post(
            &app,
            &tok_a,
            &format!("/api/v1/chat/conversations/{id}/messages"),
            ondol_core::serde_json::json!({ "content": format!("m{i}") }),
        )
        .await;
    }

    let (_, page1) = get(&app, &tok_a, &format!("/api/v1/chat/conversations/{id}/messages?limit=2")).await;
    let items = page1["data"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["content"], "m5", "최신이 먼저");
    let cursor = page1["page"]["next_before"].as_i64().unwrap();

    let (_, page2) = get(
        &app,
        &tok_a,
        &format!("/api/v1/chat/conversations/{id}/messages?limit=2&before={cursor}"),
    )
    .await;
    assert_eq!(page2["data"][0]["content"], "m3", "커서 다음 페이지");
}

/// 없는 회원을 참여자로 지정하면 500(FK 위반)이 아니라 400 이어야 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_participant_is_rejected_as_bad_request() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let aid = app.user_id(&a.username).await;
    let tok = user_token(&app, Some(aid), SCOPES).await;
    let (s, body) = post(
        &app,
        &tok,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "direct", "participant_ids": [99_999_999] }),
    )
    .await;
    assert_eq!(s, 400, "{body}");
    assert_eq!(body["error"]["code"], "unknown_participant");
}

/// 회원 검색은 검색어가 있어야 결과를 준다 — 토큰 하나로 명부를 긁을 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn user_search_requires_a_query() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let aid = app.user_id(&a.username).await;
    let bid = app.user_id(&b.username).await;
    let tok = user_token(&app, Some(aid), SCOPES).await;

    let (s, empty) = get(&app, &tok, "/api/v1/users/search?q=").await;
    assert_eq!(s, 200);
    assert_eq!(empty["data"].as_array().unwrap().len(), 0, "빈 검색어는 빈 결과");

    let (s, found) = get(&app, &tok, &format!("/api/v1/users/search?q={}", b.username)).await;
    assert_eq!(s, 200, "{found}");
    assert!(
        found["data"].as_array().unwrap().iter().any(|u| u["id"].as_i64() == Some(bid)),
        "검색 결과에 상대(id={bid})가 있어야 한다: {found}"
    );
}

/// 푸시 토큰 등록은 같은 토큰을 다시 보내도 성공한다(소유자·시각만 갱신).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn push_token_registration_is_idempotent() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let aid = app.user_id(&a.username).await;
    let tok = user_token(&app, Some(aid), SCOPES).await;
    let body = ondol_core::serde_json::json!({ "token": format!("ExponentPushToken[{}]", uniq()), "platform": "ios" });

    let (s1, _) = post(&app, &tok, "/api/v1/chat/push_token", body.clone()).await;
    let (s2, second) = post(&app, &tok, "/api/v1/chat/push_token", body).await;
    assert_eq!((s1, s2), (200, 200), "{second}");

    let (s, empty) = post(
        &app,
        &tok,
        "/api/v1/chat/push_token",
        ondol_core::serde_json::json!({ "token": "  " }),
    )
    .await;
    assert_eq!(s, 400, "빈 토큰 거부: {empty}");
}

/// GET /chat/policy — chat_retention 워커가 읽는 것과 같은 두 설정을 그대로 비춘다 (D-209).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn policy_reflects_retention_settings() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let aid = app.user_id(&a.username).await;
    let tok = user_token(&app, Some(aid), SCOPES).await;

    app.set_setting("chat_retention_days", "30").await;
    app.set_setting("chat_retention_mode", "hard").await;

    let (s, body) = get(&app, &tok, "/api/v1/chat/policy").await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["data"]["retention_days"], 30);
    assert_eq!(body["data"]["retention_mode"], "hard");

    app.set_setting("chat_retention_days", "0").await; // 복구
    app.set_setting("chat_retention_mode", "anonymize").await;
}

/// 목록·상세·생성 응답 모두 `my_settings`를 실어야 한다 — 응용 층은 채워 주는데 DTO 조립에서
/// 빠뜨리면 뮤트·고정·숨김이 실연결 순간 전부 "꺼짐"으로 보인다 (D-209).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn conversation_responses_include_my_settings_and_joined_at() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    let b = app.register().await;
    let (aid, bid) = (app.user_id(&a.username).await, app.user_id(&b.username).await);
    let tok = user_token(&app, Some(aid), SCOPES).await;

    let (s, created) = post(
        &app,
        &tok,
        "/api/v1/chat/conversations",
        ondol_core::serde_json::json!({ "kind": "group", "title": "설정 테스트", "participant_ids": [bid] }),
    )
    .await;
    assert_eq!(s, 201, "{created}");
    assert!(created["data"]["my_settings"].is_object(), "생성 응답에 my_settings 가 있어야 한다: {created}");
    assert!(created["data"]["my_joined_at"].is_string(), "생성 응답에 my_joined_at 이 있어야 한다: {created}");
    assert_eq!(created["data"]["unread"], 0);
    let id = created["data"]["id"].as_i64().unwrap();

    // 뮤트를 걸어 목록·상세에서 실제 값이 실려 오는지까지 본다(빈 객체가 아니라 값이 맞는지).
    let far_future = "2999-01-01T00:00:00Z";
    let patch_res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}/settings", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .json(&ondol_core::serde_json::json!({ "muted_until": far_future }))
        .send()
        .await
        .unwrap();
    assert_eq!(patch_res.status(), 200);

    // 응답은 RFC3339 형식만 보장한다(`+00:00` vs `Z` 는 같은 시각의 다른 표기) — 값은 파싱해 비교한다.
    let is_far_future = |v: &ondol_core::serde_json::Value| {
        v.as_str()
            .and_then(|s| ondol_core::chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp() > ondol_core::chrono::Utc::now().timestamp() + 365 * 86_400)
            .unwrap_or(false)
    };

    let (s, list) = get(&app, &tok, "/api/v1/chat/conversations").await;
    assert_eq!(s, 200);
    let row = list["data"].as_array().unwrap().iter().find(|c| c["id"].as_i64() == Some(id)).unwrap();
    assert!(is_far_future(&row["my_settings"]["muted_until"]), "목록: {list}");

    let (s, detail) = get(&app, &tok, &format!("/api/v1/chat/conversations/{id}")).await;
    assert_eq!(s, 200);
    assert!(is_far_future(&detail["data"]["my_settings"]["muted_until"]), "상세: {detail}");
    assert!(detail["data"]["my_joined_at"].is_string(), "상세: {detail}");
}
