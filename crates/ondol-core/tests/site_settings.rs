//! 전역 설정/스팸 방어 기능 테스트 (D-034) — 환경설정 반영·금지어·도배 방지.
//!
//! 이 테스트들은 공유 `site_settings`(전역 싱글톤)를 바꾸므로 **바이너리 안에서 직렬화**한다
//! (GATE 뮤텍스). cargo는 테스트 바이너리를 순차 실행하므로 다른 파일과는 겹치지 않는다.
//!
//! ⚠ 설정 폼 POST 는 **체크박스 미포함 필드를 전부 "0" 으로 재기록**한다
//! (`promotion_allow_demote` 등). 병렬 러너(nextest 등)로 바꾸면 다른 파일의 토글 의존
//! 테스트가 깨진다 — 그때는 DB advisory lock 이 필요하다.

mod common;
use common::{location, uniq, TestApp};
use ondol_core::tokio::sync::Mutex;

static GATE: Mutex<()> = Mutex::const_new(());

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_update_changes_site_name() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let admin = app.register_admin().await;
    let name = format!("테스트사이트{}", uniq());

    let res = app
        .post_form(
            &admin.client,
            "/admin/settings",
            "/admin/settings",
            &[
                ("theme", "default"),
                ("site_name", name.as_str()),
                ("write_interval_sec", "0"), // 테스트 친화 상태 유지
                ("banned_words", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(app.get_text("/").await.contains(&name), "환경설정의 사이트명이 화면에 반영");

    // 원상복구(개발 DB 보호)
    app.set_setting("site_name", "Ondol").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn announce_bar_shows_and_hides() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let admin = app.register_admin().await;
    let msg = format!("공지테스트{}", uniq());

    // 설정 폼으로 공지 문구 저장 → 홈에 공지 바 노출
    let res = app
        .post_form(
            &admin.client,
            "/admin/settings",
            "/admin/settings",
            &[
                ("theme", "default"),
                ("site_name", "Ondol"),
                ("write_interval_sec", "0"),
                ("announce_text", msg.as_str()),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let home = app.get_text("/").await;
    assert!(home.contains(&msg), "공지 문구가 화면에 노출");
    assert!(home.contains("announce-bar"), "공지 바 요소가 렌더");

    // 문구 비우면 숨김
    app.set_setting("announce_text", "").await;
    assert!(!app.get_text("/").await.contains("announce-bar"), "공지 비우면 숨김");
}

/// 채팅 공개 채널 생성 레벨(§16-2, D-201 잔여) — 설정 폼에 드롭다운이 렌더되고, 저장이
/// 실제로 `site_settings`까지 이어지는가.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_channel_min_level_setting_round_trips() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let admin = app.register_admin().await;

    let page = app.cget_text(&admin.client, "/admin/settings").await;
    assert!(page.contains("name=\"chat_channel_min_level\""), "설정 폼에 드롭다운이 있어야 한다");

    let res = app
        .post_form(
            &admin.client,
            "/admin/settings",
            "/admin/settings",
            &[
                ("theme", "default"),
                ("site_name", "Ondol"),
                ("write_interval_sec", "0"),
                ("chat_channel_min_level", "8"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);

    let saved: String = ondol_core::sqlx::query_scalar(
        "SELECT value FROM site_settings WHERE key = 'chat_channel_min_level'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(saved, "8");

    app.set_setting("chat_channel_min_level", "1").await; // 복구(기본값 = 문턱 없음)
}

/// 채팅 보존 정책(§11-6, D-205) — 폼이 렌더되고 저장이 실제로 이어지는가.
/// 모르는 방식 문자열은 도메인이 anonymize 로 눌러 담아야 한다(하드 삭제가 오타로 켜지면 안 된다).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_retention_setting_round_trips_and_unknown_mode_falls_back() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let admin = app.register_admin().await;

    let page = app.cget_text(&admin.client, "/admin/settings").await;
    assert!(page.contains("name=\"chat_retention_days\""), "보존 일수 입력란이 있어야 한다");
    assert!(page.contains("name=\"chat_retention_mode\""), "보존 방식 드롭다운이 있어야 한다");

    let res = app
        .post_form(
            &admin.client,
            "/admin/settings",
            "/admin/settings",
            &[
                ("theme", "default"),
                ("site_name", "Ondol"),
                ("write_interval_sec", "0"),
                ("chat_retention_days", "90"),
                ("chat_retention_mode", "hard"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);

    let days: String =
        ondol_core::sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'chat_retention_days'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(days, "90");
    let mode: String =
        ondol_core::sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'chat_retention_mode'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(mode, "hard");

    // 폼이 임의 문자열(오타·조작)을 보내도 저장 값은 hard 아니면 anonymize 뿐이어야 한다.
    app.post_form(
        &admin.client,
        "/admin/settings",
        "/admin/settings",
        &[
            ("theme", "default"),
            ("site_name", "Ondol"),
            ("write_interval_sec", "0"),
            ("chat_retention_days", "90"),
            ("chat_retention_mode", "Hard"), // 대소문자 오타
        ],
    )
    .await;
    let mode: String =
        ondol_core::sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'chat_retention_mode'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(mode, "anonymize", "모르는 값은 덜 파괴적인 쪽으로 떨어져야 한다");

    app.set_setting("chat_retention_days", "0").await; // 복구(기본값 = 무제한)
    app.set_setting("chat_retention_mode", "anonymize").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn banned_word_blocks_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let word = format!("금칙어{}", uniq()); // 다른 테스트 본문과 겹치지 않게 고유
    app.set_setting("banned_words", &word).await;

    let user = app.register().await;
    let slug = app.create_board().await;
    let title = format!("{word} 포함 제목");
    let csrf = app.csrf(&user.client, &format!("/board/{slug}/write")).await;
    let form = reqwest::multipart::Form::new()
        .text("title", title.clone())
        .text("content", "본문")
        .text("category", "");
    let res = user
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("banned"), "금지어 글은 작성 폼으로 되돌려보냄");

    let (cnt,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE title = $1")
        .bind(&title)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 0, "금지어 글은 저장되지 않아야 함");

    app.set_setting("banned_words", "").await; // 복구
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_interval_blocks_rapid_posts() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    app.set_setting("write_interval_sec", "30").await;

    let user = app.register().await;
    let slug = app.create_board().await;
    // 첫 글은 성공
    app.write_post(&user, &slug, &format!("첫글{}", uniq()), "본문").await;

    // 같은 세션에서 곧바로 두 번째 글 → 도배 방지로 차단(작성 폼으로 되돌림)
    let csrf = app.csrf(&user.client, &format!("/board/{slug}/write")).await;
    let form = reqwest::multipart::Form::new()
        .text("title", format!("둘째글{}", uniq()))
        .text("content", "본문")
        .text("category", "");
    let res = user
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    let loc = location(&res);
    assert!(loc.contains("interval"), "연속 작성은 도배 방지로 차단: {loc}");
    assert!(!loc.starts_with("/post/"), "두 번째 글은 작성되면 안 됨");

    app.set_setting("write_interval_sec", "0").await; // 복구
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shipping_fee_is_applied_to_order_total() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    // 배송비 정책(D-035 도메인 ShippingPolicy)이 실제 주문 총액에 반영되는지 end-to-end 확인
    app.set_setting("shop_ship_fee", "2500").await;
    app.set_setting("shop_free_ship_threshold", "0").await; // 무료 기준 없음

    let pid = app.create_product(10000, 5).await;
    let buyer = app.register().await;
    app.post_form(
        &buyer.client,
        "/shop/cart",
        &format!("/shop/item/{pid}"),
        &[("product_id", &pid.to_string()), ("qty", "1")],
    )
    .await;
    let res = app
        .post_form(
            &buyer.client,
            "/shop/checkout",
            "/shop/checkout",
            &[("orderer_name", "홍길동"), ("phone", "010-0000-0000"), ("address", "서울")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let oid: i64 = location(&res).trim_start_matches("/shop/order/").parse().unwrap();

    let (total, ship): (i64, i64) =
        ondol_core::sqlx::query_as("SELECT total, ship_fee FROM shop_orders WHERE id = $1")
            .bind(oid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(ship, 2500, "기본 배송비 부과");
    assert_eq!(total, 12500, "상품 10000 + 배송비 2500");

    app.set_setting("shop_ship_fee", "0").await; // 복구
}

/// 트랜잭션 메일은 받는 사람의 언어로 나간다 (D-151).
///
/// 폴백 순서: 언어별 템플릿 → 모든 언어 공통 행 → 코드 기본값(i18n 카탈로그).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mail_template_falls_back_language_then_common_then_default() {
    let Some(app) = TestApp::spawn().await else { return };
    let scenario = "verify_email";
    // 이 테스트가 만든 행만 다루도록 시나리오 행을 정리하고 시작한다(공유 DB, D-044).
    ondol_core::sqlx::query("DELETE FROM mail_templates WHERE scenario=$1")
        .bind(scenario)
        .execute(&app.pool)
        .await
        .unwrap();

    let vars = [("nickname", "길동"), ("link", "https://example.com/v")];

    // ① 행이 없으면 코드 기본값 — 언어마다 다른 문구가 나온다.
    let (ko_subject, ko_body) =
        ondol_core::mail::render_template(&app.pool, scenario, "ko", &vars).await.unwrap();
    let (en_subject, _) =
        ondol_core::mail::render_template(&app.pool, scenario, "en", &vars).await.unwrap();
    assert_ne!(ko_subject, en_subject, "기본 템플릿도 언어별로 달라야 한다");
    assert!(ko_body.contains("https://example.com/v"), "변수 치환");

    // ② 공통 행(lang='')은 언어와 무관하게 쓰인다.
    ondol_core::sqlx::query(
        "INSERT INTO mail_templates(scenario, lang, subject, body) VALUES($1,'','공통 제목','공통 {{link}}')",
    )
    .bind(scenario)
    .execute(&app.pool)
    .await
    .unwrap();
    for lang in ["ko", "en", "ja"] {
        let (s, _) = ondol_core::mail::render_template(&app.pool, scenario, lang, &vars).await.unwrap();
        assert_eq!(s, "공통 제목", "{lang}: 공통 행이 기본값을 덮는다");
    }

    // ③ 언어별 행이 있으면 그 언어에만 적용되고, 공통 행보다 우선한다.
    ondol_core::sqlx::query(
        "INSERT INTO mail_templates(scenario, lang, subject, body) VALUES($1,'en','English subject','Hi {{nickname}}')",
    )
    .bind(scenario)
    .execute(&app.pool)
    .await
    .unwrap();
    let (en, en_body) =
        ondol_core::mail::render_template(&app.pool, scenario, "en", &vars).await.unwrap();
    assert_eq!(en, "English subject", "en 은 언어별 행");
    assert_eq!(en_body, "Hi 길동");
    let (ko, _) = ondol_core::mail::render_template(&app.pool, scenario, "ko", &vars).await.unwrap();
    assert_eq!(ko, "공통 제목", "다른 언어는 공통 행 유지");

    ondol_core::sqlx::query("DELETE FROM mail_templates WHERE scenario=$1")
        .bind(scenario)
        .execute(&app.pool)
        .await
        .unwrap();
}
