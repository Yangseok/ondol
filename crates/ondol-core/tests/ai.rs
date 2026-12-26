//! AI 글쓰기 보조 엔드포인트 테스트 (D-064 Step 0).
//! 테스트 환경엔 AI_API_KEY가 없어 DisabledWriter 경로 — 게이팅(권한/비활성)을 검증한다.

mod common;
#[allow(unused_imports)]
use common::{location, new_client, uniq, TestApp};
use ondol_core::config::AiDailyLimit;

/// `/admin/ai/assign` 은 용도(purpose)를 하드코딩된 화이트리스트로 검증한다. 새 용도를
/// 추가하고 이 목록을 함께 고치지 않으면, 폼 제출이 **오류 없이 조용히 무시**된다
/// (D-253 — SNS 마케팅 배정이 실제로 이렇게 저장되지 않았다). 용도를 하나 추가할 때마다
/// 여기에도 한 줄을 더해서 같은 실수를 반복하지 않게 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn social_purpose_assignment_actually_persists() {
    let _serialize = common::lock_shared(common::LOCK_AI_ASSIGNMENTS).await;
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    let name = format!("QA-social-{}", uniq());
    app.post_form(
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
    let pid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM ai_presets WHERE name=$1")
        .bind(&name)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let res = app
        .post_form(
            &admin.client,
            "/admin/ai/assign",
            "/admin/ai",
            &[("purpose", "social"), ("preset_id", &pid.to_string())],
        )
        .await;
    assert_eq!(res.status(), 303);

    let assigned: Option<i64> =
        ondol_core::sqlx::query_scalar("SELECT preset_id FROM ai_assignments WHERE purpose='social'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(assigned, Some(pid), "social 용도 배정이 저장돼야 한다");
}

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
    // 배정을 바꾸는 시험이 도는 동안에는 읽지 않는다.
    let _gate = common::lock_read(common::LOCK_AI_ASSIGNMENTS).await;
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
        ondol_core::sqlx::query_as("SELECT is_draft FROM posts WHERE title = $1")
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
    // 배정이 없는 화면을 본다 — 배정을 만드는 시험과 겹치지 않게 (D-332).
    let _serialize = common::lock_shared(common::LOCK_AI_ASSIGNMENTS).await;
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
async fn admin_ai_models_crud_and_assign() {
    // `ai_assignments` 는 용도당 한 행뿐인 **전역 배정**이라 테스트끼리 서로의 값을 본다.
    // 인프로세스 뮤텍스(`serial_test`)로는 다른 테스트 프로세스를 막지 못한다 (D-182).
    let _serialize = common::lock_shared(common::LOCK_AI_ASSIGNMENTS).await;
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
    let (pid, model, limit, cw): (i64, String, bool, i64) = ondol_core::sqlx::query_as(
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
        ondol_core::sqlx::query_scalar("SELECT preset_id FROM ai_assignments WHERE purpose='studio'")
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
    let sub: Option<i64> = ondol_core::sqlx::query_scalar(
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
    let (model2, limit2, ot2): (String, bool, i64) = ondol_core::sqlx::query_as(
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
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM ai_presets WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 0, "프리셋 삭제됨");
    let assigned2: Option<i64> =
        ondol_core::sqlx::query_scalar("SELECT preset_id FROM ai_assignments WHERE purpose='studio'")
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

/// AI 일일 예산은 DB 카운터가 정본이다 (D-149).
///
/// 인메모리 카운터는 워커 재기동으로 리셋되고 다중 인스턴스에서 각자 세어,
/// 유료 API 비용 방어가 되지 않았다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daily_quota_counts_in_db_and_blocks_at_limit() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid = app.user_id(&u.username).await;

    for i in 1..=3 {
        assert!(
            ondol_core::ai::consume_quota(&app.pool, uid, AiDailyLimit::Calls(3)).await.unwrap(),
            "{i}번째 호출은 한도 안"
        );
    }
    assert!(
        !ondol_core::ai::consume_quota(&app.pool, uid, AiDailyLimit::Calls(3)).await.unwrap(),
        "한도 초과 호출은 차단"
    );
    assert_eq!(ondol_core::ai::today_usage(&app.pool, uid).await.unwrap(), 3, "차단분은 세지 않는다");

    // 한도 0 = 사용 금지 — 첫 호출부터 막힌다.
    let v = app.register().await;
    let vid = app.user_id(&v.username).await;
    assert!(!ondol_core::ai::consume_quota(&app.pool, vid, AiDailyLimit::Calls(0)).await.unwrap());
    assert_eq!(ondol_core::ai::today_usage(&app.pool, vid).await.unwrap(), 0);
}

/// 계량 래퍼는 **호출마다** 센다 (D-149) — 한 요청이 LLM 을 여러 번 부르는 경로(스튜디오 집필,
/// 묶기 2단계 reduce)에서 핸들러 앞단 카운트는 실제 비용과 어긋난다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metered_writer_charges_per_call_and_reports_quota_error() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid = app.user_id(&u.username).await;

    struct EchoWriter;
    impl ondol_core::ai::AiWriter for EchoWriter {
        fn is_enabled(&self) -> bool {
            true
        }
        fn generate<'a>(&'a self, _s: &'a str, user: &'a str, _m: u32) -> ondol_core::ai::AiFuture<'a> {
            Box::pin(async move { Ok(user.to_string()) })
        }
    }

    let w = ondol_core::ai::metered(std::sync::Arc::new(EchoWriter), &app.pool, Some(uid), AiDailyLimit::Calls(2));
    assert_eq!(w.generate("s", "1회", 100).await.unwrap(), "1회");
    assert_eq!(w.generate("s", "2회", 100).await.unwrap(), "2회");
    let e = w.generate("s", "3회", 100).await.unwrap_err();
    assert!(ondol_core::ai::is_quota_exceeded(&e), "예산 소진은 타입으로 구분된다: {e}");
    assert_eq!(ondol_core::ai::today_usage(&app.pool, uid).await.unwrap(), 2);

    // 계량하지 않는 경로(시스템 작업)는 그대로 통과한다.
    let sys = ondol_core::ai::metered(std::sync::Arc::new(EchoWriter), &app.pool, None, AiDailyLimit::Calls(0));
    assert_eq!(sys.generate("s", "시스템", 100).await.unwrap(), "시스템");
}

/// 묶기 입력에 상한이 있다 (D-156).
///
/// 예산은 호출 단위로 세지만(D-149), 그룹 수 자체에 상한이 없으면 대용량 붙여넣기 한 번이
/// 수천 회 호출로 번져 일일 한도를 통째로 태우고 프로세스를 몇 시간 점유한다.
/// 앞부분만 조용히 묶어 돌려주지 않고 **시작 전에 막고 안내**한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn synthesize_rejects_oversized_input_before_calling_the_model() {
    /// 코어의 `MAX_SYNTHESIS_GROUPS` 와 같은 값(비공개 상수라 여기서 다시 적는다).
    const MAX_GROUPS: usize = 20;
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    // 모델 배정을 만들지 않는다 — 크기 거절은 모델 설정과 무관해야 한다(D-156).
    // (공유 테스트 DB 에 전역 배정을 남기면 "AI 미설정" 테스트들이 함께 깨진다.)

    // 5,000자 예산 × 21그룹 이상이 되도록 블록을 만든다(빈 줄 두 개로 분리).
    // ASCII 로 만든다 — 한글은 URL 인코딩에서 3배가 되어 CSRF 본문 상한(1MB)에 먼저 걸린다.
    let block = "a".repeat(4000);
    let context = (0..30).map(|_| block.as_str()).collect::<Vec<_>>().join("\n\n");
    let res = app
        .post_form(
            &admin.client,
            "/ai/assist",
            "/profile",
            &[("task", "synthesize"), ("context", &context)],
        )
        .await;
    assert_eq!(res.status(), 413, "상한 초과는 413으로 구분 안내");
    let body = res.text().await.unwrap();
    assert!(!body.contains("aj.err.too_long"), "카탈로그 키가 그대로 노출되면 안 된다");
    // 폼 크기 상한(CSRF 버퍼)이 아니라 **묶기 그룹 상한**에서 걸렸는지 구분한다.
    assert!(
        body.contains("묶을 내용이") && body.contains(&MAX_GROUPS.to_string()),
        "그룹 상한 안내가 나와야 한다: {body}"
    );

    // 사용량은 늘지 않는다 — 모델을 부르기 전에 막았다는 뜻.
    let uid = app.user_id(&admin.username).await;
    assert_eq!(ondol_core::ai::today_usage(&app.pool, uid).await.unwrap(), 0);
}

/// 한도 없음 (D-332) — 막지 않고 세기만 한다. 숫자로 되돌리면 그날 쓴 것부터 센다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unlimited_never_blocks_but_keeps_counting() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let uid = app.user_id(&u.username).await;
    let used = || async { ondol_core::ai::today_usage(&app.pool, uid).await.unwrap() };
    let consume = |limit| ondol_core::ai::consume_quota(&app.pool, uid, limit);
    for i in 1..=60 {
        assert!(consume(AiDailyLimit::Unlimited).await.unwrap(), "{i}번째 호출을 막았다");
    }
    assert_eq!(used().await, 60, "한도가 없어도 쓴 만큼은 남는다");
    assert!(!consume(AiDailyLimit::Calls(60)).await.unwrap(), "n번을 쓴 뒤 한도 n");
    assert!(consume(AiDailyLimit::Calls(61)).await.unwrap(), "n번을 쓴 뒤 한도 n+1");
    assert!(!consume(AiDailyLimit::Calls(0)).await.unwrap(), "0 은 금지다");
    assert_eq!(used().await, 61);
}

/// 작성기의 오늘 쓴 수 — 한도가 없으면 분모를 지어내지 않는다 (D-332).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_badge_shows_a_limit_only_when_there_is_one() {
    let _serialize = common::lock_shared(common::LOCK_AI_ASSIGNMENTS).await;
    let Some(app) = TestApp::spawn().await else { return };
    let preset: i64 = ondol_core::sqlx::query_scalar("INSERT INTO ai_presets (name, provider, model, base_url) VALUES ($1, 'openai_compat', 'fake', 'http://127.0.0.1:9/v1') RETURNING id")
        .bind(format!("한도QA{}", uniq())).fetch_one(&app.pool).await.unwrap();
    ondol_core::sqlx::query("INSERT INTO ai_assignments (purpose, preset_id) VALUES ('admin_assist', $1) ON CONFLICT (purpose) DO UPDATE SET preset_id = EXCLUDED.preset_id")
        .bind(preset).execute(&app.pool).await.unwrap();
    let mut seen = Vec::new();
    for limit in [AiDailyLimit::Unlimited, AiDailyLimit::Calls(9), AiDailyLimit::Calls(0)] {
        let app = TestApp::spawn_configured(ondol_core::axum::Router::new(), |c| c.ai_daily_limit = limit).await.unwrap();
        let admin = app.register_admin().await;
        ondol_core::sqlx::query("INSERT INTO ai_usage_daily (user_id, day, calls) VALUES ($1, (now() AT TIME ZONE 'UTC')::date, 7)")
            .bind(app.user_id(&admin.username).await).execute(&app.pool).await.unwrap();
        let html = app.cget_text(&admin.client, "/admin/compose").await;
        seen.push(html.split("오늘 ").nth(1).unwrap_or_default().split('<').next().unwrap().to_string());
    }
    ondol_core::sqlx::query("DELETE FROM ai_presets WHERE id=$1").bind(preset).execute(&app.pool).await.unwrap();
    assert_eq!(seen, ["7회", "7/9회", "7/0회"]);
}
