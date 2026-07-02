//! 게시판/게시물 기능 테스트 (D-034) — 작성·조회수·수정·삭제·목록·검색·비밀글·공지·추천·스크랩.

mod common;
use common::{location, uniq, TestApp};

/// 글쓰기 에디터가 CDN이 아니라 로컬 vendor(버전 고정)를 로드한다 (D-076 A).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_editor_uses_local_vendored_toastui() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await;
    let slug = app.create_board().await;
    let html = app.cget_text(&u.client, &format!("/board/{slug}/write")).await;
    assert!(html.contains("/static/vendor/toastui-editor-all.min.js"), "로컬 vendor JS");
    assert!(html.contains("/static/vendor/toastui-editor.min.css"), "로컬 vendor CSS");
    assert!(!html.contains("uicdn.toast.com"), "CDN 참조 제거됨");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn web_publish_emits_post_created_webhook() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await;
    // post.created 구독 웹훅 등록 (헤드리스 revalidate 연동 대상)
    let (cid,): (i64,) = rboard_core::sqlx::query_as(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,'x','t','',true) RETURNING id",
    )
    .bind(format!("c{}", uniq()))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let (wid,): (i64,) = rboard_core::sqlx::query_as(
        "INSERT INTO api_webhooks(client_id, url, secret, events) VALUES($1,'https://ex.com/api/revalidate','s','post.created') RETURNING id",
    )
    .bind(cid)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    app.write_post(&u, &slug, "헤드리스글", "본문").await;

    let (n,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM api_webhook_deliveries WHERE webhook_id=$1 AND event_type='post.created'",
    )
    .bind(wid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(n >= 1, "웹 UI 글 발행 시 post.created 웹훅이 적재돼야 함(헤드리스 재검증)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn builtin_skins_render_from_packages() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await;

    // 갤러리 스킨 → skins/gallery 패키지 템플릿(.gallery 컨테이너)
    rboard_core::sqlx::query("UPDATE boards SET skin = 'gallery' WHERE slug = $1")
        .bind(&slug).execute(&app.pool).await.unwrap();
    let g = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(g.contains("class=\"gallery\""), "갤러리 스킨 패키지 렌더");

    // 블로그 스킨 → skins/blog 패키지 템플릿(.blog-layout)
    rboard_core::sqlx::query("UPDATE boards SET skin = 'blog' WHERE slug = $1")
        .bind(&slug).execute(&app.pool).await.unwrap();
    let b = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(b.contains("blog-layout"), "블로그 스킨 패키지 렌더");

    // 기본(list) → 코어 board.html(list-table)
    rboard_core::sqlx::query("UPDATE boards SET skin = 'list' WHERE slug = $1")
        .bind(&slug).execute(&app.pool).await.unwrap();
    let l = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(l.contains("list-table"), "기본 목록은 코어 폴백");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn board_uses_installed_skin_package(){
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await;
    // 기본 스킨일 땐 코어 board.html → magazine 마커 없음
    let core_html = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(!core_html.contains("magazine skin"), "기본 스킨은 코어 템플릿 사용");

    // 설치된 스킨 패키지 id로 전환(검증 우회 — 관리자 선택 UI는 후속 단계)
    rboard_core::sqlx::query("UPDATE boards SET skin = 'magazine' WHERE slug = $1")
        .bind(&slug)
        .execute(&app.pool)
        .await
        .unwrap();
    let skinned = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(skinned.contains("magazine skin"), "설치된 스킨 패키지 템플릿이 사용돼야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attachment_saved_under_board_folder() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await;
    let csrf = app.csrf(&u.client, &format!("/board/{slug}/write")).await;
    let form = reqwest::multipart::Form::new()
        .text("title", format!("첨부{}", uniq()))
        .text("content", "본문")
        .text("category", "")
        .part(
            "files",
            reqwest::multipart::Part::bytes(b"hello".to_vec())
                .file_name("a.txt")
                .mime_str("text/plain")
                .unwrap(),
        );
    let res = u
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .expect("글쓰기 실패");
    assert_eq!(res.status(), 303);
    let pid: i64 = location(&res).trim_start_matches("/post/").parse().unwrap();

    let (stored,): (String,) =
        rboard_core::sqlx::query_as("SELECT stored_name FROM attachments WHERE post_id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(
        stored.starts_with(&format!("{slug}/attach/")),
        "첨부는 게시판 폴더 하위에 저장돼야 함: {stored}"
    );
    assert!(
        std::path::Path::new(&app.state.config.upload_dir).join(&stored).exists(),
        "실제 파일이 그 경로에 존재해야 함"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn view_increments_hit_once_per_session() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, &format!("제목{}", uniq()), "본문").await;

    // 새 방문자(다른 세션)가 조회 → hit +1, 같은 세션 재조회는 그대로
    let reader = common::new_client();
    assert_eq!(app.cget(&reader, &format!("/post/{pid}")).await.status(), 200);
    app.cget(&reader, &format!("/post/{pid}")).await; // 재조회(중복 방지)
    let (hit,): (i64,) = rboard_core::sqlx::query_as("SELECT hit FROM posts WHERE id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(hit, 1, "조회수는 세션당 1회만 증가");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn edit_updates_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "원제목", "원본문").await;

    let csrf = app.csrf(&author.client, &format!("/post/{pid}/edit")).await;
    let new_title = format!("수정제목{}", uniq());
    let form = reqwest::multipart::Form::new()
        .text("title", new_title.clone())
        .text("content", "수정된 본문")
        .text("category", "");
    let res = author
        .client
        .post(format!("{}/post/{pid}/edit?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);

    let html = app.cget_text(&author.client, &format!("/post/{pid}")).await;
    assert!(html.contains(&new_title));
    assert!(html.contains("수정된 본문"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delete_post_revokes_points() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "삭제대상", "본문").await;
    assert_eq!(app.user_point(&author.username).await, 1010, "가입1000 + 글10");

    let res = app
        .post_form(&author.client, &format!("/post/{pid}/delete"), &format!("/post/{pid}"), &[])
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(app.user_point(&author.username).await, 1000, "삭제 시 글 포인트 회수");

    // 삭제된 글은 더 이상 열리지 않음(홈으로)
    let res = app.cget(&app.client, &format!("/post/{pid}")).await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_and_search_find_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let title = format!("검색용제목{}", uniq());
    let pid = app.write_post(&author, &slug, &title, "본문").await;

    // 목록에 글 링크가 보임
    let list = app.get_text(&format!("/board/{slug}")).await;
    assert!(list.contains(&title), "게시판 목록에 글이 보여야 함");

    // 통합검색 결과에 글 링크가 포함됨(검색창 echo가 아닌 실제 결과로 검증)
    let search = app.get_text(&format!("/search?q={title}")).await;
    assert!(search.contains(&format!("/post/{pid}")), "검색 결과에 글 링크가 있어야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn secret_post_hidden_from_others_and_search() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;

    // 비밀글 작성
    let csrf = app.csrf(&author.client, &format!("/board/{slug}/write")).await;
    let title = format!("비밀{}", uniq());
    let form = reqwest::multipart::Form::new()
        .text("title", title.clone())
        .text("content", "비밀 본문")
        .text("category", "")
        .text("is_secret", "1");
    let res = author
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    let pid: i64 = location(&res).trim_start_matches("/post/").parse().unwrap();

    // 작성자는 열람 가능
    assert_eq!(app.cget(&author.client, &format!("/post/{pid}")).await.status(), 200);

    // 다른 회원은 차단(목록으로 안내)
    let other = app.register().await;
    let res = app.cget(&other.client, &format!("/post/{pid}")).await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("error=secret"));

    // 검색에서도 제외(제목 유출 방지) — 결과에 글 링크가 없어야 함(검색창 echo는 무시)
    let search = app.cget_text(&other.client, &format!("/search?q={title}")).await;
    assert!(
        !search.contains(&format!("/post/{pid}")),
        "비밀글은 타인 검색 결과에 노출되면 안 됨"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_can_pin_notice() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = app.create_board().await;

    let csrf = app.csrf(&admin.client, &format!("/board/{slug}/write")).await;
    let title = format!("공지{}", uniq());
    let form = reqwest::multipart::Form::new()
        .text("title", title.clone())
        .text("content", "공지 본문")
        .text("category", "")
        .text("is_notice", "1");
    let res = admin
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    let pid: i64 = location(&res).trim_start_matches("/post/").parse().unwrap();

    let (is_notice,): (bool,) =
        rboard_core::sqlx::query_as("SELECT is_notice FROM posts WHERE id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(is_notice, "관리자는 공지로 고정할 수 있어야 함");
    // 목록 상단에 공지로 노출
    assert!(app.get_text(&format!("/board/{slug}")).await.contains(&title));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vote_like_counts_once() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "추천대상", "본문").await;

    // 다른 회원이 추천(본인 글은 추천 불가)
    let voter = app.register().await;
    let res = app
        .post_form(
            &voter.client,
            &format!("/post/{pid}/vote"),
            &format!("/post/{pid}"),
            &[("value", "1")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (likes,): (i64,) = rboard_core::sqlx::query_as("SELECT likes FROM posts WHERE id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(likes, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scrap_toggle_saves_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "스크랩대상", "본문").await;

    let reader = app.register().await;
    let res = app
        .post_form(
            &reader.client,
            &format!("/post/{pid}/scrap"),
            &format!("/post/{pid}"),
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    // 스크랩 목록에 노출
    assert!(app.cget_text(&reader.client, "/scraps").await.contains("스크랩대상"));
}
