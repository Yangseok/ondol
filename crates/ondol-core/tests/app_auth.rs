//! 앱 로그인 통합 테스트 (§11-1, D-137) — 1st-party 관문·캡차 챌린지·유예 계정.
//!
//! 판정 규칙 자체는 `domain::app_auth` 단위 테스트가 지킨다. 여기서 확인하는 것은
//! **그 규칙이 실제 HTTP 경로와 스키마를 통과해도 그대로인가**다.
//!
//! 스로틀 카운터는 `(IP, 아이디)` 키를 쓴다 — 테스트 아이디가 매번 달라(`uniq()`) 서로의
//! 실패 누적에 끼어들지 않으므로, 같은 IP(127.0.0.1)에서 병렬로 돌아도 간섭이 없다.

mod common;
use common::{new_client, uniq, TestApp, PW};
use ondol_core::serde_json::{json, Value};

const SCOPES: &str = "message:read message:write";

/// 1st-party 클라이언트를 하나 만든다 — 시드된 앱 클라이언트를 건드리지 않기 위해서다
/// (테스트가 공유 자원을 고치면 다른 테스트가 그 영향을 받는다, D-182).
async fn first_party_client(app: &TestApp) -> String {
    client_with(app, true, true).await
}

async fn client_with(app: &TestApp, first_party: bool, is_active: bool) -> String {
    let client_id = format!("rbc_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, client_type, first_party, is_active)
         VALUES($1,'',$2,$3,'public',$4,$5)",
    )
    .bind(&client_id)
    .bind("테스트앱")
    .bind(SCOPES)
    .bind(first_party)
    .bind(is_active)
    .execute(&app.pool)
    .await
    .unwrap();
    client_id
}

async fn login(app: &TestApp, body: Value) -> reqwest::Response {
    new_client()
        .post(format!("{}/api/v1/auth/login", app.base))
        .json(&body)
        .send()
        .await
        .expect("로그인 요청 실패")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_party_client_gets_a_user_delegated_token() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;

    let res = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW }),
    )
    .await;
    assert_eq!(res.status(), 200, "1st-party 클라이언트는 통과한다");
    let body: Value = res.json().await.unwrap();

    assert!(body["access_token"].as_str().unwrap().starts_with("rbt_"));
    assert!(body["refresh_token"].as_str().unwrap().starts_with("rbr_"));
    assert_eq!(body["token_type"], "Bearer");
    // 앱 계약은 **배열**이다(`AuthSession.scopes: string[]`) — OAuth 토큰 응답의 공백 구분
    // 문자열과 다르다. 앱이 `includes()` 로 판정하므로 여기서 어긋나면 조용히 권한이 없어진다.
    assert_eq!(body["scopes"], json!(["message:read", "message:write"]));
    assert_eq!(body["user"]["name"], user.nickname);

    // 발급된 토큰이 **실제로 채팅에 통한다** — 사용자 위임 토큰이어야 "내 대화"가 성립한다.
    let token = body["access_token"].as_str().unwrap();
    let res = new_client()
        .get(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "발급 토큰으로 채팅 조회가 되어야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn third_party_clients_cannot_use_the_password_door() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    // `first_party` 없이 등록된 평범한 클라이언트 — 여기가 열리면 서드파티가 우리 회원의
    // 비밀번호를 직접 받게 되고, OAuth 를 둔 이유가 무너진다.
    let client_id = client_with(&app, false, true).await;

    let res = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW }),
    )
    .await;
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "client_not_first_party");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_client_id_answers_exactly_like_a_third_party_one() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let res = login(
        &app,
        json!({ "client_id": format!("없는{}", uniq()), "login_id": user.username, "password": PW }),
    )
    .await;
    // 구분해 답하면 `client_id` 를 하나씩 넣어 보며 **등록된 앱 목록을 알아낼 수 있다.**
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "client_not_first_party");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_suspended_client_says_it_is_suspended() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = client_with(&app, true, false).await;

    let res = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW }),
    )
    .await;
    // 정지된 1st-party 앱에 `not_first_party` 를 주면 운영자가 "왜 우리 앱이 서드파티냐"를
    // 쫓느라 정지 사실을 못 본다 — 원인과 다른 증상을 보이면 안 된다.
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "client_disabled");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_id_and_wrong_password_are_indistinguishable() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;

    let bad_password = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": "틀린비밀번호" }),
    )
    .await;
    let no_such_user = login(
        &app,
        json!({ "client_id": client_id, "login_id": format!("없는{}", uniq()), "password": PW }),
    )
    .await;

    assert_eq!(bad_password.status(), 401);
    assert_eq!(no_such_user.status(), 401);
    let a: Value = bad_password.json().await.unwrap();
    let b: Value = no_such_user.json().await.unwrap();
    // 같아야 한다 — 다르면 아이디만 넣어 보며 **계정의 존재 여부**를 알아낼 수 있다.
    assert_eq!(a["error"]["code"], "invalid_credentials");
    assert_eq!(a, b, "두 실패는 응답이 완전히 같아야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn captcha_arrives_with_the_question_not_just_a_code() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let wrong = json!({ "client_id": client_id, "login_id": user.username, "password": "틀림" });

    // 캡차 임계(domain::app_auth::CAPTCHA_AFTER_FAILS)까지 실패를 쌓는다.
    let mut res = login(&app, wrong.clone()).await;
    for _ in 0..ondol_core::domain::app_auth::CAPTCHA_AFTER_FAILS {
        res = login(&app, wrong.clone()).await;
    }
    assert_eq!(res.status(), 403, "임계를 넘으면 캡차를 요구한다");
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "captcha_required");

    // **문제가 함께 와야 한다.** 코드만 주면 앱에는 입력칸만 생기고 무엇을 보고 답하는지가 없다.
    let c = &body["challenge"];
    assert!(c["id"].as_str().is_some_and(|s| !s.is_empty()), "챌린지 id: {c}");
    assert_eq!(c["kind"], "arithmetic", "기본 프로바이더는 산술 (D-091)");
    let question = c["question"].as_str().expect("산술은 문제 문자열이 있어야 한다");
    assert!(question.contains('+'), "문제 형식 'a + b': {question}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn solving_the_captcha_lets_the_login_through_and_a_wrong_answer_issues_a_new_one() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let wrong = json!({ "client_id": client_id, "login_id": user.username, "password": "틀림" });

    let mut res = login(&app, wrong.clone()).await;
    for _ in 0..ondol_core::domain::app_auth::CAPTCHA_AFTER_FAILS {
        res = login(&app, wrong.clone()).await;
    }
    let body: Value = res.json().await.unwrap();
    let first_id = body["challenge"]["id"].as_str().unwrap().to_string();
    let question = body["challenge"]["question"].as_str().unwrap().to_string();

    // ① 틀린 답 → **새 문제**가 온다. 같은 문제를 다시 주면 산술은 후보가 18개뿐이라 전수로 뚫린다.
    let res = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW,
                "captcha": { "id": first_id, "answer": "-1" } }),
    )
    .await;
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "captcha_required");
    let second_id = body["challenge"]["id"].as_str().unwrap().to_string();
    assert_ne!(second_id, first_id, "틀리면 새 챌린지를 발급한다");

    // ② 맞은 답 + 맞은 비밀번호 → 통과. 캡차는 잠금 앞의 완충이지 벽이 아니다.
    let answer = solve(body["challenge"]["question"].as_str().unwrap());
    let res = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW,
                "captcha": { "id": second_id, "answer": answer.to_string() } }),
    )
    .await;
    assert_eq!(res.status(), 200, "캡차를 맞히면 로그인이 성립한다 (첫 문제: {question})");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_solved_challenge_cannot_be_replayed() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    let wrong = json!({ "client_id": client_id, "login_id": user.username, "password": "틀림" });

    let mut res = login(&app, wrong.clone()).await;
    for _ in 0..ondol_core::domain::app_auth::CAPTCHA_AFTER_FAILS {
        res = login(&app, wrong.clone()).await;
    }
    let body: Value = res.json().await.unwrap();
    let id = body["challenge"]["id"].as_str().unwrap().to_string();
    let answer = solve(body["challenge"]["question"].as_str().unwrap()).to_string();

    // 같은 (id, 정답) 쌍을 두 번 쓴다. 두 번째는 통하지 않아야 한다 — 통하면 한 번 푼 캡차로
    // 무한히 시도할 수 있고, 그건 캡차가 없는 것과 같다.
    let ok = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": "또틀림",
                "captcha": { "id": id, "answer": answer } }),
    )
    .await;
    assert_eq!(ok.status(), 401, "캡차는 맞았고 비밀번호가 틀렸다");

    let replay = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW,
                "captcha": { "id": id, "answer": answer } }),
    )
    .await;
    assert_eq!(replay.status(), 403, "쓴 챌린지는 재사용되지 않는다");
    let body: Value = replay.json().await.unwrap();
    assert_eq!(body["error"]["code"], "captcha_required");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn withdrawal_pending_gets_the_purge_date_instead_of_a_token() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;
    // 탈퇴 유예 상태를 직접 만든다(웹 탈퇴 플로우를 다시 타지 않는다 — 여기 관심은 로그인 응답이다).
    ondol_core::sqlx::query("UPDATE users SET deleted_at = now() WHERE username = $1")
        .bind(&user.username)
        .execute(&app.pool)
        .await
        .unwrap();

    let res = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW }),
    )
    .await;
    // **조용히 되살리지 않는다** (D-175) — 사용자가 누른 "삭제"가 삭제로 남으려면,
    // 되돌리는 것도 누군가 명시적으로 눌러야 한다.
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "withdrawal_pending");
    assert!(body["access_token"].is_null(), "토큰을 주면 안 된다");
    // 언제까지 되돌릴 수 있는지 모르면 사용자가 결정할 수 없다.
    assert!(
        body["pending"]["purge_at"].as_str().is_some_and(|s| s.contains('T')),
        "영구 삭제 예정일이 있어야 한다: {body}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requested_scopes_cannot_exceed_what_the_client_was_granted() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;

    let res = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW,
                // 앱 번들은 뜯어볼 수 있다 — 요청 스코프는 사용자가 고칠 수 있는 값이다.
                "scope": "message:read board:write admin:all" }),
    )
    .await;
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["scopes"], json!(["message:read"]), "승인된 것 안에서만 고른다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_seeded_app_client_is_first_party_so_the_app_can_actually_log_in() {
    let Some(app) = TestApp::spawn().await else { return };
    // 시드가 없으면 엔드포인트는 존재하지만 통과할 수 있는 클라이언트가 하나도 없다 —
    // 기능이 있으나 닿을 수 없는 상태가 된다.
    let row: Option<(bool, String)> =
        ondol_core::sqlx::query_as("SELECT first_party, scopes FROM api_clients WHERE client_id = $1")
            .bind(ondol_core::APP_CLIENT_ID)
            .fetch_optional(&app.pool)
            .await
            .unwrap();
    let (first_party, scopes) = row.expect("앱 클라이언트가 시드돼 있어야 한다");
    assert!(first_party, "시드된 앱 클라이언트는 1st-party 여야 한다");
    assert!(scopes.contains("message:read"), "채팅 스코프가 있어야 한다: {scopes}");
}

/// "3 + 4" → 7. 테스트가 캡차를 푸는 유일한 방법이다(정답은 서버만 안다).
fn solve(question: &str) -> i64 {
    let (a, b) = question.split_once('+').expect("산술 문제 형식 'a + b'");
    a.trim().parse::<i64>().unwrap() + b.trim().parse::<i64>().unwrap()
}

// ─────────────────── 계정 삭제 (§11-4 2-12 · App Store 5.1.1(v)) ───────────────────

/// 앱 로그인으로 실제 토큰을 받는다 — 삭제 경로가 요구하는 것이 그것이다.
async fn logged_in(app: &TestApp) -> (common::User, String, String) {
    let user = app.register().await;
    let client_id = first_party_client(app).await;
    let res = login(
        app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW }),
    )
    .await;
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    let token = body["access_token"].as_str().unwrap().to_string();
    (user, client_id, token)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn withdrawal_options_report_what_the_account_actually_has() {
    let Some(app) = TestApp::spawn().await else { return };
    let (_user, _cid, token) = logged_in(&app).await;

    let res = new_client()
        .get(format!("{}/api/v1/auth/withdrawal-options", app.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    // 비밀번호로 가입한 회원이므로 비밀번호 수단이 있다 (`password_set_at` 이 근거, D-175).
    assert_eq!(body["has_password"], true);
    // 유예 일수를 함께 준다 — "며칠 뒤 영구 삭제"를 누르기 전에 알려야 한다.
    assert!(body["grace_days"].as_i64().is_some(), "유예 일수가 있어야 한다: {body}");
    // 소셜 재인증 경로는 앱 소셜 로그인과 함께 온다 — 지금 목록을 주면 앱이
    // **누르면 실패하는 버튼**을 그린다.
    assert_eq!(body["social_providers"], json!([]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_the_account_revokes_every_token_of_that_account() {
    let Some(app) = TestApp::spawn().await else { return };
    let (_user, _cid, token) = logged_in(&app).await;

    let res = new_client()
        .delete(format!("{}/api/v1/auth/account", app.base))
        .bearer_auth(&token)
        .json(&json!({ "kind": "password", "password": PW }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "본인 비밀번호로는 지울 수 있다");
    let body: Value = res.json().await.unwrap();
    // 유예 정책(기본 7일)이면 영구 삭제 예정일이 온다 — 웹과 같은 설정을 읽는다.
    assert!(
        body["purge_at"].as_str().is_some_and(|s| s.contains('T')),
        "유예가 있으면 영구 삭제 예정일: {body}"
    );

    // **토큰이 죽어야 한다.** 아니면 사용자는 "지웠는데 아직 로그인돼 있다"를 본다.
    let res = new_client()
        .get(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401, "탈퇴 후 토큰은 통하지 않는다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_password_does_not_delete_the_account() {
    let Some(app) = TestApp::spawn().await else { return };
    let (_user, _cid, token) = logged_in(&app).await;

    let res = new_client()
        .delete(format!("{}/api/v1/auth/account", app.base))
        .bearer_auth(&token)
        .json(&json!({ "kind": "password", "password": "틀린비밀번호" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_credentials");

    // 계정은 그대로여야 한다 — 실패한 삭제가 절반만 일어나면 안 된다.
    let res = new_client()
        .get(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "실패한 삭제는 토큰도 건드리지 않는다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn social_proof_is_refused_rather_than_accepted_without_ownership_check() {
    let Some(app) = TestApp::spawn().await else { return };
    let (_user, _cid, token) = logged_in(&app).await;

    let res = new_client()
        .delete(format!("{}/api/v1/auth/account", app.base))
        .bearer_auth(&token)
        .json(&json!({ "kind": "social", "provider": "kakao" }))
        .send()
        .await
        .unwrap();
    // 소유 확인 없이 소셜 증빙을 만들면 **아무 소셜 계정으로 남의 계정을 지울 수 있다** (D-177).
    // 확인 경로가 생기기 전까지 거부하는 것이 정직하다 — 조용히 통과시키는 쪽이 사고다.
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "reauth_required");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_token_without_a_user_cannot_delete_anyone() {
    let Some(app) = TestApp::spawn().await else { return };
    // client_credentials 로 받은 앱 토큰에는 "나"가 없다 — 그런 토큰이 삭제 경로를 지나면
    // 누구의 계정을 지우는지가 정해지지 않는다.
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
        .delete(format!("{}/api/v1/auth/account", app.base))
        .bearer_auth(&token)
        .json(&json!({ "kind": "password", "password": PW }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "user_token_required");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restore_undoes_a_withdrawal_and_only_when_asked_explicitly() {
    let Some(app) = TestApp::spawn().await else { return };
    let (user, client_id, token) = logged_in(&app).await;

    // 앱에서 탈퇴한다(유예 삭제).
    let res = new_client()
        .delete(format!("{}/api/v1/auth/account", app.base))
        .bearer_auth(&token)
        .json(&json!({ "kind": "password", "password": PW }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    // ① 로그인은 **되살리지 않는다** — 유예 상태를 알려 주고 멈춘다 (D-175).
    let res = login(
        &app,
        json!({ "client_id": client_id, "login_id": user.username, "password": PW }),
    )
    .await;
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "withdrawal_pending");

    // ② 명시적으로 복구를 누르면 되살아나고 그 자리에서 로그인된다.
    let res = new_client()
        .post(format!("{}/api/v1/auth/restore", app.base))
        .json(&json!({ "client_id": client_id, "login_id": user.username, "password": PW }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "복구 후 토큰을 받는다");
    let body: Value = res.json().await.unwrap();
    let new_token = body["access_token"].as_str().unwrap();

    // ③ 복구된 계정으로 실제로 쓸 수 있어야 한다 — 되살렸다면서 못 쓰면 되살린 것이 아니다.
    let res = new_client()
        .get(format!("{}/api/v1/chat/conversations", app.base))
        .bearer_auth(new_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restoring_an_account_that_is_not_withdrawing_is_a_conflict_not_a_login() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let client_id = first_party_client(&app).await;

    let res = new_client()
        .post(format!("{}/api/v1/auth/restore", app.base))
        .json(&json!({ "client_id": client_id, "login_id": user.username, "password": PW }))
        .send()
        .await
        .unwrap();
    // 되돌릴 것이 없는데 토큰을 주면 이 경로가 두 번째 로그인 문이 된다 — 관문이 둘이면
    // 한쪽에만 방어를 붙이는 실수가 언젠가 난다.
    assert_eq!(res.status(), 409);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "not_withdrawing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restore_also_goes_through_the_first_party_gate() {
    let Some(app) = TestApp::spawn().await else { return };
    let user = app.register().await;
    let third = client_with(&app, false, true).await;

    let res = new_client()
        .post(format!("{}/api/v1/auth/restore", app.base))
        .json(&json!({ "client_id": third, "login_id": user.username, "password": PW }))
        .send()
        .await
        .unwrap();
    // 관문이 로그인에만 있으면 복구 경로가 **비밀번호를 받는 두 번째 열린 문**이 된다.
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "client_not_first_party");
}

// ─────────────────── Apple 로그인 (§11-1 · App Store 4.8) ───────────────────
//
// **여기서 확인하는 것과 못 하는 것**: `identityToken` 서명 검증은 실제 키쌍으로 서명한 토큰을
// 써서 `security::apple` 단위 테스트가 덮는다(다른 키·`alg:none`·만료·aud 위조·키 회전 11건).
// 여기서는 그 앞의 **HTTP 계층 판정**만 본다 — 자격증명이 없는 사이트의 응답과 1st-party 관문.
//
// 유효한 토큰으로 끝까지 가는 경로는 **Apple 자격증명이 필요하다**(JWKS 는 Apple 호스트에서
// 온다). 그 왕복은 자동 테스트로 닫히지 않는 구간이라 ROADMAP 에 수동 확인 항목으로 남긴다 —
// PG 샌드박스(D-117)와 같은 취급이다.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn apple_sign_in_is_absent_rather_than_broken_when_unconfigured() {
    let Some(app) = TestApp::spawn().await else { return };
    let client_id = first_party_client(&app).await;

    let res = new_client()
        .post(format!("{}/api/v1/auth/social/apple", app.base))
        .json(&json!({ "client_id": client_id, "identity_token": "eyJraWQiOiJ4In0.e30.x" }))
        .send()
        .await
        .unwrap();
    // 켜지지 않은 기능을 500 으로 알리지 않는다 (D-026) — 파생 사이트는 Apple 없이도 돈다.
    assert_eq!(res.status(), 501);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "provider_disabled");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn apple_sign_in_goes_through_the_first_party_gate_before_anything_else() {
    let Some(app) = TestApp::spawn().await else { return };
    let third = client_with(&app, false, true).await;

    let res = new_client()
        .post(format!("{}/api/v1/auth/social/apple", app.base))
        .json(&json!({ "client_id": third, "identity_token": "eyJraWQiOiJ4In0.e30.x" }))
        .send()
        .await
        .unwrap();
    // 관문이 먼저다. 뒤에 두면 서드파티가 이 경로로 **토큰 검증 서비스**를 공짜로 쓴다
    // (그리고 Apple 자격증명 설정 여부까지 알아낼 수 있다).
    assert_eq!(res.status(), 403);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["code"], "client_not_first_party");
}
