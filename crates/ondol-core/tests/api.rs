//! 외부 연동 API 테스트 (D-057) — client_credentials 토큰 발급 + 읽기 엔드포인트 + 인증/스코프.

mod common;
use common::{location, new_client, uniq, TestApp};
use ondol_core::serde_json::Value;

/// api_clients 행을 직접 만들어 (client_id, secret)을 돌려준다.
async fn make_client(app: &TestApp, scopes: &str) -> (String, String) {
    let secret = format!("rbs_{}", uniq());
    let client_id = format!("rbc_{}", uniq());
    let hash = ondol_core::bcrypt::hash(&secret, ondol_core::bcrypt::DEFAULT_COST).unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,$2,$3,$4,true)",
    )
    .bind(&client_id)
    .bind(&hash)
    .bind("테스트앱")
    .bind(scopes)
    .execute(&app.pool)
    .await
    .unwrap();
    (client_id, secret)
}

async fn token(app: &TestApp, cid: &str, secret: &str, scope: &str) -> String {
    let c = new_client();
    let res = c
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[
            ("grant_type", "client_credentials"),
            ("client_id", cid),
            ("client_secret", secret),
            ("scope", scope),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "토큰 발급 200");
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    j["access_token"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_credentials_and_read() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board_levels(1, 1, 1).await; // 공개 게시판
    let (cid, secret) = make_client(&app, "board:read shop:read wiki:read search:read").await;
    let tok = token(&app, &cid, &secret, "board:read").await;

    let c = new_client();
    let res = c
        .get(format!("{}/api/v1/boards", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers().get("x-request-id").is_some(), "X-Request-Id 헤더 부여");
    assert!(res.headers().get("x-ratelimit-limit").is_some(), "레이트리밋 헤더");
    let body = res.text().await.unwrap();
    assert!(body.contains(&slug), "생성한 게시판이 목록에 보여야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_web_path_returns_html_404_not_api_error() {
    let Some(app) = TestApp::spawn().await else { return };
    // 없는 웹 경로는 API 토큰 검사를 거치지 않고 친절한 404 HTML 페이지여야 한다
    let res = app.get("/ss").await;
    assert_eq!(res.status(), 404);
    let body = res.text().await.unwrap();
    assert!(!body.contains("invalid_token"), "없는 웹 경로가 API 인증을 거치면 안 됨");
    assert!(body.contains("페이지를 찾을 수 없습니다"), "HTML 404 에러 페이지여야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_api_path_returns_json_404() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();
    let res = c.get(format!("{}/api/v1/does-not-exist", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 404);
    assert!(res.text().await.unwrap().contains("not_found"), "API 미존재 경로는 JSON 404");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_missing_token_and_wrong_scope() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();

    // 토큰 없이 → 401
    let res = c.get(format!("{}/api/v1/boards", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 401, "토큰 없으면 401");

    // board:read만 가진 토큰으로 상점 호출 → 403 forbidden_scope
    let (cid, secret) = make_client(&app, "board:read").await;
    let tok = token(&app, &cid, &secret, "board:read").await;
    let res = c
        .get(format!("{}/api/v1/shop/products", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403, "스코프 없으면 403");
    assert!(res.text().await.unwrap().contains("forbidden_scope"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn developer_creates_app_and_admin_approves() {
    let Some(app) = TestApp::spawn().await else { return };
    let dev = app.register().await;

    // 개발자: 읽기+쓰기 스코프로 앱 생성
    let res = app
        .post_form(
            &dev.client,
            "/developer/apps",
            "/developer/apps",
            &[
                ("name", "내 연동앱"),
                ("description", "테스트"),
                ("scopes", "board:read"),
                ("scopes", "board:write"),
            ],
        )
        .await;
    assert_eq!(location(&res), "/developer/apps", "PRG (D-307)");
    let body = app.cget_text(&dev.client, "/developer/apps").await;
    assert!(body.contains("client_secret"), "시크릿 1회 노출");
    assert!(body.contains("rbc_"), "client_id 표시");

    // 읽기는 즉시 활성, 쓰기는 승인 대기
    let (scopes, pending): (String, String) = ondol_core::sqlx::query_as(
        "SELECT scopes, pending_scopes FROM api_clients WHERE owner_user_id=(SELECT id FROM users WHERE username=$1)",
    )
    .bind(&dev.username)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(scopes.trim(), "board:read");
    assert_eq!(pending.trim(), "board:write");

    // 관리자: 목록에 보이고, 승인하면 활성화
    let admin = app.register_admin().await;
    assert!(app.cget_text(&admin.client, "/admin/api").await.contains("내 연동앱"));
    let (cid,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT id FROM api_clients WHERE owner_user_id=(SELECT id FROM users WHERE username=$1)",
    )
    .bind(&dev.username)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let res = app
        .post_form(&admin.client, &format!("/admin/api/{cid}/approve"), "/admin/api", &[])
        .await;
    assert_eq!(res.status(), 303);
    let (scopes2, pending2): (String, String) =
        ondol_core::sqlx::query_as("SELECT scopes, pending_scopes FROM api_clients WHERE id=$1")
            .bind(cid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(scopes2.contains("board:write"), "승인 후 활성 스코프에 포함");
    assert_eq!(pending2.trim(), "", "대기 비워짐");
}

// ───────────────────── 채팅 스코프는 회원 셀프서비스에서 뺀다 (D-207) ─────────────────────
//
// 동의는 승인하는 한 사람의 것인데 채팅에서 읽히는 것은 그 사람과 상대방 둘의 대화라,
// 다른 스코프처럼 회원이 고르거나 승인 대기로 요청할 수 없다 — 선택지 자체가 없다.

/// 회원이 `/developer/apps`에 `message:*`를 제출해도 활성·대기 어느 쪽에도 들어가지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn member_cannot_grant_chat_scopes_via_self_service() {
    let Some(app) = TestApp::spawn().await else { return };
    let dev = app.register().await;

    let res = app
        .post_form(
            &dev.client,
            "/developer/apps",
            "/developer/apps",
            &[
                ("name", "채팅 시도앱"),
                ("scopes", "board:read"),
                ("scopes", "message:read"),
                ("scopes", "message:write"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303, "PRG (D-307)");

    let (scopes, pending): (String, String) = ondol_core::sqlx::query_as(
        "SELECT scopes, pending_scopes FROM api_clients WHERE owner_user_id=(SELECT id FROM users WHERE username=$1)",
    )
    .bind(&dev.username)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(scopes.trim(), "board:read", "고른 채팅 스코프는 조용히 걸러져야 한다");
    assert!(!pending.contains("message"), "승인 대기로도 넘어가면 안 된다: {pending}");

    // 생성 폼 자체에 채팅 체크박스가 없어야 한다 — 선택지가 안 보이는 것도 계약의 일부.
    let page = app.cget_text(&dev.client, "/developer/apps").await;
    assert!(!page.contains("value=\"message:read\""), "회원 폼에 채팅 스코프 체크박스가 없어야 한다");
}

/// 일반 회원은 `/admin/api/apps`에 닿을 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_admin_cannot_reach_admin_api_apps() {
    let Some(app) = TestApp::spawn().await else { return };
    let plain = app.register().await;

    let res = app.cget(&plain.client, "/admin/api/apps").await;
    assert_eq!(res.status(), 303, "관리자 아니면 리다이렉트");

    let res = app
        .post_form(&plain.client, "/admin/api/apps", "/", &[("name", "몰래앱"), ("scopes", "message:read")])
        .await;
    assert_eq!(res.status(), 303);
    let (cnt,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM api_clients WHERE name = '몰래앱'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 0, "권한 없는 생성 시도는 아무 것도 만들면 안 된다");
}

/// 관리자는 `/admin/api/apps`에서 채팅 스코프로 앱을 만들 수 있고, 즉시 활성이다(승인 대기 없음).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_creates_chat_scoped_app_and_it_is_active_immediately() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    let res = app
        .post_form(
            &admin.client,
            "/admin/api/apps",
            "/admin/api/apps",
            &[("name", "채팅 연동앱"), ("scopes", "message:read"), ("scopes", "message:write")],
        )
        .await;
    assert_eq!(location(&res), "/admin/api/apps", "PRG (D-307)");
    let body = app.cget_text(&admin.client, "/admin/api/apps").await;
    assert!(body.contains("client_secret"), "시크릿 1회 노출");

    let (scopes, pending, owner): (String, String, Option<i64>) = ondol_core::sqlx::query_as(
        "SELECT scopes, pending_scopes, owner_user_id FROM api_clients WHERE name = '채팅 연동앱'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(scopes.contains("message:read") && scopes.contains("message:write"), "즉시 활성: {scopes}");
    assert_eq!(pending.trim(), "", "관리자 생성은 승인 대기 단계가 없다");
    assert!(owner.is_some(), "만든 관리자가 owner 로 기록돼야 한다(추적 가능해야 한다)");
}

/// 채팅 문서 장(`grp_chat`)은 로그인 안 한 방문자·일반 회원에게는 안 보이고, 관리자에게만 보인다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_docs_chapter_is_admin_only() {
    let Some(app) = TestApp::spawn().await else { return };

    // 로그인 안 한 방문자 — 500 이 아니라(널 세이프) 정상 렌더되고, 채팅 장만 없어야 한다.
    let anon = app.get_text("/developer/docs").await;
    assert!(anon.contains("curl"), "비-채팅 문서는 여전히 보여야 한다");
    assert!(!anon.contains("/api/v1/chat/conversations"), "비로그인에게 채팅 엔드포인트가 보이면 안 된다");
    assert!(!anon.contains("/api/v1/chat/friends"), "친구 API 도 message:* 스코프라 함께 숨어야 한다");

    // 일반 회원 — 마찬가지로 안 보여야 한다.
    let plain = app.register().await;
    let member = app.cget_text(&plain.client, "/developer/docs").await;
    assert!(!member.contains("/api/v1/chat/conversations"), "회원도 채팅 엔드포인트를 못 봐야 한다");

    // 관리자 — 보여야 한다.
    let admin = app.register_admin().await;
    let admin_view = app.cget_text(&admin.client, "/developer/docs").await;
    assert!(admin_view.contains("/api/v1/chat/conversations"), "관리자는 채팅 엔드포인트를 봐야 한다");
    assert!(admin_view.contains("/api/v1/chat/friends"), "관리자는 친구 API 도 봐야 한다");
}

/// user 모드 confidential 클라이언트를 직접 만든다(redirect 화이트리스트 + 부여 스코프).
async fn make_user_client(app: &TestApp, scopes: &str, redirect: &str) -> (String, String) {
    let secret = format!("rbs_{}", uniq());
    let client_id = format!("rbc_{}", uniq());
    let hash = ondol_core::bcrypt::hash(&secret, ondol_core::bcrypt::DEFAULT_COST).unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, write_mode, client_type, redirect_uris, is_active)
         VALUES($1,$2,$3,$4,'user','confidential',$5,true)",
    )
    .bind(&client_id)
    .bind(&hash)
    .bind("위임앱")
    .bind(scopes)
    .bind(redirect)
    .execute(&app.pool)
    .await
    .unwrap();
    (client_id, secret)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn authorization_code_flow_with_refresh_and_revoke() {
    let Some(app) = TestApp::spawn().await else { return };
    let member = app.register().await; // 로그인된 사용자
    let redirect = "https://app.example/cb";
    let (cid, secret) = make_user_client(&app, "board:write", redirect).await;

    // 1) 동의 화면(GET) — 로그인 상태라 200 + 앱/스코프 표시
    let authz = format!(
        "/oauth/authorize?response_type=code&client_id={cid}&redirect_uri=https%3A%2F%2Fapp.example%2Fcb&scope=board:write&state=xyz"
    );
    let page = app.cget_text(&member.client, &authz).await;
    assert!(page.contains("권한 요청"), "동의 화면");
    assert!(page.contains("board:write"), "요청 스코프 표시");

    // 2) 허용(POST) → redirect_uri로 code 반환
    let res = app
        .post_form(
            &member.client,
            "/oauth/authorize",
            &authz,
            &[
                ("decision", "approve"),
                ("client_id", cid.as_str()),
                ("redirect_uri", redirect),
                ("scope", "board:write"),
                ("state", "xyz"),
                ("code_challenge", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let loc = common::location(&res);
    assert!(loc.starts_with(redirect), "redirect_uri로 복귀: {loc}");
    assert!(loc.contains("state=xyz"));
    let code = loc.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string();

    // 3) code → 토큰 교환 (access + refresh)
    let c = new_client();
    let res = c
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", cid.as_str()),
            ("client_secret", secret.as_str()),
            ("redirect_uri", redirect),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "토큰 교환 200");
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    let access = j["access_token"].as_str().unwrap().to_string();
    let refresh = j["refresh_token"].as_str().unwrap().to_string();
    assert!(j["scope"].as_str().unwrap().contains("board:write"));

    // 4) introspect → active + user 귀속
    let res = c
        .post(format!("{}/api/oauth/introspect", app.base))
        // D-147: 클라이언트 인증 필수 (RFC 7662)
        .form(&[("token", access.as_str()), ("client_id", cid.as_str()), ("client_secret", secret.as_str())])
        .send()
        .await
        .unwrap();
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(j["active"], true);
    assert!(j["user_id"].as_i64().is_some(), "사용자 토큰");

    // 5) refresh → 새 access
    let res = c
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("client_id", cid.as_str()),
            // D-147: 기밀 클라이언트는 시크릿 확인
            ("client_secret", secret.as_str()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "refresh 200");

    // 6) revoke → 이후 introspect inactive
    let auth = [("client_id", cid.as_str()), ("client_secret", secret.as_str())];
    let res = c
        .post(format!("{}/api/oauth/revoke", app.base))
        .form(&[("token", access.as_str()), auth[0], auth[1]])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let res = c
        .post(format!("{}/api/oauth/introspect", app.base))
        .form(&[("token", access.as_str()), auth[0], auth[1]])
        .send()
        .await
        .unwrap();
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(j["active"], false, "폐기 후 inactive");
}

/// 회원에 귀속된 액세스 토큰을 직접 발급(쓰기 테스트용).
async fn make_token(app: &TestApp, user_id: Option<i64>, scopes: &str) -> String {
    let (client_id, _secret) = make_client(app, scopes).await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_post_idempotent_and_attributed() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let uid = app.user_id(&admin.username).await;
    let slug = app.create_board_levels(1, 1, 1).await;
    let tok = make_token(&app, Some(uid), "board:write").await;
    let c = new_client();
    let url = format!("{}/api/v1/boards/{slug}/posts", app.base);

    // 1) 글 작성 (멱등키 k1)
    let res = c
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Idempotency-Key", "k1")
        .header("content-type", "application/json")
        .body(r#"{"title":"API글","content":"<p>본문</p>"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201, "작성 201");

    // 2) 같은 멱등키 재시도 → 동일 201, 중복 생성 안 됨
    let res2 = c
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Idempotency-Key", "k1")
        .header("content-type", "application/json")
        .body(r#"{"title":"API글","content":"<p>본문</p>"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(res2.status(), 201);

    let (cnt,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM posts p JOIN boards b ON b.id=p.board_id WHERE b.slug=$1",
    )
    .bind(&slug)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(cnt, 1, "멱등키로 중복 생성 방지");

    // 작성자 = 토큰 사용자
    let (author,): (Option<i64>,) = ondol_core::sqlx::query_as(
        "SELECT user_id FROM posts p JOIN boards b ON b.id=p.board_id WHERE b.slug=$1",
    )
    .bind(&slug)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(author, Some(uid), "작성자 귀속");

    // 3) 스코프 없으면 차단 — board:read 토큰으로 작성 시도 → 403
    let ro = make_token(&app, Some(uid), "board:read").await;
    let res = c
        .post(&url)
        .header("Authorization", format!("Bearer {ro}"))
        .header("content-type", "application/json")
        .body(r#"{"title":"x","content":"y"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403, "board:write 없으면 403");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn order_create_idempotent_and_decrements_stock() {
    let Some(app) = TestApp::spawn().await else { return };
    // 공유 테스트 DB(D-044)에 다른 테스트가 남긴 배송비 설정에 영향받지 않도록 명시 초기화.
    app.set_setting("shop_ship_fee", "0").await;
    app.set_setting("shop_free_ship_threshold", "0").await;
    let buyer = app.register().await;
    let uid = app.user_id(&buyer.username).await;
    let pid = app.create_product(10000, 5).await;
    let tok = make_token(&app, Some(uid), "shop:order").await;
    let c = new_client();
    let url = format!("{}/api/v1/shop/orders", app.base);
    let payload = format!(
        r#"{{"items":[{{"product_id":{pid},"qty":2}}],"orderer_name":"홍길동","phone":"010-0000-0000","address":"서울시"}}"#
    );

    // 1) 주문 생성
    let res = c
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Idempotency-Key", "ord1")
        .header("content-type", "application/json")
        .body(payload.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201, "주문 201");
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    let order_id = j["data"]["order_id"].as_i64().unwrap();
    assert_eq!(j["data"]["total"].as_i64().unwrap(), 20000, "총액 = 2 x 10000");

    // 재고 차감 확인
    let (stock,): (i64,) = ondol_core::sqlx::query_as("SELECT stock FROM shop_products WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stock, 3, "재고 2 차감");

    // 2) 같은 멱등키 재시도 → 동일 응답, 재고 추가 차감 없음
    let res = c
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Idempotency-Key", "ord1")
        .header("content-type", "application/json")
        .body(payload)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let (stock2,): (i64,) = ondol_core::sqlx::query_as("SELECT stock FROM shop_products WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stock2, 3, "멱등키로 재고 중복 차감 방지");

    // 3) 주문 조회 (본인)
    let res = c
        .get(format!("{}/api/v1/shop/orders/{order_id}", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("order_no"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn product_detail_includes_review_summary() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(12000, 10).await;
    let (cid, secret) = make_client(&app, "shop:read").await;
    let tok = token(&app, &cid, &secret, "shop:read").await;
    let c = new_client();

    // 후기 없을 때: rating=null, review_count=0, reviews=[]
    let res = c
        .get(format!("{}/api/v1/shop/products/{pid}", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert!(j["rating"].is_null(), "후기 없으면 rating은 null");
    assert_eq!(j["review_count"], 0);
    assert_eq!(j["reviews"].as_array().unwrap().len(), 0);

    // 두 회원이 별점(4, 2) 후기 작성 → 평균 3.0, 목록 최신순(2점이 뒤 삽입 = 앞)
    let u1 = app.register().await;
    let u2 = app.register().await;
    let id1 = app.user_id(&u1.username).await;
    let id2 = app.user_id(&u2.username).await;
    for (uid, rating, content) in [(id1, 4, "만족합니다"), (id2, 2, "아쉬워요")] {
        ondol_core::sqlx::query(
            "INSERT INTO shop_reviews(product_id, user_id, rating, content) VALUES($1,$2,$3,$4)",
        )
        .bind(pid)
        .bind(uid)
        .bind(rating as i64)
        .bind(content)
        .execute(&app.pool)
        .await
        .unwrap();
    }

    let res = c
        .get(format!("{}/api/v1/shop/products/{pid}", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(j["review_count"], 2);
    assert!((j["rating"].as_f64().unwrap() - 3.0).abs() < 1e-9, "평균 별점 3.0");
    let reviews = j["reviews"].as_array().unwrap();
    assert_eq!(reviews.len(), 2);
    // id DESC 정렬: 나중에 삽입한 u2(아쉬워요, 2점)가 먼저
    assert_eq!(reviews[0]["rating"], 2);
    assert_eq!(reviews[0]["content"], "아쉬워요");
    assert!(reviews[0]["author"].is_string(), "작성자 닉네임 노출");
    assert_eq!(reviews[1]["rating"], 4);

    // shop:read 스코프가 없으면 접근 불가(403) — 후기도 노출되지 않음
    let (cid2, secret2) = make_client(&app, "board:read").await;
    let tok2 = token(&app, &cid2, &secret2, "board:read").await;
    let res = c
        .get(format!("{}/api/v1/shop/products/{pid}", app.base))
        .header("Authorization", format!("Bearer {tok2}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403, "shop:read 없으면 403");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openapi_and_docs_are_public() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();
    // OpenAPI 스펙은 토큰 없이 공개
    let res = c.get(format!("{}/api/openapi.json", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 200);
    let body = res.text().await.unwrap();
    assert!(body.contains("\"openapi\""), "OpenAPI 스펙");
    assert!(body.contains("/boards") && body.contains("board:write"), "엔드포인트·스코프 포함");
    assert!(body.contains("스코프"), "스펙 설명에 스코프 안내 포함");
    // 상품 상세 응답에 후기 필드가 문서화돼 있어야 함 (D-121 후속)
    assert!(
        body.contains("review_count") && body.contains("reviews[]"),
        "openapi에 상품 상세 후기 필드 문서화"
    );
    // 개발자 문서 페이지 — 파라미터 표 + curl + 응답 예시
    let docs = app.get_text("/developer/docs").await;
    assert!(docs.contains("curl") && docs.contains("응답 201") && docs.contains("필수"), "표·예시 포함 문서");

    // 대시보드 통계 — 앱 생성 후 목록에 호출 통계 노출
    let dev = app.register().await;
    app.post_form(&dev.client, "/developer/apps", "/developer/apps",
        &[("name", "통계앱"), ("scopes", "board:read")])
        .await;
    let page = app.cget_text(&dev.client, "/developer/apps").await;
    assert!(page.contains("호출"), "앱별 호출 통계 표시");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webhook_create_and_event_enqueues_delivery() {
    let Some(app) = TestApp::spawn().await else { return };
    let dev = app.register().await;
    let uid = app.user_id(&dev.username).await;

    // 1) 앱 생성
    app.post_form(&dev.client, "/developer/apps", "/developer/apps",
        &[("name", "훅앱"), ("scopes", "board:read")]).await;
    let (app_id,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT id FROM api_clients WHERE owner_user_id=$1")
        .bind(uid).fetch_one(&app.pool).await.unwrap();

    // 2) 웹훅 등록(post.created) — 시크릿 1회 노출
    let path = format!("/developer/apps/{app_id}/webhooks");
    let res = app.post_form(&dev.client, &path, &path,
        &[("url", "https://example.com/hook"), ("events", "post.created")]).await;
    assert_eq!(location(&res), path, "PRG (D-307)");
    assert!(app.cget_text(&dev.client, &path).await.contains("whsec"), "웹훅 시크릿 노출");
    assert!(!app.cget_text(&dev.client, &path).await.contains("whsec_"), "새로고침하면 다시 안 보인다");

    // 3) 글을 API로 작성 → post.created 이벤트
    let slug = app.create_board_levels(1, 1, 1).await;
    let tok = make_token(&app, Some(uid), "board:write").await;
    let c = new_client();
    let res = c.post(format!("{}/api/v1/boards/{slug}/posts", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .header("content-type", "application/json")
        .body(r#"{"title":"훅","content":"x"}"#)
        .send().await.unwrap();
    assert_eq!(res.status(), 201);

    // 4) 전송 대기(delivery)로 적재됨
    let (cnt,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM api_webhook_deliveries d JOIN api_webhooks w ON w.id=d.webhook_id
         WHERE w.client_id=$1 AND d.event_type='post.created'")
        .bind(app_id).fetch_one(&app.pool).await.unwrap();
    assert!(cnt >= 1, "이벤트가 웹훅 전송 대기로 적재됨");
}

/// 헤드리스 읽기 확장 (D-112): reserve:read·book:read 스코프로 회차/좌석·서가/목차/본문을 읽고,
/// 토큰 스코프 밖 엔드포인트는 403이어야 한다. 책은 발행(published)된 것만 노출(리더와 동일 조건).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reserve_and_books_read_endpoints() {
    let Some(app) = TestApp::spawn().await else { return };

    // ── 픽스처: 지정석 회차(좌석 2, 그중 1 예매됨) + 발행 책(본문 1절) + 미발행 책 ──
    let slot_title = format!("공연{}", uniq());
    let slot_id: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO reservation_slots(title, venue, open_at, price)
         VALUES($1, '테스트홀', now() - interval '1 hour', 1000) RETURNING id",
    )
    .bind(&slot_title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query("INSERT INTO reservation_seats(slot_id, seat_no) VALUES($1,'A-1'),($1,'A-2')")
        .bind(slot_id)
        .execute(&app.pool)
        .await
        .unwrap();
    let uid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM users ORDER BY id LIMIT 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO bookings(slot_id, seat_no, qty, user_id, status, booking_no)
         VALUES($1,'A-1',1,$2,'confirmed',$3)",
    )
    .bind(slot_id)
    .bind(uid)
    .bind(format!("T-{}", uniq()))
    .execute(&app.pool)
    .await
    .unwrap();

    let book_title = format!("공개책{}", uniq());
    let book_id: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_projects(title, status) VALUES($1, 'published') RETURNING id",
    )
    .bind(&book_title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    // 완성(drafted)된 절만 공개된다 (D-149) — 상태를 명시한다.
    let node_id: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes(project_id, order_index, depth, kind, title, content, char_count, status)
         VALUES($1, 1, 0, 'section', '공개절', '공개 본문입니다.', 8, 'drafted') RETURNING id",
    )
    .bind(book_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    // 뒤따르는 절은 품질 게이트 탈락(needs_review) — 발행해도 독자에게 나가면 안 된다.
    let hidden_node: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes(project_id, order_index, depth, kind, title, content, char_count, status)
         VALUES($1, 2, 0, 'section', '검토필요절', '아직 손봐야 하는 원고.', 12, 'needs_review') RETURNING id",
    )
    .bind(book_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let draft_title = format!("초안책{}", uniq());
    let draft_id: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_projects(title, status) VALUES($1, 'planning') RETURNING id",
    )
    .bind(&draft_title)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let (cid, secret) = make_client(&app, "reserve:read book:read").await;
    let tok = token(&app, &cid, &secret, "reserve:read book:read").await;
    let c = new_client();
    let auth = format!("Bearer {tok}");

    // 1) 회차 목록 — 상태/잔여 포함 (list_slots 재사용)
    let body = c
        .get(format!("{}/api/v1/reserve/events", app.base))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(body.status(), 200);
    let j: Value = ondol_core::serde_json::from_str(&body.text().await.unwrap()).unwrap();
    let ev = j["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["title"] == slot_title.as_str())
        .expect("시드한 회차가 목록에 보여야 함");
    assert_eq!(ev["state"], "open");
    assert_eq!(ev["total"], 2);
    assert_eq!(ev["remaining"], 1, "예매 1건이 잔여에 반영");

    // 2) 좌석 가용성 — 확정 예매만 booked=true
    let j: Value = ondol_core::serde_json::from_str(
        &c.get(format!("{}/api/v1/reserve/events/{slot_id}/seats", app.base))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
    )
    .unwrap();
    let seats = j["data"].as_array().unwrap();
    let seat = |no: &str| seats.iter().find(|s| s["seat_no"] == no).unwrap();
    assert_eq!(seat("A-1")["booked"], true);
    assert_eq!(seat("A-2")["booked"], false);

    // 3) 서가 — 발행 책만 (미발행은 미노출)
    let body = c
        .get(format!("{}/api/v1/books", app.base))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(body.contains(&book_title), "발행 책은 서가에 보임");
    assert!(!body.contains(&draft_title), "미발행 책은 서가에 안 보임");

    // 4) 표지(노드 트리) + 절 본문
    let j: Value = ondol_core::serde_json::from_str(
        &c.get(format!("{}/api/v1/books/{book_id}", app.base))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(j["data"]["title"], book_title.as_str());
    assert!(
        j["nodes"].as_array().unwrap().iter().any(|n| n["id"] == node_id && n["has_content"] == true),
        "본문 있는 절이 트리에 표시"
    );
    // 검토 필요 절은 본문이 있어도 "읽을 수 있음"으로 광고하지 않는다 (D-149).
    assert!(
        j["nodes"].as_array().unwrap().iter().any(|n| n["id"] == hidden_node && n["has_content"] == false),
        "검토 필요 절은 공개 대상이 아니다"
    );
    // 본문 직접 요청도 404 — 트리에서 감추고 본문은 내주면 감춘 의미가 없다.
    let res = c
        .get(format!("{}/api/v1/books/{book_id}/nodes/{hidden_node}", app.base))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404, "검토 필요 절 본문은 404");
    let j: Value = ondol_core::serde_json::from_str(
        &c.get(format!("{}/api/v1/books/{book_id}/nodes/{node_id}", app.base))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(j["data"]["content"], "공개 본문입니다.");
    // AI 퇴고를 마친 절도 완성된 절이다 — 공개 API 에서 사라지지 않는다.
    ondol_core::sqlx::query("UPDATE book_nodes SET status='reviewed' WHERE id=$1")
        .bind(node_id)
        .execute(&app.pool)
        .await
        .unwrap();
    let res = c
        .get(format!("{}/api/v1/books/{book_id}/nodes/{node_id}", app.base))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "퇴고한 절이 공개 API 에서 사라졌다");

    // 5) 미발행 책 표지/노드는 404
    let res = c
        .get(format!("{}/api/v1/books/{draft_id}", app.base))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404, "미발행 책은 404");

    // 6) 스코프 격리 — 이 토큰(reserve/book)으로 게시판 읽기는 403
    let res = c
        .get(format!("{}/api/v1/boards", app.base))
        .header("Authorization", &auth)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403, "board:read 없는 토큰은 게시판 접근 불가");
}

// ── D-138 회귀: 공개 API 댓글 작성이 게시판 권한을 우회 ──────────────────────
// create_post 는 write_level 을 검사하는데 create_comment 는 `NOT is_draft`만 봤다.
// board:write 토큰으로 읽을 수 없는 글(읽기 레벨 미달·비밀글)에 댓글을 달 수 있었다.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_comment_requires_read_and_comment_level() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let aid = app.user_id(&admin.username).await;

    // 읽기 레벨 9 게시판에 관리자가 글을 쓴다
    let slug = app.create_board_levels(9, 1, 9).await;
    let (board_id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug=$1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let (post_id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO posts(board_id, user_id, title, content) VALUES($1,$2,'제한글','본문') RETURNING id",
    )
    .bind(board_id)
    .bind(aid)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    // 일반 회원(레벨 2) 토큰으로 댓글 시도 → 403
    let member = app.register().await;
    let mid = app.user_id(&member.username).await;
    let tok = make_token(&app, Some(mid), "board:write").await;
    let c = new_client();
    let res = c
        .post(format!("{}/api/v1/posts/{post_id}/comments", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .header("content-type", "application/json")
        .body(r#"{"content":"우회 댓글"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403, "읽을 수 없는 글에 댓글이 달리면 안 된다");

    let (cnt,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM comments WHERE post_id=$1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cnt, 0, "댓글이 생성되면 안 된다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_comment_on_secret_post_is_hidden_from_others() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let aid = app.user_id(&admin.username).await;
    let slug = app.create_board_levels(1, 1, 1).await;
    let (board_id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug=$1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let (post_id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO posts(board_id, user_id, title, content, is_secret) VALUES($1,$2,'비밀','본문',true) RETURNING id",
    )
    .bind(board_id)
    .bind(aid)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let member = app.register().await;
    let mid = app.user_id(&member.username).await;
    let tok = make_token(&app, Some(mid), "board:write").await;
    let c = new_client();
    let res = c
        .post(format!("{}/api/v1/posts/{post_id}/comments", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .header("content-type", "application/json")
        .body(r#"{"content":"비밀글 댓글"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404, "비밀글은 작성자 외에는 존재를 드러내지 않는다");
}

/// `page` 상한 — 예전에는 (page-1)*per 이 오버플로해 음수 OFFSET → 500 이었다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_huge_page_does_not_error() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board_levels(1, 1, 1).await;
    let tok = make_token(&app, None, "board:read").await;
    let c = new_client();
    let res = c
        .get(format!("{}/api/v1/boards/{slug}/posts?page=9223372036854775807", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "거대한 page 도 200 이어야 한다(빈 목록)");
}

// ── D-138 계약 대조: 라우터 ↔ openapi.json ↔ HTML 문서 ────────────────────────
//
// D-112(reserve·books) 때 HTML 문서를 빠뜨렸고, 재발 방지를 명문화(D-137 §6)했음에도
// D-121(shop 후기)에서 **또 HTML 만 누락**됐다. 사람의 규율로는 막히지 않는다 —
// 라우트를 추가하고 문서를 하나도 안 고쳐도 CI 가 초록이었던 것이 구조적 원인이다.
// 이 테스트가 그 구멍을 막는다.

/// `handlers/api/mod.rs` 의 `v1_routes` 에 등록된 `/api/v1/*` 경로 집합.
fn registered_v1_paths() -> std::collections::BTreeSet<String> {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/handlers/api/mod.rs"
    ))
    .expect("api/mod.rs 읽기");
    let mut out = std::collections::BTreeSet::new();
    for line in src.lines() {
        // `/api/v1/*` 과 함께, 명세가 다루는 `/api/v1` 밖 공개 엔드포인트도 센다 (D-165).
        let Some(p) = line
            .find(".route(\"/api/v1")
            .or_else(|| line.find(".route(\"/api/site"))
        else {
            continue;
        };
        let rest = &line[p + ".route(\"".len()..]; // 여는 따옴표 다음부터
        let Some(end) = rest.find('"') else { continue };
        out.insert(rest[..end].to_string());
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openapi_and_html_docs_cover_every_v1_route() {
    let Some(app) = TestApp::spawn().await else { return };
    let routes = registered_v1_paths();
    assert!(routes.len() >= 15, "라우트 추출 실패로 보인다: {routes:?}");

    // ① openapi.json — paths 키는 기본 서버(`/api/v1`) 기준 상대 경로다.
    //    다만 **경로 단위 `servers` 오버라이드**가 있으면 그 서버가 기준이다 (OpenAPI 3 규격) —
    //    `/api/site` 처럼 `/api/v1` 밖에 있는 공개 엔드포인트가 그 경우다 (D-165).
    let spec: ondol_core::serde_json::Value = new_client()
        .get(format!("{}/api/openapi.json", app.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .expect("openapi.json 파싱");
    let spec_paths: std::collections::BTreeSet<String> = spec["paths"]
        .as_object()
        .expect("openapi.paths")
        .iter()
        .map(|(k, v)| {
            // 경로가 자기 `servers` 를 선언했으면 그 url 의 경로 부분을 접두사로 쓴다.
            let prefix = v
                .get("servers")
                .and_then(|s| s.get(0))
                .and_then(|s| s.get("url"))
                .and_then(|u| u.as_str())
                .and_then(|u| u.rsplit_once("://").map(|(_, rest)| rest.to_string()))
                .and_then(|rest| rest.split_once('/').map(|(_, path)| format!("/{path}")))
                .unwrap_or_else(|| "/api/v1".to_string());
            format!("{prefix}{k}")
        })
        .collect();

    let missing_in_spec: Vec<&String> = routes.difference(&spec_paths).collect();
    assert!(
        missing_in_spec.is_empty(),
        "openapi.json 에 없는 라우트 {}건 — 구현과 같은 커밋에서 명세를 갱신하세요 (D-137 §6):\n{:#?}",
        missing_in_spec.len(),
        missing_in_spec
    );
    let stale_in_spec: Vec<&String> = spec_paths.difference(&routes).collect();
    assert!(
        stale_in_spec.is_empty(),
        "구현에 없는데 openapi.json 에만 있는 경로 {}건 — 명세가 앞서갔거나 라우트가 지워졌습니다:\n{:#?}",
        stale_in_spec.len(),
        stale_in_spec
    );

    // ② 개발자 HTML 문서 — 실제 사람이 읽는 문서. 경로 문자열이 그대로 등장해야 한다.
    let html = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../templates/developer/docs.html"
    ))
    .expect("developer/docs.html 읽기");
    let missing_in_html: Vec<&String> = routes.iter().filter(|p| !html.contains(p.as_str())).collect();
    assert!(
        missing_in_html.is_empty(),
        "HTML 개발자 문서에 없는 라우트 {}건 — D-112·D-121 에서 두 번 반복된 누락입니다 (D-137 §6):\n{:#?}",
        missing_in_html.len(),
        missing_in_html
    );

    // ③ 응답 스키마 (D-145) — 예전에는 전 엔드포인트가 `{"200": {"description":"Success"}}` 뿐이고
    // `components.schemas` 자체가 없어, 기계 가독 스펙에 **필드 계약이 존재하지 않았다**.
    let schemas = spec["components"]["schemas"]
        .as_object()
        .expect("components.schemas 가 있어야 한다");
    for name in ["Error", "Envelope", "Page", "CreatedId"] {
        assert!(schemas.contains_key(name), "공통 스키마 {name} 누락: {:?}", schemas.keys());
    }
    // 모든 성공 응답이 스키마를 참조하는지 — 설명만 있는 응답이 남으면 계약이 다시 비어버린다
    let mut bare: Vec<String> = Vec::new();
    for (path, item) in spec["paths"].as_object().expect("paths").iter() {
        for (method, op) in item.as_object().expect("operations").iter() {
            for code in ["200", "201"] {
                let Some(r) = op["responses"].get(code) else { continue };
                if r.get("content").is_none() {
                    bare.push(format!("{method} {path} → {code}"));
                }
            }
        }
    }
    assert!(
        bare.is_empty(),
        "성공 응답에 스키마가 없는 오퍼레이션 {}건 — 스펙이 필드 계약을 담지 못합니다:\n{:#?}",
        bare.len(),
        bare
    );
}

/// D-142 회귀: 공개 API 가 비밀댓글 **내용**을 반환하면 안 된다.
///
/// 웹 화면은 작성자·관리자에게만 내용을 보여주는데 공개 API 만 마스킹 없이 반환하고 있었다.
/// 앱 토큰은 비로그인 주체(PUBLIC_LEVEL)라 열람 자격이 성립할 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_post_detail_masks_secret_comment_content() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let aid = app.user_id(&admin.username).await;
    let slug = app.create_board_levels(1, 1, 1).await;
    let (board_id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug=$1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let (post_id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO posts(board_id, user_id, title, content) VALUES($1,$2,'공개글','본문') RETURNING id",
    )
    .bind(board_id)
    .bind(aid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO comments(post_id, user_id, content, is_secret) VALUES($1,$2,'비밀내용XYZ',true)",
    )
    .bind(post_id)
    .bind(aid)
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query("INSERT INTO comments(post_id, user_id, content) VALUES($1,$2,'공개댓글')")
        .bind(post_id)
        .bind(aid)
        .execute(&app.pool)
        .await
        .unwrap();

    let tok = make_token(&app, None, "board:read").await;
    let body = new_client()
        .get(format!("{}/api/v1/posts/{post_id}", app.base))
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!body.contains("비밀내용XYZ"), "비밀댓글 내용이 노출되면 안 된다: {body}");
    assert!(body.contains("공개댓글"), "공개 댓글은 그대로 보여야 한다");
}

// ── D-147 회귀: OAuth 엔드포인트 인증 + refresh 회전 ─────────────────────────

/// `revoke`·`introspect` 는 클라이언트 인증 없이는 동작하면 안 된다 (RFC 7009/7662).
///
/// 예전에는 **토큰만** 받아서, 토큰 문자열만 알면 누구든 남의 토큰을 철회하거나(서비스 거부)
/// 유효성·스코프·소유자를 캐낼 수 있었다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoke_and_introspect_require_client_auth() {
    let Some(app) = TestApp::spawn().await else { return };
    let tok = make_token(&app, None, "board:read").await;
    let c = new_client();

    for path in ["revoke", "introspect"] {
        // 인증 없이
        let res = c
            .post(format!("{}/api/oauth/{path}", app.base))
            .form(&[("token", tok.as_str())])
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 401, "{path}: 인증 없으면 401");

        // 잘못된 시크릿
        let res = c
            .post(format!("{}/api/oauth/{path}", app.base))
            .form(&[("token", tok.as_str()), ("client_id", "nope"), ("client_secret", "wrong")])
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 401, "{path}: 잘못된 자격은 401");
    }

    // 인증 실패했으니 토큰은 살아 있어야 한다
    let alive: bool = ondol_core::sqlx::query_scalar(
        "SELECT NOT revoked FROM api_tokens WHERE token_hash = $1",
    )
    .bind(ondol_core::handlers::api::sha256_hex(&tok))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(alive, "인증 실패한 요청이 토큰을 철회하면 안 된다");
}

/// refresh 토큰은 **1회용**이어야 한다 — 쓰면 회전되고 옛 것은 죽는다.
///
/// 회전이 없으면 한 번 새어나간 refresh 토큰이 만료까지 계속 access 토큰을 찍어낸다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refresh_token_rotates_and_old_one_dies() {
    let Some(app) = TestApp::spawn().await else { return };
    let (cid, secret) = make_client(&app, "board:read").await;
    let (cdb,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM api_clients WHERE client_id=$1")
        .bind(&cid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    // refresh 를 가진 토큰을 직접 심는다(코드 교환 흐름은 위 테스트가 덮는다)
    let refresh = format!("rbr_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_tokens(token_hash, client_id, scopes, expires_at, refresh_hash, refresh_expires_at)
         VALUES($1,$2,'board:read', now() + interval '1 hour', $3, now() + interval '30 days')",
    )
    .bind(ondol_core::handlers::api::sha256_hex(&format!("acc_{}", uniq())))
    .bind(cdb)
    .bind(ondol_core::handlers::api::sha256_hex(&refresh))
    .execute(&app.pool)
    .await
    .unwrap();

    let c = new_client();
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
        ("client_id", cid.as_str()),
        ("client_secret", secret.as_str()),
    ];
    let res = c.post(format!("{}/api/oauth/token", app.base)).form(&form).send().await.unwrap();
    assert_eq!(res.status(), 200, "첫 refresh 는 성공");
    let j: ondol_core::serde_json::Value =
        ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    let new_refresh = j["refresh_token"].as_str().expect("회전된 refresh 토큰을 돌려줘야 한다");
    assert_ne!(new_refresh, refresh, "같은 refresh 를 다시 주면 회전이 아니다");

    // 같은(옛) refresh 재사용 → 거부
    let res = c.post(format!("{}/api/oauth/token", app.base)).form(&form).send().await.unwrap();
    assert_eq!(res.status(), 400, "쓴 refresh 토큰은 재사용될 수 없다");
}

/// 기밀 클라이언트의 refresh 는 시크릿 없이 통과하면 안 된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refresh_requires_client_secret_for_confidential_client() {
    let Some(app) = TestApp::spawn().await else { return };
    let (cid, _secret) = make_client(&app, "board:read").await;
    let (cdb,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM api_clients WHERE client_id=$1")
        .bind(&cid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let refresh = format!("rbr_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_tokens(token_hash, client_id, scopes, expires_at, refresh_hash, refresh_expires_at)
         VALUES($1,$2,'board:read', now() + interval '1 hour', $3, now() + interval '30 days')",
    )
    .bind(ondol_core::handlers::api::sha256_hex(&format!("acc_{}", uniq())))
    .bind(cdb)
    .bind(ondol_core::handlers::api::sha256_hex(&refresh))
    .execute(&app.pool)
    .await
    .unwrap();

    let res = new_client()
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("client_id", cid.as_str()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401, "시크릿 없는 refresh 는 401");
}

/// 멱등키 선점 (D-148) — 실행 **전에** 키를 잡으므로 처리 중 재시도는 중복 실행 대신 409.
///
/// 예전에는 키가 작업 완료 후에 기록돼, 조회와 기록 사이에 같은 키가 두 번 들어오면
/// 둘 다 "기록 없음"을 보고 주문을 각각 만들었다 — 멱등키가 막아야 할 바로 그 사고다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn order_idempotency_key_in_flight_blocks_duplicate() {
    let Some(app) = TestApp::spawn().await else { return };
    app.set_setting("shop_ship_fee", "0").await;
    app.set_setting("shop_free_ship_threshold", "0").await;
    let buyer = app.register().await;
    let uid = app.user_id(&buyer.username).await;
    let pid = app.create_product(10000, 5).await;
    let tok = make_token(&app, Some(uid), "shop:order").await;
    let cdb = client_db_of(&app, &tok).await;
    let c = new_client();
    let url = format!("{}/api/v1/shop/orders", app.base);
    let payload = format!(
        r#"{{"items":[{{"product_id":{pid},"qty":2}}],"orderer_name":"홍길동","phone":"010-0000-0000","address":"서울시"}}"#
    );
    let key = format!("race_{}", uniq());

    // 먼저 들어온 요청이 아직 처리 중인 상태를 만든다.
    claim_row(&app, cdb, &key, "now()").await;
    let res = c
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Idempotency-Key", &key)
        .header("content-type", "application/json")
        .body(payload.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 409, "처리 중인 키는 409");
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(j["error"]["code"], "idempotency_in_flight");
    let (stock,): (i64,) = ondol_core::sqlx::query_as("SELECT stock FROM shop_products WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stock, 5, "차단된 요청은 재고를 건드리지 않는다");

    // 죽은 선점(응답 없이 프로세스가 사라진 경우)은 영구 409 가 되면 안 된다 — 넘겨받는다.
    ondol_core::sqlx::query(
        "UPDATE api_idempotency_keys SET created_at = now() - interval '1 hour'
         WHERE client_id=$1 AND idem_key=$2",
    )
    .bind(cdb)
    .bind(&key)
    .execute(&app.pool)
    .await
    .unwrap();
    let res = c
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Idempotency-Key", &key)
        .header("content-type", "application/json")
        .body(payload)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201, "방치된 선점은 인수해서 처리한다");
}

/// 실패한 요청은 선점을 풀어야 한다 (D-148) — 오류를 캐시하면 같은 키로 영영 재시도할 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_request_releases_idempotency_key() {
    let Some(app) = TestApp::spawn().await else { return };
    app.set_setting("shop_ship_fee", "0").await;
    app.set_setting("shop_free_ship_threshold", "0").await;
    let buyer = app.register().await;
    let uid = app.user_id(&buyer.username).await;
    let pid = app.create_product(10000, 5).await;
    let tok = make_token(&app, Some(uid), "shop:order").await;
    let cdb = client_db_of(&app, &tok).await;
    let c = new_client();
    let url = format!("{}/api/v1/shop/orders", app.base);
    let key = format!("retry_{}", uniq());

    // 주소 누락 → 400 (선점은 해제돼야 한다)
    let res = c
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Idempotency-Key", &key)
        .header("content-type", "application/json")
        .body(format!(
            r#"{{"items":[{{"product_id":{pid},"qty":1}}],"orderer_name":"홍길동","phone":"010-0000-0000","address":""}}"#
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    let (left,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM api_idempotency_keys WHERE client_id=$1 AND idem_key=$2",
    )
    .bind(cdb)
    .bind(&key)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(left, 0, "실패는 캐시하지 않는다");

    // 같은 키로 정상 재시도 → 성공해야 한다
    let res = c
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Idempotency-Key", &key)
        .header("content-type", "application/json")
        .body(format!(
            r#"{{"items":[{{"product_id":{pid},"qty":1}}],"orderer_name":"홍길동","phone":"010-0000-0000","address":"서울시"}}"#
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201, "고쳐서 다시 보내면 처리돼야 한다");
}

/// 브라우저(Expo web)가 크로스 오리진에서 로그인·채팅 API 를 부를 수 있어야 한다 (D-211).
///
/// `Authorization: Bearer` 인증이라 쿠키 자격증명이 안 실린다 — `public_routes`(D-066)와
/// 같은 이유로 permissive CORS 가 안전하다. preflight 는 인증 미들웨어보다 **먼저** 답해야
/// 한다 — 안 그러면 토큰 없는 OPTIONS 가 401 로 막혀 실제 요청이 나가지도 못한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn browser_preflight_is_allowed_on_login_and_chat_api() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();

    for path in ["/api/v1/auth/login", "/api/oauth/token"] {
        let res = c
            .request(reqwest::Method::OPTIONS, format!("{}{path}", app.base))
            .header("Origin", "http://localhost:8081")
            .header("Access-Control-Request-Method", "POST")
            .send()
            .await
            .unwrap();
        assert!(res.status().is_success(), "{path} preflight: {}", res.status());
        assert!(
            res.headers().get("access-control-allow-origin").is_some(),
            "{path} 에 CORS 헤더가 없다"
        );
    }

    // Bearer 미들웨어 안쪽(v1_routes)도 같은 레이어를 타야 한다 — 토큰 없는 preflight 가
    // require_api 의 401 을 맞으면 안 된다.
    let res = c
        .request(reqwest::Method::OPTIONS, format!("{}/api/v1/chat/conversations", app.base))
        .header("Origin", "http://localhost:8081")
        .header("Access-Control-Request-Method", "GET")
        .send()
        .await
        .unwrap();
    assert!(res.status().is_success(), "chat API preflight: {}", res.status());
    assert!(res.headers().get("access-control-allow-origin").is_some());
}

/// 토큰이 속한 api_clients.id
async fn client_db_of(app: &TestApp, token: &str) -> i64 {
    let (cdb,): (i64,) =
        ondol_core::sqlx::query_as("SELECT client_id FROM api_tokens WHERE token_hash=$1")
            .bind(ondol_core::handlers::api::sha256_hex(token))
            .fetch_one(&app.pool)
            .await
            .unwrap();
    cdb
}

/// 처리 중(in_flight) 선점 행을 직접 심는다 — 동시 재시도 상황 재현용.
async fn claim_row(app: &TestApp, cdb: i64, key: &str, created_at_sql: &str) {
    ondol_core::sqlx::query(&format!(
        "INSERT INTO api_idempotency_keys(idem_key, client_id, endpoint, status, response_json, state, created_at)
         VALUES($1,$2,'POST /api/v1/shop/orders',0,'','in_flight',{created_at_sql})"
    ))
    .bind(key)
    .bind(cdb)
    .execute(&app.pool)
    .await
    .unwrap();
}

/// 앱 생성·시크릿 재발급은 Post/Redirect/Get (D-307) — 새로고침해도 앱이 하나 더 생기지 않고,
/// 시크릿은 리다이렉트 뒤 첫 GET 에서 한 번만 보인다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_create_and_rotate_follow_post_redirect_get() {
    let Some(app) = TestApp::spawn().await else { return };
    let dev = app.register().await;
    let uid = app.user_id(&dev.username).await;
    let name = format!("PRG앱{}", uniq());

    let res = app
        .post_form(&dev.client, "/developer/apps", "/developer/apps", &[("name", name.as_str()), ("scopes", "board:read")])
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/developer/apps");
    let first = app.cget(&dev.client, "/developer/apps").await;
    assert_eq!(first.headers().get("cache-control").and_then(|v| v.to_str().ok()), Some("no-store"));
    let first = first.text().await.unwrap();
    assert!(first.contains("rbs_"), "리다이렉트 뒤 첫 화면에 시크릿");
    let again = app.cget_text(&dev.client, "/developer/apps").await;
    assert!(!again.contains("rbs_"), "새로고침하면 시크릿은 다시 안 보인다");
    let (cnt,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM api_clients WHERE owner_user_id = $1 AND name = $2")
        .bind(uid)
        .bind(&name)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 1);

    // 재발급도 같은 모양
    let (id, h1): (i64, String) = ondol_core::sqlx::query_as("SELECT id, secret_hash FROM api_clients WHERE owner_user_id = $1 AND name = $2")
        .bind(uid)
        .bind(&name)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let res = app.post_form(&dev.client, &format!("/developer/apps/{id}/rotate"), "/developer/apps", &[]).await;
    assert_eq!(location(&res), "/developer/apps");
    assert!(app.cget_text(&dev.client, "/developer/apps").await.contains("rbs_"));
    assert!(!app.cget_text(&dev.client, "/developer/apps").await.contains("rbs_"));
    let (h2,): (String,) = ondol_core::sqlx::query_as("SELECT secret_hash FROM api_clients WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_ne!(h1, h2, "재발급됨");

    // 관리자 화면에서 재발급하면 관리자 화면으로 돌아간다 — 다른 값은 무시(열린 리다이렉트 없음)
    let admin = app.register_admin().await;
    app.post_form(&admin.client, "/admin/api/apps", "/admin/api/apps", &[("name", name.as_str())]).await;
    let aid = app.user_id(&admin.username).await;
    let (admin_app,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM api_clients WHERE owner_user_id = $1")
        .bind(aid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let res = app
        .post_form(&admin.client, &format!("/developer/apps/{admin_app}/rotate"), "/admin/api/apps", &[("from", "admin")])
        .await;
    assert_eq!(location(&res), "/admin/api/apps");
    let res = app
        .post_form(&admin.client, &format!("/developer/apps/{admin_app}/rotate"), "/admin/api/apps", &[("from", "https://evil.example")])
        .await;
    assert_eq!(location(&res), "/developer/apps");
}
