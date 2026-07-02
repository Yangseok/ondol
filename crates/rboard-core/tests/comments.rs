//! 댓글 기능 테스트 (D-034) — 작성+포인트·대댓글·삭제+회수·좋아요·비밀댓글.

mod common;
use common::{uniq, TestApp};

async fn last_comment_id(app: &TestApp, post_id: i64) -> i64 {
    let (id,): (i64,) =
        rboard_core::sqlx::query_as("SELECT id FROM comments WHERE post_id = $1 ORDER BY id DESC LIMIT 1")
            .bind(post_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    id
}

/// 글보기의 상호작용(댓글·추천/스크랩)이 htmx 부분 갱신 마크업을 갖춘다 (D-076).
/// JS 없이도 폼은 그대로 동작(점진 강화) — 여기선 마크업 존재만 확인.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn post_view_has_htmx_interaction_markup() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register_admin().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "상호작용글", "본문").await;
    let html = app.cget_text(&author.client, &format!("/post/{pid}")).await;
    // 댓글 영역 in-place: #comments + 댓글 폼 hx-post
    assert!(html.contains("id=\"comments\""), "댓글 영역");
    assert!(html.contains("hx-target=\"#comments\""), "댓글 폼 부분 갱신");
    // 추천/스크랩 바 in-place
    assert!(html.contains("id=\"vote-bar\""), "추천/스크랩 바");
    assert!(html.contains("hx-target=\"#vote-bar\""), "추천/스크랩 부분 갱신");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn comment_appears_and_grants_points() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;

    let commenter = app.register().await;
    let text = format!("댓글내용{}", uniq());
    let res = app
        .post_form(
            &commenter.client,
            &format!("/post/{pid}/comment"),
            &format!("/post/{pid}"),
            &[("content", text.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(app.cget_text(&commenter.client, &format!("/post/{pid}")).await.contains(&text));
    assert_eq!(app.user_point(&commenter.username).await, 1005, "가입1000 + 댓글5");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reply_is_nested_under_parent() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;

    // 최상위 댓글
    app.post_form(
        &author.client,
        &format!("/post/{pid}/comment"),
        &format!("/post/{pid}"),
        &[("content", "부모댓글")],
    )
    .await;
    let parent_id = last_comment_id(&app, pid).await;

    // 대댓글 (parent_id 지정)
    let res = app
        .post_form(
            &author.client,
            &format!("/post/{pid}/comment"),
            &format!("/post/{pid}"),
            &[("content", "자식댓글"), ("parent_id", &parent_id.to_string())],
        )
        .await;
    assert_eq!(res.status(), 303);

    let child_id = last_comment_id(&app, pid).await;
    let (depth, parent): (i64, Option<i64>) = rboard_core::sqlx::query_as(
        "SELECT depth, parent_id FROM comments WHERE id = $1",
    )
    .bind(child_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(parent, Some(parent_id), "대댓글의 부모가 연결돼야 함");
    assert!(depth >= 1, "대댓글은 depth가 1 이상");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn comment_delete_revokes_points() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;

    let commenter = app.register().await;
    app.post_form(
        &commenter.client,
        &format!("/post/{pid}/comment"),
        &format!("/post/{pid}"),
        &[("content", "삭제될댓글")],
    )
    .await;
    assert_eq!(app.user_point(&commenter.username).await, 1005);
    let cid = last_comment_id(&app, pid).await;

    let res = app
        .post_form(
            &commenter.client,
            &format!("/comment/{cid}/delete"),
            &format!("/post/{pid}"),
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(app.user_point(&commenter.username).await, 1000, "댓글 삭제 시 포인트 회수");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn comment_like_counts() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;
    app.post_form(
        &author.client,
        &format!("/post/{pid}/comment"),
        &format!("/post/{pid}"),
        &[("content", "좋아요대상")],
    )
    .await;
    let cid = last_comment_id(&app, pid).await;

    // 다른 회원이 좋아요
    let liker = app.register().await;
    let res = app
        .post_form(
            &liker.client,
            &format!("/comment/{cid}/like"),
            &format!("/post/{pid}"),
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (likes,): (i64,) = rboard_core::sqlx::query_as("SELECT likes FROM comments WHERE id = $1")
        .bind(cid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(likes, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn secret_comment_masked_for_others() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "글", "본문").await;

    // B가 비밀댓글 작성
    let b = app.register().await;
    let secret_text = format!("비밀댓글{}", uniq());
    app.post_form(
        &b.client,
        &format!("/post/{pid}/comment"),
        &format!("/post/{pid}"),
        &[("content", secret_text.as_str()), ("is_secret", "1")],
    )
    .await;

    // 작성자 B는 내용 열람 가능
    assert!(app.cget_text(&b.client, &format!("/post/{pid}")).await.contains(&secret_text));

    // 제3자 C에게는 마스킹
    let c = app.register().await;
    let seen = app.cget_text(&c.client, &format!("/post/{pid}")).await;
    assert!(!seen.contains(&secret_text), "비밀댓글 내용이 타인에게 보이면 안 됨");
    assert!(seen.contains("비밀댓글입니다"), "마스킹 문구가 보여야 함");
}
