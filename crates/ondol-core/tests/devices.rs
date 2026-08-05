//! 내 기기 관리 통합 테스트 (§12-2, D-172) — 등록(로그인)·목록·이름 변경·원격 로그아웃.
//!
//! 순수 규칙(`devices_to_evict`·`should_touch_last_seen`·`validate_registration`)은
//! `domain::device` 단위 테스트가 지킨다. 여기서 확인하는 것은 **그 규칙이 실제 로그인
//! 요청·토큰 발급·HTTP 경로를 통과해도 그대로인가**다.

mod common;
use common::{new_client, uniq, TestApp, PW};
use ondol_core::serde_json::{json, Value};

const SCOPES: &str = "message:read message:write";

async fn user_id_of(app: &TestApp, username: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    id
}

async fn first_party_client(app: &TestApp) -> String {
    let client_id = format!("rbc_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, client_type, first_party, is_active)
         VALUES($1,'',$2,$3,'public',true,true)",
    )
    .bind(&client_id)
    .bind("테스트앱")
    .bind(SCOPES)
    .execute(&app.pool)
    .await
    .unwrap();
    client_id
}

/// 기기 정보를 실어 로그인한다 — 등록 경로는 이것뿐이다(별도 등록 API 없음).
async fn login_with_device(app: &TestApp, client_id: &str, login_id: &str, device_id: &str) -> Value {
    let res = new_client()
        .post(format!("{}/api/v1/auth/login", app.base))
        .json(&json!({
            "client_id": client_id, "login_id": login_id, "password": PW,
            "device": { "device_id": device_id, "platform": "ios", "model": "iPhone 15", "os_version": "17.2", "app_version": "1.0" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "{:?}", res.text().await);
    res.json().await.unwrap()
}

async fn devices(app: &TestApp, token: &str) -> Vec<Value> {
    new_client()
        .get(format!("{}/api/v1/auth/devices", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["data"]
        .as_array()
        .cloned()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logging_in_with_a_device_registers_it_and_marks_it_current() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let did = format!("dev-{}", uniq());
    let session = login_with_device(&app, &client_id, &user.username, &did).await;
    let token = session["access_token"].as_str().unwrap();

    let list = devices(&app, token).await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["device_id"], did);
    assert_eq!(list[0]["current"], true, "지금 이 토큰이 쓴 기기여야 한다");
    assert_eq!(list[0]["model"], "iPhone 15");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logging_in_again_from_the_same_device_does_not_duplicate_it() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let did = format!("dev-{}", uniq());
    login_with_device(&app, &client_id, &user.username, &did).await;
    let session2 = login_with_device(&app, &client_id, &user.username, &did).await;
    let token2 = session2["access_token"].as_str().unwrap();

    let list = devices(&app, token2).await;
    assert_eq!(list.len(), 1, "같은 device_id 는 새 행을 만들지 않는다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn renaming_a_device_only_changes_the_label() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let did = format!("dev-{}", uniq());
    let session = login_with_device(&app, &client_id, &user.username, &did).await;
    let token = session["access_token"].as_str().unwrap();

    let res = new_client()
        .patch(format!("{}/api/v1/auth/devices/{did}", app.base))
        .bearer_auth(token)
        .json(&json!({ "label": "내 아이폰" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    let list = devices(&app, token).await;
    assert_eq!(list[0]["label"], "내 아이폰");
    assert_eq!(list[0]["model"], "iPhone 15", "이름 말고는 그대로");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn renaming_someone_elses_device_is_404_not_someone_elses_data() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let did = format!("dev-{}", uniq());
    login_with_device(&app, &client_id, &user.username, &did).await;

    // 다른 회원의 토큰으로 시도.
    let other = app.register().await;
    let session2 = login_with_device(&app, &client_id, &other.username, &format!("dev-{}", uniq())).await;
    let other_token = session2["access_token"].as_str().unwrap();

    let res = new_client()
        .patch(format!("{}/api/v1/auth/devices/{did}", app.base))
        .bearer_auth(other_token)
        .json(&json!({ "label": "가로채기" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoking_the_device_this_request_used_logs_it_out_immediately() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let did = format!("dev-{}", uniq());
    let session = login_with_device(&app, &client_id, &user.username, &did).await;
    let token = session["access_token"].as_str().unwrap();

    let res = new_client()
        .delete(format!("{}/api/v1/auth/devices/{did}", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    // **같은 토큰**으로 다음 요청 — 그 자리에서 로그아웃됐어야 한다(D-157).
    let res = new_client()
        .get(format!("{}/api/v1/auth/devices", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401, "폐기된 기기의 토큰은 즉시 무효여야 한다");

    // 두 번째 폐기 시도는 404(이미 없는 기기) — 멱등하지 않되 사용자에게 뭐가 문제인지는 분명하다.
    let res = new_client()
        .delete(format!("{}/api/v1/auth/devices/{did}", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401, "토큰 자체가 이미 무효");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoking_a_device_kills_its_refresh_token_too() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let did = format!("dev-{}", uniq());
    let session = login_with_device(&app, &client_id, &user.username, &did).await;
    let access = session["access_token"].as_str().unwrap();
    let refresh = session["refresh_token"].as_str().unwrap();

    new_client()
        .delete(format!("{}/api/v1/auth/devices/{did}", app.base))
        .bearer_auth(access)
        .send()
        .await
        .unwrap();

    let res = new_client()
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", &client_id)])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400, "폐기된 기기의 refresh_token 으로 새 토큰을 못 받아야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refreshing_carries_the_device_id_forward_so_revocation_keeps_working() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let did = format!("dev-{}", uniq());
    let session = login_with_device(&app, &client_id, &user.username, &did).await;
    let refresh = session["refresh_token"].as_str().unwrap();

    let res = new_client()
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", &client_id)])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let refreshed: Value = res.json().await.unwrap();
    let new_access = refreshed["access_token"].as_str().unwrap();

    // 새로 발급된(회전된) 토큰도 여전히 이 기기에 묶여 있어야 한다 — 지금 그 기기를 지우면
    // 회전된 토큰도 함께 죽어야 "원격 로그아웃"이 refresh 뒤에도 유효하다.
    let res = new_client()
        .delete(format!("{}/api/v1/auth/devices/{did}", app.base))
        .bearer_auth(new_access)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let res = new_client()
        .get(format!("{}/api/v1/auth/devices", app.base))
        .bearer_auth(new_access)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401, "회전된 토큰도 폐기됐어야 한다 — device_id 가 안 이어졌다면 이게 통과한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_beyond_the_active_limit_evicts_the_oldest_one() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let uid = user_id_of(&app, &user.username).await;
    let client_id = first_party_client(&app).await;

    // 상한(20)에 딱 맞게 미리 심는다 — 가장 오래된 것부터 순서를 매긴다.
    let mut oldest_id = String::new();
    for i in 0..20 {
        let did = format!("seed-{}-{}", i, uniq());
        if i == 0 {
            oldest_id = did.clone();
        }
        ondol_core::sqlx::query(
            "INSERT INTO user_devices(user_id, device_id, platform, last_seen_at)
             VALUES($1, $2, 'ios', now() - ($3 || ' minutes')::interval)",
        )
        .bind(uid)
        .bind(&did)
        .bind((20 - i).to_string())
        .execute(&app.pool)
        .await
        .unwrap();
    }

    // 21번째(새 기기) 로그인 — 상한을 넘기므로 가장 오래된 것이 밀려나야 한다.
    let did = format!("dev-{}", uniq());
    let session = login_with_device(&app, &client_id, &user.username, &did).await;
    let token = session["access_token"].as_str().unwrap();

    let list = devices(&app, token).await;
    assert_eq!(list.len(), 20, "상한을 넘지 않는다");
    assert!(
        !list.iter().any(|d| d["device_id"] == oldest_id),
        "가장 오래 미사용한 기기가 밀려나야 한다"
    );
    assert!(list.iter().any(|d| d["device_id"] == did), "새 기기는 들어와 있어야 한다");
}
