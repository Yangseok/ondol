//! AI 글쓰기 보조 엔드포인트 테스트 (D-064 Step 0).
//! 테스트 환경엔 AI_API_KEY가 없어 DisabledWriter 경로 — 게이팅(권한/비활성)을 검증한다.

mod common;
#[allow(unused_imports)]
use common::{location, new_client, uniq, TestApp};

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
async fn assist_forbidden_for_non_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 일반 회원(비관리자)
    let res = app
        .post_form(&u.client, "/ai/assist", "/profile", &[("task", "draft"), ("instruction", "테스트 주제")])
        .await;
    // 관리자 전용 → 비관리자는 403 (비활성 검사보다 먼저)
    assert_eq!(res.status(), 403, "비관리자는 403");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn assist_disabled_without_key() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await; // 관리자
    let res = app
        .post_form(&u.client, "/ai/assist", "/profile", &[("task", "draft"), ("instruction", "테스트 주제")])
        .await;
    // 관리자 + 키 미설정 → AI 비활성 → 503
    assert_eq!(res.status(), 503, "AI 미설정이면 503");
    assert!(res.text().await.unwrap().contains("설정되지 않"), "비활성 안내 메시지");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_creates_draft_and_redirects_to_edit() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await; // 관리자 전용 (D-064)
    let slug = app.create_board().await; // write_level 2 → 작성 가능
    let title = format!("묶음초안{}", common::uniq());

    let res = app
        .post_form(
            &u.client,
            "/admin/compose/draft",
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
    let u = app.register_admin().await; // 관리자 전용 (D-064)
    // 공개 게시판(read_level 1) 글 작성 → 검색·로드 대상
    let slug = app.create_board().await; // read_level=1
    let kw = common::uniq();
    let pid = app
        .write_post(&u, &slug, &format!("검색대상{kw}"), "본문 내용입니다")
        .await;

    // 검색 → 결과에 글 노출
    let body = app.cget_text(&u.client, &format!("/admin/compose/search?q=검색대상{kw}")).await;
    assert!(body.contains("\"post\"") && body.contains(&pid.to_string()), "검색에 공개글 노출: {body}");

    // 로드 → 본문 평문 + 출처 URL
    let src = app.cget_text(&u.client, &format!("/admin/compose/source?type=post&id={pid}")).await;
    assert!(src.contains("본문 내용입니다"), "본문 평문 로드");
    assert!(src.contains(&format!("/post/{pid}")), "출처 URL 포함");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_wiki_dest_redirects_to_new_editor() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await; // 관리자 전용 (level 10 → 위키 작성 레벨 충족)
    let res = app
        .post_form(
            &u.client,
            "/admin/compose/draft",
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
async fn compose_page_renders_for_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await;
    let html = app.cget_text(&u.client, "/admin/compose").await;
    assert!(html.contains("묶음 작성기"), "작성기 화면 렌더");
    // 테스트 환경은 AI 키 미설정 → 비활성 안내가 보여야 함(전체 도구는 AI 활성 시 노출).
    assert!(html.contains("설정되지 않"), "AI 미설정 안내");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_page_blocks_non_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 일반 회원
    // 비관리자는 홈으로 리다이렉트 → 작성기 화면이 보이지 않아야 함
    let html = app.cget_text(&u.client, "/admin/compose").await;
    assert!(!html.contains("묶음 작성기"), "비관리자에겐 작성기 미노출");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn admin_ai_models_crud_and_assign() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    assert_eq!(app.cget(&admin.client, "/admin/ai").await.status(), 200, "AI 모델 관리 페이지");

    // 프리셋 생성(로컬 = 키 없음, limit_output 미체크)
    let name = format!("QA-로컬-{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/ai/preset",
            "/admin/ai",
            &[
                ("name", &name),
                ("provider", "openai_compat"),
                ("model", "gemma4:12b"),
                ("base_url", "http://localhost:11434/v1"),
                ("key", ""),
                ("context_window", "16000"),
                ("output_tokens", "5000"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (pid, model, limit, cw): (i64, String, bool, i64) = rboard_core::sqlx::query_as(
        "SELECT id, model, limit_output, context_window FROM ai_presets WHERE name=$1",
    )
    .bind(&name)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(model, "gemma4:12b");
    assert!(!limit, "limit_output 미체크 = false");
    assert_eq!(cw, 16000);

    // 목록 노출
    let body = app.cget(&admin.client, "/admin/ai").await.text().await.unwrap();
    assert!(body.contains(&name), "프리셋이 목록에 표시");

    // studio 배정
    let res = app
        .post_form(
            &admin.client,
            "/admin/ai/assign",
            "/admin/ai",
            &[("purpose", "studio"), ("preset_id", &pid.to_string())],
        )
        .await;
    assert_eq!(res.status(), 303);
    let assigned: Option<i64> =
        rboard_core::sqlx::query_scalar("SELECT preset_id FROM ai_assignments WHERE purpose='studio'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(assigned, Some(pid), "studio에 배정됨");

    // 세부 역할 배정(D-072): studio_writer에도 같은 프리셋 배정 가능해야
    let res = app
        .post_form(
            &admin.client,
            "/admin/ai/assign",
            "/admin/ai",
            &[("purpose", "studio_writer"), ("preset_id", &pid.to_string())],
        )
        .await;
    assert_eq!(res.status(), 303);
    let sub: Option<i64> = rboard_core::sqlx::query_scalar(
        "SELECT preset_id FROM ai_assignments WHERE purpose='studio_writer'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(sub, Some(pid), "studio_writer 세부 역할 배정됨");

    // 수정: limit_output 켜기 + 모델 변경(키는 비워 유지)
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/ai/preset/{pid}"),
            "/admin/ai",
            &[
                ("name", &name),
                ("provider", "openai_compat"),
                ("model", "gemma4-book"),
                ("base_url", ""),
                ("key", ""),
                ("context_window", "32000"),
                ("limit_output", "on"),
                ("output_tokens", "8000"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (model2, limit2, ot2): (String, bool, i64) = rboard_core::sqlx::query_as(
        "SELECT model, limit_output, output_tokens FROM ai_presets WHERE id=$1",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(model2, "gemma4-book", "모델 변경");
    assert!(limit2, "limit_output 체크 = true");
    assert_eq!(ot2, 8000);

    // 삭제 → 배정 자동 해제(ON DELETE SET NULL)
    let res = app
        .post_form(&admin.client, &format!("/admin/ai/preset/{pid}/delete"), "/admin/ai", &[])
        .await;
    assert_eq!(res.status(), 303);
    let (n,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM ai_presets WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 0, "프리셋 삭제됨");
    let assigned2: Option<i64> =
        rboard_core::sqlx::query_scalar("SELECT preset_id FROM ai_assignments WHERE purpose='studio'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(assigned2, None, "삭제 시 배정 해제(SET NULL)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_ai_models_forbidden_for_non_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 일반 회원
    assert_ne!(app.cget(&u.client, "/admin/ai").await.status(), 200, "권한 없으면 진입 불가");
}
