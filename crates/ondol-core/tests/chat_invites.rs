//! 초대 링크 · 공개 채널 통합 테스트 (§11-5, D-171).
//!
//! 단위 테스트(`application::chat_invites`)는 가짜 리포지토리라 **SQL 을 보지 않는다**.
//! 여기서 확인하는 것은 그 층이다:
//!
//! - 자리 선점(`UPDATE ... WHERE used_count < max_uses`)이 실제로 상한을 지키는가
//! - 디렉터리 쿼리가 비공개 대화를 흘리지 않는가
//! - 미리보기가 **사용자 없는 토큰**으로도 도는가 (`actor` 를 부르지 않는 유일한 경로)
//! - `read_only` 컬럼이 전송 판정까지 이어지는가

mod common;
use common::{new_client, uniq, TestApp};
use ondol_core::serde_json::{json, Value};

const SCOPES: &str = "message:read message:write";

/// 클라이언트를 하나 만들고 그 DB id 를 준다.
async fn client_row(app: &TestApp, scopes: &str) -> i64 {
    let client_id = format!("rbc_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,'',$2,$3,true)",
    )
    .bind(&client_id)
    .bind("초대앱")
    .bind(scopes)
    .execute(&app.pool)
    .await
    .unwrap();
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM api_clients WHERE client_id=$1")
        .bind(&client_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

/// `user_id` 가 `None` 이면 **사용자 없는 앱 토큰**(client_credentials 상당)이다.
async fn token(app: &TestApp, user_id: Option<i64>, scopes: &str) -> String {
    let cdb = client_row(app, scopes).await;
    let t = format!("rbt_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_tokens(token_hash, client_id, user_id, scopes, expires_at)
         VALUES($1,$2,$3,$4, now() + interval '1 hour')",
    )
    .bind(ondol_core::handlers::api::sha256_hex(&t))
    .bind(cdb)
    .bind(user_id)
    .bind(scopes)
    .execute(&app.pool)
    .await
    .unwrap();
    t
}

async fn user_id_of(app: &TestApp, username: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

struct Actor {
    id: i64,
    token: String,
}

async fn actor(app: &TestApp) -> Actor {
    let a = app.register().await;
    let id = user_id_of(app, &a.username).await;
    Actor { token: token(app, Some(id), SCOPES).await, id }
}

/// 대화를 직접 만든다 — 생성 API 를 거치지 않아야 종류·공개범위를 자유롭게 세울 수 있다.
async fn conversation(
    app: &TestApp,
    owner: i64,
    kind: &str,
    visibility: &str,
    slug: Option<String>,
    read_only: bool,
    title: &str,
) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_conversations (kind, title, created_by, visibility, slug, read_only)
         VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
    )
    .bind(kind)
    .bind(title)
    .bind(owner)
    .bind(visibility)
    .bind(slug)
    .bind(read_only)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,'owner')",
    )
    .bind(id)
    .bind(owner)
    .execute(&app.pool)
    .await
    .unwrap();
    id
}

async fn create_invite(app: &TestApp, tok: &str, conv: i64, body: Value) -> (u16, Value) {
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{conv}/invites", app.base))
        .bearer_auth(tok)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

async fn accept(app: &TestApp, tok: &str, code: &str) -> (u16, Value) {
    let res = new_client()
        .post(format!("{}/api/v1/chat/invites/{code}/accept", app.base))
        .bearer_auth(tok)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

async fn preview(app: &TestApp, tok: &str, code: &str) -> (u16, Value) {
    let res = new_client()
        .get(format!("{}/api/v1/chat/invites/{code}", app.base))
        .bearer_auth(tok)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

async fn join(app: &TestApp, tok: &str, conv: i64) -> (u16, Value) {
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{conv}/join", app.base))
        .bearer_auth(tok)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

/// 몸통이 있는 참여 — 비밀방(§16-3-A) 테스트 전용. `join()`은 기존 몸통 없는 호출을
/// 흉내내려고 일부러 남겨 뒀다(핸들러가 둘 다 받는지도 그렇게 확인된다).
async fn join_with_password(app: &TestApp, tok: &str, conv: i64, password: &str) -> (u16, Value) {
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations/{conv}/join", app.base))
        .bearer_auth(tok)
        .json(&json!({ "password": password }))
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

async fn create_channel(app: &TestApp, tok: &str, body: Value) -> (u16, Value) {
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(tok)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json::<Value>().await.unwrap_or(Value::Null))
}

async fn patch_conversation(app: &TestApp, tok: &str, conv: i64, body: Value) -> (u16, Value) {
    let res = new_client()
        .patch(format!("{}/api/v1/chat/conversations/{conv}", app.base))
        .bearer_auth(tok)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json::<Value>().await.unwrap_or(Value::Null))
}

async fn channels(app: &TestApp, tok: &str, q: &str) -> Vec<Value> {
    let res = new_client()
        .get(format!("{}/api/v1/chat/channels?q={q}", app.base))
        .bearer_auth(tok)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    body["data"].as_array().cloned().unwrap_or_default()
}

// ── 발급 ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn an_owner_creates_a_link_and_a_member_cannot() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let member = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    ondol_core::sqlx::query(
        "INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,'member')",
    )
    .bind(conv)
    .bind(member.id)
    .execute(&app.pool)
    .await
    .unwrap();

    let (status, body) = create_invite(&app, &owner.token, conv, json!({})).await;
    assert_eq!(status, 201);
    assert!(!body["data"]["code"].as_str().unwrap().is_empty());
    // 주소는 하드코딩이 아니라 설정에서 온다 — 파생 사이트가 자기 도메인으로 뿌려야 한다.
    assert!(
        body["data"]["url"].as_str().unwrap().contains("/chat/invite/"),
        "링크 주소가 없다: {body}"
    );

    let (status, body) = create_invite(&app, &member.token, conv, json!({})).await;
    assert_eq!(status, 403, "멤버는 링크를 만들 수 없다: {body}");
}

/// 참여하지 않은 대화는 **없는 것으로 답한다** — id 로 존재를 알아낼 수 없어야 한다.
#[tokio::test]
async fn a_stranger_gets_404_not_403() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let stranger = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    let (status, _) = create_invite(&app, &stranger.token, conv, json!({})).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn every_link_gets_an_expiry_stored_in_the_row() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    let (_, body) = create_invite(&app, &owner.token, conv, json!({})).await;
    let code = body["data"]["code"].as_str().unwrap().to_string();
    // NOT NULL 이라 컬럼이 비어 있을 수는 없지만, **미래**인지가 규칙이다.
    let (future,): (bool,) =
        ondol_core::sqlx::query_as("SELECT expires_at > now() FROM chat_invites WHERE code = $1")
            .bind(&code)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(future, "만료가 이미 지난 링크가 만들어졌다");
}

// ── 수락 ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn accepting_a_link_joins_and_burns_a_seat() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let guest = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    let (_, body) = create_invite(&app, &owner.token, conv, json!({ "max_uses": 2 })).await;
    let code = body["data"]["code"].as_str().unwrap().to_string();

    let (status, body) = accept(&app, &guest.token, &code).await;
    assert_eq!(status, 201);
    assert_eq!(body["data"]["conversation_id"], conv);
    assert_eq!(body["data"]["joined"], true);

    let (used,): (i32,) =
        ondol_core::sqlx::query_as("SELECT used_count FROM chat_invites WHERE code = $1")
            .bind(&code)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(used, 1);
    // 누가 어느 링크로 들어왔는지가 남는다 — `used_count` 는 "몇 자리"만 안다.
    let (n,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT count(*) FROM chat_invite_uses u
         JOIN chat_invites i ON i.id = u.invite_id WHERE i.code = $1 AND u.user_id = $2",
    )
    .bind(&code)
    .bind(guest.id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n, 1, "사용 기록이 남지 않았다");
}

/// 링크를 두 번 열었을 뿐인데 남은 자리가 줄면 안 된다.
#[tokio::test]
async fn opening_the_same_link_twice_does_not_burn_a_second_seat() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let guest = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    let (_, body) = create_invite(&app, &owner.token, conv, json!({ "max_uses": 1 })).await;
    let code = body["data"]["code"].as_str().unwrap().to_string();

    assert_eq!(accept(&app, &guest.token, &code).await.0, 201);
    let (status, body) = accept(&app, &guest.token, &code).await;
    assert_eq!(status, 200, "이미 참여 중이면 새로 들어간 것이 아니다");
    assert_eq!(body["data"]["joined"], false);

    let (used,): (i32,) =
        ondol_core::sqlx::query_as("SELECT used_count FROM chat_invites WHERE code = $1")
            .bind(&code)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(used, 1, "자리는 한 번만 소비된다");
}

/// **여기가 이 파일의 핵심이다** — 상한 판정과 증가가 한 문장이라야 마지막 자리를
/// 둘이 나눠 갖지 않는다 (D-152/D-148).
///
/// 이 테스트가 실제로 그 문장을 시험한다는 근거: 응용 층에는 만료·폐기·상한의 사전 판정이
/// **없다**. 같은 규칙을 두 곳에 두면 답을 내는 것은 언제나 뒤쪽이고, 앞의 검사는 시험되지
/// 않은 채 초록으로 남는다 — 사보타주로 확인했다(SQL 에서 상한 조건을 지웠을 때, 사전 판정이
/// 있던 시절에는 이 파일이 전부 통과했다).
#[tokio::test]
async fn the_last_seat_cannot_be_taken_twice() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let a = actor(&app).await;
    let b = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    let (_, body) = create_invite(&app, &owner.token, conv, json!({ "max_uses": 1 })).await;
    let code = body["data"]["code"].as_str().unwrap().to_string();

    assert_eq!(accept(&app, &a.token, &code).await.0, 201);
    let (status, body) = accept(&app, &b.token, &code).await;
    assert_eq!(status, 410, "상한을 넘은 두 번째 수락이 통과했다: {body}");

    let (used,): (i32,) =
        ondol_core::sqlx::query_as("SELECT used_count FROM chat_invites WHERE code = $1")
            .bind(&code)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(used, 1, "상한을 넘겨 세어졌다");
    // 자리를 못 잡았으면 참여도 없어야 한다 — 트랜잭션이 통째로 되돌아야 성립한다.
    let (n,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT count(*) FROM chat_participants WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(conv)
    .bind(b.id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n, 0, "자리를 못 잡았는데 참여자로 들어갔다");
}

#[tokio::test]
async fn an_expired_link_is_gone_and_a_revoked_one_too() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;

    let (_, body) = create_invite(&app, &owner.token, conv, json!({})).await;
    let expired = body["data"]["code"].as_str().unwrap().to_string();
    ondol_core::sqlx::query("UPDATE chat_invites SET expires_at = now() - interval '1 hour' WHERE code = $1")
        .bind(&expired)
        .execute(&app.pool)
        .await
        .unwrap();
    let guest = actor(&app).await;
    let (status, body) = accept(&app, &guest.token, &expired).await;
    assert_eq!(status, 410, "{body}");
    assert_eq!(body["error"]["code"], "invite_unusable");

    let (_, body) = create_invite(&app, &owner.token, conv, json!({})).await;
    let revoked = body["data"]["code"].as_str().unwrap().to_string();
    let res = new_client()
        .delete(format!("{}/api/v1/chat/conversations/{conv}/invites/{revoked}", app.base))
        .bearer_auth(&owner.token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(accept(&app, &guest.token, &revoked).await.0, 410);
}

/// 차단당한 사람이 링크 하나로 차단을 무효화하면 차단이 차단이 아니다 —
/// 그리고 만료된 링크와 **같은 답**을 받아야 한다.
#[tokio::test]
async fn a_blocked_user_cannot_walk_in_and_cannot_tell_why() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let blocked = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    ondol_core::sqlx::query("INSERT INTO chat_blocks(blocker_id, blocked_id) VALUES($1,$2)")
        .bind(owner.id)
        .bind(blocked.id)
        .execute(&app.pool)
        .await
        .unwrap();
    let (_, body) = create_invite(&app, &owner.token, conv, json!({})).await;
    let code = body["data"]["code"].as_str().unwrap().to_string();

    let (status, body) = accept(&app, &blocked.token, &code).await;
    assert_eq!(status, 410, "{body}");
    assert_eq!(body["error"]["code"], "invite_unusable", "차단이 드러났다");
    let (used,): (i32,) =
        ondol_core::sqlx::query_as("SELECT used_count FROM chat_invites WHERE code = $1")
            .bind(&code)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(used, 0, "거부는 자리를 먹지 않는다");
}

/// 코드만으로 폐기되면 남의 대화 링크를 코드 추측으로 없앨 수 있다.
#[tokio::test]
async fn a_link_cannot_be_revoked_from_another_conversation() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let victim = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    let mine = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    let (_, body) = create_invite(&app, &owner.token, victim, json!({})).await;
    let code = body["data"]["code"].as_str().unwrap().to_string();

    let res = new_client()
        .delete(format!("{}/api/v1/chat/conversations/{mine}/invites/{code}", app.base))
        .bearer_auth(&owner.token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "멱등이라 성공은 한다");
    let (revoked,): (bool,) = ondol_core::sqlx::query_as(
        "SELECT revoked_at IS NOT NULL FROM chat_invites WHERE code = $1",
    )
    .bind(&code)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(!revoked, "다른 대화의 링크가 폐기됐다");
}

// ── 미리보기 ─────────────────────────────────────────────────────────────────

/// 채팅에서 **유일하게** 사용자 없는 토큰으로 도는 경로다 — 앱은 로그인 전에 링크를 연다.
#[tokio::test]
async fn a_preview_works_with_an_app_token_that_has_no_user() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let conv = conversation(&app, owner.id, "group", "private", None, false, &format!("방 {}", uniq())).await;
    let (_, body) = create_invite(&app, &owner.token, conv, json!({})).await;
    let code = body["data"]["code"].as_str().unwrap().to_string();

    let app_token = token(&app, None, SCOPES).await;
    let (status, body) = preview(&app, &app_token, &code).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["participant_count"], 1);
    assert_eq!(body["data"]["usable"], true);
    // 링크를 주운 사람에게 대화를 보여 주면 링크가 곧 열람권이 된다.
    assert!(body["data"].get("participants").is_none(), "참여자 명단이 샜다");
    assert!(body["data"].get("messages").is_none(), "메시지가 샜다");

    // 같은 토큰으로 수락은 안 된다 — "누가 들어왔는가"는 위임된 사용자여야 한다.
    assert_eq!(accept(&app, &app_token, &code).await.0, 403);
}

// ── 공개 채널 ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn the_directory_lists_public_channels_only() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let seeker = actor(&app).await;
    let slug = format!("ch{}", uniq()).to_lowercase();
    // **세 대화가 같은 이름을 공유한다** — 그래야 검색이 셋을 모두 후보로 올리고,
    // 걸러 내는 것이 `visibility` 와 `kind` 조건이라는 것이 실제로 시험된다.
    // (슬러그로만 검색하면 슬러그 없는 그룹은 애초에 후보가 아니라 `kind` 조건이
    //  없어도 테스트가 통과한다 — 사보타주로 확인한 구멍이다.)
    let name = format!("dir{}", uniq());
    let public =
        conversation(&app, owner.id, "channel", "public", Some(slug.clone()), false, &name).await;
    let private_channel =
        conversation(&app, owner.id, "channel", "private", None, false, &name).await;
    // 실수로 공개로 표시된 그룹 — 디렉터리에 나오면 안 된다(종류도 함께 본다).
    let public_group = conversation(&app, owner.id, "group", "public", None, false, &name).await;

    let rows = channels(&app, &seeker.token, &name).await;
    let ids: Vec<i64> = rows.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert!(ids.contains(&public), "공개 채널이 목록에 없다");
    assert!(!ids.contains(&private_channel), "비공개 채널이 샜다");
    assert!(!ids.contains(&public_group), "공개로 표시된 그룹이 샜다");
    assert_eq!(rows[0]["joined"], false);
}

#[tokio::test]
async fn joining_a_public_channel_is_idempotent_and_shows_up_as_joined() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let guest = actor(&app).await;
    let slug = format!("ch{}", uniq()).to_lowercase();
    let conv = conversation(&app, owner.id, "channel", "public", Some(slug.clone()), false,
                            &format!("방 {}", uniq())).await;

    let (status, body) = join(&app, &guest.token, conv).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["joined"], true);
    assert_eq!(join(&app, &guest.token, conv).await.0, 200, "두 번 눌러도 두 번 들어가지 않는다");

    let rows = channels(&app, &guest.token, &slug).await;
    assert_eq!(rows[0]["joined"], true, "화면이 '열기'로 바꿀 근거가 없다");
    assert_eq!(rows[0]["participant_count"], 2);
}

/// 공개 여부만 보고 종류를 보지 않으면 실수로 공개된 그룹에 아무나 들어온다.
#[tokio::test]
async fn a_private_channel_and_a_public_group_both_refuse_a_join() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let guest = actor(&app).await;
    let private_channel = conversation(&app, owner.id, "channel", "private", None, false, &format!("방 {}", uniq())).await;
    let public_group = conversation(&app, owner.id, "group", "public", None, false, &format!("방 {}", uniq())).await;

    for conv in [private_channel, public_group] {
        let (status, body) = join(&app, &guest.token, conv).await;
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["error"]["code"], "not_joinable");
    }
}

/// 디렉터리 경로에는 숨길 것이 없다 — 채널이 있다는 사실은 이미 공개돼 있다.
#[tokio::test]
async fn a_blocked_user_is_refused_plainly_when_joining_a_channel() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let blocked = actor(&app).await;
    let slug = format!("ch{}", uniq()).to_lowercase();
    let conv = conversation(&app, owner.id, "channel", "public", Some(slug), false, &format!("방 {}", uniq())).await;
    ondol_core::sqlx::query("INSERT INTO chat_blocks(blocker_id, blocked_id) VALUES($1,$2)")
        .bind(owner.id)
        .bind(blocked.id)
        .execute(&app.pool)
        .await
        .unwrap();

    let (status, body) = join(&app, &blocked.token, conv).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["code"], "blocked_from_conversation");
}

// ── 공지형 · 생성 ────────────────────────────────────────────────────────────

/// `read_only` 는 이제 실제 컬럼이다 — 하드코딩된 `false` 가 아니라 전송 판정까지 이어진다.
#[tokio::test]
async fn only_the_owner_posts_in_a_read_only_channel() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let member = actor(&app).await;
    let slug = format!("ch{}", uniq()).to_lowercase();
    let conv = conversation(&app, owner.id, "channel", "public", Some(slug), true, &format!("방 {}", uniq())).await;
    join(&app, &member.token, conv).await;

    async fn post(app: &TestApp, tok: &str, conv: i64) -> reqwest::Response {
        new_client()
            .post(format!("{}/api/v1/chat/conversations/{conv}/messages", app.base))
            .bearer_auth(tok)
            .json(&json!({ "content": "안녕" }))
            .send()
            .await
            .unwrap()
    }
    assert_eq!(post(&app, &owner.token, conv).await.status(), 201, "방장은 쓸 수 있다");
    let res = post(&app, &member.token, conv).await;
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "read_only_conversation");
}

#[tokio::test]
async fn creating_a_public_channel_needs_a_valid_free_address() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let slug = format!("ch{}", uniq()).to_lowercase();

    async fn create(app: &TestApp, tok: &str, body: Value) -> (u16, Value) {
        let res = new_client()
            .post(format!("{}/api/v1/chat/conversations", app.base))
            .bearer_auth(tok)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = res.status().as_u16();
        (status, res.json::<Value>().await.unwrap_or(Value::Null))
    }
    let create = |body: Value| create(&app, &owner.token, body);

    // 이름 없는 채널은 디렉터리에서 아무것도 아니다.
    let (status, body) =
        create(json!({ "kind": "channel", "visibility": "public", "slug": slug })).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "title_required");

    // 공개인데 주소가 없으면 디렉터리에서 눌러도 갈 곳이 없다.
    let (status, body) = create(json!({ "kind": "channel", "title": "뉴스", "visibility": "public" })).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], "slug_required");

    let (status, body) =
        create(json!({ "kind": "channel", "title": "뉴스", "visibility": "public", "slug": "!!" }))
            .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "invalid_slug");

    // 제대로 된 요청은 통과하고, 같은 주소를 두 번 쓰면 409 다.
    let ok = json!({ "kind": "channel", "title": "뉴스", "visibility": "public", "slug": slug });
    assert_eq!(create(ok.clone()).await.0, 201);
    let (status, body) = create(ok).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "slug_taken");
}

/// 대소문자를 구분하면 `News` 와 `news` 가 다른 채널이 되어, 링크를 옮겨 적는 사이에
/// 엉뚱한 곳으로 간다 — 정규화가 DB 까지 이어져야 한다.
#[tokio::test]
async fn an_address_is_stored_lowercased() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let slug = format!("Ch{}", uniq());
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(&owner.token)
        .json(&json!({
            "kind": "channel", "title": "뉴스", "visibility": "public", "slug": slug
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["data"]["slug"], slug.to_lowercase());
    // 채널은 가입 이전 대화를 열지 않는다 — 참여가 곧 열람권이 되면 안 된다.
    assert_eq!(body["data"]["history_visibility"], "since_join");
}

/// 채널이 아닌 대화는 공개할 수 없다 — 요청이 public 이어도 private 으로 눌러 담는다.
#[tokio::test]
async fn a_group_asking_to_be_public_is_quietly_kept_private() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let peer = actor(&app).await;
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(&owner.token)
        .json(&json!({
            "kind": "group", "title": "팀방", "participant_ids": [peer.id],
            "visibility": "public", "slug": "team-room", "read_only": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["data"]["visibility"], "private");
    assert_eq!(body["data"]["slug"], Value::Null);
    // 공지형도 채널에서만 뜻이 있다 — 그룹을 공지형으로 만들면 방장의 독백이 된다.
    assert_eq!(body["data"]["read_only"], false);
}

/// 채널은 혼자 시작한다 — 그룹처럼 상대를 요구하면 아무도 모르는 채널을 열 수 없다.
#[tokio::test]
async fn a_channel_can_be_created_with_nobody_else() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let res = new_client()
        .post(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(&owner.token)
        .json(&json!({ "kind": "channel", "title": "혼자 채널" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["data"]["kind"], "channel");
    assert_eq!(body["data"]["visibility"], "private");
}

// ── 방의 정원 · 비밀번호 (§16-3-A, D-221) ─────────────────────────────────

/// 정원·비밀번호는 그룹에는 안 붙는다(§16-3-A 스코프 밖) — 채널에서만 뜻이 있다.
#[tokio::test]
async fn capacity_and_password_are_channel_only_and_ignored_for_groups() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let peer = actor(&app).await;
    let (status, body) = create_channel(
        &app,
        &owner.token,
        json!({
            "kind": "group", "title": "팀방", "participant_ids": [peer.id],
            "max_members": 2, "password": "1234"
        }),
    )
    .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["max_members"], Value::Null);
    assert_eq!(body["data"]["locked"], false);
}

/// 정원 밖 요청은 생성 시점에 거절한다 — 1명은 모순이고 100 초과는 상한의 상한을 넘는다.
#[tokio::test]
async fn absurd_capacity_requests_are_rejected_at_creation() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let slug = format!("cap{}", uniq()).to_lowercase();

    let (status, body) = create_channel(
        &app,
        &owner.token,
        json!({ "kind": "channel", "title": "방", "visibility": "public", "slug": slug, "max_members": 1 }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "capacity_too_low");

    let (status, body) = create_channel(
        &app,
        &owner.token,
        json!({ "kind": "channel", "title": "방", "visibility": "public", "slug": slug, "max_members": 101 }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "capacity_too_high");
}

/// 너무 짧거나 너무 긴 비밀번호는 생성 시점에 거절한다.
#[tokio::test]
async fn absurd_passwords_are_rejected_at_creation() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let slug = format!("pw{}", uniq()).to_lowercase();

    let (status, body) = create_channel(
        &app,
        &owner.token,
        json!({ "kind": "channel", "title": "방", "visibility": "public", "slug": slug, "password": "abc" }),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "password_too_short");
}

/// 비밀방은 목록에 "locked" 로 뜨지만, 비밀번호 없이는 못 들어간다. 틀린 비밀번호는
/// 403, 맞는 비밀번호는 통과 — 해시는 절대 응답에 실리지 않는다.
#[tokio::test]
async fn a_locked_room_shows_up_locked_and_needs_the_right_password() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let stranger = actor(&app).await;
    let slug = format!("secret{}", uniq()).to_lowercase();
    let (status, created) = create_channel(
        &app,
        &owner.token,
        json!({
            "kind": "channel", "title": "비밀방", "visibility": "public", "slug": slug,
            "password": "let-me-in"
        }),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(created["data"]["locked"], true);
    // 응답 어디에도 해시 문자열이 없어야 한다 — `locked` 불리언만.
    assert!(created["data"].get("password_hash").is_none());
    assert!(created["data"].get("password").is_none());
    let conv = created["data"]["id"].as_i64().unwrap();

    let list = channels(&app, &stranger.token, &slug).await;
    assert_eq!(list[0]["locked"], true);

    let (status, body) = join(&app, &stranger.token, conv).await; // 몸통 없음
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "password_required");

    let (status, body) = join_with_password(&app, &stranger.token, conv, "wrong").await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["code"], "wrong_password");

    let (status, body) = join_with_password(&app, &stranger.token, conv, "let-me-in").await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["joined"], true);
}

/// 정원이 찬 방은 더 못 들어간다 — 방장 포함 2명이 정원이면 세 번째는 거절.
#[tokio::test]
async fn a_full_room_refuses_the_next_join() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let first = actor(&app).await;
    let second = actor(&app).await;
    let slug = format!("small{}", uniq()).to_lowercase();
    let (status, created) = create_channel(
        &app,
        &owner.token,
        json!({
            "kind": "channel", "title": "작은방", "visibility": "public", "slug": slug,
            "max_members": 2
        }),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let conv = created["data"]["id"].as_i64().unwrap();

    // 방장(1) + first(2) = 정원. second 는 못 들어간다.
    let (status, body) = join(&app, &first.token, conv).await;
    assert_eq!(status, 201, "{body}");
    let (status, body) = join(&app, &second.token, conv).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "too_many_participants");
}

/// 방장만 정원·비밀번호를 바꾼다. `null` 은 "해제"(무제한/자유 입장)다.
#[tokio::test]
async fn only_the_owner_changes_capacity_and_password() {
    let Some(app) = TestApp::spawn().await else { return };
    let owner = actor(&app).await;
    let member = actor(&app).await;
    let slug = format!("edit{}", uniq()).to_lowercase();
    let (_, created) = create_channel(
        &app,
        &owner.token,
        json!({ "kind": "channel", "title": "방", "visibility": "public", "slug": slug }),
    )
    .await;
    let conv = created["data"]["id"].as_i64().unwrap();
    join(&app, &member.token, conv).await;

    // 멤버는 못 바꾼다.
    let (status, body) = patch_conversation(&app, &member.token, conv, json!({ "max_members": 5 })).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["code"], "not_owner");

    // 방장은 정원을 걸고, 비밀번호를 건다.
    let (status, _) =
        patch_conversation(&app, &owner.token, conv, json!({ "max_members": 5, "password": "guarded" })).await;
    assert_eq!(status, 200);

    let (status, body) = join(&app, &actor(&app).await.token, conv).await; // 몸통 없음, 비밀번호 안 보냄
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "password_required");

    // `null` 로 해제하면 다시 자유 입장이다.
    let (status, _) =
        patch_conversation(&app, &owner.token, conv, json!({ "password": Value::Null })).await;
    assert_eq!(status, 200);
    let (status, body) = join(&app, &actor(&app).await.token, conv).await;
    assert_eq!(status, 201, "{body}");
}
