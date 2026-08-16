//! SNS 자동화 규칙 (D-258, Phase 2) — 이벤트/일정 트리거가 실제로 포스트를 만드는지,
//! §10-5의 방어 장치가 실제로 동작하는지.
//!
//! 순수 판정(quiet hours 이동·상한 판정·일정 도래)은 `domain::social_rule` 단위 테스트가
//! 지킨다. 여기서는 그게 못 보는 것만 본다: DB 조회·게시판 화이트리스트·실제 발행 결과 전파.

mod common;

use chrono::Datelike;
use common::{location, TestApp};
use ondol_core::socialpub::rules;

// 규칙 자체는 관리 화면 폼을 거치지 않고 직접 심는다 — 화면(CRUD)은 handlers 쪽에서
// 이미 폼 검증을 갖고 있고, 여기 관심사는 "규칙이 실제로 발행을 만드는가"다.
//
// 이 파일의 모든 테스트가 같은 event_type("post.created")을 구독하는 규칙을 만든다.
// 통합 테스트가 공유 DB를 쓰므로(D-044), 정리 없이 두면 이전 테스트가 남긴 규칙까지
// 이번 테스트의 이벤트에 함께 반응해 버린다 — `#[serial]`은 동시 실행만 막을 뿐 누적된
// 상태는 못 막으므로, 각 테스트가 시작할 때 직접 청소한다.
async fn clean_slate(app: &TestApp) {
    // source_id 999000~999999 는 이 파일 전용 범위다. social_posts 를 먼저 지우지 않으면
    // 실패해서 중간에 끊긴 이전 실행의 행이 rule_id=NULL(ON DELETE SET NULL)로 남아
    // 다음 실행의 SELECT ... WHERE source_id=$1 에 그대로 걸린다 — 실제로 겪은 결함이다.
    ondol_core::sqlx::query("DELETE FROM social_posts WHERE source_id BETWEEN 999000 AND 999999").execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("DELETE FROM social_rules").execute(&app.pool).await.unwrap();
}

async fn seed_account(app: &TestApp, label: &str) -> i64 {
    let admin = app.register_admin().await;
    let res = app
        .post_form(
            &admin.client,
            "/admin/social/accounts",
            "/admin/social/accounts",
            &[("kind", "telegram"), ("label", label), ("credential", "123456:AA-test-bot"), ("target", "@t")],
        )
        .await;
    assert!(location(&res).contains("/admin/social/accounts"));
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM social_accounts WHERE label = $1").bind(label).fetch_one(&app.pool).await.unwrap();
    id
}

async fn seed_template(app: &TestApp, body: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO social_templates (name, body) VALUES ('t', $1) RETURNING id").bind(body).fetch_one(&app.pool).await.unwrap();
    id
}

#[allow(clippy::too_many_arguments)]
async fn seed_rule(app: &TestApp, trigger_kind: &str, trigger_spec: &str, template_id: i64, account_id: i64, auto_level: &str, hold_minutes: i32, max_per_hour: i32) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO social_rules (name, trigger_kind, trigger_spec, template_id, account_ids, auto_level, hold_minutes, max_per_hour)
         VALUES ('r', $1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(trigger_kind)
    .bind(trigger_spec)
    .bind(template_id)
    .bind(account_id.to_string())
    .bind(auto_level)
    .bind(hold_minutes)
    .bind(max_per_hour)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    id
}

#[tokio::test]
#[serial_test::serial(social_rules)]
async fn event_rule_at_l3_creates_a_scheduled_post_with_deliveries() {
    let Some(app) = TestApp::spawn().await else { return };
    clean_slate(&app).await;
    let pool = app.pool.clone();
    let account = seed_account(&app, "acc-l3").await;
    let tpl = seed_template(&app, "{{title}} 나왔어요\n{{link}}").await;
    seed_rule(&app, "event", "post.created", tpl, account, "publish", 30, 10).await;

    let payload = serde_json::json!({ "id": 999001, "board": "notice", "title": "테스트 공지" });
    rules::evaluate_event_rules(&app.state, "post.created", &payload).await;

    let row: (String, Option<i64>) = ondol_core::sqlx::query_as("SELECT status, rule_id FROM social_posts WHERE source_id = 999001").fetch_one(&pool).await.unwrap();
    assert_eq!(row.0, "scheduled", "L3는 즉시 예약 상태로 나간다");
    assert!(row.1.is_some());

    let deliveries: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_deliveries d JOIN social_posts p ON p.id = d.post_id WHERE p.source_id = 999001").fetch_one(&pool).await.unwrap();
    assert_eq!(deliveries, 1, "선택한 채널 수만큼 전달이 만들어진다");
}

#[tokio::test]
#[serial_test::serial(social_rules)]
async fn event_rule_at_l1_creates_a_draft_without_deliveries() {
    let Some(app) = TestApp::spawn().await else { return };
    clean_slate(&app).await;
    let account = seed_account(&app, "acc-l1").await;
    let tpl = seed_template(&app, "{{title}}\n{{link}}").await;
    seed_rule(&app, "event", "post.created", tpl, account, "suggest", 30, 10).await;

    let payload = serde_json::json!({ "id": 999002, "board": "notice", "title": "초안 테스트" });
    rules::evaluate_event_rules(&app.state, "post.created", &payload).await;

    let row: (String,) = ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE source_id = 999002").fetch_one(&app.pool).await.unwrap();
    assert_eq!(row.0, "draft", "L1은 초안으로 멈춘다");
    let deliveries: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_deliveries d JOIN social_posts p ON p.id = d.post_id WHERE p.source_id = 999002").fetch_one(&app.pool).await.unwrap();
    assert_eq!(deliveries, 0, "L1은 아직 발행이 아니므로 전달이 없다");
}

#[tokio::test]
#[serial_test::serial(social_rules)]
async fn event_rule_at_l2_schedules_at_hold_expiry() {
    let Some(app) = TestApp::spawn().await else { return };
    clean_slate(&app).await;
    let account = seed_account(&app, "acc-l2").await;
    let tpl = seed_template(&app, "{{title}}\n{{link}}").await;
    seed_rule(&app, "event", "post.created", tpl, account, "hold", 45, 10).await;

    let payload = serde_json::json!({ "id": 999003, "board": "notice", "title": "유예 테스트" });
    rules::evaluate_event_rules(&app.state, "post.created", &payload).await;

    let row: (String, Option<chrono::DateTime<chrono::Utc>>, Option<chrono::DateTime<chrono::Utc>>) =
        ondol_core::sqlx::query_as("SELECT status, hold_until, scheduled_at FROM social_posts WHERE source_id = 999003").fetch_one(&app.pool).await.unwrap();
    assert_eq!(row.0, "scheduled");
    let hold_until = row.1.expect("hold_until 이 있어야 취소 여지를 화면에서 보여줄 수 있다");
    let scheduled_at = row.2.expect("scheduled_at");
    assert_eq!(hold_until, scheduled_at, "L2 의 유예 만료가 곧 예약 시각이다");
    let delta = (hold_until - chrono::Utc::now()).num_minutes();
    assert!((40..=46).contains(&delta), "약 45분 뒤로 잡혀야 한다: {delta}분");
}

#[tokio::test]
#[serial_test::serial(social_rules)]
async fn staff_board_posts_never_leak_into_a_rule() {
    let Some(app) = TestApp::spawn().await else { return };
    clean_slate(&app).await;
    let slug = format!("staffonly{}", common::uniq());
    ondol_core::sqlx::query("INSERT INTO boards (slug, name, audience) VALUES ($1, '스태프전용', 'staff')").bind(&slug).execute(&app.pool).await.unwrap();
    let account = seed_account(&app, "acc-scope").await;
    let tpl = seed_template(&app, "{{title}}\n{{link}}").await;
    seed_rule(&app, "event", "post.created", tpl, account, "publish", 30, 10).await;

    let payload = serde_json::json!({ "id": 999004, "board": slug, "title": "새는지 확인" });
    rules::evaluate_event_rules(&app.state, "post.created", &payload).await;

    let n: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_posts WHERE source_id = 999004").fetch_one(&app.pool).await.unwrap();
    assert_eq!(n, 0, "audience=staff 게시판 글은 규칙을 트리거하지 않는다(§10-5 #3)");
}

#[tokio::test]
#[serial_test::serial(social_rules)]
async fn hourly_overflow_is_merged_into_one_digest_not_lost() {
    let Some(app) = TestApp::spawn().await else { return };
    clean_slate(&app).await;
    let account = seed_account(&app, "acc-digest").await;
    let tpl = seed_template(&app, "{{title}}\n{{link}}").await;
    let rule_id = seed_rule(&app, "event", "post.created", tpl, account, "publish", 30, 1).await;

    for i in 0..3 {
        let payload = serde_json::json!({ "id": 999100 + i, "board": "notice", "title": format!("글{i}") });
        rules::evaluate_event_rules(&app.state, "post.created", &payload).await;
    }

    // 상한 1: 1번째는 정상 발행(Send), 2번째는 상한에 막 도달해 묶음 시작(Digest, 첫 포스트에
    // 병합), 3번째는 묶음도 이미 나간 뒤라 다음 시간으로 밀린다(Defer, 새 포스트). 결과 2건 —
    // 어느 것도 사라지지 않는다(§10-5 #1). "버려지지 않는다"를 "전부 한 묶음"으로 착각하면
    // 묶음이 무한정 커질 수 있다는 걸 놓친다 — Defer 가 그 상한 역할을 한다.
    let posts: Vec<(i64, String)> = ondol_core::sqlx::query_as("SELECT id, body FROM social_posts WHERE rule_id = $1 ORDER BY id").bind(rule_id).fetch_all(&app.pool).await.unwrap();
    assert_eq!(posts.len(), 2, "버려지지 않고 (묶음 1건 + 다음 시간 1건)으로 나뉜다(§10-5 #1)");
    // 템플릿이 2줄({{title}}/{{link}})이라 1건이면 2줄, 2건이 합쳐지면 4줄.
    assert_eq!(posts[0].1.lines().count(), 4, "첫 포스트는 1번째+2번째가 합쳐져야 한다: {:?}", posts[0].1);
    assert_eq!(posts[1].1.lines().count(), 2, "세 번째는 다음 시간의 별도 포스트라 혼자다: {:?}", posts[1].1);
}

#[tokio::test]
#[serial_test::serial(social_rules)]
async fn the_same_link_is_not_published_twice_within_the_window() {
    let Some(app) = TestApp::spawn().await else { return };
    clean_slate(&app).await;
    let account = seed_account(&app, "acc-dup").await;
    let tpl = seed_template(&app, "{{title}}\n{{link}}").await;
    seed_rule(&app, "event", "post.created", tpl, account, "publish", 30, 10).await;

    let payload = serde_json::json!({ "id": 999200, "board": "notice", "title": "중복 방지" });
    rules::evaluate_event_rules(&app.state, "post.created", &payload).await;
    // 같은 소스가 이벤트를 두 번 쏘는 것을 흉내(예: 재시도로 인한 중복 호출) — 링크가 같다.
    rules::evaluate_event_rules(&app.state, "post.created", &payload).await;

    let n: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_posts WHERE source_id = 999200").fetch_one(&app.pool).await.unwrap();
    assert_eq!(n, 1, "같은 링크는 창 안에서 한 번만(§10-5 #7)");
}

#[tokio::test]
#[serial_test::serial(social_rules)]
async fn repeated_delivery_failures_auto_disable_the_rule_and_notify_admins() {
    let Some(app) = TestApp::spawn().await else { return };
    clean_slate(&app).await;
    let account = seed_account(&app, "acc-fail").await;
    let tpl = seed_template(&app, "x").await;
    let rule_id = seed_rule(&app, "event", "post.created", tpl, account, "publish", 30, 10).await;
    let admin = app.register_admin().await;
    let before_notifs: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = (SELECT id FROM users WHERE username = $1)").bind(&admin.username).fetch_one(&app.pool).await.unwrap();

    // 실제 채널 전송 없이 "확정 결과"만 반복 주입 — 이 경로가 워커의 settle_posts 가 호출하는 것과 같다.
    for _ in 0..5 {
        rules::record_rule_delivery_outcome(&app.state, rule_id, false).await;
    }

    let (is_active, fail_streak): (bool, i32) = ondol_core::sqlx::query_as("SELECT is_active, fail_streak FROM social_rules WHERE id = $1").bind(rule_id).fetch_one(&app.pool).await.unwrap();
    assert!(!is_active, "연속 5회 실패면 자동 비활성화된다(§10-5 #5)");
    assert_eq!(fail_streak, 5);

    let after_notifs: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = (SELECT id FROM users WHERE username = $1)").bind(&admin.username).fetch_one(&app.pool).await.unwrap();
    assert!(after_notifs > before_notifs, "운영자에게 알림이 가야 한다");

    // 성공 한 번이면 스트릭이 초기화된다(재활성 없이 성공이 이어지면 다시 5회를 채워야 한다).
    rules::record_rule_delivery_outcome(&app.state, rule_id, true).await;
    let (_, fail_streak2): (bool, i32) = ondol_core::sqlx::query_as("SELECT is_active, fail_streak FROM social_rules WHERE id = $1").bind(rule_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(fail_streak2, 0);
}

#[tokio::test]
#[serial_test::serial(social_rules)]
async fn schedule_rule_fires_when_due_and_not_before() {
    let Some(app) = TestApp::spawn().await else { return };
    clean_slate(&app).await;
    let account = seed_account(&app, "acc-sched").await;
    let tpl = seed_template(&app, "정기 공지").await;
    // 지금 시각 기준 이미 지난 시각으로 잡아 "도래함"을 만든다.
    let tz = app.state.config.timezone();
    let now_local = chrono::Utc::now().with_timezone(&tz);
    let weekday = match now_local.weekday() {
        chrono::Weekday::Mon => "MON", chrono::Weekday::Tue => "TUE", chrono::Weekday::Wed => "WED",
        chrono::Weekday::Thu => "THU", chrono::Weekday::Fri => "FRI", chrono::Weekday::Sat => "SAT",
        chrono::Weekday::Sun => "SUN",
    };
    let spec = format!("{weekday}@00:00");
    seed_rule(&app, "schedule", &spec, tpl, account, "publish", 30, 10).await;

    rules::evaluate_scheduled_rules(&app.state).await;

    let n: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_posts WHERE source_kind = 'manual' AND rule_id IS NOT NULL").fetch_one(&app.pool).await.unwrap();
    assert_eq!(n, 1, "오늘 00:00 은 이미 지났으므로 지금 돌아야 한다");

    // 같은 창에서 두 번째 호출은 재발행하지 않는다(last_run_at 갱신 확인).
    rules::evaluate_scheduled_rules(&app.state).await;
    let n2: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_posts WHERE source_kind = 'manual' AND rule_id IS NOT NULL").fetch_one(&app.pool).await.unwrap();
    assert_eq!(n2, 1, "같은 날 두 번 돌면 안 된다");
}
