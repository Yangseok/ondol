//! 자동 등업 시스템 테스트 (D-058).
//!
//! 등업 규칙은 전역 상태(evaluate가 모든 활성 규칙을 읽음)라 **바이너리 안에서 직렬화**하고
//! (GATE), 각 테스트는 전용 그룹+규칙을 만든 뒤 끝나면 그룹을 삭제(FK CASCADE로 규칙/배정/이력
//! 정리)해 개발 DB를 더럽히지 않는다.

mod common;
use common::{location, uniq, TestApp};
use rboard_core::sqlx;
use rboard_core::tokio::sync::Mutex;

static GATE: Mutex<()> = Mutex::const_new(());

/// rank를 가진 전용 그룹 생성 → id
async fn make_group(app: &TestApp, rank: i64) -> i64 {
    let (id,): (i64,) =
        sqlx::query_as("INSERT INTO member_groups (name, rank) VALUES ($1, $2) RETURNING id")
            .bind(format!("promo{}", uniq()))
            .bind(rank)
            .fetch_one(&app.pool)
            .await
            .expect("그룹 생성");
    id
}

async fn add_rule(app: &TestApp, group_id: i64, points: i64, posts: i64, comments: i64, days: i64, auto: bool) {
    sqlx::query(
        "INSERT INTO promotion_rules (target_group_id, min_points, min_posts, min_comments, min_days, auto)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(group_id)
    .bind(points)
    .bind(posts)
    .bind(comments)
    .bind(days)
    .bind(auto)
    .execute(&app.pool)
    .await
    .expect("규칙 생성");
}

async fn in_group(app: &TestApp, user_id: i64, group_id: i64) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM user_groups WHERE user_id = $1 AND group_id = $2)",
    )
    .bind(user_id)
    .bind(group_id)
    .fetch_one(&app.pool)
    .await
    .expect("멤버십 조회")
}

async fn history_kinds(app: &TestApp, user_id: i64, group_id: i64) -> Vec<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT kind FROM promotion_history WHERE user_id = $1 AND group_id = $2 ORDER BY id",
    )
    .bind(user_id)
    .bind(group_id)
    .fetch_all(&app.pool)
    .await
    .expect("이력 조회")
}

async fn drop_group(app: &TestApp, group_id: i64) {
    sqlx::query("DELETE FROM member_groups WHERE id = $1")
        .bind(group_id)
        .execute(&app.pool)
        .await
        .expect("그룹 삭제");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn auto_promotes_after_writing_a_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let gid = make_group(&app, 5).await;
    add_rule(&app, gid, 0, 1, 0, 0, true).await; // 글 1개면 등업

    let u = app.register().await;
    let uid = app.user_id(&u.username).await;
    let slug = app.create_board().await;
    app.write_post(&u, &slug, "첫 글", "본문").await;

    assert!(in_group(&app, uid, gid).await, "글 작성으로 자동 등업되어야 함");
    assert_eq!(history_kinds(&app, uid, gid).await, vec!["auto"], "auto 이력 1건");

    drop_group(&app, gid).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn does_not_promote_when_short_of_condition() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let gid = make_group(&app, 5).await;
    add_rule(&app, gid, 0, 5, 0, 0, true).await; // 글 5개 필요

    let u = app.register().await;
    let uid = app.user_id(&u.username).await;
    let slug = app.create_board().await;
    app.write_post(&u, &slug, "한 개만", "본문").await;

    assert!(!in_group(&app, uid, gid).await, "조건 미달이면 등업 없음");

    drop_group(&app, gid).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn rules_page_requires_members_capability() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;

    // 일반 회원은 접근 불가(홈으로 리다이렉트)
    let member = app.register().await;
    let res = app.cget(&member.client, "/admin/promotions").await;
    assert_eq!(location(&res), "/", "비권한자는 홈으로");

    // 관리자는 접근 가능
    let admin = app.register_admin().await;
    let html = app.cget_text(&admin.client, "/admin/promotions").await;
    assert!(html.contains("자동 등업 규칙"), "관리자는 규칙 페이지 노출");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn admin_manual_promote_and_demote() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let gid = make_group(&app, 5).await;
    let admin = app.register_admin().await;
    let target = app.register().await;
    let uid = app.user_id(&target.username).await;

    // 수동 등업
    let gid_s = gid.to_string();
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{uid}/promote"),
            &format!("/admin/members/{uid}"),
            &[("group_id", gid_s.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(in_group(&app, uid, gid).await, "수동 등업 반영");
    assert_eq!(history_kinds(&app, uid, gid).await, vec!["manual"]);

    // 수동 강등(등급 제거)
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{uid}/demote"),
            &format!("/admin/members/{uid}"),
            &[("group_id", gid_s.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(!in_group(&app, uid, gid).await, "수동 강등으로 등급 제거");
    assert_eq!(history_kinds(&app, uid, gid).await, vec!["manual", "demote"]);

    drop_group(&app, gid).await;
}

async fn group_id_by_name(app: &TestApp, name: &str) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT id FROM member_groups WHERE name = $1")
        .bind(name)
        .fetch_one(&app.pool)
        .await
        .expect("그룹 id 조회")
}

/// 권한상승 차단(보안): '회원 관리'만 가진 스태프는 슈퍼관리자 그룹을 부여할 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn members_staff_cannot_grant_superadmin_group() {
    let Some(app) = TestApp::spawn().await else { return };

    let mgr = app.register().await;
    app.grant_caps(&mgr.username, &["members"]).await; // 회원관리만 가진 스태프
    let victim = app.register().await;
    let vid = app.user_id(&victim.username).await;
    let su_gid = group_id_by_name(&app, "전체관리자").await;
    let su_s = su_gid.to_string();

    // 스태프가 피해자를 슈퍼관리자 그룹으로 수동 등업 시도 → 무시되어야 함
    let res = app
        .post_form(
            &mgr.client,
            &format!("/admin/members/{vid}/promote"),
            &format!("/admin/members/{vid}"),
            &[("group_id", su_s.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303, "처리는 되지만(리다이렉트)");
    assert!(!in_group(&app, vid, su_gid).await, "슈퍼관리자 부여는 거부되어야 함(권한상승 차단)");

    // 그룹 배정 엔드포인트로도 시도 → 마찬가지로 차단
    let res = app
        .post_form(
            &mgr.client,
            &format!("/admin/members/{vid}/groups"),
            &format!("/admin/members/{vid}"),
            &[("groups", su_s.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(!in_group(&app, vid, su_gid).await, "그룹 배정으로도 슈퍼관리자 부여 불가");
}

/// 대조군: 슈퍼관리자(admin)는 정상적으로 부여 가능.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn superadmin_can_grant_any_group() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let victim = app.register().await;
    let vid = app.user_id(&victim.username).await;
    let gid = make_group(&app, 3).await; // 권한 없는 콘텐츠 그룹

    let gid_s = gid.to_string();
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{vid}/promote"),
            &format!("/admin/members/{vid}"),
            &[("group_id", gid_s.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(in_group(&app, vid, gid).await, "슈퍼관리자는 부여 가능");

    drop_group(&app, gid).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn auto_demote_on_reevaluate_when_toggle_on() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    app.set_setting("promotion_allow_demote", "1").await;
    let gid = make_group(&app, 5).await;
    add_rule(&app, gid, 0, 1, 0, 0, true).await; // 글 1개면 등업

    let u = app.register().await;
    let uid = app.user_id(&u.username).await;
    let slug = app.create_board().await;
    app.write_post(&u, &slug, "글", "본문").await;
    assert!(in_group(&app, uid, gid).await, "선행: 자동 등업");

    // 규칙을 강화 → 더 이상 충족 못 함
    sqlx::query("UPDATE promotion_rules SET min_posts = 100 WHERE target_group_id = $1")
        .bind(gid)
        .execute(&app.pool)
        .await
        .expect("규칙 강화");

    // 관리자 전체 재평가 → 자동부여분 회수
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/admin/promotions/reevaluate", "/admin/promotions", &[])
        .await;
    assert_eq!(res.status(), 303);
    assert!(!in_group(&app, uid, gid).await, "강등 토글 on이면 조건 미달 시 회수");
    assert!(history_kinds(&app, uid, gid).await.contains(&"demote".to_string()));

    drop_group(&app, gid).await;
    app.set_setting("promotion_allow_demote", "0").await;
}
