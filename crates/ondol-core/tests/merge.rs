//! 계정 병합 (D-088) — 관리자 도구: 글·댓글·포인트·소셜 연결 이관 + 중복 계정 삭제.

mod common;
use common::{location, TestApp};

/// 병합: source의 글·포인트·소셜 연결이 target으로 넘어가고 source는 삭제된다.
/// 추천처럼 (글, 회원) 유일 제약이 있는 것은 양쪽 중복 시 하나만 남는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn merge_transfers_content_points_and_identities() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = app.create_board().await;

    let source = app.register().await;
    let target = app.register().await;
    let sid = app.user_id(&source.username).await;
    let tid = app.user_id(&target.username).await;

    // source가 글 1개 작성(+글 포인트), 소셜 연결 1개 보유
    let post_id = app.write_post(&source, &slug, "병합될 글", "<p>본문</p>").await;
    ondol_core::sqlx::query(
        "INSERT INTO user_identities (user_id, provider, provider_uid) VALUES ($1, 'kakao', $2)",
    )
    .bind(sid)
    .bind(format!("m{sid}"))
    .execute(&app.pool)
    .await
    .unwrap();
    // 양쪽 모두 같은 글을 추천 → 병합 후 1표만 남아야 함(유일 제약)
    for uid in [sid, tid] {
        ondol_core::sqlx::query(
            "INSERT INTO post_votes (post_id, user_id, value) VALUES ($1, $2, 1)",
        )
        .bind(post_id)
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    }
    let src_point = app.user_point(&source.username).await;
    let tgt_point_before = app.user_point(&target.username).await;
    assert!(src_point > 0, "가입+글 포인트 보유 전제");

    // 관리자가 병합 실행
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{sid}/merge"),
            &format!("/admin/members/{sid}"),
            &[("target", target.username.as_str())],
        )
        .await;
    assert_eq!(location(&res), format!("/admin/members/{tid}?msg=merged"));

    // 글 소유 이전 + source 삭제 + 포인트 합산 + 연결 이전 + 추천 1표
    let (owner,): (i64,) =
        ondol_core::sqlx::query_as("SELECT user_id FROM posts WHERE id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(owner, tid, "글이 target 소유가 됨");
    let gone: Option<(i64,)> =
        ondol_core::sqlx::query_as("SELECT id FROM users WHERE id = $1")
            .bind(sid)
            .fetch_optional(&app.pool)
            .await
            .unwrap();
    assert!(gone.is_none(), "source 계정 삭제됨");
    assert_eq!(
        app.user_point(&target.username).await,
        tgt_point_before + src_point,
        "포인트 합산"
    );
    let (ident_owner,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT user_id FROM user_identities WHERE provider = 'kakao' AND provider_uid = $1",
    )
    .bind(format!("m{sid}"))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(ident_owner, tid, "소셜 연결 이전");
    let (votes,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM post_votes WHERE post_id = $1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(votes, 1, "중복 추천은 1표만 남음");
}

/// 안전 규칙: 관리자(스태프) 계정은 병합 대상이 될 수 없고, 없는 대상 아이디는 거부.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn merge_rejects_staff_source_and_unknown_target() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let staff = app.register_admin().await; // 또 다른 관리자 = 스태프 source
    let plain = app.register().await;
    let staff_id = app.user_id(&staff.username).await;
    let plain_id = app.user_id(&plain.username).await;

    // 스태프를 병합(삭제)하려는 시도 → 거부
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{staff_id}/merge"),
            &format!("/admin/members/{staff_id}"),
            &[("target", plain.username.as_str())],
        )
        .await;
    assert_eq!(location(&res), format!("/admin/members/{staff_id}?error=merge_staff"));
    let still: Option<(i64,)> =
        ondol_core::sqlx::query_as("SELECT id FROM users WHERE id = $1")
            .bind(staff_id)
            .fetch_optional(&app.pool)
            .await
            .unwrap();
    assert!(still.is_some(), "스태프 계정은 남아 있음");

    // 존재하지 않는 대상 → 거부
    let res2 = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{plain_id}/merge"),
            &format!("/admin/members/{plain_id}"),
            &[("target", "no_such_user_xyz")],
        )
        .await;
    assert_eq!(location(&res2), format!("/admin/members/{plain_id}?error=merge_target"));
}
