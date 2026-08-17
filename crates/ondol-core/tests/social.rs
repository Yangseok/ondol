//! SNS 마케팅 발행 (D-253) — 관리 화면·권한 경계·큐 적재.
//!
//! 순수 판정(렌더·실패분류·백오프·점검)은 `domain::social` 단위 테스트가 지킨다.
//! 여기서는 단위 테스트가 볼 수 없는 것만 본다:
//!   1. **권한 경계** — 작성자가 채널 자격증명 화면에 닿을 수 있는가(§4-3)
//!   2. **자격증명이 평문으로 남는가** — 암호화 약속이 실제로 지켜지는가
//!   3. **작성 시점에 채널별 문구가 확정되는가**(§7-2)
//!
//! `socialpub::worker::process_queue`를 직접 부르는 테스트는 전부
//! `common::lock_shared(common::LOCK_SOCIAL_WORKER)`로 직렬화한다 — 공유 테스트 DB에서(D-044)
//! 두 테스트가 동시에 워커를 부르면, 한쪽이 만든 `pending` 전달을 다른 쪽의 claim(SKIP LOCKED,
//! D-180)이 가로챌 수 있다. 실제로 겪었다: 자기가 만든 전달을 자기 `process_queue()` 호출이
//! 끝난 뒤 조회했는데 상태가 `sending`이었다 — 다른 병렬 테스트의 워커가 먼저 집어간
//! 것이었다(D-258).
//!
//! 처음 처방은 `#[serial_test::serial(social_worker)]`였는데 **한 바이너리 안에서만** 통했다.
//! `social_queue.rs`가 생기면서 두 프로세스가 같은 큐를 집어가 그대로 깨졌다 — DB advisory
//! lock 으로 바꾼 이유다 (D-182/D-263).

mod common;

use common::{location, lock_read, TestApp, LOCK_AI_ASSIGNMENTS};

/// Promo 권한을 가진 운영자 + 로그인된 클라이언트.
async fn promo_user(app: &TestApp) -> (reqwest::Client, String) {
    let u = app.register().await;
    app.grant_caps(&u.username, &["promo"]).await;
    (u.client, u.username)
}

/// 텔레그램 채널 계정 하나를 심는다(암호화 저장 경로를 그대로 탄다).
async fn seed_account(app: &TestApp, admin: &reqwest::Client, label: &str) -> i64 {
    let res = app
        .post_form(
            admin,
            "/admin/social/accounts",
            "/admin/social/accounts",
            &[
                ("kind", "telegram"),
                ("label", label),
                ("credential", "123456:AA-test-bot-token"),
                ("target", "@ondol_test"),
            ],
        )
        .await;
    assert!(location(&res).contains("/admin/social/accounts"), "계정 등록 리다이렉트");
    let (id,): (i64,) =
        ondol_core::sqlx::query_as("SELECT id FROM social_accounts WHERE label = $1")
            .bind(label)
            .fetch_one(&app.pool)
            .await
            .expect("계정이 저장되지 않았다");
    id
}

#[tokio::test]
async fn calendar_opens_for_promo_and_is_closed_to_everyone_else() {
    let Some(app) = TestApp::spawn().await else { return };
    let (promo, _) = promo_user(&app).await;
    let plain = app.register().await;

    let res = app.cget(&promo, "/admin/social").await;
    assert_eq!(res.status(), 200, "Promo 권한이면 캘린더가 열린다");

    let res = app.cget(&plain.client, "/admin/social").await;
    assert_ne!(res.status(), 200, "권한 없는 회원에게 열리면 안 된다");
}

#[tokio::test]
async fn credentials_are_never_stored_in_plaintext() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    seed_account(&app, &admin.client, &label).await;

    let (stored,): (String,) =
        ondol_core::sqlx::query_as("SELECT credential FROM social_accounts WHERE label = $1")
            .bind(&label)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(
        !stored.contains("123456:AA-test-bot-token"),
        "자격증명이 평문으로 남았다 — 암호화 약속이 깨졌다"
    );
    assert!(!stored.is_empty());
}

#[tokio::test]
async fn the_accounts_screen_needs_settings_not_just_promo() {
    // 작성자가 채널 토큰에 닿을 수 있으면, 외주 마케터에게 계정을 넘기는 것과 같아진다(§4-3).
    let Some(app) = TestApp::spawn().await else { return };
    let (promo, _) = promo_user(&app).await;

    let res = app.cget(&promo, "/admin/social").await;
    assert_eq!(res.status(), 200, "작성 화면은 Promo 로 열려야 한다");

    let res = app.cget(&promo, "/admin/social/accounts").await;
    assert_ne!(res.status(), 200, "채널 자격증명 화면은 Promo 만으로 열리면 안 된다");
}

#[tokio::test]
async fn the_accounts_page_never_returns_the_credential() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    seed_account(&app, &admin.client, &label).await;

    let html = app.cget_text(&admin.client, "/admin/social/accounts").await;
    assert!(html.contains(&label), "등록한 계정은 보여야 한다");
    assert!(
        !html.contains("123456:AA-test-bot-token"),
        "자격증명을 화면으로 되돌려 보내면 히스토리·스크린샷·화면공유로 샌다"
    );
}

#[tokio::test]
async fn creating_a_post_freezes_the_per_channel_body_at_queue_time() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;

    let body = format!("여름 세일 {}", common::uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/social/new",
            "/admin/social/new",
            &[
                ("body", body.as_str()),
                ("link_url", "https://example.com/shop"),
                ("utm_campaign", "summer"),
                ("account_ids", &account_id.to_string()),
                ("when", "now"),
            ],
        )
        .await;
    let loc = location(&res);
    assert!(loc.starts_with("/admin/social/"), "상세로 이동해야 한다: {loc}");

    // 채널별 문구는 발행 시점이 아니라 **적재 시점**에 확정된다(§7-2).
    let (rendered,): (String,) = ondol_core::sqlx::query_as(
        "SELECT d.rendered_body FROM social_deliveries d
           JOIN social_posts p ON p.id = d.post_id
          WHERE p.body = $1",
    )
    .bind(&body)
    .fetch_one(&app.pool)
    .await
    .expect("전달이 적재되지 않았다");

    assert!(rendered.contains(&body), "본문이 그대로 들어가야 한다");
    assert!(
        rendered.contains("utm_source=telegram") && rendered.contains("utm_campaign=summer"),
        "UTM 이 자동으로 붙어야 유입을 측정할 수 있다: {rendered}"
    );
}

#[tokio::test]
async fn a_post_without_channels_is_refused_instead_of_vanishing() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    let res = app
        .post_form(
            &admin.client,
            "/admin/social/new",
            "/admin/social/new",
            &[("body", "채널 없이 저장"), ("when", "now")],
        )
        .await;
    // 조용히 저장돼 영영 안 나가는 것이 최악이다 — 되돌려보내 사유를 알린다.
    assert!(location(&res).contains("error=nochannel"), "채널 미선택은 거부되어야 한다");
    let (count,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM social_posts WHERE body = '채널 없이 저장'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(count, 0, "거부된 글이 DB에 남으면 안 된다");
}

#[tokio::test]
async fn preview_shows_exactly_what_will_be_sent() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("dc-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;

    let res = app
        .post_form(
            &admin.client,
            "/admin/social/preview",
            "/admin/social/new",
            &[
                ("body", "미리보기 확인"),
                ("link_url", "https://example.com/x"),
                ("account_ids", &account_id.to_string()),
            ],
        )
        .await;
    assert_eq!(res.status(), 200);
    let html = res.text().await.unwrap();
    assert!(html.contains("미리보기 확인"));
    assert!(html.contains("utm_source=telegram"), "미리보기에도 실제 링크가 보여야 한다");
}

// ── AI 초안 (§12) ──

/// AI 용도에 프리셋을 배정한다. 실제 호출은 죽은 주소라 실패하지만,
/// **UI 노출 조건**과 **오류 처리**는 이걸로 검증된다.
async fn assign_social_ai(app: &TestApp) {
    let name = format!("p{}", common::uniq());
    ondol_core::sqlx::query(
        "INSERT INTO ai_presets (name, provider, model, base_url) VALUES ($1,'openai_compat','m','http://127.0.0.1:9/v1')",
    )
    .bind(&name)
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO ai_assignments (purpose, preset_id) VALUES ('social', (SELECT id FROM ai_presets WHERE name = $1))
         ON CONFLICT (purpose) DO UPDATE SET preset_id = EXCLUDED.preset_id",
    )
    .bind(&name)
    .execute(&app.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn unassigned_ai_shows_guidance_instead_of_disappearing() {
    // 예전에는 배정 없을 때 블록 전체를 숨겼다 — "AI 모델을 지정했는데 왜 안 보이나"가
    // 조용히 사라지는 실패였다(사용자가 실제로 겪었다). 지금은 블록은 항상 뜨고,
    // 배정 여부에 따라 버튼 대신 안내(→ AI 모델 관리)가 보여야 한다.
    let Some(app) = TestApp::spawn().await else { return };
    // ai_assignments 는 purpose 가 UNIQUE 인 **전역 설정**이라, 배정을 건드리는 테스트끼리
    // 겹치면 서로의 전제를 무너뜨린다 (D-248 의 캡차 설정과 같은 문제).
    let _gate = lock_read(LOCK_AI_ASSIGNMENTS).await;
    let admin = app.register_admin().await;
    ondol_core::sqlx::query("DELETE FROM ai_assignments WHERE purpose = 'social'")
        .execute(&app.pool)
        .await
        .unwrap();

    let html = app.cget_text(&admin.client, "/admin/social/new").await;
    assert!(html.contains("social-ai"), "블록 자체는 배정과 무관하게 떠야 한다");
    assert!(html.contains("/admin/ai"), "미배정이면 배정 화면으로 가는 안내가 있어야 한다");
    assert!(!html.contains("ai-topic"), "미배정이면 생성 입력창은 없어야 한다");

    assign_social_ai(&app).await;
    let html = app.cget_text(&admin.client, "/admin/social/new").await;
    assert!(html.contains("ai-topic"), "배정 후에는 생성 입력창이 떠야 한다");
}

#[tokio::test]
async fn ai_failure_is_shown_not_swallowed() {
    // 죽은 엔드포인트를 배정했으므로 호출은 실패한다. 조용히 빈 화면이 되면
    // 사용자는 "AI가 안 된다"고만 알 뿐 무엇을 고쳐야 하는지 모른다(§12-5 4).
    let Some(app) = TestApp::spawn().await else { return };
    let _gate = lock_read(LOCK_AI_ASSIGNMENTS).await;
    let admin = app.register_admin().await;
    assign_social_ai(&app).await;

    let res = app
        .post_form(
            &admin.client,
            "/admin/social/ai",
            "/admin/social/new",
            &[("topic", "여름 세일 30% 할인")],
        )
        .await;
    assert_eq!(res.status(), 200);
    let html = res.text().await.unwrap();
    assert!(!html.trim().is_empty(), "실패해도 무언가는 말해야 한다");
}

#[tokio::test]
async fn ai_origin_is_recorded_for_later_comparison() {
    // "AI 초안이 실제로 성과가 좋은가"를 나중에 우리 데이터로 답하려면 출처가 남아야 한다(§12-4).
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;

    let body = format!("AI로 쓴 문구 {}", common::uniq());
    app.post_form(
        &admin.client,
        "/admin/social/new",
        "/admin/social/new",
        &[
            ("body", body.as_str()),
            ("account_ids", &account_id.to_string()),
            ("when", "now"),
            ("origin", "ai_edited"),
        ],
    )
    .await;

    let (origin,): (String,) =
        ondol_core::sqlx::query_as("SELECT origin FROM social_posts WHERE body = $1")
            .bind(&body)
            .fetch_one(&app.pool)
            .await
            .expect("글이 저장되지 않았다");
    assert_eq!(origin, "ai_edited");
}

#[tokio::test]
async fn an_unknown_origin_value_falls_back_to_manual() {
    // 폼 값이 그대로 컬럼에 들어가면 집계가 오염된다.
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;

    let body = format!("이상한 출처 {}", common::uniq());
    app.post_form(
        &admin.client,
        "/admin/social/new",
        "/admin/social/new",
        &[
            ("body", body.as_str()),
            ("account_ids", &account_id.to_string()),
            ("when", "now"),
            ("origin", "'; DROP TABLE social_posts; --"),
        ],
    )
    .await;

    let (origin,): (String,) =
        ondol_core::sqlx::query_as("SELECT origin FROM social_posts WHERE body = $1")
            .bind(&body)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(origin, "manual", "모르는 값은 manual 로 떨어져야 한다");
}

// ── 워커 상태 전이 (검수에서 발견한 결함 3건 고정) ──

/// 발행 대기 상태의 글 하나 + 그 전달을 만든다. 워커가 집을 수 있는 상태(`publishing`)로 둔다.
async fn seed_publishing_post(app: &TestApp, account_id: i64) -> i64 {
    let (post_id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO social_posts (body, status, scheduled_at) VALUES ($1,'publishing', now()) RETURNING id",
    )
    .bind(format!("워커 테스트 {}", common::uniq()))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO social_deliveries (post_id, account_id, rendered_body, next_attempt_at)
         VALUES ($1,$2,'본문', now())",
    )
    .bind(post_id)
    .bind(account_id)
    .execute(&app.pool)
    .await
    .unwrap();
    post_id
}

#[tokio::test]
async fn a_disabled_channel_fails_the_delivery_instead_of_hanging_forever() {
    // 워커는 비활성 계정의 전달을 집지 않는다. 그것만으로 두면 전달은 영원히 pending 이고
    // 글은 영원히 'publishing' 에 갇혀, 화면에 "발행 중"으로 멈춘 채 아무도 이유를 모른다.
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;
    let post_id = seed_publishing_post(&app, account_id).await;

    // 채널을 끈다 = "이리로 보내지 마라".
    ondol_core::sqlx::query("UPDATE social_accounts SET is_active = false WHERE id = $1")
        .bind(account_id)
        .execute(&app.pool)
        .await
        .unwrap();

    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let (d_status,): (String,) =
        ondol_core::sqlx::query_as("SELECT status FROM social_deliveries WHERE post_id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(d_status, "failed", "비활성 채널 전달은 실패로 확정돼야 한다");

    let (p_status,): (String,) =
        ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(p_status, "failed", "글도 확정돼야 화면에 드러난다");
}

#[tokio::test]
async fn a_post_with_no_deliveries_is_not_marked_published() {
    // 계정을 지우면 CASCADE 로 전달이 사라진다. 그때 아무 데도 안 보낸 글이
    // '발행 완료'가 되면 기록이 거짓말을 한다.
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;
    let post_id = seed_publishing_post(&app, account_id).await;

    ondol_core::sqlx::query("DELETE FROM social_accounts WHERE id = $1")
        .bind(account_id)
        .execute(&app.pool)
        .await
        .unwrap();

    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let (p_status,): (String,) =
        ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_ne!(p_status, "done", "보낸 것이 없는데 '발행 완료'가 되면 안 된다");
}

#[tokio::test]
async fn retrying_a_canceled_post_actually_republishes_it() {
    // 취소는 글을 draft 로 되돌린다. 재시도가 'failed' 인 글만 되살리면,
    // 취소한 글을 재시도했을 때 전달만 pending 이 되고 글은 draft 에 남아 영원히 안 나간다.
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;
    let post_id = seed_publishing_post(&app, account_id).await;

    app.post_form(
        &admin.client,
        &format!("/admin/social/{post_id}/cancel"),
        &format!("/admin/social/{post_id}"),
        &[],
    )
    .await;
    let (after_cancel,): (String,) =
        ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(after_cancel, "draft", "취소하면 초안으로 돌아간다");

    app.post_form(
        &admin.client,
        &format!("/admin/social/{post_id}/retry"),
        &format!("/admin/social/{post_id}"),
        &[],
    )
    .await;
    let (after_retry,): (String,) =
        ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(after_retry, "publishing", "재시도하면 워커가 집을 수 있는 상태가 돼야 한다");
}

#[tokio::test]
async fn canceling_is_not_reported_as_an_error() {
    // 취소는 운영자가 의도한 행동이다. `invalid` 로 남기면 화면에
    // "요청 오류 — 내용을 고쳐야 합니다"가 떠서, 고칠 것도 없는데 고치라고 한다.
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;
    let post_id = seed_publishing_post(&app, account_id).await;

    app.post_form(
        &admin.client,
        &format!("/admin/social/{post_id}/cancel"),
        &format!("/admin/social/{post_id}"),
        &[],
    )
    .await;

    let (kind, last_error): (String, String) = ondol_core::sqlx::query_as(
        "SELECT failure_kind, last_error FROM social_deliveries WHERE post_id = $1",
    )
    .bind(post_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(kind, ondol_core::domain::social::CANCELED, "취소는 전송 실패와 구분돼야 한다");
    assert!(last_error.is_empty(), "취소에는 보여줄 오류가 없다");

    // 화면이 그 상태를 읽을 수 있어야 한다 — 키가 없으면 'SOCIAL.FAILURE.CANCELED' 가 그대로 뜬다.
    let html = app.cget_text(&admin.client, &format!("/admin/social/{post_id}")).await;
    assert!(!html.contains("SOCIAL.FAILURE"), "카탈로그 키가 화면에 노출되면 안 된다");
}

// ── 월간 캘린더 ──

#[tokio::test]
async fn the_month_view_shows_a_post_the_week_view_would_miss() {
    // 월간 뷰의 존재 이유: 이번 주 밖의 일정을 한 화면에서 본다.
    // 주간에서 안 보이던 글이 월간에서 보여야 뷰를 추가한 의미가 있다.
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;

    // 이번 달 안이지만 3주 뒤 — 이번 주 격자에는 들어오지 않는다.
    let body = format!("월간 확인 {}", common::uniq());
    let (post_id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO social_posts (body, status, scheduled_at)
         VALUES ($1, 'scheduled', date_trunc('month', now()) + interval '20 days' + interval '9 hours')
         RETURNING id",
    )
    .bind(&body)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO social_deliveries (post_id, account_id, rendered_body) VALUES ($1,$2,'x')",
    )
    .bind(post_id)
    .bind(account_id)
    .execute(&app.pool)
    .await
    .unwrap();

    let month = app.cget_text(&admin.client, "/admin/social?view=month").await;
    // 템플릿이 16자로 자르므로 앞부분만 본다 — 바이트가 아니라 **문자** 단위로 잘라야
    // 한글 경계에서 패닉하지 않는다.
    let head: String = body.chars().take(10).collect();
    assert!(month.contains(&head), "월간 격자에 그 달의 글이 보여야 한다");
    assert!(month.contains("is-month"), "월간 뷰 클래스가 붙어야 한다");
}

#[tokio::test]
async fn a_broken_month_parameter_does_not_break_the_page() {
    // 쿼리스트링은 사용자가 아무 값이나 넣을 수 있다 — 13월이 와도 화면이 죽으면 안 된다.
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    for bad in ["2026-13", "nope", "", "2026-00", "9999999-01"] {
        let res = app
            .cget(&admin.client, &format!("/admin/social?view=month&month={bad}"))
            .await;
        assert_eq!(res.status(), 200, "month={bad} 에서 캘린더가 죽었다");
    }
}

#[tokio::test]
async fn both_views_agree_on_the_first_weekday() {
    // 두 뷰의 요일 열이 어긋나면 사용자가 요일을 잘못 읽는다.
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    let week = app.cget_text(&admin.client, "/admin/social").await;
    let month = app.cget_text(&admin.client, "/admin/social?view=month").await;
    // 첫 요일 머리가 같은 문자열이어야 한다(둘 다 월요일에서 시작).
    let first_head = |html: &str| -> String {
        html.split(r#"class="social-wh""#)
            .nth(1)
            .and_then(|s| s.split('>').nth(1))
            .and_then(|s| s.split('<').next())
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    assert_eq!(first_head(&week), first_head(&month), "두 뷰의 첫 요일이 달라졌다");
    assert!(!first_head(&week).is_empty(), "요일 머리를 못 읽었다");
}

// ── 발행 직전 원본 재확인 (D-258 §10-5 #2) ──
//
// 규칙(자동화)이 만든 글은 예약해 둔 사이 원본 게시글이 삭제되거나 비밀글·임시저장으로
// 바뀔 수 있다. 그러면 죽은 링크가 SNS로 나간다 — 워커가 실제로 채널을 부르기 직전에
// 다시 확인해서 막는다. 존재하지 않는 계정을 쓰지 않고 **실제 계정**을 물려 둔다 —
// 그래야 "계정 없음"이 아니라 "원본 없음"으로 실패했다는 걸 last_error 로 구분할 수 있다.
async fn seed_rule_sourced_post(app: &TestApp, account_id: i64, source_id: i64) -> i64 {
    let (post_id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO social_posts (body, status, scheduled_at, source_kind, source_id)
         VALUES ($1, 'publishing', now(), 'post', $2) RETURNING id",
    )
    .bind(format!("워커 원본확인 테스트 {}", common::uniq()))
    .bind(source_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO social_deliveries (post_id, account_id, rendered_body, next_attempt_at)
         VALUES ($1,$2,'본문', now())",
    )
    .bind(post_id)
    .bind(account_id)
    .execute(&app.pool)
    .await
    .unwrap();
    post_id
}

#[tokio::test]
async fn a_deleted_source_post_is_not_published() {
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;
    let board = app.create_board().await;
    let source_post_id = app.write_post(&admin, &board, "곧 지울 원본", "본문").await;
    ondol_core::sqlx::query("DELETE FROM posts WHERE id = $1").bind(source_post_id).execute(&app.pool).await.unwrap();

    let post_id = seed_rule_sourced_post(&app, account_id, source_post_id).await;
    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let (status, err): (String, String) =
        ondol_core::sqlx::query_as("SELECT status, last_error FROM social_deliveries WHERE post_id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(status, "failed", "원본이 사라졌으면 발행하지 않고 실패로 확정돼야 한다");
    assert!(err.contains("no longer public"), "계정 문제가 아니라 원본 소멸 사유여야 한다: {err}");
}

#[tokio::test]
async fn a_source_post_turned_secret_is_not_published() {
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;
    let board = app.create_board().await;
    let source_post_id = app.write_post(&admin, &board, "곧 비밀글로", "본문").await;
    ondol_core::sqlx::query("UPDATE posts SET is_secret = true WHERE id = $1").bind(source_post_id).execute(&app.pool).await.unwrap();

    let post_id = seed_rule_sourced_post(&app, account_id, source_post_id).await;
    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let (status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM social_deliveries WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(status, "failed", "비밀글로 바뀐 원본은 발행되면 안 된다");
}

#[tokio::test]
async fn a_manually_composed_post_has_no_source_to_recheck() {
    // source_kind='manual'(직접 작성)은 원본 재확인 대상이 아니다 — 확인할 원본이 없다.
    // 이 방어가 수동 작성 글까지 잘못 걸면 아무 이유 없이 발행이 멈춘다.
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    let admin = app.register_admin().await;
    let label = format!("tg-{}", common::uniq());
    let account_id = seed_account(&app, &admin.client, &label).await;
    let post_id = seed_publishing_post(&app, account_id).await;

    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let (status, err): (String, String) =
        ondol_core::sqlx::query_as("SELECT status, last_error FROM social_deliveries WHERE post_id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(!err.contains("no longer public"), "수동 작성 글은 원본 재확인 대상이 아니다: {err}");
    let _ = status; // 실제 텔레그램 API 호출은 실패하겠지만(가짜 토큰), 그건 이 테스트의 관심사가 아니다.
}
