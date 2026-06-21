//! 신고 관리 테스트 (D-034) — 글/댓글 신고 등록·로그인 요구·사유 필수,
//! 관리자 신고 목록·처리(resolve), Reports 권한 게이팅.

mod common;
use common::{uniq, TestApp};

/// 특정 글을 신고한 reports 행 수
async fn post_reports(app: &TestApp, post_id: i64) -> i64 {
    let (n,): (i64,) =
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM reports WHERE post_id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    n
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn member_reports_post_and_comment() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;

    // 댓글 하나 작성 → 신고 대상 댓글 id 확보
    let commenter = app.register().await;
    app.post_form(
        &commenter.client,
        &format!("/post/{pid}/comment"),
        &format!("/post/{pid}"),
        &[("content", "댓글내용")],
    )
    .await;
    let (cid,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT id FROM comments WHERE post_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let reporter = app.register().await;
    // 글 신고
    let reason_p = format!("스팸{}", uniq());
    let res = app
        .post_form(
            &reporter.client,
            &format!("/post/{pid}/report"),
            &format!("/post/{pid}"),
            &[("reason", reason_p.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(common::location(&res), format!("/post/{pid}"), "신고 후 글로 복귀");

    // 댓글 신고
    let res = app
        .post_form(
            &reporter.client,
            &format!("/comment/{cid}/report"),
            &format!("/post/{pid}"),
            &[("reason", "욕설")],
        )
        .await;
    assert_eq!(res.status(), 303);

    // reports 행 확인: 글 신고 1, 댓글 신고 1
    assert_eq!(post_reports(&app, pid).await, 1, "글 신고 1건");
    let (cnt,): (i64,) =
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM reports WHERE comment_id = $1")
            .bind(cid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cnt, 1, "댓글 신고 1건");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn empty_reason_is_ignored() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;

    let reporter = app.register().await;
    let res = app
        .post_form(
            &reporter.client,
            &format!("/post/{pid}/report"),
            &format!("/post/{pid}"),
            &[("reason", "   ")], // 공백만 → 무시
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(post_reports(&app, pid).await, 0, "사유가 비면 신고가 등록되지 않아야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn report_requires_login() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;

    // 비로그인 신고 → /login 리다이렉트, 미등록.
    // CSRF 토큰은 세션 단위 — 비로그인도 받는 /login 페이지에서 가져온다.
    let anon = common::new_client();
    let res = app
        .post_form(
            &anon,
            &format!("/post/{pid}/report"),
            "/login",
            &[("reason", "스팸")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(common::location(&res), "/login");
    assert_eq!(post_reports(&app, pid).await, 0, "비로그인은 신고 미등록");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_lists_and_resolves_report() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;

    let reporter = app.register().await;
    let reason = format!("신고사유{}", uniq());
    app.post_form(
        &reporter.client,
        &format!("/post/{pid}/report"),
        &format!("/post/{pid}"),
        &[("reason", reason.as_str())],
    )
    .await;
    let (rid,): (i64,) =
        rboard_core::sqlx::query_as("SELECT id FROM reports WHERE post_id = $1 ORDER BY id DESC LIMIT 1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();

    // 관리자 목록에 신고 사유가 보임
    let admin = app.register_admin().await;
    let html = app.cget_text(&admin.client, "/admin/reports").await;
    assert!(html.contains("신고 관리"), "신고 관리 화면 렌더");
    assert!(html.contains(&reason), "신고 사유가 목록에 표시: {reason}");

    // 처리 완료 → resolved=true
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/reports/{rid}/resolve"),
            "/admin/reports",
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (resolved,): (bool,) =
        rboard_core::sqlx::query_as("SELECT resolved FROM reports WHERE id = $1")
            .bind(rid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(resolved, "처리 후 resolved=true");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_bulk_deletes_reports() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;
    let reporter = app.register().await;

    // 같은 글에 신고 3건 등록
    let mut ids = Vec::new();
    for i in 0..3 {
        app.post_form(
            &reporter.client,
            &format!("/post/{pid}/report"),
            &format!("/post/{pid}"),
            &[("reason", format!("사유{i}").as_str())],
        )
        .await;
    }
    let rows: Vec<(i64,)> =
        rboard_core::sqlx::query_as("SELECT id FROM reports WHERE post_id = $1 ORDER BY id")
            .bind(pid)
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 3, "신고 3건 등록");
    for (id,) in &rows {
        ids.push(*id);
    }

    // 앞의 2건만 선택해 일괄 삭제
    let admin = app.register_admin().await;
    let (a, b) = (ids[0].to_string(), ids[1].to_string());
    let res = app
        .post_form(
            &admin.client,
            "/admin/reports/bulk-delete",
            "/admin/reports",
            &[("ids", a.as_str()), ("ids", b.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(post_reports(&app, pid).await, 1, "선택한 2건 삭제, 1건 잔존");

    // 대상 글은 보존
    let (posts_left,): (i64,) =
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(posts_left, 1, "신고 삭제는 대상 글을 지우지 않음");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_deletes_single_report() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;
    let reporter = app.register().await;
    app.post_form(
        &reporter.client,
        &format!("/post/{pid}/report"),
        &format!("/post/{pid}"),
        &[("reason", "사유")],
    )
    .await;
    let (rid,): (i64,) =
        rboard_core::sqlx::query_as("SELECT id FROM reports WHERE post_id = $1 ORDER BY id DESC LIMIT 1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let admin = app.register_admin().await;
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/reports/{rid}/delete"),
            "/admin/reports",
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(post_reports(&app, pid).await, 0, "단일 삭제로 신고 제거");
    // 대상 글은 보존
    let (posts_left,): (i64,) =
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(posts_left, 1, "신고 삭제는 대상 글을 지우지 않음");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_cap_member_blocked_from_reports() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;
    let reporter = app.register().await;
    app.post_form(
        &reporter.client,
        &format!("/post/{pid}/report"),
        &format!("/post/{pid}"),
        &[("reason", "사유")],
    )
    .await;
    let (rid,): (i64,) =
        rboard_core::sqlx::query_as("SELECT id FROM reports WHERE post_id = $1 ORDER BY id DESC LIMIT 1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();

    // 권한 없는 일반 회원: 목록 접근 시 홈으로 리다이렉트(신고 관리 미노출)
    let plain = app.register().await;
    let html = app.cget_text(&plain.client, "/admin/reports").await;
    assert!(!html.contains("신고 관리"), "권한 없으면 신고 관리 미노출");

    // 처리도 차단 — resolved 그대로 false
    app.post_form(
        &plain.client,
        &format!("/admin/reports/{rid}/resolve"),
        "/",
        &[],
    )
    .await;
    let (resolved,): (bool,) =
        rboard_core::sqlx::query_as("SELECT resolved FROM reports WHERE id = $1")
            .bind(rid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(!resolved, "권한 없는 처리 시도는 무시되어 false 유지");
}
