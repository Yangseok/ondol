//! Ondol 을 로그인 제공자로 쓰는 외부 앱 (D-304) — OIDC userinfo · 신원 스코프 · 앱별 로그인 허용 그룹.
//!
//! 실제 서버를 띄워 Outline 같은 OIDC 클라이언트가 지나는 길을 그대로 밟는다:
//! `/oauth/authorize`(동의) → `/api/oauth/token`(client_secret) → `/api/oauth/userinfo`(Bearer).

mod common;
use common::{new_client, uniq, TestApp, User};
use ondol_core::serde_json::Value;

const REDIRECT: &str = "https://wiki.example/auth/oidc.callback";
const REDIRECT_ENC: &str = "https%3A%2F%2Fwiki.example%2Fauth%2Foidc.callback";

/// 앱 허용 스코프에 신원 스코프를 **적지 않은** 위임 앱 — 신원 스코프는 따로 등록하지 않아도 된다.
async fn make_wiki_client(app: &TestApp) -> (i64, String, String) {
    let secret = format!("rbs_{}", uniq());
    let client_id = format!("rbc_{}", uniq());
    let hash = ondol_core::bcrypt::hash(&secret, ondol_core::bcrypt::DEFAULT_COST).unwrap();
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, write_mode, client_type, redirect_uris, is_active)
         VALUES($1,$2,'사내 위키','board:read','user','confidential',$3,true) RETURNING id",
    )
    .bind(&client_id)
    .bind(&hash)
    .bind(REDIRECT)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    (id, client_id, secret)
}

fn authz_path(cid: &str) -> String {
    format!(
        "/oauth/authorize?response_type=code&client_id={cid}&redirect_uri={REDIRECT_ENC}&scope=openid%20profile%20email&state=st1"
    )
}

/// 동의(허용) POST — Location 을 돌려준다.
async fn approve(app: &TestApp, u: &User, cid: &str) -> reqwest::Response {
    app.post_form(
        &u.client,
        "/oauth/authorize",
        // CSRF 토큰은 세션 단위다 — 그룹 밖 회원은 동의 폼이 없으므로 폼이 있는 다른 화면에서 받는다.
        "/developer/apps",
        &[
            ("decision", "approve"),
            ("client_id", cid),
            ("redirect_uri", REDIRECT),
            ("scope", "openid profile email"),
            ("state", "st1"),
            ("code_challenge", ""),
        ],
    )
    .await
}

/// 동의 → 코드 → 토큰. (access, refresh, scope)
/// `basic` 이면 자격을 본문 대신 `Authorization: Basic` 으로 보낸다(client_secret_basic, RFC 6749 §2.3.1).
async fn login_via_oidc(app: &TestApp, u: &User, cid: &str, secret: &str, basic: bool) -> (String, String, String) {
    let res = approve(app, u, cid).await;
    assert_eq!(res.status(), 303);
    let loc = common::location(&res);
    assert!(loc.starts_with(REDIRECT) && loc.contains("state=st1"), "redirect_uri 로 복귀: {loc}");
    let code = loc.split("code=").nth(1).expect("code").split('&').next().unwrap().to_string();
    let req = new_client().post(format!("{}/api/oauth/token", app.base));
    let req = if basic {
        req.basic_auth(cid, Some(secret))
            .form(&[("grant_type", "authorization_code"), ("code", code.as_str()), ("redirect_uri", REDIRECT)])
    } else {
        req.form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", cid),
            ("client_secret", secret),
            ("redirect_uri", REDIRECT),
        ])
    };
    let res = req.send().await.unwrap();
    assert_eq!(res.status(), 200, "코드 교환");
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    (
        j["access_token"].as_str().unwrap().to_string(),
        j["refresh_token"].as_str().unwrap().to_string(),
        j["scope"].as_str().unwrap().to_string(),
    )
}

async fn userinfo(app: &TestApp, token: &str) -> (u16, Value) {
    let res = new_client()
        .get(format!("{}/api/oauth/userinfo", app.base))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    let st = res.status().as_u16();
    (st, ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap_or(Value::Null))
}

async fn refresh(app: &TestApp, cid: &str, secret: &str, rt: &str) -> u16 {
    new_client()
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[("grant_type", "refresh_token"), ("refresh_token", rt), ("client_id", cid), ("client_secret", secret)])
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// 순위는 기존 시드 그룹과 같은 값(2)을 쓴다 — 새 순위값을 만들면 게시판 권한 드롭다운의
/// "사용자 지정" 폴백을 검사하는 테스트(rbac.rs)가 공유 DB 에서 깨진다.
async fn new_group(app: &TestApp) -> i64 {
    let (gid,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO member_groups(name, rank) VALUES($1, 2) RETURNING id")
        .bind(format!("직원{}", uniq()))
        .fetch_one(&app.pool)
        .await
        .unwrap();
    gid
}

async fn put_in_group(app: &TestApp, username: &str, gid: i64) {
    let uid = app.user_id(username).await;
    ondol_core::sqlx::query("INSERT INTO user_groups(user_id, group_id) VALUES($1,$2)")
        .bind(uid)
        .bind(gid)
        .execute(&app.pool)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oidc_code_flow_then_userinfo_returns_identity_claims() {
    let Some(app) = TestApp::spawn().await else { return };
    let member = app.register().await;
    let email = format!("{}@example.com", member.username);
    ondol_core::sqlx::query("UPDATE users SET email = $1 WHERE username = $2")
        .bind(&email)
        .bind(&member.username)
        .execute(&app.pool)
        .await
        .unwrap();
    let (_id, cid, secret) = make_wiki_client(&app).await;

    // 동의 화면에 신원 스코프가 보인다 — 앱 허용 스코프에 적지 않았어도 걸러지지 않는다.
    let page = app.cget_text(&member.client, &authz_path(&cid)).await;
    assert!(page.contains("openid") && page.contains("email"), "신원 스코프 표시");

    let (access, _rt, scope) = login_via_oidc(&app, &member, &cid, &secret, true).await;
    assert_eq!(scope, "openid profile email", "토큰 응답 scope");

    let (st, j) = userinfo(&app, &access).await;
    assert_eq!(st, 200, "userinfo: {j}");
    let uid = app.user_id(&member.username).await;
    assert_eq!(j["sub"], uid.to_string(), "sub 은 회원 id 문자열");
    assert_eq!(j["email"], email.as_str());
    assert_eq!(j["email_verified"], true);
    assert_eq!(j["preferred_username"], member.username.as_str());
    assert_eq!(j["name"], member.nickname.as_str());

    // OIDC Core §5.3.1 — POST 도 받는다.
    let res = new_client()
        .post(format!("{}/api/oauth/userinfo", app.base))
        .header("Authorization", format!("Bearer {access}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "POST userinfo");

    // 토큰 없이 → 401
    let res = new_client().get(format!("{}/api/oauth/userinfo", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 401);

    // 정지된 회원 → 신원을 내주지 않는다
    ondol_core::sqlx::query("UPDATE users SET is_blocked = true WHERE id = $1")
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    let res = new_client()
        .get(format!("{}/api/oauth/userinfo", app.base))
        .header("Authorization", format!("Bearer {access}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401, "정지 회원");
    assert!(
        res.headers().get("www-authenticate").is_some_and(|v| v.to_str().unwrap().contains("invalid_token")),
        "RFC 6750 §3 WWW-Authenticate"
    );
}

/// 토큰 엔드포인트의 클라이언트 인증 (D-304): 두 방식 혼용 거부, 기밀 클라이언트는 PKCE 여도 시크릿 필수.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn token_client_auth_rules() {
    let Some(app) = TestApp::spawn().await else { return };
    let member = app.register().await;
    let (_id, cid, secret) = make_wiki_client(&app).await;

    // Basic 헤더 + 본문 시크릿 → invalid_request
    let res = new_client()
        .post(format!("{}/api/oauth/token", app.base))
        .basic_auth(&cid, Some(&secret))
        .form(&[("grant_type", "client_credentials"), ("client_secret", secret.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400, "인증 방식 혼용");

    // 기밀 클라이언트 + code_challenge: 검증자만 있고 시크릿이 없으면 거부
    let verifier = "v".repeat(50);
    // base64url(sha256("v"×50)) — python3 hashlib 로 미리 계산한 값 (S256, RFC 7636 §4.2)
    let challenge = "CrlVwe1WSHWuTQYh3iczmx3aS-faRx6C92k9_hNxl4A".to_string();
    let res = app
        .post_form(
            &member.client,
            "/oauth/authorize",
            "/developer/apps",
            &[
                ("decision", "approve"),
                ("client_id", cid.as_str()),
                ("redirect_uri", REDIRECT),
                ("scope", "openid"),
                ("state", "s"),
                ("code_challenge", challenge.as_str()),
            ],
        )
        .await;
    let loc = common::location(&res);
    let code = loc.split("code=").nth(1).expect("code").split('&').next().unwrap().to_string();
    let exchange = |with_secret: bool| {
        let mut f = vec![
            ("grant_type", "authorization_code".to_string()),
            ("code", code.clone()),
            ("client_id", cid.clone()),
            ("redirect_uri", REDIRECT.to_string()),
            ("code_verifier", verifier.clone()),
        ];
        if with_secret {
            f.push(("client_secret", secret.clone()));
        }
        new_client().post(format!("{}/api/oauth/token", app.base)).form(&f).send()
    };
    let res = exchange(false).await.unwrap();
    assert_eq!(res.status(), 400, "기밀 클라이언트는 PKCE 여도 시크릿 필요");
    let res = exchange(true).await.unwrap();
    assert_eq!(res.status(), 200, "PKCE + 시크릿이면 통과");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn userinfo_rejects_app_tokens_and_tokens_without_openid() {
    let Some(app) = TestApp::spawn().await else { return };
    let member = app.register().await;
    let (cdb, cid, secret) = make_wiki_client(&app).await;

    // client_credentials: 신원 스코프를 요청해도 부여되지 않고, userinfo 는 사용자 토큰 전용
    let res = new_client()
        .post(format!("{}/api/oauth/token", app.base))
        .form(&[
            ("grant_type", "client_credentials"),
            ("client_id", cid.as_str()),
            ("client_secret", secret.as_str()),
            ("scope", "openid board:read"),
        ])
        .send()
        .await
        .unwrap();
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(j["scope"], "board:read", "앱 토큰엔 openid 가 없다");
    let (st, body) = userinfo(&app, j["access_token"].as_str().unwrap()).await;
    assert_eq!(st, 403);
    assert_eq!(body["error"]["code"], "user_token_required");

    // 사용자 토큰이지만 openid 없이 발급된 것 → insufficient_scope
    let uid = app.user_id(&member.username).await;
    let token = format!("rbt_{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO api_tokens(token_hash, client_id, user_id, scopes, expires_at)
         VALUES($1,$2,$3,'board:read', now() + interval '1 hour')",
    )
    .bind(ondol_core::handlers::api::sha256_hex(&token))
    .bind(cdb)
    .bind(uid)
    .execute(&app.pool)
    .await
    .unwrap();
    let (st, body) = userinfo(&app, &token).await;
    assert_eq!(st, 403);
    assert_eq!(body["error"]["code"], "insufficient_scope");
}

/// 관리자가 화면에서 redirect_uri·로그인 허용 그룹을 지정하면, 그룹 밖 회원은 동의 단계에서 막히고
/// 그룹에서 빠진 회원은 refresh·userinfo 로도 더 들어오지 못한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_groups_gate_authorize_refresh_and_userinfo() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let staff = app.register().await;
    let outsider = app.register().await;
    let (id, cid, secret) = make_wiki_client(&app).await;
    let gid = new_group(&app).await;
    put_in_group(&app, &staff.username, gid).await;
    let settings = format!("/admin/api/{id}/settings");

    // 관리 화면 — 잘못된 redirect_uri 는 아무것도 저장하지 않는다
    let res = app
        .post_form(&admin.client, &settings, &settings, &[("redirect_uris", "/relative"), ("login_groups", &gid.to_string())])
        .await;
    assert_eq!(res.status(), 200, "오류와 함께 다시 그린다");
    // Tera 자동 이스케이프가 `/` 를 `&#x2F;` 로 바꾸므로 경로 조각으로 본다.
    assert!(res.text().await.unwrap().contains("relative"), "틀린 값을 짚어 준다");
    let n: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM api_client_login_groups WHERE client_id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 0, "redirect_uri 가 틀리면 그룹도 저장하지 않는다");

    // 고른 그룹 중 없는 것이 섞이면 저장하지 않는다 (조용히 빼면 제한 없음으로 열릴 수 있다)
    let res = app
        .post_form(
            &admin.client,
            &settings,
            &settings,
            &[("redirect_uris", REDIRECT), ("login_groups", "999999999999")],
        )
        .await;
    assert_eq!(res.status(), 200, "오류와 함께 다시 그린다");
    let n: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM api_client_login_groups WHERE client_id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 0, "없는 그룹이 섞이면 아무것도 저장하지 않는다");

    // 정상 저장
    let res = app
        .post_form(&admin.client, &settings, &settings, &[("redirect_uris", REDIRECT), ("login_groups", &gid.to_string())])
        .await;
    assert_eq!(res.status(), 303);
    let saved: String = ondol_core::sqlx::query_scalar("SELECT redirect_uris FROM api_clients WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(saved, REDIRECT, "redirect_uri 저장");
    let page = app.cget_text(&admin.client, &settings).await;
    assert!(page.contains("oidc.callback"), "저장된 redirect_uri 표시");
    assert!(page.contains(&format!("value=\"{gid}\" checked")), "허용 그룹 체크 표시");

    // 일반 회원은 이 화면에 못 온다
    let res = app.cget(&outsider.client, &settings).await;
    assert_ne!(res.status(), 200, "관리 화면 권한");

    // 그룹 밖 회원: 동의 화면 대신 안내(403) + 앱으로 돌아가는 표준 거부 링크
    let res = app.cget(&outsider.client, &authz_path(&cid)).await;
    assert_eq!(res.status(), 403);
    let body = res.text().await.unwrap();
    assert!(body.contains("error=access_denied"), "앱으로 돌아가는 거부 링크");
    assert!(!body.contains("name=\"decision\""), "허용 버튼이 없다");
    // 화면을 건너뛴 직접 POST 도 코드 없이 거부
    let res = approve(&app, &outsider, &cid).await;
    assert_eq!(res.status(), 303);
    let loc = common::location(&res);
    assert!(loc.starts_with(REDIRECT) && loc.contains("error=access_denied") && !loc.contains("code="), "{loc}");

    // 그룹 안 회원: 통과
    let (access, rt, _) = login_via_oidc(&app, &staff, &cid, &secret, false).await;
    assert_eq!(userinfo(&app, &access).await.0, 200);

    // 쓰이는 그룹은 삭제되지 않는다 (지우면 제한이 풀려 모두에게 열린다)
    let res = app.post_form(&admin.client, &format!("/admin/roles/{gid}/delete"), "/admin/roles", &[]).await;
    assert!(res.status().is_redirection() || res.status() == 200, "삭제 요청 응답: {}", res.status());
    let still: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM member_groups WHERE id = $1")
        .bind(gid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(still, 1, "허용 그룹으로 쓰이는 그룹은 남아 있어야 한다");

    // 그룹에서 빼면 refresh·userinfo 모두 거부
    ondol_core::sqlx::query("DELETE FROM user_groups WHERE group_id = $1")
        .bind(gid)
        .execute(&app.pool)
        .await
        .unwrap();
    assert_eq!(refresh(&app, &cid, &secret, &rt).await, 400, "그룹 밖 refresh → invalid_grant");
    assert_eq!(userinfo(&app, &access).await.0, 401, "그룹 밖 userinfo");

    // 허용 그룹을 모두 해제하면 다시 제한 없음
    let res = app.post_form(&admin.client, &settings, &settings, &[("redirect_uris", REDIRECT)]).await;
    assert_eq!(res.status(), 303);
    assert_eq!(refresh(&app, &cid, &secret, &rt).await, 200, "제한 해제 뒤 refresh");
}

/// 동의 생략 (D-305): 관리자가 켠 기밀 앱은 그룹 안 회원에게 동의 화면 없이 바로 code 를 보낸다.
/// 그룹 밖은 그대로 거절, prompt=consent 면 화면, 공개 앱·redirect 미등록 앱에는 켤 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skip_consent_issues_code_without_screen_only_when_safe() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let staff = app.register().await;
    let outsider = app.register().await;
    let (id, cid, secret) = make_wiki_client(&app).await;
    let gid = new_group(&app).await;
    put_in_group(&app, &staff.username, gid).await;
    let settings = format!("/admin/api/{id}/settings");
    let gid_s = gid.to_string();

    // 플래그를 켜기 전: 동의 화면
    let res = app.cget(&staff.client, &authz_path(&cid)).await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("name=\"decision\""), "동의 화면");

    // redirect_uri 없이 켜려 하면 거부 + 아무것도 저장 안 함
    let res = app
        .post_form(&admin.client, &settings, &settings, &[("redirect_uris", ""), ("skip_consent", "1")])
        .await;
    assert_eq!(res.status(), 200, "오류와 함께 다시 그린다");
    let (skip, redirects): (bool, String) =
        ondol_core::sqlx::query_as("SELECT skip_consent, redirect_uris FROM api_clients WHERE id = $1")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(!skip && redirects == REDIRECT, "거부되면 redirect_uri 도 그대로");

    // 정상 저장 (그룹 + 동의 생략)
    let res = app
        .post_form(
            &admin.client,
            &settings,
            &settings,
            &[("redirect_uris", REDIRECT), ("login_groups", gid_s.as_str()), ("skip_consent", "1")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let page = app.cget_text(&admin.client, &settings).await;
    assert!(page.contains("name=\"skip_consent\" value=\"1\" checked"), "체크 표시");

    // 그룹 안 회원: 화면 없이 redirect_uri?code=..&state=.. → 코드 교환 → userinfo
    let res = app.cget(&staff.client, &authz_path(&cid)).await;
    assert_eq!(res.status(), 303, "바로 리다이렉트");
    let loc = common::location(&res);
    assert!(loc.starts_with(REDIRECT) && loc.contains("code=") && loc.contains("state=st1"), "{loc}");
    let code = loc.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string();
    let res = new_client()
        .post(format!("{}/api/oauth/token", app.base))
        .basic_auth(&cid, Some(&secret))
        .form(&[("grant_type", "authorization_code"), ("code", code.as_str()), ("redirect_uri", REDIRECT)])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "자동 발급 코드도 같은 교환 규칙");
    let j: Value = ondol_core::serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(j["scope"], "openid profile email");
    assert_eq!(userinfo(&app, j["access_token"].as_str().unwrap()).await.0, 200);

    // prompt=consent 면 동의 화면
    let res = app.cget(&staff.client, &format!("{}&prompt=consent", authz_path(&cid))).await;
    assert_eq!(res.status(), 200, "prompt=consent");
    // 신원 밖 권한(앱 허용 스코프 board:read)을 함께 요청하면 동의 화면
    let res = app.cget(&staff.client, &authz_path(&cid).replace("scope=openid%20profile%20email", "scope=openid%20email%20board%3Aread")).await;
    assert_eq!(res.status(), 200, "신원 밖 스코프");

    // 그룹 밖 회원: 그대로 거절
    let res = app.cget(&outsider.client, &authz_path(&cid)).await;
    assert_eq!(res.status(), 403);
    // prompt=none + 그룹 밖 → 화면 없이 access_denied
    let res = app.cget(&outsider.client, &format!("{}&prompt=none", authz_path(&cid))).await;
    assert_eq!(res.status(), 303);
    let loc = common::location(&res);
    assert!(loc.contains("error=access_denied") && !loc.contains("code="), "{loc}");
    // prompt=none + 비로그인 → login_required
    let res = new_client().get(app.url(&format!("{}&prompt=none", authz_path(&cid)))).send().await.unwrap();
    assert!(common::location(&res).contains("error=login_required"));

    // 공개 클라이언트로 바뀐 앱: 런타임에서도 자동 승인하지 않고, 켜진 채 저장도 거부
    ondol_core::sqlx::query("UPDATE api_clients SET client_type = 'public', secret_hash = '' WHERE id = $1")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();
    let res = app.cget(&staff.client, &authz_path(&cid)).await;
    assert_eq!(res.status(), 200, "공개 앱은 동의 화면");
    let res = app
        .post_form(
            &admin.client,
            &settings,
            &settings,
            &[("redirect_uris", REDIRECT), ("login_groups", gid_s.as_str()), ("skip_consent", "1")],
        )
        .await;
    assert_eq!(res.status(), 200, "공개 앱에는 켤 수 없다");
}

/// D-304 "확인 필요" 해소 (D-306): 프로필에서 남의 이메일로 바꿔도 확인 전에는 userinfo 가 **기존** 이메일을 낸다.
/// 확인 링크를 누른 뒤에야 새 이메일이 신원으로 나간다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn userinfo_keeps_old_email_until_new_one_is_confirmed() {
    let Some(app) = TestApp::spawn().await else { return };
    let member = app.register().await;
    let old = format!("{}@old.example", member.username);
    let new = format!("{}@new.example", member.username);
    ondol_core::sqlx::query("UPDATE users SET email = $1 WHERE username = $2")
        .bind(&old)
        .bind(&member.username)
        .execute(&app.pool)
        .await
        .unwrap();
    let (_id, cid, secret) = make_wiki_client(&app).await;
    let (access, _rt, _scope) = login_via_oidc(&app, &member, &cid, &secret, false).await;

    let res = app
        .post_form(&member.client, "/profile", "/profile", &[
            ("nickname", member.nickname.as_str()),
            ("email", new.as_str()),
            ("current_password", common::PW),
            ("new_password", ""),
            ("new_password2", ""),
        ])
        .await;
    assert_eq!(res.status(), 200);
    let (st, j) = userinfo(&app, &access).await;
    assert_eq!(st, 200, "대기 중에도 로그인·신원 조회는 끊기지 않는다");
    assert_eq!(j["email"], old.as_str(), "확인 전에는 기존 이메일");
    assert_eq!(j["email_verified"], true);

    let raw = format!("t{}", uniq());
    ondol_core::sqlx::query(
        "UPDATE email_tokens SET token = encode(sha256(convert_to($1, 'UTF8')), 'hex')
          WHERE user_id = (SELECT id FROM users WHERE username = $2) AND new_email IS NOT NULL",
    )
    .bind(&raw)
    .bind(&member.username)
    .execute(&app.pool)
    .await
    .unwrap();
    let res = new_client().get(format!("{}/profile/email/confirm?token={raw}", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 200, "로그인 안 한 브라우저(메일 앱)에서 눌러도 된다");
    let (_, j) = userinfo(&app, &access).await;
    assert_eq!(j["email"], new.as_str(), "확인 뒤 새 이메일");
    assert_eq!(j["email_verified"], true);
}
