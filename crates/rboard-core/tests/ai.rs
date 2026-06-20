//! AI 글쓰기 보조 엔드포인트 테스트 (D-064 Step 0).
//! 테스트 환경엔 AI_API_KEY가 없어 DisabledWriter 경로 — 게이팅(권한/비활성)을 검증한다.

mod common;
use common::{location, new_client, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn assist_requires_login() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client(); // 비로그인
    let res = app
        .post_form(&c, "/ai/assist", "/login", &[("task", "draft"), ("instruction", "테스트 주제")])
        .await;
    assert_eq!(res.status(), 401, "비로그인은 401");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn assist_disabled_without_key() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 로그인 회원
    let res = app
        .post_form(&u.client, "/ai/assist", "/profile", &[("task", "draft"), ("instruction", "테스트 주제")])
        .await;
    // 키 미설정 → AI 비활성 → 503
    assert_eq!(res.status(), 503, "AI 미설정이면 503");
    assert!(res.text().await.unwrap().contains("설정되지 않"), "비활성 안내 메시지");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_creates_draft_and_redirects_to_edit() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 회원(레벨2)
    let slug = app.create_board().await; // write_level 2 → 작성 가능
    let title = format!("묶음초안{}", common::uniq());

    let res = app
        .post_form(
            &u.client,
            "/compose/draft",
            "/profile",
            &[
                ("title", title.as_str()),
                ("content", "첫 문단입니다.\n\n둘째 문단입니다."),
                ("board", slug.as_str()),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let loc = location(&res);
    assert!(loc.starts_with("/post/") && loc.ends_with("/edit"), "초안 편집 페이지로: {loc}");

    // 임시저장 초안으로 생성됐는지
    let (is_draft,): (bool,) =
        rboard_core::sqlx::query_as("SELECT is_draft FROM posts WHERE title = $1")
            .bind(&title)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(is_draft, "is_draft=true 초안이어야 함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_searches_and_loads_public_post() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    // 공개 게시판(read_level 1) 글 작성 → 검색·로드 대상
    let slug = app.create_board().await; // read_level=1
    let kw = common::uniq();
    let pid = app
        .write_post(&u, &slug, &format!("검색대상{kw}"), "본문 내용입니다")
        .await;

    // 검색 → 결과에 글 노출
    let body = app.cget_text(&u.client, &format!("/compose/search?q=검색대상{kw}")).await;
    assert!(body.contains("\"post\"") && body.contains(&pid.to_string()), "검색에 공개글 노출: {body}");

    // 로드 → 본문 평문 + 출처 URL
    let src = app.cget_text(&u.client, &format!("/compose/source?type=post&id={pid}")).await;
    assert!(src.contains("본문 내용입니다"), "본문 평문 로드");
    assert!(src.contains(&format!("/post/{pid}")), "출처 URL 포함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_wiki_dest_redirects_to_new_editor() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_level(5).await; // 위키 작성 레벨(기본 5) 충족
    let res = app
        .post_form(
            &u.client,
            "/compose/draft",
            "/profile",
            &[
                ("title", "위키초안제목"),
                ("content", "위키 본문"),
                ("dest", "wiki"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).starts_with("/wiki/new?"), "위키 대상은 새 문서 에디터로 프리필 이동");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_page_renders_for_member() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let html = app.cget_text(&u.client, "/compose").await;
    assert!(html.contains("묶음 작성기"), "작성기 화면 렌더");
    // 테스트 환경은 AI 키 미설정 → 비활성 안내가 보여야 함(전체 도구는 AI 활성 시 노출).
    assert!(html.contains("설정되지 않"), "AI 미설정 안내");
}
