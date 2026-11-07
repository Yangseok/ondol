//! 글 운영 화면 `/admin/posts` (D-287) — 공개 화면에서 옮겨 온 이동·복사·공지와 담당자 스코프.
//!
//! 권한·대상 판정 자체는 `domain::board_admin`·`application::post_bulk` 단위 테스트가 지킨다.
//! 여기서는 **배선**을 지킨다: 가드·내비·실제 SQL·파일 복사, 그리고 제거된 공개 경로.

mod common;

use common::{location, uniq, TestApp, User};

/// 게시판 하나를 만들고 (slug, id).
async fn board(app: &TestApp) -> (String, i64) {
    let slug = app.create_board().await;
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    (slug, id)
}

async fn assign_manager(app: &TestApp, board_id: i64, user: &User) {
    let uid = app.user_id(&user.username).await;
    ondol_core::sqlx::query("INSERT INTO board_managers (board_id, user_id) VALUES ($1, $2)")
        .bind(board_id)
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
}

async fn make_internal(app: &TestApp, board_id: i64, cap: &str) {
    ondol_core::sqlx::query("UPDATE boards SET audience = 'staff', staff_cap = $1 WHERE id = $2")
        .bind(cap)
        .bind(board_id)
        .execute(&app.pool)
        .await
        .unwrap();
}

async fn bulk(app: &TestApp, u: &User, fields: &[(&str, &str)]) -> reqwest::Response {
    app.post_form(&u.client, "/admin/posts", "/admin/posts", fields).await
}

async fn board_of(app: &TestApp, post_id: i64) -> i64 {
    let (b,): (i64,) = ondol_core::sqlx::query_as("SELECT board_id FROM posts WHERE id = $1")
        .bind(post_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    b
}

async fn notice_of(app: &TestApp, post_id: i64) -> bool {
    let (b,): (bool,) = ondol_core::sqlx::query_as("SELECT is_notice FROM posts WHERE id = $1")
        .bind(post_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    b
}

async fn count_titled(app: &TestApp, title: &str) -> i64 {
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE title = $1")
        .bind(title)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    n
}

/// 답변글 작성 (D-022) — post_id 반환.
async fn write_reply(app: &TestApp, u: &User, slug: &str, parent: i64, title: &str) -> i64 {
    let csrf = app.csrf(&u.client, &format!("/board/{slug}/write")).await;
    let form = reqwest::multipart::Form::new()
        .text("title", title.to_string())
        .text("content", "답변 본문")
        .text("category", "")
        .text("reply_to", parent.to_string());
    let res = u
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    location(&res).trim_start_matches("/post/").parse().unwrap()
}

/// 글 수정 폼을 그대로 제출한다 — 공지 필드가 폼에 없는 상태의 저장 경로.
async fn edit_post(app: &TestApp, u: &User, id: i64) {
    let csrf = app.csrf(&u.client, &format!("/post/{id}/edit")).await;
    let form = reqwest::multipart::Form::new()
        .text("title", format!("수정{}", uniq()))
        .text("content", "수정 본문")
        .text("category", "");
    let res = u
        .client
        .post(format!("{}/post/{id}/edit?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), format!("/post/{id}"), "수정이 성공해야 검증이 의미가 있다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delegate_enters_admin_and_sees_only_assigned_boards() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let (mine, mine_id) = board(&app).await;
    let (other, other_id) = board(&app).await;
    let own_title = format!("담당글{}", uniq());
    let other_title = format!("남의글{}", uniq());
    app.write_post(&author, &mine, &own_title, "본문").await;
    app.write_post(&author, &other, &other_title, "본문").await;
    let mgr = app.register().await;
    assign_manager(&app, mine_id, &mgr).await;

    // 진입: 관리 권한(caps)이 없어도 /admin 과 내비의 글관리가 열려야 한다.
    let dash = app.cget(&mgr.client, "/admin").await;
    assert_eq!(dash.status(), 200, "담당자는 /admin 에 들어온다");
    let dash = dash.text().await.unwrap();
    assert!(dash.contains(r#"href="/admin/posts""#), "내비에 글관리 링크");
    assert!(!dash.contains(r#"href="/admin/boards""#), "게시판 설정은 담당자 메뉴가 아니다");
    assert!(app.cget_text(&mgr.client, "/").await.contains(r#"href="/admin""#), "공개 헤더에 입구");

    let list = app.cget_text(&mgr.client, "/admin/posts").await;
    assert!(list.contains(&own_title), "담당 게시판 글은 보인다");
    assert!(!list.contains(&other_title), "남의 게시판 글은 안 보인다");
    assert!(!list.contains(&format!(r#"value="{other_id}""#)), "남의 게시판은 선택지에도 없다");

    // 주소창으로 남의 게시판을 지정해도 범위를 벗어나지 않는다.
    let forced = app.cget_text(&mgr.client, &format!("/admin/posts?board_id={other_id}")).await;
    assert!(!forced.contains(&other_title));

    // 담당자에게 다른 관리 화면이 함께 열리면 안 된다 (Staff 를 넓히지 않은 이유).
    let res = app.cget(&mgr.client, "/admin/boards").await;
    assert_eq!(res.status(), 303);
    let res = app.cget(&mgr.client, "/admin/visitors").await;
    assert_eq!(res.status(), 303);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plain_member_and_unrelated_staff_are_kept_out() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let (slug, _) = board(&app).await;
    let pid = app.write_post(&author, &slug, &format!("글{}", uniq()), "본문").await;
    let id = pid.to_string();

    let member = app.register().await;
    let shop = app.register().await;
    app.grant_caps(&shop.username, &["shop"]).await;
    for u in [&member, &shop] {
        assert_eq!(app.cget(&u.client, "/admin/posts").await.status(), 303);
        // CSRF 토큰은 관리 화면이 아니라 공개 폼에서 얻는다 — 가드가 막는지를 보려는 것이다.
        app.post_form(&u.client, "/admin/posts", &format!("/post/{pid}"), &[("ids", id.as_str()), ("action", "delete")])
            .await;
        let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
        assert_eq!(n, 1, "권한 없는 일괄 삭제는 효력이 없다");
    }
    assert_eq!(app.cget(&member.client, "/admin").await.status(), 303, "일반 회원은 /admin 불가");
    assert_eq!(app.cget(&shop.client, "/admin").await.status(), 200, "기존 스태프 진입은 그대로");
    assert!(
        !app.cget_text(&shop.client, "/admin").await.contains(r#"href="/admin/posts""#),
        "쓸 수 없는 메뉴는 보이지 않는다 (D-048)"
    );
}

/// 폼 조작: 담당자가 남의 게시판 글 id 를 섞어 보내면 그 글만 빠진다 — 네 가지 처리 모두.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forged_ids_of_other_boards_are_ignored() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let (mine, mine_id) = board(&app).await;
    let (_, mine2_id) = board(&app).await;
    let (other, other_id) = board(&app).await;
    let mgr = app.register().await;
    assign_manager(&app, mine_id, &mgr).await;
    assign_manager(&app, mine2_id, &mgr).await;

    let foreign_title = format!("남의글{}", uniq());
    let foreign = app.write_post(&author, &other, &foreign_title, "본문").await;
    let own = app.write_post(&author, &mine, &format!("담당글{}", uniq()), "본문").await;
    let (f, o, t) = (foreign.to_string(), own.to_string(), mine2_id.to_string());

    let res = bulk(&app, &mgr, &[("ids", &f), ("ids", &o), ("action", "notice_on")]).await;
    assert!(location(&res).contains("done=1&skipped=1"), "{}", location(&res));
    assert!(notice_of(&app, own).await);
    assert!(!notice_of(&app, foreign).await, "남의 글 공지 지정 금지");

    bulk(&app, &mgr, &[("ids", &f), ("action", "copy"), ("target_board_id", &t)]).await;
    assert_eq!(count_titled(&app, &foreign_title).await, 1, "남의 글 복사 금지");

    bulk(&app, &mgr, &[("ids", &f), ("action", "move"), ("target_board_id", &t)]).await;
    assert_eq!(board_of(&app, foreign).await, other_id, "남의 글 이동 금지");

    bulk(&app, &mgr, &[("ids", &f), ("action", "delete")]).await;
    assert_eq!(count_titled(&app, &foreign_title).await, 1, "남의 글 삭제 금지");
}

/// 대상 게시판도 운영 범위 안이어야 한다 — 예전엔 "들어갈 수 있는 게시판"이면 충분했다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delegate_cannot_target_a_board_it_does_not_manage() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let (mine, mine_id) = board(&app).await;
    let (_, other_id) = board(&app).await;
    let mgr = app.register().await;
    assign_manager(&app, mine_id, &mgr).await;

    let title = format!("글{}", uniq());
    let pid = app.write_post(&author, &mine, &title, "본문").await;
    let (id, target) = (pid.to_string(), other_id.to_string());

    let res = bulk(&app, &mgr, &[("ids", &id), ("action", "move"), ("target_board_id", &target)]).await;
    assert!(location(&res).contains("err=target"));
    assert_eq!(board_of(&app, pid).await, mine_id);

    let res = bulk(&app, &mgr, &[("ids", &id), ("action", "copy"), ("target_board_id", &target)]).await;
    assert!(location(&res).contains("err=target"));
    assert_eq!(count_titled(&app, &title).await, 1);

    // 대상 미선택도 같은 거부다.
    let res = bulk(&app, &mgr, &[("ids", &id), ("action", "move"), ("target_board_id", "")]).await;
    assert!(location(&res).contains("err=target"));
}

/// action 이 없는 제출은 아무 일도 하지 않는다 — 옛 폼처럼 삭제로 읽히면 안 된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_action_does_nothing() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, _) = board(&app).await;
    let title = format!("글{}", uniq());
    let pid = app.write_post(&admin, &slug, &title, "본문").await;
    let id = pid.to_string();
    let res = bulk(&app, &admin, &[("ids", &id)]).await;
    assert!(location(&res).contains("err=action"));
    assert_eq!(count_titled(&app, &title).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bulk_delete_removes_selected_posts_and_records_moderation() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let (slug, bid) = board(&app).await;
    let mgr = app.register().await;
    assign_manager(&app, bid, &mgr).await;
    let title = format!("글{}", uniq());
    let pid = app.write_post(&author, &slug, &title, "본문").await;
    let id = pid.to_string();

    let res = bulk(&app, &mgr, &[("ids", &id), ("action", "delete"), ("board_id", &bid.to_string())]).await;
    assert_eq!(location(&res), format!("/admin/posts?board_id={bid}&done=1&skipped=0"));
    assert_eq!(count_titled(&app, &title).await, 0);
    let (n,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM moderation_events WHERE target_id = $1 AND actor_id = $2",
    )
    .bind(pid)
    .bind(app.user_id(&mgr.username).await)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n, 1, "관리자 삭제 라벨(D-136)은 담당자 삭제에도 남는다");
}

/// 이동은 스레드 단위 + 카테고리 초기화 (D-022) — 답변글 하나만 골라도 원글부터 통째로.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn move_takes_the_whole_thread_and_clears_category() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (from, from_id) = board(&app).await;
    let (_, to_id) = board(&app).await;
    let root = app.write_post(&admin, &from, &format!("원글{}", uniq()), "본문").await;
    let reply = write_reply(&app, &admin, &from, root, &format!("답글{}", uniq())).await;
    let reply2 = write_reply(&app, &admin, &from, reply, &format!("답답글{}", uniq())).await;
    let bystander = app.write_post(&admin, &from, &format!("곁글{}", uniq()), "본문").await;
    ondol_core::sqlx::query("UPDATE posts SET category = '잡담' WHERE id = ANY($1)")
        .bind(vec![root, reply, reply2])
        .execute(&app.pool)
        .await
        .unwrap();

    let (id, target) = (reply2.to_string(), to_id.to_string());
    let res = bulk(&app, &admin, &[("ids", &id), ("action", "move"), ("target_board_id", &target)]).await;
    assert!(location(&res).contains("done=1"), "{}", location(&res));
    for p in [root, reply, reply2] {
        assert_eq!(board_of(&app, p).await, to_id, "스레드 전체가 옮겨 간다");
    }
    assert_eq!(board_of(&app, bystander).await, from_id, "다른 글은 그대로");
    let (cats,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id = ANY($1) AND category = ''")
            .bind(vec![root, reply, reply2])
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cats, 3, "카테고리는 게시판마다 다르므로 초기화");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn move_to_the_same_board_keeps_the_category() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, bid) = board(&app).await;
    let pid = app.write_post(&admin, &slug, &format!("글{}", uniq()), "본문").await;
    ondol_core::sqlx::query("UPDATE posts SET category = '잡담' WHERE id = $1")
        .bind(pid)
        .execute(&app.pool)
        .await
        .unwrap();
    let (id, target) = (pid.to_string(), bid.to_string());
    let res = bulk(&app, &admin, &[("ids", &id), ("action", "move"), ("target_board_id", &target)]).await;
    assert!(location(&res).contains("done=0&skipped=1"));
    let (cat,): (String,) = ondol_core::sqlx::query_as("SELECT category FROM posts WHERE id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cat, "잡담");
}

/// 복사의 의미는 공개 화면 시절 그대로: 첨부는 대상 폴더로 물리 복사, 카테고리는 비움,
/// 비밀글·작성자 유지, 공지·답변 관계는 따라가지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_duplicates_attachments_independently() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (from, from_id) = board(&app).await;
    let (to, to_id) = board(&app).await;

    let title = format!("복사원본{}", uniq());
    let csrf = app.csrf(&admin.client, &format!("/board/{from}/write")).await;
    let part = reqwest::multipart::Part::bytes(b"hello attachment".to_vec()).file_name("note.txt");
    let form = reqwest::multipart::Form::new()
        .text("title", title.clone())
        .text("content", "본문")
        .text("category", "")
        .text("is_secret", "1")
        .part("files", part);
    let res = admin
        .client
        .post(format!("{}/board/{from}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    let pid: i64 = location(&res).trim_start_matches("/post/").parse().unwrap();
    ondol_core::sqlx::query("UPDATE posts SET category = '잡담', is_notice = TRUE WHERE id = $1")
        .bind(pid)
        .execute(&app.pool)
        .await
        .unwrap();

    let (id, target) = (pid.to_string(), to_id.to_string());
    let res = bulk(&app, &admin, &[("ids", &id), ("action", "copy"), ("target_board_id", &target)]).await;
    assert!(location(&res).contains("done=1&skipped=0"), "{}", location(&res));

    let (copy_id, category, is_secret, is_notice, user_id): (i64, String, bool, bool, Option<i64>) =
        ondol_core::sqlx::query_as(
            "SELECT id, category, is_secret, is_notice, user_id FROM posts WHERE title = $1 AND board_id = $2",
        )
        .bind(&title)
        .bind(to_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(category, "");
    assert!(is_secret, "비밀글은 비밀글로 복사");
    assert!(!is_notice, "공지는 따라가지 않는다");
    assert_eq!(user_id, Some(app.user_id(&admin.username).await));
    assert_eq!(board_of(&app, pid).await, from_id, "원본은 제자리");

    let (filename, stored): (String, String) =
        ondol_core::sqlx::query_as("SELECT filename, stored_name FROM attachments WHERE post_id = $1")
            .bind(copy_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    let (orig,): (String,) = ondol_core::sqlx::query_as("SELECT stored_name FROM attachments WHERE post_id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(filename, "note.txt");
    assert_ne!(stored, orig, "원본/사본은 독립 삭제가 가능해야 한다");
    assert!(stored.starts_with(&format!("{to}/attach/")), "사본은 대상 게시판 폴더로 (D-065): {stored}");
    assert!(stored.ends_with(".txt"));
    assert_eq!(app.cget(&admin.client, &format!("/uploads/{stored}")).await.status(), 200, "파일이 실제로 있다");
}

/// 체크박스 한 번에 남의 초안이 공개되면 안 된다 — 사본은 발행 상태로 생기기 때문이다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_skips_drafts() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, bid) = board(&app).await;
    let title = format!("초안{}", uniq());
    let pid = app.write_post(&admin, &slug, &title, "본문").await;
    ondol_core::sqlx::query("UPDATE posts SET is_draft = TRUE WHERE id = $1")
        .bind(pid)
        .execute(&app.pool)
        .await
        .unwrap();
    let (id, target) = (pid.to_string(), bid.to_string());
    let res = bulk(&app, &admin, &[("ids", &id), ("action", "copy"), ("target_board_id", &target)]).await;
    assert!(location(&res).contains("done=0&skipped=1"), "{}", location(&res));
    assert_eq!(count_titled(&app, &title).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn notice_toggles_and_list_shows_notice_and_board() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, bid) = board(&app).await;
    let name = format!("표시게시판{}", uniq());
    ondol_core::sqlx::query("UPDATE boards SET name = $1 WHERE id = $2")
        .bind(&name)
        .bind(bid)
        .execute(&app.pool)
        .await
        .unwrap();
    let root = app.write_post(&admin, &slug, &format!("원글{}", uniq()), "본문").await;
    let reply = write_reply(&app, &admin, &slug, root, &format!("답글{}", uniq())).await;
    let (r, p) = (root.to_string(), reply.to_string());

    let res = bulk(&app, &admin, &[("ids", &r), ("ids", &p), ("action", "notice_on")]).await;
    assert!(location(&res).contains("done=1&skipped=1"), "답변글은 공지 불가 (D-020)");
    assert!(notice_of(&app, root).await);
    assert!(!notice_of(&app, reply).await);

    let page = app.cget_text(&admin.client, &format!("/admin/posts?board_id={bid}")).await;
    assert!(page.contains(r#"<span class="badge">"#), "공지 표시");
    assert!(page.matches(&name).count() >= 2, "선택지와 소속 게시판 칸");

    bulk(&app, &admin, &[("ids", &r), ("action", "notice_off")]).await;
    assert!(!notice_of(&app, root).await);
}

/// 폼에서 공지 체크박스가 사라져도 글 수정이 공지를 끄면 안 된다.
/// 예전 저장 경로는 `can_notice ? 폼값 : 기존값` 이라 관리자가 수정하면 false 가 저장된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editing_keeps_the_notice_flag() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let admin = app.register_admin().await;
    let (slug, bid) = board(&app).await;
    let mgr = app.register().await;
    assign_manager(&app, bid, &mgr).await;
    let pid = app.write_post(&author, &slug, &format!("글{}", uniq()), "본문").await;
    let id = pid.to_string();
    bulk(&app, &admin, &[("ids", &id), ("action", "notice_on")]).await;

    for u in [&admin, &mgr, &author] {
        edit_post(&app, u, pid).await;
        assert!(notice_of(&app, pid).await, "수정 후에도 공지 유지 ({})", u.username);
    }
}

/// 공개 화면에서 운영 기능이 사라졌다 — 폼·체크박스·라우트.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_surfaces_no_longer_offer_board_management() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, bid) = board(&app).await;
    let (_, other) = board(&app).await;
    let pid = app.write_post(&admin, &slug, &format!("글{}", uniq()), "본문").await;

    let view = app.cget_text(&admin.client, &format!("/post/{pid}")).await;
    assert!(!view.contains("/move"), "글보기에 이동 폼 없음");
    assert!(!view.contains("/copy"), "글보기에 복사 폼 없음");
    assert!(view.contains(&format!("/admin/posts?board_id={bid}")), "관리 화면 입구는 남는다");

    for path in [format!("/board/{slug}/write"), format!("/post/{pid}/edit")] {
        assert!(!app.cget_text(&admin.client, &path).await.contains("is_notice"), "{path} 공지 체크박스 없음");
    }

    let target = other.to_string();
    for action in ["move", "copy"] {
        let res = app
            .post_form(&admin.client, &format!("/post/{pid}/{action}"), &format!("/post/{pid}"), &[("board_id", target.as_str())])
            .await;
        assert_eq!(res.status(), 404, "/post/{{id}}/{action} 라우트는 제거됐다");
    }
    assert_eq!(board_of(&app, pid).await, bid);
}

/// 담당자 지정은 audience(D-246)를 넘지 못한다 — 공개 경로가 막은 게시판은 운영 화면에도 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn internal_boards_stay_gated_on_the_desk() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, bid) = board(&app).await;
    let title = format!("내부글{}", uniq());
    let pid = app.write_post(&admin, &slug, &title, "본문").await;
    make_internal(&app, bid, "inquiries").await;
    let id = pid.to_string();

    // 내부 게시판의 담당자로만 지정된 일반 회원: 운영할 게시판이 없으므로 입구도 없다.
    let delegate = app.register().await;
    assign_manager(&app, bid, &delegate).await;
    assert_eq!(app.cget(&delegate.client, "/admin").await.status(), 303);
    assert_eq!(app.cget(&delegate.client, "/admin/posts").await.status(), 303);

    // boards 권한자라도 staff_cap 없으면 그 게시판은 범위 밖이다.
    let boards_staff = app.register().await;
    app.grant_caps(&boards_staff.username, &["boards"]).await;
    let page = app.cget_text(&boards_staff.client, "/admin/posts").await;
    assert!(!page.contains(&title));
    let res = bulk(&app, &boards_staff, &[("ids", &id), ("action", "delete")]).await;
    assert!(location(&res).contains("done=0&skipped=1"), "{}", location(&res));
    assert_eq!(count_titled(&app, &title).await, 1);

    // 대상으로도 못 쓴다.
    let (other, _) = board(&app).await;
    let src = app.write_post(&admin, &other, &format!("공개글{}", uniq()), "본문").await;
    let (s, t) = (src.to_string(), bid.to_string());
    let res = bulk(&app, &boards_staff, &[("ids", &s), ("action", "move"), ("target_board_id", &t)]).await;
    assert!(location(&res).contains("err=target"), "{}", location(&res));

    // 입장 권한까지 가지면 운영 대상이다.
    app.grant_caps(&boards_staff.username, &["boards", "inquiries"]).await;
    assert!(app.cget_text(&boards_staff.client, "/admin/posts").await.contains(&title));
}

// ───────────── 글 상세 관리 화면 (D-292) ─────────────

/// 목록의 제목은 관리자 상세로, 새 창 아이콘은 공개 글로 간다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_title_opens_admin_detail_and_icon_opens_public_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, bid) = board(&app).await;
    let title = format!("상세{}", uniq());
    let id = app.write_post(&admin, &slug, &title, "<p>본문내용</p>").await;
    let list = app.cget_text(&admin.client, &format!("/admin/posts?board_id={bid}")).await;
    assert!(list.contains(&format!(r#"href="/admin/posts/{id}""#)), "제목 → 관리자 상세");
    assert!(list.contains(&format!(r#"href="/post/{id}" target="_blank""#)), "아이콘 → 새 창 공개 글");

    let detail = app.cget_text(&admin.client, &format!("/admin/posts/{id}")).await;
    assert!(detail.contains(&title) && detail.contains("본문내용"));
    assert!(detail.contains(&format!(r#"name="detail" value="{id}""#)), "개별 처리 폼");
}

/// 상세에서 한 글만 처리하면 상세로 돌아오고, 삭제하면 목록으로 간다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn single_post_actions_return_to_the_detail() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, bid) = board(&app).await;
    let id = app.write_post(&admin, &slug, &format!("개별{}", uniq()), "본문").await;
    let (sid, b) = (id.to_string(), bid.to_string());
    let page = format!("/admin/posts/{id}");
    let res = app
        .post_form(&admin.client, "/admin/posts", &page, &[("ids", &sid), ("action", "notice_on"), ("detail", &sid), ("board_id", &b)])
        .await;
    assert_eq!(location(&res), format!("/admin/posts/{id}?done=1&skipped=0"));
    let (notice,): (bool,) = ondol_core::sqlx::query_as("SELECT is_notice FROM posts WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(notice);

    let res = app
        .post_form(&admin.client, "/admin/posts", &page, &[("ids", &sid), ("action", "delete"), ("detail", &sid), ("board_id", &b)])
        .await;
    assert!(location(&res).starts_with(&format!("/admin/posts?board_id={bid}&done=1")), "{}", location(&res));
}

/// 운영 범위 밖의 글 상세는 목록으로 돌려보낸다 — 담당 게시판이 아닌 글은 없는 것으로 본다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn detail_outside_the_desk_is_refused() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, _) = board(&app).await;
    let (_, other_bid) = board(&app).await;
    let id = app.write_post(&admin, &slug, &format!("범위{}", uniq()), "본문").await;
    let mgr = app.register().await;
    assign_manager(&app, other_bid, &mgr).await;
    let res = app.cget(&mgr.client, &format!("/admin/posts/{id}")).await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/admin/posts");
}

/// 상세의 수정 버튼은 관리자 수정 화면으로 가고, 저장하면 관리자 상세로 돌아온다 (D-293).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_edit_stays_inside_the_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, _) = board(&app).await;
    let id = app.write_post(&admin, &slug, &format!("수정전{}", uniq()), "<p>전</p>").await;

    let detail = app.cget_text(&admin.client, &format!("/admin/posts/{id}")).await;
    assert!(detail.contains(&format!(r#"href="/admin/posts/{id}/edit""#)));
    let form = app.cget_text(&admin.client, &format!("/admin/posts/{id}/edit")).await;
    assert!(form.contains(&format!("/post/{id}/edit?csrf_token=")) && form.contains("&back=admin"), "저장은 같은 수정 경로 + back=admin");
    assert!(form.contains(&format!(r#"href="/admin/posts/{id}" class="btn""#)), "취소는 관리자 상세로");

    let csrf = common::extract_csrf(&form);
    let title = format!("수정후{}", uniq());
    let body = reqwest::multipart::Form::new()
        .text("title", title.clone())
        .text("content", "<p>후</p>")
        .text("category", "");
    let res = admin
        .client
        .post(app.url(&format!("/post/{id}/edit?csrf_token={csrf}&back=admin")))
        .multipart(body)
        .send()
        .await
        .unwrap();
    assert_eq!(location(&res), format!("/admin/posts/{id}?saved=1"));
    assert_eq!(count_titled(&app, &title).await, 1);
}

/// 운영 범위 밖의 글은 관리자 수정 화면도 열리지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_edit_outside_the_desk_is_refused() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, _) = board(&app).await;
    let (_, other_bid) = board(&app).await;
    let id = app.write_post(&admin, &slug, &format!("범위{}", uniq()), "본문").await;
    let mgr = app.register().await;
    assign_manager(&app, other_bid, &mgr).await;
    assert_eq!(location(&app.cget(&mgr.client, &format!("/admin/posts/{id}/edit")).await), "/admin/posts");
}

/// 태그 칸이 없는 게시판(블로그형이 아닌 스킨)에서 글을 고쳐도 태그가 지워지지 않는다 (D-293).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editing_without_a_tag_field_keeps_the_tags() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (slug, _) = board(&app).await;
    let id = app.write_post(&admin, &slug, &format!("태그{}", uniq()), "<p>본문</p>").await;
    ondol_core::sqlx::query("INSERT INTO post_tags(post_id, tag) VALUES ($1, 'rust'), ($1, 'axum')")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();
    let csrf = app.csrf(&admin.client, &format!("/admin/posts/{id}/edit")).await;
    let body = reqwest::multipart::Form::new().text("title", "고친 제목").text("content", "<p>고침</p>").text("category", "");
    let res = admin
        .client
        .post(app.url(&format!("/post/{id}/edit?csrf_token={csrf}&back=admin")))
        .multipart(body)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM post_tags WHERE post_id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 2, "폼에 없던 태그는 그대로");
}
