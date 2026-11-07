//! WAF(경량 인프로세스 봇 차단) 기능 테스트 (D-040, 모델 B).
//!
//! 전역 `site_settings`(WAF 규칙)를 바꾸는 테스트는 바이너리 안에서 직렬화(GATE)하고
//! 끝나면 기본값으로 복구한다. 허니팟/UA 규칙은 특정 경로·UA에만 매칭되므로
//! 일반 트래픽(다른 테스트)에는 영향이 없다.

mod common;
use common::{location, new_client, uniq, TestApp};
use ondol_core::tokio::sync::Mutex;

static GATE: Mutex<()> = Mutex::const_new(());

const DEFAULT_HONEYPOTS: &str = "/wp-login.php,/xmlrpc.php,/.env,/.git/config";

/// 기본 시드된 허니팟 경로는 설정 없이도 차단되고 로그가 남는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_honeypot_blocks_scanner_path() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    // 기본 허니팟 상태 보장(앞 테스트가 바꿨을 수 있음)
    app.set_setting("waf_honeypots", DEFAULT_HONEYPOTS).await;

    let res = app.get("/wp-login.php").await;
    assert_eq!(res.status(), 403, "스캐너 함정 경로는 차단");

    let (cnt,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM waf_events WHERE path = '/wp-login.php' AND rule = 'honeypot'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(cnt >= 1, "차단이 waf_events에 기록되어야 함");
}

/// 악성 User-Agent 부분일치는 일반 경로라도 차단한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bad_user_agent_is_blocked() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let tag = format!("evilscan{}", uniq());
    app.set_setting("waf_ua_block", &tag).await;

    let bot = reqwest::Client::builder()
        .user_agent(format!("Mozilla {tag} probe"))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let res = bot.get(format!("{}/", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 403, "차단 UA는 막힌다");

    // 일반 UA(빈 UA)는 통과
    let ok = app.get("/").await;
    assert_eq!(ok.status(), 200, "정상 트래픽은 통과");

    app.set_setting("waf_ua_block", "").await; // 복구
}

/// 관리자가 화면에서 규칙을 바꾸면 재시작 없이 다음 요청부터 적용된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_can_edit_rules_and_they_take_effect() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let admin = app.register_admin().await;
    let trap = format!("/trap-{}", uniq());

    let res = app
        .post_form(
            &admin.client,
            "/admin/waf",
            "/admin/waf",
            &[
                ("waf_ua_block", ""),
                ("waf_honeypots", trap.as_str()),
                ("waf_rate_limit", "0"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303, "규칙 저장 성공");

    // 저장 즉시 새 허니팟이 적용
    let blocked = app.get(&trap).await;
    assert_eq!(blocked.status(), 403, "새 규칙이 바로 반영");

    app.set_setting("waf_honeypots", DEFAULT_HONEYPOTS).await; // 복구
}

/// 비관리자는 WAF 관리 화면에 접근할 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_admin_cannot_access_waf_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();
    let res = app.cget(&c, "/admin/waf").await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).starts_with("/login?next="), "비로그인은 로그인 화면으로 (D-289)");
}

/// 규칙이 활성이어도 정상 경로/UA 요청은 영향받지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn normal_request_passes() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    app.set_setting("waf_honeypots", DEFAULT_HONEYPOTS).await;
    let res = app.get("/").await;
    assert_eq!(res.status(), 200, "홈은 정상 응답");
}
