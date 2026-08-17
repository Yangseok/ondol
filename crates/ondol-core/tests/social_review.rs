//! SNS 마케팅 승인 흐름 + 캠페인 (D-259, Phase 2.5) — docs/SOCIAL-PUBLISHING.md §4-4, §4-2.
//!
//! 위키 승인 화면(D-038)은 diff 를 안 보여주고 승인/반려 시 알림도 안 간다(조사로 확인,
//! D-259). 여기서는 그 셋 — 이력·알림·반려 — 이 실제로 지켜지는지, 그리고 승인 게이트
//! 자체(`social_require_approval` on/off, `SocialApprove` 유무)가 정확히 작동하는지 본다.

mod common;

use common::{location, TestApp, LOCK_SOCIAL_APPROVAL};

async fn seed_account(app: &TestApp, admin: &reqwest::Client, label: &str) -> i64 {
    let res = app
        .post_form(
            admin,
            "/admin/social/accounts",
            "/admin/social/accounts",
            &[("kind", "telegram"), ("label", label), ("credential", "123456:AA-test"), ("target", "@t")],
        )
        .await;
    assert!(location(&res).contains("/admin/social/accounts"));
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM social_accounts WHERE label = $1").bind(label).fetch_one(&app.pool).await.unwrap();
    id
}

/// review 상태 포스트를 전역 설정과 무관하게 직접 심는다 — 승인/반려 로직 자체를
/// 검증하는 테스트는 `social_require_approval` 게이트를 안 거쳐도 된다.
async fn seed_review_post(app: &TestApp, author_id: i64, account_id: i64, body: &str) -> i64 {
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO social_posts (author_id, body, status, scheduled_at, pending_account_ids)
         VALUES ($1, $2, 'review', now(), $3) RETURNING id",
    )
    .bind(author_id)
    .bind(body)
    .bind(account_id.to_string())
    .fetch_one(&app.pool)
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn the_review_gate_only_applies_when_the_setting_is_on_and_the_writer_cannot_approve() {
    // social_require_approval 은 전역 설정이라 값을 바꾸는 동안 배타 잠금(D-117 과 같은 이유) —
    // 안 그러면 이 창에 끼어든 다른 파일의 포스트 생성 테스트가 의도치 않게 review 로 빠진다.
    let Some(app) = TestApp::spawn().await else { return };
    let _guard = common::lock_shared(LOCK_SOCIAL_APPROVAL).await;
    ondol_core::sqlx::query("UPDATE site_settings SET value = '1' WHERE key = 'social_require_approval'").execute(&app.pool).await.unwrap();

    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, &format!("tg-{}", common::uniq())).await;

    let writer = app.register().await;
    app.grant_caps(&writer.username, &["promo"]).await;
    let approver = app.register().await;
    app.grant_caps(&approver.username, &["promo", "social_approve"]).await;

    let common_fields: &[(&str, &str)] = &[
        ("link_url", ""), ("utm_campaign", ""), ("campaign_id", ""), ("image_path", ""),
        ("account_ids", "__ACCOUNT__"), ("when", "now"), ("scheduled_at", ""), ("origin", "manual"),
    ];
    let _ = common_fields;

    let res = app
        .post_form(
            &writer.client,
            "/admin/social/new",
            "/admin/social/new",
            &[
                ("body", "승인 필요 게이트 테스트"),
                ("link_url", ""),
                ("utm_campaign", ""),
                ("campaign_id", ""),
                ("image_path", ""),
                ("account_ids", &account.to_string()),
                ("when", "now"),
                ("scheduled_at", ""),
                ("origin", "manual"),
            ],
        )
        .await;
    let post_id_writer: i64 = location(&res).trim_start_matches("/admin/social/").parse().unwrap();
    let (status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE id = $1").bind(post_id_writer).fetch_one(&app.pool).await.unwrap();
    assert_eq!(status, "review", "승인 권한 없는 작성자는 게이트에 걸려야 한다");
    let deliveries: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_deliveries WHERE post_id = $1").bind(post_id_writer).fetch_one(&app.pool).await.unwrap();
    assert_eq!(deliveries, 0, "검토 중엔 전달을 만들지 않는다(§7-2)");

    // 게이트에 걸린 글은 **승인 권한자에게 알려야** 한다 — 안 그러면 검토 대기열은
    // 아무도 들여다보지 않는 곳이 되고, 작성자는 자기 글이 어디로 갔는지 모른다.
    // 예전 판의 INSERT 는 대상 열이 둘(`user_id, message`)인데 SELECT 가 하나뿐이라
    // **항상 실패**했고, 호출부가 그 실패를 `tracing::warn!` 으로만 삼켜서 아무도 몰랐다.
    // 알림 경로에 자동 테스트가 없었기 때문이다 (D-263).
    let approver_id = app.user_id(&approver.username).await;
    let notified: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications
          WHERE user_id = $1 AND message LIKE 'nt.social_review_new%'",
    )
    .bind(approver_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(notified > 0, "검토 요청이 승인 권한자에게 알려지지 않았다");

    let res2 = app
        .post_form(
            &approver.client,
            "/admin/social/new",
            "/admin/social/new",
            &[
                ("body", "승인권자는 게이트를 안 탄다"),
                ("link_url", ""),
                ("utm_campaign", ""),
                ("campaign_id", ""),
                ("image_path", ""),
                ("account_ids", &account.to_string()),
                ("when", "now"),
                ("scheduled_at", ""),
                ("origin", "manual"),
            ],
        )
        .await;
    let post_id_approver: i64 = location(&res2).trim_start_matches("/admin/social/").parse().unwrap();
    let (status2,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM social_posts WHERE id = $1").bind(post_id_approver).fetch_one(&app.pool).await.unwrap();
    assert_eq!(status2, "scheduled", "SocialApprove 보유자는 자기 글을 자기가 승인하는 게 아니라 게이트 자체를 안 탄다");

    // 정리 — 다음 테스트가 이 창을 물려받지 않게 즉시 원복.
    ondol_core::sqlx::query("UPDATE site_settings SET value = '0' WHERE key = 'social_require_approval'").execute(&app.pool).await.unwrap();
}

#[tokio::test]
async fn approving_a_review_post_schedules_it_and_notifies_the_author() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, &format!("tg-{}", common::uniq())).await;
    let writer = app.register().await;
    let writer_id = app.user_id(&writer.username).await;
    let post_id = seed_review_post(&app, writer_id, account, "그대로 승인").await;

    let res = app.post_form(&admin.client, &format!("/admin/social/review/{post_id}/approve"), "/admin/social/review", &[]).await;
    assert!(location(&res).contains("/admin/social/review"));

    let (status, approved_by): (String, Option<i64>) = ondol_core::sqlx::query_as("SELECT status, approved_by FROM social_posts WHERE id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(status, "scheduled");
    assert!(approved_by.is_some());

    let deliveries: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_deliveries WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(deliveries, 1, "승인 시점에 비로소 전달이 만들어진다(§7-2)");

    let revisions: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_post_revisions WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(revisions, 0, "그대로 승인은 수정이 아니므로 이력을 남기지 않는다");

    let notif: String = ondol_core::sqlx::query_scalar("SELECT message FROM notifications WHERE user_id = $1 ORDER BY id DESC LIMIT 1").bind(writer_id).fetch_one(&app.pool).await.unwrap();
    assert!(notif.starts_with("nt.social_review_approved"), "작성자에게 알림이 가야 한다: {notif}");
}

#[tokio::test]
async fn editing_then_approving_keeps_a_revision_and_notifies_with_the_edited_flag() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, &format!("tg-{}", common::uniq())).await;
    let writer = app.register().await;
    let writer_id = app.user_id(&writer.username).await;
    let post_id = seed_review_post(&app, writer_id, account, "원본 문구").await;

    let res = app
        .post_form(&admin.client, &format!("/admin/social/review/{post_id}/edit_approve"), "/admin/social/review", &[("body", "고친 문구"), ("reason", "오탈자 수정")])
        .await;
    assert!(location(&res).contains("/admin/social/review"));

    let (status, body): (String, String) = ondol_core::sqlx::query_as("SELECT status, body FROM social_posts WHERE id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(status, "scheduled");
    assert_eq!(body, "고친 문구");

    let (rev_body, rev_reason, editor_name): (String, String, String) =
        ondol_core::sqlx::query_as("SELECT body, reason, editor_name FROM social_post_revisions WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(rev_body, "고친 문구");
    assert_eq!(rev_reason, "오탈자 수정");
    assert!(!editor_name.is_empty(), "누가 고쳤는지 이력에 남아야 한다");

    let deliveries: (String,) = ondol_core::sqlx::query_as("SELECT rendered_body FROM social_deliveries WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert!(deliveries.0.contains("고친 문구"), "전달은 수정된 문구로 렌더돼야 한다: {}", deliveries.0);

    let notif: String = ondol_core::sqlx::query_scalar("SELECT message FROM notifications WHERE user_id = $1 ORDER BY id DESC LIMIT 1").bind(writer_id).fetch_one(&app.pool).await.unwrap();
    assert!(notif.starts_with("nt.social_review_edited_approved"), "수정 후 승인은 다른 알림 문구를 써야 한다: {notif}");
}

#[tokio::test]
async fn rejecting_returns_the_post_to_draft_with_a_reason_and_notifies_the_author() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, &format!("tg-{}", common::uniq())).await;
    let writer = app.register().await;
    let writer_id = app.user_id(&writer.username).await;
    let post_id = seed_review_post(&app, writer_id, account, "반려될 문구").await;

    let res = app
        .post_form(&admin.client, &format!("/admin/social/review/{post_id}/reject"), "/admin/social/review", &[("reason", "타이밍이 안 맞습니다")])
        .await;
    assert!(location(&res).contains("/admin/social/review"));

    let (status, reason): (String, String) = ondol_core::sqlx::query_as("SELECT status, reject_reason FROM social_posts WHERE id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(status, "draft", "반려는 초안으로 되돌린다(승인자가 고쳐 쓰지 않는다, §4-4)");
    assert_eq!(reason, "타이밍이 안 맞습니다");

    let deliveries: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM social_deliveries WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(deliveries, 0);

    let notif: String = ondol_core::sqlx::query_scalar("SELECT message FROM notifications WHERE user_id = $1 ORDER BY id DESC LIMIT 1").bind(writer_id).fetch_one(&app.pool).await.unwrap();
    assert!(notif.starts_with("nt.social_review_rejected"), "{notif}");
}

#[tokio::test]
async fn a_promo_only_user_cannot_reach_the_review_screen() {
    let Some(app) = TestApp::spawn().await else { return };
    let writer = app.register().await;
    app.grant_caps(&writer.username, &["promo"]).await;
    let res = app.cget(&writer.client, "/admin/social/review").await;
    assert_ne!(res.status(), 200, "Promo 만으로는 검토 화면에 닿으면 안 된다(§4-3)");
}

#[tokio::test]
async fn campaign_utm_defaults_are_overridden_by_the_post_tag() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, &format!("tg-{}", common::uniq())).await;

    let (cid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO social_campaigns (name, utm_source, utm_campaign) VALUES ('여름 세일', 'newsletter', 'summer') RETURNING id",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();

    // 캠페인만 고르고 자유텍스트 태그는 비움 — 캠페인 값이 그대로 쓰여야 한다.
    let res = app
        .post_form(
            &admin.client,
            "/admin/social/new",
            "/admin/social/new",
            &[
                ("body", "캠페인 기본값 테스트"),
                ("link_url", "https://example.com/x"),
                ("utm_campaign", ""),
                ("campaign_id", &cid.to_string()),
                ("image_path", ""),
                ("account_ids", &account.to_string()),
                ("when", "now"),
                ("scheduled_at", ""),
                ("origin", "manual"),
            ],
        )
        .await;
    let post_id: i64 = location(&res).trim_start_matches("/admin/social/").parse().unwrap();
    let (rendered,): (String,) = ondol_core::sqlx::query_as("SELECT rendered_body FROM social_deliveries WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert!(rendered.contains("utm_source=newsletter"), "캠페인의 utm_source가 기본값이어야 한다: {rendered}");
    assert!(rendered.contains("utm_campaign=summer"), "{rendered}");

    // 이번엔 자유텍스트 태그도 채운다 — 그게 캠페인 값을 덮어야 한다.
    let res2 = app
        .post_form(
            &admin.client,
            "/admin/social/new",
            "/admin/social/new",
            &[
                ("body", "오버라이드 테스트"),
                ("link_url", "https://example.com/y"),
                ("utm_campaign", "special-tag"),
                ("campaign_id", &cid.to_string()),
                ("image_path", ""),
                ("account_ids", &account.to_string()),
                ("when", "now"),
                ("scheduled_at", ""),
                ("origin", "manual"),
            ],
        )
        .await;
    let post_id2: i64 = location(&res2).trim_start_matches("/admin/social/").parse().unwrap();
    let (rendered2,): (String,) = ondol_core::sqlx::query_as("SELECT rendered_body FROM social_deliveries WHERE post_id = $1").bind(post_id2).fetch_one(&app.pool).await.unwrap();
    assert!(rendered2.contains("utm_campaign=special-tag"), "자유텍스트 태그가 캠페인 값을 덮어야 한다: {rendered2}");
    assert!(!rendered2.contains("utm_campaign=summer"), "{rendered2}");
}

#[tokio::test]
async fn archived_campaigns_are_not_offered_as_a_default() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let account = seed_account(&app, &admin.client, &format!("tg-{}", common::uniq())).await;
    let (cid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO social_campaigns (name, utm_source, is_archived) VALUES ('종료된 캠페인', 'oldsrc', true) RETURNING id",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let res = app
        .post_form(
            &admin.client,
            "/admin/social/new",
            "/admin/social/new",
            &[
                ("body", "보관된 캠페인 테스트"),
                ("link_url", "https://example.com/z"),
                ("utm_campaign", ""),
                ("campaign_id", &cid.to_string()),
                ("image_path", ""),
                ("account_ids", &account.to_string()),
                ("when", "now"),
                ("scheduled_at", ""),
                ("origin", "manual"),
            ],
        )
        .await;
    let post_id: i64 = location(&res).trim_start_matches("/admin/social/").parse().unwrap();
    let (rendered,): (String,) = ondol_core::sqlx::query_as("SELECT rendered_body FROM social_deliveries WHERE post_id = $1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert!(!rendered.contains("utm_source=oldsrc"), "보관된 캠페인의 UTM은 적용되면 안 된다: {rendered}");
}
