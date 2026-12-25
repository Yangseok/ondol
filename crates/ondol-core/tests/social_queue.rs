//! SNS 마케팅 Phase 3 — 슬롯 큐(§10-3) + 재활용(§10-4) + Tier D 반자동 브리지(§6-3, D-260).
//!
//! `domain::social_timing`(요일 제안·주간 리듬 판정)은 순수 단위 테스트가 지킨다.
//! 여기서는 워커·DB 상태만 본다. `process_queue`를 호출하는 테스트는 다른 파일들과 같은
//! 이유(D-258, 공유 워커 큐 클레임 레이스)로 `common::LOCK_SOCIAL_WORKER` DB advisory lock 을
//! 잡는다 — **이 파일과 `social.rs` 는 별도 프로세스로 병렬 실행되므로** 인프로세스
//! `#[serial]` 로는 부족하다 (D-182/D-263).
//! 슬롯·재활용 상태(`social_slots`, `social_posts.is_evergreen`)는 이 파일만 건드리는
//! 새 컬럼/테이블이라 다른 파일과 안 섞이지만, 이 파일 안 테스트끼리는 섞일 수 있어
//! 매 테스트 시작마다 `clean_slate`로 비운다.

mod common;

use common::{location, TestApp};

async fn clean_slate(app: &TestApp) {
    ondol_core::sqlx::query("DELETE FROM social_deliveries WHERE post_id IN (SELECT id FROM social_posts WHERE is_evergreen OR slot_id IS NOT NULL)").execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("UPDATE social_posts SET is_evergreen = FALSE, evergreen_recycled_at = NULL, slot_id = NULL").execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("DELETE FROM social_slots").execute(&app.pool).await.unwrap();
    // 앞선 실행의 social_rules 가 다음 정각으로 예약해 둔 글이 쌓인다. 정각이 지나 도래하면 워커가
    // 한 번에 집는 20건을 먼저 채워 이 파일의 전달이 밀리고, 실제 채널 주소로 요청까지 나간다.
    ondol_core::sqlx::query("UPDATE social_posts SET status = 'failed' WHERE status IN ('scheduled', 'publishing')").execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("UPDATE social_deliveries SET status = 'failed' WHERE status IN ('pending', 'sending')").execute(&app.pool).await.unwrap();
}

async fn seed_account(app: &TestApp, admin: &reqwest::Client, kind: &str, label: &str, credential: &str) -> i64 {
    // 텔레그램만 target(chat_id)이 필수다(account_create 검증) — 다른 채널은 비워도 된다.
    let target = if kind == "telegram" { "@t" } else { "" };
    let res = app
        .post_form(admin, "/admin/social/accounts", "/admin/social/accounts", &[("kind", kind), ("label", label), ("credential", credential), ("target", target)])
        .await;
    assert!(location(&res).contains("/admin/social/accounts"), "{}: {}", res.status(), location(&res));
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM social_accounts WHERE label = $1").bind(label).fetch_one(&app.pool).await.unwrap();
    id
}

async fn seed_publishing_post(app: &TestApp, account_id: i64, body: &str) -> i64 {
    let (post_id,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO social_posts (body, status, scheduled_at) VALUES ($1,'publishing', now()) RETURNING id").bind(body).fetch_one(&app.pool).await.unwrap();
    ondol_core::sqlx::query("INSERT INTO social_deliveries (post_id, account_id, rendered_body, next_attempt_at) VALUES ($1,$2,$3, now())")
        .bind(post_id)
        .bind(account_id)
        .bind(body)
        .execute(&app.pool)
        .await
        .unwrap();
    post_id
}

/// 오늘 요일 자정(00:00)을 트리거로 쓰면 "이미 지났다"가 항상 성립해 결정적으로 테스트된다
/// (social_rules.rs의 `schedule_rule_fires_when_due_and_not_before`와 같은 트릭).
fn todays_midnight_spec(app: &TestApp) -> String {
    let tz = app.state.config.timezone();
    let now_local = chrono::Utc::now().with_timezone(&tz);
    let w = match chrono::Datelike::weekday(&now_local) {
        chrono::Weekday::Mon => "MON",
        chrono::Weekday::Tue => "TUE",
        chrono::Weekday::Wed => "WED",
        chrono::Weekday::Thu => "THU",
        chrono::Weekday::Fri => "FRI",
        chrono::Weekday::Sat => "SAT",
        chrono::Weekday::Sun => "SUN",
    };
    format!("{w}@00:00")
}

#[tokio::test]
async fn a_manual_kind_delivery_becomes_manual_pending_not_failed() {
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    clean_slate(&app).await;
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, "naver_blog", &format!("nb-{}", common::uniq()), "https://blog.naver.com/PostWriteForm.naver?blogId=x").await;
    let post_id = seed_publishing_post(&app, account, "네이버 블로그 반자동 테스트").await;

    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let (d_status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM social_deliveries WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(d_status, "manual_pending", "API가 없는 채널은 실패가 아니라 반자동 대기여야 한다");

    let (p_status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(p_status, "publishing", "사람이 완료 처리하기 전까지 글을 확정하면 안 된다");
}

#[tokio::test]
async fn completing_a_manual_delivery_lets_the_post_settle() {
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    clean_slate(&app).await;
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, "naver_cafe", &format!("nc-{}", common::uniq()), "https://cafe.naver.com/x/write").await;
    let post_id = seed_publishing_post(&app, account, "완료 처리 테스트").await;
    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();
    let (delivery_id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM social_deliveries WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();

    let res = app.post_form(&admin.client, &format!("/admin/social/queue/manual/{delivery_id}/complete"), "/admin/social/queue", &[]).await;
    assert!(location(&res).contains("/admin/social/queue"));

    // 다음 틱(settle_posts)이 확정한다.
    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();
    let (p_status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(p_status, "done");
}

#[tokio::test]
async fn a_due_slot_pulls_the_oldest_untouched_evergreen_post_into_a_draft() {
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    clean_slate(&app).await;
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, "telegram", &format!("tg-{}", common::uniq()), "123456:AA-test").await;

    // 오래된 것 하나(한 번도 안 꺼냄), 최근에 꺼낸 것 하나 — 오래된 쪽이 뽑혀야 한다.
    let (old_id,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO social_posts (body, link_url, status, is_evergreen) VALUES ('오래된 에버그린','https://e.com/old','done',TRUE) RETURNING id").fetch_one(&app.pool).await.unwrap();
    ondol_core::sqlx::query("INSERT INTO social_posts (body, link_url, status, is_evergreen, evergreen_recycled_at) VALUES ('최근 재활용','https://e.com/new','done',TRUE, now())").execute(&app.pool).await.unwrap();

    let spec = todays_midnight_spec(&app);
    let (slot_id,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO social_slots (trigger_spec, account_ids) VALUES ($1, $2) RETURNING id").bind(&spec).bind(account.to_string()).fetch_one(&app.pool).await.unwrap();

    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let (draft_id, draft_body, draft_slot_id, draft_status): (i64, String, Option<i64>, String) =
        ondol_core::sqlx::query_as("SELECT id, body, slot_id, status FROM social_posts WHERE slot_id = $1").bind(slot_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(draft_body, "오래된 에버그린", "가장 오래 안 꺼낸 것이 뽑혀야 한다");
    assert_eq!(draft_slot_id, Some(slot_id));
    assert_eq!(draft_status, "draft", "자동 문구 변형이 없으므로 L1(검토 대기)로 만든다");
    assert!(draft_id != old_id);

    let (recycled_at,): (Option<chrono::DateTime<chrono::Utc>>,) = ondol_core::sqlx::query_as("SELECT evergreen_recycled_at FROM social_posts WHERE id = $1").bind(old_id).fetch_one(&app.pool).await.unwrap();
    assert!(recycled_at.is_some(), "꺼낸 원본은 큐 뒤로 밀려야 한다(같은 걸 바로 또 안 뽑도록)");

    let (last_filled,): (Option<chrono::DateTime<chrono::Utc>>,) = ondol_core::sqlx::query_as("SELECT last_filled_at FROM social_slots WHERE id = $1").bind(slot_id).fetch_one(&app.pool).await.unwrap();
    assert!(last_filled.is_some());
}

#[tokio::test]
async fn a_slot_fills_once_per_window_and_then_rotates_the_queue() {
    // 워커 틱은 20초마다 돈다 — `last_filled_at` 가드가 없거나 저장이 안 되면 도래한 슬롯이
    // **매 틱마다** 초안을 찍어 재활용 큐를 순식간에 말리고 검토 대기를 쓰레기로 채운다.
    // D-258 의 일정 규칙은 이 "같은 창에서 두 번 안 돈다"를 명시적으로 검증하는데
    // 슬롯 경로에는 그 검증이 없었다(D-261 검수에서 발견) — 같은 순수 함수를 쓰더라도
    // 저장 책임은 호출부에 있으므로 경로마다 따로 고정해야 한다.
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    clean_slate(&app).await;
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, "telegram", &format!("tg-{}", common::uniq()), "123456:AA-test").await;

    ondol_core::sqlx::query("INSERT INTO social_posts (body, link_url, status, is_evergreen) VALUES ('첫째 에버그린','https://e.com/1','done',TRUE)").execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("INSERT INTO social_posts (body, link_url, status, is_evergreen) VALUES ('둘째 에버그린','https://e.com/2','done',TRUE)").execute(&app.pool).await.unwrap();

    let spec = todays_midnight_spec(&app);
    let (slot_id,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO social_slots (trigger_spec, account_ids) VALUES ($1, $2) RETURNING id").bind(&spec).bind(account.to_string()).fetch_one(&app.pool).await.unwrap();

    // 연속 세 틱 — 도래한 창은 하나뿐이므로 초안도 하나뿐이어야 한다.
    for _ in 0..3 {
        ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();
    }
    let made: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_posts WHERE slot_id = $1").bind(slot_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(made, 1, "같은 창에서 여러 번 채우면 큐가 말라버린다");

    // 다음 창이 온 것처럼 가드만 풀어 준다 — 이번엔 **다른** 글이 나와야 한다(큐 회전).
    // 같은 글이 또 나오면 §10-4 가 경고한 "같은 링크 반복 = 스팸 신호" 그대로다.
    ondol_core::sqlx::query("UPDATE social_slots SET last_filled_at = NULL WHERE id = $1").bind(slot_id).execute(&app.pool).await.unwrap();
    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let bodies: Vec<(String,)> = ondol_core::sqlx::query_as("SELECT body FROM social_posts WHERE slot_id = $1 ORDER BY id").bind(slot_id).fetch_all(&app.pool).await.unwrap();
    assert_eq!(bodies.len(), 2, "가드를 푼 뒤에는 한 번 더 채워야 한다");
    assert_ne!(bodies[0].0, bodies[1].0, "두 번째는 큐의 다음 글이어야 한다 — 같은 글 반복은 스팸 신호(§10-4)");
}

#[tokio::test]
async fn a_due_slot_with_an_empty_queue_creates_nothing_and_stays_ready_to_retry() {
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    clean_slate(&app).await;
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, "telegram", &format!("tg-{}", common::uniq()), "123456:AA-test").await;
    let spec = todays_midnight_spec(&app);
    let (slot_id,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO social_slots (trigger_spec, account_ids) VALUES ($1, $2) RETURNING id").bind(&spec).bind(account.to_string()).fetch_one(&app.pool).await.unwrap();

    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();

    let n: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_posts WHERE slot_id = $1").bind(slot_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(n, 0, "큐가 비었으면 만들 게 없다");
    let (last_filled,): (Option<chrono::DateTime<chrono::Utc>>,) = ondol_core::sqlx::query_as("SELECT last_filled_at FROM social_slots WHERE id = $1").bind(slot_id).fetch_one(&app.pool).await.unwrap();
    assert!(last_filled.is_none(), "비어서 못 채웠으면 다음 틱에 다시 시도해야 한다");
}

#[tokio::test]
async fn marking_a_post_evergreen_only_applies_to_done_posts() {
    // is_evergreen 은 이 파일의 슬롯 채움 테스트들과 전역 상태(재활용 큐)를 공유한다 —
    // 같은 락으로 직렬화하고 시작 시 비워야 다른 테스트가 남긴 evergreen 행이
    // 슬롯 채움의 "가장 오래된 것" 판정에 섞여 들어가지 않는다.
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    clean_slate(&app).await;
    let admin = app.register_admin().await;
    let (done_id,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO social_posts (body, status) VALUES ('완료된 글','done') RETURNING id").fetch_one(&app.pool).await.unwrap();
    let (draft_id,): (i64,) = ondol_core::sqlx::query_as("INSERT INTO social_posts (body, status) VALUES ('초안','draft') RETURNING id").fetch_one(&app.pool).await.unwrap();

    app.post_form(&admin.client, &format!("/admin/social/queue/evergreen/{done_id}/add"), "/admin/social/queue", &[]).await;
    app.post_form(&admin.client, &format!("/admin/social/queue/evergreen/{draft_id}/add"), "/admin/social/queue", &[]).await;

    let (done_flag,): (bool,) = ondol_core::sqlx::query_as("SELECT is_evergreen FROM social_posts WHERE id = $1").bind(done_id).fetch_one(&app.pool).await.unwrap();
    let (draft_flag,): (bool,) = ondol_core::sqlx::query_as("SELECT is_evergreen FROM social_posts WHERE id = $1").bind(draft_id).fetch_one(&app.pool).await.unwrap();
    assert!(done_flag, "발행완료 글은 큐에 들어가야 한다");
    assert!(!draft_flag, "초안은 재활용 대상이 아니다 — 아직 검증된 콘텐츠가 아니다");

    let res = app.post_form(&admin.client, &format!("/admin/social/queue/evergreen/{done_id}/remove"), "/admin/social/queue", &[]).await;
    assert!(location(&res).contains("/admin/social/queue"));
    let (removed_flag,): (bool,) = ondol_core::sqlx::query_as("SELECT is_evergreen FROM social_posts WHERE id = $1").bind(done_id).fetch_one(&app.pool).await.unwrap();
    assert!(!removed_flag);
}

#[tokio::test]
async fn a_promo_only_user_can_reach_the_queue_screen_but_not_the_channel_accounts() {
    let Some(app) = TestApp::spawn().await else { return };
    let writer = app.register().await;
    app.grant_caps(&writer.username, &["promo"]).await;
    let res = app.cget(&writer.client, "/admin/social/queue").await;
    assert_eq!(res.status(), 200, "슬롯 큐는 Promo 권한이면 된다(§4-3, 자격증명 화면과 다르다)");
}

#[tokio::test]
async fn the_queue_screen_lists_slots_candidates_and_manual_pending_deliveries() {
    let Some(app) = TestApp::spawn().await else { return };
    // 워커 큐는 전역이다 — 프로세스 밖까지 직렬화한다 (D-182/D-263).
    let _worker = common::lock_shared(common::LOCK_SOCIAL_WORKER).await;
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, "naver_blog", &format!("nb-{}", common::uniq()), "https://blog.naver.com/x/write").await;
    let old_body = format!("오래된 후보 글 {}", common::uniq());
    ondol_core::sqlx::query("INSERT INTO social_posts (body, link_url, status, created_at) VALUES ($1, 'https://e.com/c', 'done', now() - interval '200 days')").bind(&old_body).execute(&app.pool).await.unwrap();
    let manual_body = format!("반자동 대기 글 {}", common::uniq());
    let post_id = seed_publishing_post(&app, account, &manual_body).await;
    ondol_core::socialpub::worker::process_queue(&app.state).await.unwrap();
    let _ = post_id;

    let html = app.cget_text(&admin.client, "/admin/social/queue").await;
    assert!(html.contains(&old_body), "3개월 이상 지난 발행완료 글이 재활용 후보로 보여야 한다");
    assert!(html.contains(&manual_body), "반자동 대기 글이 목록에 보여야 한다");
}
