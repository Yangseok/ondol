//! 설치 마법사 (D-124) 통합 테스트 — 리다이렉트 가드, 초기 비밀번호 인증, 완료 플로우.
//!
//! 마법사 대기 플래그는 이 TestApp 인스턴스의 인메모리 원자만 켠다(다른 슬라이스의
//! 앱 인스턴스에는 영향 없음 — DB의 setup_pending은 하네스 부트스트랩이 '0'으로 유지).
//! 상태 전이(켬→완료→꺼짐)를 한 함수에서 순서대로 검증한다.

mod common;

use std::sync::atomic::Ordering;

use common::{location, TestApp};

/// 두 테스트 모두 **공유 테스트 DB 의 같은 admin 행**(비밀번호 해시)을 바꾸므로 직렬화한다.
/// (앱 인스턴스는 분리돼도 DB 는 공유다 — D-044)
///
/// 인프로세스 뮤텍스로는 부족하다 (D-179): 로그인 잠금 카운터가 PG 로 옮겨가면서,
/// 무차별 대입 테스트가 남긴 `setup|127.0.0.1` 잠금이 **15분간 DB 에 남아** 다른 프로세스의
/// 마법사 테스트까지 막는다. 그래서 DB advisory lock 으로 프로세스 밖까지 직렬화하고,
/// 각 테스트가 자기 시작점에서 카운터를 리셋한다.
static SETUP_LOCK: ondol_core::tokio::sync::Mutex<()> =
    ondol_core::tokio::sync::Mutex::const_new(());

/// 설치 마법사 스로틀 키는 IP 만으로 정해져 **모든 테스트가 같은 값을 쓴다**.
/// 남이 남긴 잠금을 물려받지 않도록 시작할 때 지운다 (D-179).
async fn reset_setup_throttle(pool: &ondol_core::sqlx::PgPool) {
    ondol_core::sqlx::query("DELETE FROM login_attempts WHERE key LIKE 'setup|%'")
        .execute(pool)
        .await
        .expect("스로틀 리셋");
}

#[tokio::test]
async fn 설치_마법사_전체_플로우() {
    let _serialize = SETUP_LOCK.lock().await;
    let _cross_process = common::lock_shared(common::LOCK_SETUP_THROTTLE).await;
    let Some(app) = TestApp::spawn().await else { return };
    reset_setup_throttle(&app.pool).await;

    // 알려진 초기 비밀번호로 admin 해시를 교체(시드의 랜덤 값은 알 수 없으므로)
    let initial_pw = "init-secret-1";
    let hash = ondol_core::pwhash::hash(initial_pw).await.expect("해시 실패");
    ondol_core::sqlx::query("UPDATE users SET password_hash = $1 WHERE username = 'admin'")
        .bind(&hash)
        .execute(&app.pool)
        .await
        .expect("admin 비밀번호 교체 실패");

    // 마법사 대기 상태로 전환 (이 인스턴스만)
    app.state.setup_pending.store(true, Ordering::Relaxed);

    // 1) 가드: 일반 페이지는 /setup으로 리다이렉트, 면제 경로는 통과
    let res = app.get("/").await;
    assert_eq!(res.status(), 303, "대기 중 홈은 /setup으로");
    assert_eq!(location(&res), "/setup");
    let res = app.get("/health").await;
    assert_eq!(res.status(), 200, "/health는 가드 면제");

    // 2) 마법사 폼 렌더
    let html = app.get_text("/setup").await;
    assert!(html.contains("initial_password"), "초기 비밀번호 입력란");
    assert!(html.contains("site_name"), "사이트명 입력란");

    // 3) 초기 비밀번호 오류 → 재렌더(오류 표시, 마법사 유지)
    let res = app
        .post_form(
            &app.client,
            "/setup",
            "/setup",
            &[
                ("initial_password", "wrong-password"),
                ("site_name", "새 사이트"),
                ("site_description", ""),
                ("new_password", "new-secret-1"),
                ("new_password2", "new-secret-1"),
            ],
        )
        .await;
    assert_eq!(res.status(), 200, "인증 실패는 폼 재렌더");
    assert!(app.state.setup_pending.load(Ordering::Relaxed), "여전히 대기 중");

    // 4) 도메인 규칙 위반(확인 불일치) → 재렌더
    let res = app
        .post_form(
            &app.client,
            "/setup",
            "/setup",
            &[
                ("initial_password", initial_pw),
                ("site_name", "새 사이트"),
                ("site_description", ""),
                ("new_password", "new-secret-1"),
                ("new_password2", "different-1"),
            ],
        )
        .await;
    assert_eq!(res.status(), 200, "확인 불일치는 폼 재렌더");

    // 5) 정상 제출 → /admin 리다이렉트 + 자동 로그인 + 플래그/설정 반영
    let res = app
        .post_form(
            &app.client,
            "/setup",
            "/setup",
            &[
                ("initial_password", initial_pw),
                ("site_name", "  새 사이트  "),
                ("site_description", "초기 설정으로 만든 사이트"),
                ("new_password", "new-secret-1"),
                ("new_password2", "new-secret-1"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303, "완료 시 리다이렉트");
    assert_eq!(location(&res), "/admin");
    assert!(!app.state.setup_pending.load(Ordering::Relaxed), "마법사 종료");

    let (pending,): (String,) = ondol_core::sqlx::query_as(
        "SELECT value FROM site_settings WHERE key = 'setup_pending'",
    )
    .fetch_one(&app.pool)
    .await
    .expect("setup_pending 조회 실패");
    assert_eq!(pending, "0", "DB 플래그도 꺼짐(재기동에도 유지)");

    let (name,): (String,) =
        ondol_core::sqlx::query_as("SELECT value FROM site_settings WHERE key = 'site_name'")
            .fetch_one(&app.pool)
            .await
            .expect("site_name 조회 실패");
    assert_eq!(name, "새 사이트", "사이트명은 트림되어 저장");

    // 새 비밀번호로 교체됐고 초기 비밀번호는 폐기됨
    let (new_hash,): (String,) = ondol_core::sqlx::query_as(
        "SELECT password_hash FROM users WHERE username = 'admin'",
    )
    .fetch_one(&app.pool)
    .await
    .expect("admin 조회 실패");
    assert!(ondol_core::pwhash::verify("new-secret-1", &new_hash).await);
    assert!(!ondol_core::pwhash::verify(initial_pw, &new_hash).await);

    // 6) 가드 해제 + 마법사를 제출한 세션은 admin으로 로그인돼 있음
    let res = app.get("/").await;
    assert_eq!(res.status(), 200, "가드 해제 후 홈 정상");
    let res = app.get("/admin").await;
    assert_eq!(res.status(), 200, "완료 세션은 관리자 대시보드 접근 가능");

    // 7) 완료 후 /setup 재방문은 홈으로
    let res = app.get("/setup").await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/");
}

/// 초기 비밀번호 무차별 대입은 막힌다 (D-152).
///
/// 마법사 대기 중에는 전 요청이 `/setup` 으로 유도되므로, 공개 서버에 최초 기동한 순간
/// 초기 비밀번호를 무제한 추측할 수 있었다. 통과하면 admin 비밀번호 교체 + 자동 로그인이라
/// 사이트를 통째로 넘겨주는 경로다.
#[tokio::test]
async fn 설치_마법사_초기_비밀번호_무차별_대입_차단() {
    let _serialize = SETUP_LOCK.lock().await;
    let _cross_process = common::lock_shared(common::LOCK_SETUP_THROTTLE).await;
    let Some(app) = TestApp::spawn().await else { return };
    reset_setup_throttle(&app.pool).await;
    let initial_pw = "init-secret-2";
    let hash = ondol_core::pwhash::hash(initial_pw).await.expect("해시 실패");
    ondol_core::sqlx::query("UPDATE users SET password_hash = $1 WHERE username = 'admin'")
        .bind(&hash)
        .execute(&app.pool)
        .await
        .expect("admin 비밀번호 교체 실패");
    app.state.setup_pending.store(true, Ordering::Relaxed);

    let submit = |pw: &'static str| {
        let app = &app;
        async move {
            app.post_form(
                &app.client,
                "/setup",
                "/setup",
                &[
                    ("initial_password", pw),
                    ("site_name", "무차별 대입"),
                    ("site_description", ""),
                    ("new_password", "new-secret-2"),
                    ("new_password2", "new-secret-2"),
                ],
            )
            .await
        }
    };

    for _ in 0..5 {
        assert_eq!(submit("wrong-password").await.status(), 200, "실패는 폼 재렌더");
    }
    // 잠금 후에는 **맞는 비밀번호로도** 통과하지 못한다 — 잠금이 인증보다 앞이어야
    // 추측 성공 시점을 타이밍으로 흘리지 않는다.
    let res = submit(initial_pw).await;
    assert_eq!(res.status(), 200, "잠금 중에는 정답도 폼 재렌더");
    assert!(app.state.setup_pending.load(Ordering::Relaxed), "마법사는 여전히 대기 중");
    let html = res.text().await.unwrap();
    assert!(html.contains("15") || html.contains("15분"), "잠금 안내 표시: {}", &html[..200.min(html.len())]);

    // 새 비밀번호로 교체되지 않았다(사이트를 넘겨주지 않았다).
    let (h,): (String,) =
        ondol_core::sqlx::query_as("SELECT password_hash FROM users WHERE username = 'admin'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(ondol_core::pwhash::verify(initial_pw, &h).await, "admin 비밀번호 유지");

    // 이 테스트는 **일부러** 잠금을 만든다. PG 에 남으면 15분간 다른 프로세스의 마법사
    // 테스트가 그 잠금을 물려받으므로 치우고 나간다 (D-179).
    reset_setup_throttle(&app.pool).await;
}
