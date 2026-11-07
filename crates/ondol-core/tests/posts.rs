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
    let (cid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO api_clients(client_id, secret_hash, name, scopes, is_active) VALUES($1,'x','t','',true) RETURNING id",
    )
    .bind(format!("c{}", uniq()))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let (wid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO api_webhooks(client_id, url, secret, events) VALUES($1,'https://ex.com/api/revalidate','s','post.created') RETURNING id",
    )
    .bind(cid)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    app.write_post(&u, &slug, "헤드리스글", "본문").await;

    let (n,): (i64,) = ondol_core::sqlx::query_as(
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
    ondol_core::sqlx::query("UPDATE boards SET skin = 'gallery' WHERE slug = $1")
        .bind(&slug).execute(&app.pool).await.unwrap();
    let g = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(g.contains("class=\"gallery\""), "갤러리 스킨 패키지 렌더");

    // 블로그 스킨 → skins/blog 패키지 템플릿(.blog-layout)
    ondol_core::sqlx::query("UPDATE boards SET skin = 'blog' WHERE slug = $1")
        .bind(&slug).execute(&app.pool).await.unwrap();
    let b = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(b.contains("blog-layout"), "블로그 스킨 패키지 렌더");

    // 기본(list) → 코어 board.html(list-table)
    ondol_core::sqlx::query("UPDATE boards SET skin = 'list' WHERE slug = $1")
        .bind(&slug).execute(&app.pool).await.unwrap();
    let l = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(l.contains("list-table"), "기본 목록은 코어 폴백");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn board_uses_installed_skin_package(){
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await;
    // 어느 템플릿이 쓰였는지는 구조로 판정한다 — 코어는 표(list-table), 스킨은 카드 격자(card-grid).
    // 예전엔 화면에 찍히던 "magazine skin" 개발용 문구를 근거로 삼아, 그걸 지우자 깨졌다 (D-245).
    let core_html = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(core_html.contains("list-table"), "기본 스킨은 코어 템플릿 사용");
    assert!(!core_html.contains("card-grid"), "코어 템플릿에는 스킨의 카드 격자가 없다");

    // 설치된 스킨 패키지 id로 전환(검증 우회 — 관리자 선택 UI는 후속 단계)
    ondol_core::sqlx::query("UPDATE boards SET skin = 'magazine' WHERE slug = $1")
        .bind(&slug)
        .execute(&app.pool)
        .await
        .unwrap();
    let skinned = app.cget_text(&u.client, &format!("/board/{slug}")).await;
    assert!(skinned.contains("card-grid"), "설치된 스킨 패키지 템플릿이 사용돼야 함");
    assert!(!skinned.contains("list-table"), "스킨이 코어 목록을 대체해야 함");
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
        ondol_core::sqlx::query_as("SELECT stored_name FROM attachments WHERE post_id = $1")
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
    let (hit,): (i64,) = ondol_core::sqlx::query_as("SELECT hit FROM posts WHERE id = $1")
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

/// 공지 지정은 `/admin/posts` 로 옮겼다 (D-287) — 글쓰기 폼 값은 관리자가 보내도 무시된다.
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

    let is_notice = || async {
        let (v,): (bool,) = ondol_core::sqlx::query_as("SELECT is_notice FROM posts WHERE id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
        v
    };
    assert!(!is_notice().await, "글쓰기 폼의 is_notice 는 더 이상 효력이 없다");

    let id = pid.to_string();
    let res = app
        .post_form(&admin.client, "/admin/posts", "/admin/posts", &[("ids", id.as_str()), ("action", "notice_on")])
        .await;
    assert_eq!(res.status(), 303);
    assert!(is_notice().await, "관리자는 공지로 고정할 수 있어야 함");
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
    let (likes,): (i64,) = ondol_core::sqlx::query_as("SELECT likes FROM posts WHERE id = $1")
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

/// 비회원 글 삭제 비밀번호도 무차별 대입에서 보호된다 (D-152).
///
/// 비회원 비밀번호는 최소 4자라 로그인보다 훨씬 약한데 시도 제한이 없었다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn guest_delete_password_is_throttled() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board_levels(1, 1, 1).await;
    let (bid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug=$1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let pw = "1234";
    let hash = ondol_core::pwhash::hash(pw).await.unwrap();
    let pid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO posts(board_id, user_id, title, content, guest_name, guest_password)
         VALUES($1, NULL, '비회원 글', '본문', '길손', $2) RETURNING id",
    )
    .bind(bid)
    .bind(&hash)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let c = common::new_client();
    let path = format!("/post/{pid}/guest-delete");
    let view = format!("/post/{pid}");
    for _ in 0..5 {
        let res = app.post_form(&c, &path, &view, &[("password", "0000")]).await;
        assert_eq!(res.status(), 303, "실패는 글로 되돌림");
    }

    // 잠금 후에는 **맞는 비밀번호로도** 지워지지 않는다.
    let res = app.post_form(&c, &path, &view, &[("password", pw)]).await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), format!("/post/{pid}?cerror=throttled"), "잠금 안내로 유도");
    let (alive,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(alive, 1, "추측으로 남의 글을 지울 수 없다");

    // 안내 문구가 실제로 화면에 보인다(키 원문이 새지 않는지 포함).
    let html = app.cget_text(&c, &format!("/post/{pid}?cerror=throttled")).await;
    assert!(!html.contains("post.err.throttled"), "카탈로그 키가 그대로 노출되면 안 된다");
}

/// 포인트 회수는 **그때 준 만큼**이다 (D-152).
///
/// 예전에는 현재 게시판 설정값으로 회수해서, 관리자가 요율을 올린 뒤 예전 글을 지우면
/// 준 적 없는 포인트가 빠져나갔다(내리면 반대로 차액이 남는 무상 적립 경로).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delete_refunds_snapshot_not_current_board_rate() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let pid = app.write_post(&author, &slug, "요율변경", "본문").await;
    let after_write = app.user_point(&author.username).await;

    let (earned,): (i64,) = ondol_core::sqlx::query_as("SELECT points_earned FROM posts WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(earned > 0, "지급액이 글에 스냅샷된다");

    // 관리자가 글 포인트를 10배로 인상
    ondol_core::sqlx::query("UPDATE boards SET point_write = point_write * 10 WHERE slug=$1")
        .bind(&slug)
        .execute(&app.pool)
        .await
        .unwrap();

    let res = app
        .post_form(&author.client, &format!("/post/{pid}/delete"), &format!("/post/{pid}"), &[])
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(
        app.user_point(&author.username).await,
        after_write - earned,
        "인상된 요율이 아니라 지급액만큼만 회수"
    );
}

/// 글 삭제도 ML 라벨을 보존한다 (D-136 후속, D-155).
///
/// 관리자가 지운 글은 스팸 분류의 최고 품질 라벨인데, 이 경로만 기록이 빠져 매일 증발했다.
/// (같은 상황의 댓글 경로는 처음부터 기록하고 있었다 — 본인/관리자 구분까지.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_post_archives_moderation_label() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let admin = app.register_admin().await;
    let slug = app.create_board().await;

    // ① 본인 삭제 → author_delete (스팸 라벨 아님, 맥락만 보존)
    let mine = app.write_post(&author, &slug, "내가지운글", "본문 A").await;
    app.post_form(&author.client, &format!("/post/{mine}/delete"), &format!("/post/{mine}"), &[])
        .await;
    let (action, title): (String, String) = ondol_core::sqlx::query_as(
        "SELECT action, title FROM moderation_events WHERE target_kind='post' AND target_id=$1",
    )
    .bind(mine)
    .fetch_one(&app.pool)
    .await
    .expect("본인 삭제도 기록된다");
    assert_eq!(action, "author_delete");
    assert_eq!(title, "내가지운글", "본문·제목 스냅샷이 남는다");

    // ② 관리자가 남의 글 삭제 → admin_delete (스팸 라벨)
    let theirs = app.write_post(&author, &slug, "관리자가지운글", "스팸 본문").await;
    app.post_form(&admin.client, &format!("/post/{theirs}/delete"), &format!("/post/{theirs}"), &[])
        .await;
    let (action, body, author_id): (String, String, Option<i64>) = ondol_core::sqlx::query_as(
        "SELECT action, body, author_id FROM moderation_events WHERE target_kind='post' AND target_id=$1",
    )
    .bind(theirs)
    .fetch_one(&app.pool)
    .await
    .expect("관리자 삭제가 기록된다");
    assert_eq!(action, "admin_delete", "관리자 삭제는 스팸 라벨로 구분된다");
    assert!(body.contains("스팸 본문"), "본문 스냅샷 보존");
    assert_eq!(author_id, Some(app.user_id(&author.username).await), "원작성자 귀속");

    // 글 자체는 지워졌다(라벨만 남는다).
    let (left,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM posts WHERE id=$1")
        .bind(theirs)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

/// 너무 큰 폼 전송은 **크기 안내**로 거절한다 (D-156).
///
/// 예전에는 CSRF 미들웨어가 본문 버퍼링(1MB)에 실패하면 "보안 토큰 불일치, 새로고침하세요"를
/// 돌려줬다 — 새로고침해도 같은 크기면 같은 오류라 사용자가 원인을 영영 못 찾는다.
/// (한글은 URL 인코딩에서 3배가 되어 체감보다 훨씬 빨리 걸린다: 1MB ≈ 한글 11만 자.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_form_body_reports_size_not_csrf() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = app.create_board().await;
    let csrf = app.csrf(&author.client, &format!("/board/{slug}/write")).await;

    // URL 인코딩 후 1MB 를 넘되 **삼키기 창(2MB) 안**이 되도록: 한글 16만 자 ≈ 1.4MB
    // (창을 넘으면 서버가 응답을 보내고 끊어도 클라이언트는 연결 리셋을 본다 — D-098과 같은 정책)
    let huge = "가".repeat(160_000);
    let res = author
        .client
        .post(format!("{}/board/{slug}/write", app.base))
        .form(&[("csrf_token", csrf.as_str()), ("title", "큰 글"), ("content", huge.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 413, "크기 초과는 413");
    let body = res.text().await.unwrap();
    assert!(body.contains("너무 큽니다"), "크기 안내가 나와야 한다: {}", &body[..200.min(body.len())]);
    assert!(!body.contains("보안 토큰"), "CSRF 실패로 오인시키지 않는다");
}
