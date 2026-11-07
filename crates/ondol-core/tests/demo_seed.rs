//! 파생 사이트 시드 툴킷 (D-286) — `ondol_core::demo` 통합 테스트.
//!
//! 사이트 크레이트 10벌이 각자 들고 있던 시드 골격을 코어로 올렸으므로, 그 골격의 규칙
//! (멱등 · 첫 시드 가드 · 관리자 변경 보존 · 프로필 공개 범위)은 여기서 한 번 검증한다 —
//! 사이트 크레이트에는 단위 테스트가 없다(D-135).

mod common;

use common::{uniq, TestApp};
use ondol_core::axum::extract::{Query, State};
use ondol_core::demo::{self, BoardSpec, PostSeed};
use std::collections::HashMap;

#[ondol_core::tokio::test]
async fn group_and_board_are_created_once_and_reused() {
    let Some(app) = TestApp::spawn().await else { return };
    let db = &app.state.db;
    let group = format!("demo-group-{}", uniq());
    let g1 = demo::ensure_group(db, &group, 7).await.unwrap();
    let g2 = demo::ensure_group(db, &group, 9).await.unwrap();
    assert_eq!(g1, g2, "같은 이름은 같은 그룹 — 재기동마다 그룹이 늘면 안 된다");

    let slug = format!("dm{}", uniq());
    let spec = BoardSpec { slug: &slug, name: "Demo Board", description: "desc", categories: "a|b", write_level: 2 };
    let b1 = demo::ensure_board(db, g1, &spec).await.unwrap();
    let b2 = demo::ensure_board(db, g1, &spec).await.unwrap();
    assert_eq!(b1, b2, "같은 slug 는 같은 게시판");

    // 사이트가 정하지 않은 값은 코어 시드와 같은 기본값이어야 한다 — 사이트마다 달랐던 적은 없지만,
    // 복붙 시절에는 한 사이트가 바꾸면 나머지 아홉이 모르는 구조였다.
    let (list, write, point_write, skin, group_id): (i64, i64, i64, String, Option<i64>) =
        ondol_core::sqlx::query_as("SELECT list_level, write_level, point_write, skin, group_id FROM boards WHERE id = $1")
            .bind(b1)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!((list, write, point_write, skin.as_str(), group_id), (1, 2, 10, "list", Some(g1)));
}

#[ondol_core::tokio::test]
async fn posts_and_comments_are_seeded_only_while_the_board_is_empty() {
    let Some(app) = TestApp::spawn().await else { return };
    let db = &app.state.db;
    let g = demo::ensure_group(db, &format!("g{}", uniq()), 3).await.unwrap();
    let slug = format!("dp{}", uniq());
    let board = demo::ensure_board(db, g, &BoardSpec { slug: &slug, name: "P", description: "", categories: "", write_level: 1 })
        .await
        .unwrap();
    assert!(demo::board_is_empty(db, board).await.unwrap());

    let admin = demo::admin_id(db).await.unwrap().expect("코어 시드가 admin 을 만든다");
    let member = demo::seed_member(db, &format!("demo_{}", uniq()), "Demo Member").await.unwrap();
    let ids = demo::insert_posts(
        db,
        board,
        &[
            PostSeed::new("first", "body", "a").likes(5).hit(100).author(Some(member)),
            PostSeed::new("second", "body", "b").summary("s").author(Some(admin)),
        ],
    )
    .await
    .unwrap();
    assert_eq!(ids.len(), 2);
    assert!(ids[0] < ids[1], "id 는 입력 순서다 — 첫 글에 댓글을 다는 사이트가 이 순서에 기댄다");
    demo::insert_comments(db, ids[0], admin, &["c1", "c2"]).await.unwrap();

    assert!(!demo::board_is_empty(db, board).await.unwrap(), "가드가 닫혀야 재기동이 글을 또 넣지 않는다");
    let (likes, hit, author): (i64, i64, Option<i64>) =
        ondol_core::sqlx::query_as("SELECT likes, hit, user_id FROM posts WHERE id = $1")
            .bind(ids[0])
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!((likes, hit, author), (5, 100, Some(member)));
    let (comments,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM comments WHERE post_id = $1")
        .bind(ids[0])
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(comments, 2);
}

#[ondol_core::tokio::test]
async fn seed_member_is_idempotent_and_only_renames() {
    let Some(app) = TestApp::spawn().await else { return };
    let db = &app.state.db;
    let username = format!("demo_{}", uniq());
    let id1 = demo::seed_member(db, &username, "Before").await.unwrap();
    let id2 = demo::seed_member(db, &username, "After").await.unwrap();
    assert_eq!(id1, id2, "같은 username 은 같은 회원");
    let (nick, is_admin): (String, bool) =
        ondol_core::sqlx::query_as("SELECT nickname, is_admin FROM users WHERE id = $1")
            .bind(id1)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(nick, "After");
    assert!(!is_admin, "데모 회원이 관리자가 되면 안 된다");
}

#[ondol_core::tokio::test]
async fn set_setting_once_does_not_override_what_the_admin_changed_later() {
    let Some(app) = TestApp::spawn().await else { return };
    let db = &app.state.db;
    let u = uniq();
    let flag = format!("seeded_test_{u}");
    let key = format!("test_setting_{u}");
    // 코어 시드가 먼저 넣어 둔 값(테마의 'default' 에 해당)이 있어도 첫 시드는 덮는다.
    common::sql_set(&app.pool, &key, "default").await;
    assert!(demo::set_setting_once(db, &flag, &key, "mine").await.unwrap());
    let (v,): (String,) = ondol_core::sqlx::query_as("SELECT value FROM site_settings WHERE key = $1")
        .bind(&key)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(v, "mine", "첫 시드는 코어 기본값을 사이트 값으로 바꾼다");

    // 관리자가 바꾼 뒤의 재기동 — 플래그가 있으니 손대지 않는다.
    common::sql_set(&app.pool, &key, "admin-choice").await;
    assert!(!demo::set_setting_once(db, &flag, &key, "mine").await.unwrap());
    let (v,): (String,) = ondol_core::sqlx::query_as("SELECT value FROM site_settings WHERE key = $1")
        .bind(&key)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(v, "admin-choice", "재기동이 관리자의 선택을 되돌리면 안 된다");
}

#[ondol_core::tokio::test]
async fn member_profile_json_lists_only_public_posts() {
    let Some(app) = TestApp::spawn().await else { return };
    let db = &app.state.db;
    let u = uniq();
    let g = demo::ensure_group(db, &format!("g{u}"), 3).await.unwrap();
    let public = demo::ensure_board(db, g, &BoardSpec { slug: &format!("pb{u}"), name: "Public", description: "", categories: "", write_level: 1 })
        .await
        .unwrap();
    let staff = demo::ensure_board(db, g, &BoardSpec { slug: &format!("sb{u}"), name: "Staff", description: "", categories: "", write_level: 1 })
        .await
        .unwrap();
    // 관리자 전용 게시판(D-246) — 등급 축과 직교하는 audience 로 닫는다.
    ondol_core::sqlx::query("UPDATE boards SET audience = 'staff' WHERE id = $1")
        .bind(staff)
        .execute(&app.pool)
        .await
        .unwrap();

    let nick = format!("Nick {u}");
    let member = demo::seed_member(db, &format!("demo_{u}"), &nick).await.unwrap();
    let ids = demo::insert_posts(
        db,
        public,
        &[
            PostSeed::new("visible", "b", "").author(Some(member)),
            PostSeed::new("secret", "b", "").author(Some(member)),
            PostSeed::new("draft", "b", "").author(Some(member)),
        ],
    )
    .await
    .unwrap();
    ondol_core::sqlx::query("UPDATE posts SET is_secret = TRUE WHERE id = $1").bind(ids[1]).execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("UPDATE posts SET is_draft = TRUE WHERE id = $1").bind(ids[2]).execute(&app.pool).await.unwrap();
    demo::insert_posts(db, staff, &[PostSeed::new("internal", "b", "").author(Some(member))])
        .await
        .unwrap();

    let call = |nick: &str| {
        let state = app.state.clone();
        let q: HashMap<String, String> = HashMap::from([("nick".to_string(), nick.to_string())]);
        async move { demo::member_profile_json(State(state), Query(q)).await.unwrap().0 }
    };

    let v = call(&nick).await;
    assert_eq!(v["found"], true);
    assert_eq!(v["post_count"], 1, "비밀글·초안·관리자 전용 게시판의 글은 프로필에 나오지 않는다");
    assert_eq!(v["posts"][0]["title"], "visible");
    assert_eq!(v["posts"][0]["board_slug"], format!("pb{u}"));

    let v = call(&format!("nobody {u}")).await;
    assert_eq!(v["found"], false);
    assert_eq!(v["nickname"], format!("nobody {u}"));

    let v = call("").await;
    assert_eq!(v["found"], false);
}
