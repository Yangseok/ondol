//! 대화별 설정 · 제목 변경 · 검색 통합 테스트 (§11-4 2-3/2-6/2-7, D-171).
//!
//! 여기서 확인하는 것은 **SQL 이 도메인 규칙과 같은 답을 내는가**다.
//! 목록 정렬(고정 먼저)·숨김 해제(새 메시지가 오면 복귀)·검색 범위는 판정이 SQL 에 있어서,
//! 단위 테스트로는 규칙만 지켜지고 쿼리가 어긋나도 알 수 없다.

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
    .bind("설정앱")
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

struct Ctx {
    me: i64,
    token: String,
    peer: i64,
    peer_token: String,
}

async fn ctx(app: &TestApp) -> Ctx {
    let a = app.register().await;
    let b = app.register().await;
    let me = user_id_of(app, &a.username).await;
    let peer = user_id_of(app, &b.username).await;
    Ctx {
        token: user_token(app, me, SCOPES).await,
        peer_token: user_token(app, peer, SCOPES).await,
        me,
        peer,
    }
}

/// 대화를 만들고 참여자를 넣는다. `kind` 는 'group' 또는 'direct'.
async fn conversation(app: &TestApp, c: &Ctx, kind: &str, title: &str) -> i64 {
    let key: Option<String> = if kind == "direct" {
        Some(format!("d{}", uniq()))
    } else {
        None
    };
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_conversations (kind, title, created_by, direct_key)
         VALUES ($1,$2,$3,$4) RETURNING id",
    )
    .bind(kind)
    .bind(title)
    .bind(c.me)
    .bind(key)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    for (uid, role) in [(c.me, "owner"), (c.peer, "member")] {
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
    id
}

async fn send(app: &TestApp, token: &str, conv: i64, text: &str) {
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{conv}/messages", app.base))
        .bearer_auth(token)
        .json(&json!({ "content": text }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201, "전송 실패");
}

async fn patch_settings(app: &TestApp, token: &str, conv: i64, body: Value) -> Value {
    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{conv}/settings", app.base))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "설정 갱신 실패");
    let v: Value = res.json().await.unwrap();
    v["data"].clone()
}

async fn list(app: &TestApp, token: &str) -> Vec<Value> {
    let res = new_client()
        .get(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    body["data"].as_array().cloned().unwrap_or_default()
}

// ───────────────────────── 제목 변경 (2-3) ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_owner_can_rename_a_group_and_a_member_cannot() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "옛 이름").await;

    let rename = |token: String, title: &str| {
        let base = app.base.clone();
        let title = title.to_string();
        async move {
            new_client()
                .patch(format!("{base}/api/v1/chat/conversations/{id}"))
                .bearer_auth(&token)
                .json(&json!({ "title": title }))
                .send()
                .await
                .unwrap()
        }
    };

    let res = rename(c.peer_token.clone(), "멤버가 바꿈").await;
    assert_eq!(res.status(), 403, "멤버는 바꿀 수 없다");

    let res = rename(c.token.clone(), "새 이름").await;
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["data"]["title"], "새 이름");

    let (title,): (String,) =
        ondol_core::sqlx::query_as("SELECT title FROM chat_conversations WHERE id = $1")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(title, "새 이름");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_response_carries_the_normalised_title_not_what_was_sent() {
    // 제목은 도메인이 정규화한다(앞뒤 공백 제거). 예전에는 HTTP 응답이 **요청 원문**을
    // 되돌려주고 실시간 이벤트만 정규화된 값을 실어서, 바꾼 사람과 나머지 참여자가
    // 서로 다른 제목을 봤다 — 요청자의 낙관적 업데이트가 공백을 그대로 갖고 있었다 (D-263).
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "옛 이름").await;

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "title": "   공백 붙은 이름   " }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["data"]["title"], "공백 붙은 이름", "응답이 정규화 전 값을 돌려줬다");
    // 안 보낸 필드는 계약대로 null 이다 — "안 보냈다"와 "비웠다"가 구분되어야 한다.
    assert!(body["data"]["avatar"].is_null(), "보내지 않은 필드까지 값이 생겼다");

    let (stored,): (String,) =
        ondol_core::sqlx::query_as("SELECT title FROM chat_conversations WHERE id = $1")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(stored, body["data"]["title"].as_str().unwrap(), "응답과 저장된 값이 갈렸다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_conversation_has_no_title_to_rename() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "direct", "").await;

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "title": "이름" }))
        .send()
        .await
        .unwrap();
    // 상대 이름으로 그리므로 바꿀 대상이 없다.
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "direct_fixed_participants");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn renaming_uses_the_same_normalisation_as_creating() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "이름").await;
    // 경로가 갈리면 만들 때는 거부되는 제목이 바꿀 때는 통과한다.
    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "title": "가".repeat(101) }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "title_too_long");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_non_participant_gets_404_when_renaming() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "이름").await;
    let outsider = app.register().await;
    let oid = user_id_of(&app, &outsider.username).await;
    let token = user_token(&app, oid, SCOPES).await;

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&token)
        .json(&json!({ "title": "남의 대화" }))
        .send()
        .await
        .unwrap();
    // 403 이면 그 대화가 있다는 것을 알려 준다.
    assert_eq!(res.status(), 404);
}

// ───────────────────────── 아바타 변경 (2-3 뒤쪽 절반, D-210) ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_owner_can_set_the_avatar_and_a_member_cannot() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;
    let path = format!("/uploads/chat/{}.jpg", uniq());

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.peer_token)
        .json(&json!({ "avatar": path }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403, "멤버는 바꿀 수 없다");

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "avatar": path }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["data"]["avatar"], path);

    let (avatar,): (String,) =
        ondol_core::sqlx::query_as("SELECT avatar FROM chat_conversations WHERE id = $1")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(avatar, path);
}

/// 아바타만 보내면 제목은 그대로여야 한다 — 방금 고친 것이 "보낸 필드만" 규약이다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn setting_only_the_avatar_leaves_the_title_alone() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "원래 이름").await;
    let path = format!("/uploads/chat/{}.jpg", uniq());

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "avatar": path }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    let (title, avatar): (String, String) =
        ondol_core::sqlx::query_as("SELECT title, avatar FROM chat_conversations WHERE id = $1")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(title, "원래 이름", "제목은 보내지 않았으니 그대로여야 한다");
    assert_eq!(avatar, path);
}

/// 아바타를 바꾸면 **교체된 옛 파일이 실제로 지워져야** 한다 — 안 그러면 바꿀 때마다
/// `uploads/chat/avatar/` 에 고아가 쌓인다(프로필 사진 D-020 과 같은 정책).
///
/// 눈으로는 구분되지 않는 실패라 테스트로 고정한다: DB 에는 화면이 그대로 쓰는 URL 경로
/// (`/uploads/...`)로 저장되지만 `FileStore` 는 업로드 루트 아래 **상대 경로**를 받는다.
/// 접두사를 안 떼고 넘기면 `root.join("/uploads/...")` 가 절대 경로로 해석돼 엉뚱한 곳을
/// 지우려 하고, `delete` 는 멱등이라(없으면 성공) **조용히 성공한 것처럼 보인다.**
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replacing_the_avatar_deletes_the_file_it_replaced() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;

    let old_rel = format!("chat/avatar/{}.jpg", uniq());
    let new_rel = format!("chat/avatar/{}.jpg", uniq());
    app.state.files.save(&old_rel, b"old").await.unwrap();
    app.state.files.save(&new_rel, b"new").await.unwrap();

    let set = |path: String| {
        let base = app.base.clone();
        let token = c.token.clone();
        async move {
            let res = new_client()
                .patch(format!("{base}/api/v1/chat/conversations/{id}"))
                .bearer_auth(&token)
                .json(&json!({ "avatar": path }))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200);
        }
    };

    // 첫 지정 — 지울 이전 값이 없다(빈 문자열이라 접두사가 없어 건드리지 않는다).
    set(format!("/uploads/{old_rel}")).await;
    assert!(app.state.files.read(&old_rel).await.is_ok(), "방금 지정한 파일은 남아 있어야 한다");

    // 교체 — 이때 옛 파일이 사라져야 한다.
    set(format!("/uploads/{new_rel}")).await;
    assert!(app.state.files.read(&old_rel).await.is_err(), "교체된 옛 파일은 지워져야 한다");
    assert!(app.state.files.read(&new_rel).await.is_ok(), "새로 지정한 파일은 남아 있어야 한다");
}

/// 제목·아바타를 바꾸면 **나머지 참여자에게 실시간으로 알려야** 한다.
///
/// 앱은 `conversation_updated` 를 받아 재조회하도록 M9 때 이미 만들어져 있었는데 서버가
/// 그 이벤트를 한 번도 쏘지 않았다 — 바꾼 기기는 자기 응답으로 캐시를 고치니 멀쩡해 보였고,
/// **다른 기기에서만** 앱을 껐다 켜야 새 사진이 보였다. 한쪽만 보면 안 드러나는 결함이라
/// 테스트로 고정한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changing_the_avatar_tells_the_other_participants() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "원래 이름").await;
    let path = format!("/uploads/chat/avatar/{}.jpg", uniq());

    // PATCH 보다 **먼저** 구독해야 한다 — 이벤트는 흘러가는 것이라 늦게 붙으면 놓친다.
    let mut rx = app.state.chat_realtime.subscribe();

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "avatar": path }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    let found = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let ondol_core::realtime::ChatEvent::ConversationUpdated {
                conversation_id,
                title,
                avatar,
            } = rx.recv().await.unwrap()
            {
                return (conversation_id, title, avatar);
            }
        }
    })
    .await
    .expect("conversation_updated 이벤트가 오지 않았다");

    assert_eq!(found.0, id);
    assert_eq!(found.2, path, "바뀐 아바타가 실려야 한다");
    assert_eq!(found.1, "원래 이름", "안 보낸 필드는 갱신 후의 현재 값이 실린다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_conversation_has_no_avatar_to_set() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "direct", "").await;

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "avatar": "/uploads/chat/x.jpg" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "direct_fixed_participants");
}

/// 목록·상세 응답에도 avatar 가 실려야 한다 — 앱 계약(`Conversation.avatar`)의 일부다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn avatar_appears_in_the_conversation_list_and_detail() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;
    let path = format!("/uploads/chat/{}.jpg", uniq());
    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "avatar": path }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    let rows = list(&app, &c.token).await;
    let row = rows.iter().find(|r| r["id"].as_i64() == Some(id)).unwrap();
    assert_eq!(row["avatar"], path, "목록: {row}");

    let res = new_client()
        .get(format!("{}/api/v1/chat/conversations/{id}", app.base))
        .bearer_auth(&c.token)
        .send()
        .await
        .unwrap();
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["data"]["avatar"], path, "상세: {body}");
}

// ───────────────────────── 설정 (2-6) ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_fields_you_send_change() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;

    let out = patch_settings(&app, &c.token, id, json!({ "muted_until": "2030-01-01T00:00:00Z" })).await;
    assert!(!out["muted_until"].is_null());
    assert!(out["pinned_at"].is_null());

    // 고정만 보낸다 — **알림 설정은 그대로여야 한다**.
    let out = patch_settings(&app, &c.token, id, json!({ "pinned_at": "2026-07-30T00:00:00Z" })).await;
    assert!(!out["muted_until"].is_null(), "보내지 않은 필드는 유지된다: {out}");
    assert!(!out["pinned_at"].is_null());

    // `null` 을 보내면 비운다 — "안 보냄"과 구분되어야 한다.
    let out = patch_settings(&app, &c.token, id, json!({ "muted_until": null })).await;
    assert!(out["muted_until"].is_null(), "null 은 비움이다: {out}");
    assert!(!out["pinned_at"].is_null(), "고정은 그대로");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_are_mine_alone() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;
    patch_settings(&app, &c.token, id, json!({ "pinned_at": "2026-07-30T00:00:00Z" })).await;

    // 대화 행에 두면 한 사람이 고정하면 모두에게 고정된다.
    let peer_list = list(&app, &c.peer_token).await;
    let mine = peer_list.iter().find(|v| v["id"].as_i64() == Some(id)).unwrap();
    assert!(mine["my_settings"]["pinned_at"].is_null(), "상대에게는 고정이 아니다: {mine}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pinned_conversations_come_first_even_when_older() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let old = conversation(&app, &c, "group", "오래된 방").await;
    send(&app, &c.token, old, "옛 말").await;
    let fresh = conversation(&app, &c, "group", "최근 방").await;
    send(&app, &c.token, fresh, "새 말").await;

    // 고정 전에는 최근이 위다.
    let ids: Vec<i64> = list(&app, &c.token).await.iter().filter_map(|v| v["id"].as_i64()).collect();
    assert_eq!(ids.first(), Some(&fresh), "정렬 기준은 최근 활동순: {ids:?}");

    patch_settings(&app, &c.token, old, json!({ "pinned_at": "2026-07-30T00:00:00Z" })).await;
    let ids: Vec<i64> = list(&app, &c.token).await.iter().filter_map(|v| v["id"].as_i64()).collect();
    // 고정은 아무리 오래됐어도 위다 — 앱 `sortConversations` 와 같은 순서여야 한다.
    assert_eq!(ids.first(), Some(&old), "고정이 먼저: {ids:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hiding_removes_it_from_the_list_until_a_new_message_arrives() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "숨길 방").await;
    send(&app, &c.token, id, "지난 말").await;

    // 마지막 메시지보다 **뒤** 시각으로 숨긴다.
    patch_settings(&app, &c.token, id, json!({ "hidden_at": "2030-01-01T00:00:00Z" })).await;
    let ids: Vec<i64> = list(&app, &c.token).await.iter().filter_map(|v| v["id"].as_i64()).collect();
    assert!(!ids.contains(&id), "숨긴 대화는 목록에 없다: {ids:?}");

    // 상대에게는 그대로 보인다 — 숨김은 내 목록의 일이다.
    let peer_ids: Vec<i64> =
        list(&app, &c.peer_token).await.iter().filter_map(|v| v["id"].as_i64()).collect();
    assert!(peer_ids.contains(&id));

    // 숨김 시각을 과거로 되돌리고 새 메시지를 보낸다 — **조건이 저절로 풀려야 한다**.
    patch_settings(&app, &c.token, id, json!({ "hidden_at": "2026-01-01T00:00:00Z" })).await;
    send(&app, &c.peer_token, id, "새 말").await;
    let ids: Vec<i64> = list(&app, &c.token).await.iter().filter_map(|v| v["id"].as_i64()).collect();
    // 값을 비우지 않았는데 돌아온다 — 판정이 "숨긴 뒤로 새 메시지가 없었는가"이기 때문이다.
    assert!(ids.contains(&id), "새 메시지가 오면 돌아온다: {ids:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bad_timestamp_does_not_silently_unmute() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;
    patch_settings(&app, &c.token, id, json!({ "muted_until": "2030-01-01T00:00:00Z" })).await;

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}/settings", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "muted_until": "내일까지" }))
        .send()
        .await
        .unwrap();
    // 파싱 실패를 "비움"으로 보면 오타가 알림을 켜 버린다.
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_timestamp");

    let (muted,): (Option<chrono::DateTime<chrono::Utc>>,) = ondol_core::sqlx::query_as(
        "SELECT muted_until FROM chat_participants WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(c.me)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(muted.is_some(), "설정은 그대로여야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_non_participant_cannot_change_settings() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;
    let outsider = app.register().await;
    let oid = user_id_of(&app, &outsider.username).await;
    let token = user_token(&app, oid, SCOPES).await;

    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{id}/settings", app.base))
        .bearer_auth(&token)
        .json(&json!({ "pinned_at": "2026-07-30T00:00:00Z" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
}

// ───────────────────────── 검색 (2-7) ─────────────────────────

async fn search(app: &TestApp, token: &str, q: &str) -> Vec<Value> {
    let res = new_client()
        .get(format!("{}/api/v1/chat/search?q={}", app.base, urlencoding(q)))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    body["data"].as_array().cloned().unwrap_or_default()
}

fn urlencoding(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_finds_my_messages_with_the_conversation_title() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "온돌 스터디").await;
    send(&app, &c.token, id, "자료는 미리 올려둘게요").await;
    send(&app, &c.token, id, "관계 없는 말").await;

    let hits = search(&app, &c.token, "자료").await;
    assert_eq!(hits.len(), 1, "실제 결과: {hits:?}");
    assert_eq!(hits[0]["conversation_id"].as_i64(), Some(id));
    assert_eq!(hits[0]["conversation_title"], "온돌 스터디", "어느 대화인지 알아야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_never_reaches_a_conversation_i_am_not_in() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "사적인 방").await;
    send(&app, &c.token, id, "비밀스러운말").await;

    let outsider = app.register().await;
    let oid = user_id_of(&app, &outsider.username).await;
    let token = user_token(&app, oid, SCOPES).await;
    // 참여자 조인이 없으면 남의 대화가 검색된다.
    assert!(search(&app, &token, "비밀스러운말").await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_message_disappears_from_search() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{id}/messages", app.base))
        .bearer_auth(&c.token)
        .json(&json!({ "content": "지울말입니다" }))
        .send()
        .await
        .unwrap();
    let sent: Value = res.json().await.unwrap();
    let mid = sent["data"]["id"].as_i64().unwrap();
    assert_eq!(search(&app, &c.token, "지울말입니다").await.len(), 1);

    new_client()
        .delete(format!("{}/api/v1/chat/messages/{mid}", app.base))
        .bearer_auth(&c.token)
        .send()
        .await
        .unwrap();
    // 검색에 남으면 삭제의 뜻이 사라진다(본문이 검색 결과로 흘러나온다).
    assert!(search(&app, &c.token, "지울말입니다").await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_query_returns_nothing_rather_than_everything() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;
    send(&app, &c.token, id, "아무 말").await;
    // 실수로 빈 요청을 보냈을 때 대화 전문이 흘러나오면 안 된다.
    assert!(search(&app, &c.token, "").await.is_empty());
    assert!(search(&app, &c.token, "   ").await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_honours_the_history_window() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = ctx(&app).await;
    let id = conversation(&app, &c, "group", "방").await;
    send(&app, &c.token, id, "가입전에오간말").await;
    // 상대의 참여 시각을 미래로 밀고 정책을 좁힌다.
    ondol_core::sqlx::query(
        "UPDATE chat_participants SET joined_at = now() + interval '1 minute'
          WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(c.peer)
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "UPDATE chat_conversations SET history_visibility = 'since_join' WHERE id = $1",
    )
    .bind(id)
    .execute(&app.pool)
    .await
    .unwrap();

    // 목록 조회가 가리는 것을 검색이 뚫으면 열람 범위가 무의미해진다.
    assert!(search(&app, &c.peer_token, "가입전에오간말").await.is_empty());
    // 처음부터 있던 사람에게는 보인다.
    assert_eq!(search(&app, &c.token, "가입전에오간말").await.len(), 1);
}
