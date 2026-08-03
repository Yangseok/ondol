//! 공개 채널 생성 레벨 문턱 통합 테스트 (§16-2, D-201 잔여) — 회원 레벨이 도메인 규칙
//! (`domain::chat::ensure_channel_level`, 단위 테스트가 지킨다)을 실제로 통과하는가.
//!
//! `site_settings.chat_channel_min_level`은 전역 싱글톤이라 이 파일을 다른 채팅 테스트
//! 파일(`chat_invites.rs` 등)과 분리했다 — 같은 바이너리 안에서만 병렬 실행되므로
//! (cargo는 테스트 바이너리를 순차 실행한다) 채널을 만드는 다른 테스트와 겹치지 않는다.

mod common;
use common::{new_client, uniq, TestApp};
use ondol_core::serde_json::{json, Value};

const SCOPES: &str = "message:read message:write";

async fn token_for(app: &TestApp, user_id: i64, scopes: &str) -> String {
    let client_id = format!("rbc_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,'',$2,$3,true)",
    )
    .bind(&client_id)
    .bind("레벨테스트앱")
    .bind(scopes)
    .execute(&app.pool)
    .await
    .unwrap();
    let (cdb,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM api_clients WHERE client_id=$1")
        .bind(&client_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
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

/// 회원가입 후 지정 레벨로 올리고, 그 회원의 (id, 사용자 위임 토큰)을 함께 돌려준다.
async fn actor_with_level(app: &TestApp, level: i64) -> (i64, String) {
    let u = app.register_level(level).await;
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(&u.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    (id, token_for(app, id, SCOPES).await)
}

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

/// 채널 생성은 설정된 레벨 미만이면 거부되고, 그룹은 같은 회원이라도 영향받지 않는다
/// — 문턱은 스스로 열리는 채널에만 있다(그룹·1:1은 초대로만 사람이 들어온다).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_channel_creation_is_gated_by_member_level() {
    let Some(app) = TestApp::spawn().await else { return };
    app.set_setting("chat_channel_min_level", "5").await;

    let (_low_id, low) = actor_with_level(&app, 2).await;
    let (peer_id, _peer) = actor_with_level(&app, 2).await;
    let slug = format!("ch{}", uniq()).to_lowercase();
    let (status, body) = create(
        &app,
        &low,
        json!({ "kind": "channel", "title": "뉴스", "visibility": "public", "slug": slug }),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["code"], "channel_level_too_low");

    // 그룹은 문턱과 무관하다 — 같은 낮은 레벨 회원도 그대로 만들 수 있다.
    let (status, body) = create(
        &app,
        &low,
        json!({ "kind": "group", "title": "잡담", "participant_ids": [peer_id] }),
    )
    .await;
    assert_eq!(status, 201, "{body}");

    // 문턱을 넘는 레벨이면 같은 요청이 통과한다.
    let (_high_id, high) = actor_with_level(&app, 5).await;
    let (status, body) = create(
        &app,
        &high,
        json!({ "kind": "channel", "title": "뉴스", "visibility": "public", "slug": slug }),
    )
    .await;
    assert_eq!(status, 201, "{body}");

    // 원상복구(개발 DB 보호) — 기본값(문턱 없음)으로.
    app.set_setting("chat_channel_min_level", "1").await;
}
