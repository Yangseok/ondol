//! 외부 연동 API 테스트 (D-057) — client_credentials 토큰 발급 + 읽기 엔드포인트 + 인증/스코프.

mod common;
use common::{new_client, uniq, TestApp};
use rboard_core::serde_json::Value;

/// api_clients 행을 직접 만들어 (client_id, secret)을 돌려준다.
async fn make_client(app: &TestApp, scopes: &str) -> (String, String) {
    let secret = format!("rbs_{}", uniq());
    let client_id = format!("rbc_{}", uniq());
    let hash = rboard_core::bcrypt::hash(&secret, rboard_core::bcrypt::DEFAULT_COST).unwrap();
    rboard_core::sqlx::query(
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
    let j: Value = rboard_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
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
    assert_eq!(res.status(), 200);
    let body = res.text().await.unwrap();
    assert!(body.contains("client_secret"), "시크릿 1회 노출");
    assert!(body.contains("rbc_"), "client_id 표시");

    // 읽기는 즉시 활성, 쓰기는 승인 대기
    let (scopes, pending): (String, String) = rboard_core::sqlx::query_as(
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
    let (cid,): (i64,) = rboard_core::sqlx::query_as(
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
        rboard_core::sqlx::query_as("SELECT scopes, pending_scopes FROM api_clients WHERE id=$1")
            .bind(cid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(scopes2.contains("board:write"), "승인 후 활성 스코프에 포함");
    assert_eq!(pending2.trim(), "", "대기 비워짐");
}

/// user 모드 confidential 클라이언트를 직접 만든다(redirect 화이트리스트 + 부여 스코프).
async fn make_user_client(app: &TestApp, scopes: &str, redirect: &str) -> (String, String) {
    let secret = format!("rbs_{}", uniq());
    let client_id = format!("rbc_{}", uniq());
    let hash = rboard_core::bcrypt::hash(&secret, rboard_core::bcrypt::DEFAULT_COST).unwrap();
    rboard_core::sqlx::query(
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
    let j: Value = rboard_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    let access = j["access_token"].as_str().unwrap().to_string();
    let refresh = j["refresh_token"].as_str().unwrap().to_string();
    assert!(j["scope"].as_str().unwrap().contains("board:write"));

    // 4) introspect → active + user 귀속
    let res = c
        .post(format!("{}/api/oauth/introspect", app.base))
        .form(&[("token", access.as_str())])
        .send()
        .await
        .unwrap();
    let j: Value = rboard_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(j["active"], true);
    assert!(j["user_id"].as_i64().is_some(), "사용자 토큰");

    // 5) refresh → 새 access
    let res = c
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("client_id", cid.as_str()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "refresh 200");

    // 6) revoke → 이후 introspect inactive
    let res = c.post(format!("{}/api/oauth/revoke", app.base)).form(&[("token", access.as_str())]).send().await.unwrap();
    assert_eq!(res.status(), 200);
    let res = c.post(format!("{}/api/oauth/introspect", app.base)).form(&[("token", access.as_str())]).send().await.unwrap();
    let j: Value = rboard_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(j["active"], false, "폐기 후 inactive");
}

/// 회원에 귀속된 액세스 토큰을 직접 발급(쓰기 테스트용).
async fn make_token(app: &TestApp, user_id: Option<i64>, scopes: &str) -> String {
    let (client_id, _secret) = make_client(app, scopes).await;
    let (cdb,): (i64,) = rboard_core::sqlx::query_as("SELECT id FROM api_clients WHERE client_id=$1")
        .bind(&client_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let token = format!("rbt_{}", uniq());
    rboard_core::sqlx::query(
        "INSERT INTO api_tokens(token_hash, client_id, user_id, scopes, expires_at)
         VALUES($1,$2,$3,$4, now() + interval '1 hour')",
    )
    .bind(rboard_core::handlers::api::sha256_hex(&token))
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

    let (cnt,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM posts p JOIN boards b ON b.id=p.board_id WHERE b.slug=$1",
    )
    .bind(&slug)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(cnt, 1, "멱등키로 중복 생성 방지");

    // 작성자 = 토큰 사용자
    let (author,): (Option<i64>,) = rboard_core::sqlx::query_as(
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
    let j: Value = rboard_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    let order_id = j["data"]["order_id"].as_i64().unwrap();
    assert_eq!(j["data"]["total"].as_i64().unwrap(), 20000, "총액 = 2 x 10000");

    // 재고 차감 확인
    let (stock,): (i64,) = rboard_core::sqlx::query_as("SELECT stock FROM shop_products WHERE id=$1")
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
    let (stock2,): (i64,) = rboard_core::sqlx::query_as("SELECT stock FROM shop_products WHERE id=$1")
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
    // 개발자 문서 페이지 — 파라미터 표 + curl + 응답 예시
    let docs = app.get_text("/developer/docs").await;
    assert!(docs.contains("curl") && docs.contains("응답 201") && docs.contains("필수"), "표·예시 포함 문서");

    // 대시보드 통계 — 앱 생성 후 목록에 호출 통계 노출
    let dev = app.register().await;
    let page = app
        .post_form(&dev.client, "/developer/apps", "/developer/apps",
            &[("name", "통계앱"), ("scopes", "board:read")])
        .await
        .text()
        .await
        .unwrap();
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
    let (app_id,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT id FROM api_clients WHERE owner_user_id=$1")
        .bind(uid).fetch_one(&app.pool).await.unwrap();

    // 2) 웹훅 등록(post.created) — 시크릿 1회 노출
    let path = format!("/developer/apps/{app_id}/webhooks");
    let res = app.post_form(&dev.client, &path, &path,
        &[("url", "https://example.com/hook"), ("events", "post.created")]).await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("whsec"), "웹훅 시크릿 노출");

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
    let (cnt,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM api_webhook_deliveries d JOIN api_webhooks w ON w.id=d.webhook_id
         WHERE w.client_id=$1 AND d.event_type='post.created'")
        .bind(app_id).fetch_one(&app.pool).await.unwrap();
    assert!(cnt >= 1, "이벤트가 웹훅 전송 대기로 적재됨");
}
