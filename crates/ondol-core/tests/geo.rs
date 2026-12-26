//! GEO(생성형 엔진 최적화) 관리 기능 테스트 (D-110) — AI 크롤러 정책·llms.txt·WAF 강제.
//!
//! 전역 `site_settings`(geo_*)를 바꾸는 테스트는 바이너리 안에서 직렬화(GATE)하고 끝나면
//! 기본값(전부 허용·강제 꺼짐·llms 켜짐)으로 복구한다.

mod common;
use common::{location, new_client, uniq, TestApp};
use ondol_core::tokio::sync::Mutex;

static GATE: Mutex<()> = Mutex::const_new(());

/// 기본 상태로 되돌린다 — 앞 테스트가 바꿨을 수 있어 각 테스트 시작 시 호출.
async fn reset(app: &TestApp) {
    app.set_setting("geo_bot_blocked", "[]").await;
    app.set_setting("geo_bot_enforce", "0").await;
    app.set_setting("geo_llms_enabled", "1").await;
}

/// 정책이 비면 robots.txt는 D-041 출력과 동일 — AI 봇 블록 없이 sitemap만 안내(회귀 없음).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn robots_default_has_no_bot_blocks() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    reset(&app).await;

    let body = app.get_text("/robots.txt").await;
    assert!(body.contains("User-agent: *"), "와일드카드 규칙 유지");
    assert!(body.contains("Sitemap:"), "sitemap 안내 유지");
    assert!(!body.contains("User-agent: GPTBot"), "기본은 AI 봇 차단 없음");
}

/// 관리자가 봇을 차단하면 robots.txt에 개별 Disallow 블록이 나타난다(재시작 없이).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_blocking_bot_appears_in_robots() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    reset(&app).await;
    let admin = app.register_admin().await;

    // 관리 화면이 봇 카탈로그를 렌더하고 i18n 라벨이 실제로 치환된다(리터럴 키 노출 없음).
    let page = app.cget_text(&admin.client, "/admin/geo").await;
    assert!(page.contains("GPTBot") && page.contains("PerplexityBot"), "봇 카탈로그 렌더");
    assert!(!page.contains("geo.cat_"), "동적 i18n 키가 라벨로 치환됨(리터럴 키 미노출)");

    let res = app
        .post_form(
            &admin.client,
            "/admin/geo/bots",
            "/admin/geo",
            &[("blocked", "GPTBot"), ("blocked", "CCBot")],
        )
        .await;
    assert_eq!(res.status(), 303, "정책 저장 성공");

    let body = app.get_text("/robots.txt").await;
    assert!(body.contains("User-agent: GPTBot\nDisallow: /"), "차단 봇 블록 생성:\n{body}");
    assert!(body.contains("User-agent: CCBot\nDisallow: /"));
    // 차단 블록은 와일드카드보다 앞선다
    assert!(body.find("User-agent: GPTBot").unwrap() < body.find("User-agent: *").unwrap());

    reset(&app).await;
}

/// llms.txt는 기본 제공(공개 게시판 링크 포함)되고, 토글을 끄면 404가 된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn llms_txt_served_and_can_be_disabled() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    reset(&app).await;
    let slug = app.create_board().await;

    let res = app.get("/llms.txt").await;
    assert_eq!(res.status(), 200, "기본 제공");
    let body = res.text().await.unwrap();
    assert!(body.starts_with("# "), "H1 사이트명으로 시작");
    assert!(body.contains(&format!("/board/{slug}")), "공개 게시판 링크 포함");
    assert!(body.contains("/faq") && body.contains("/wiki"), "공개 섹션 인덱스 포함");

    app.set_setting("geo_llms_enabled", "0").await;
    let res = app.get("/llms.txt").await;
    assert_eq!(res.status(), 404, "끄면 404");

    reset(&app).await;
}

/// 비관리자는 GEO 관리 화면에 접근할 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_admin_cannot_access_geo_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();
    let res = app.cget(&c, "/admin/geo").await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).starts_with("/login?next="), "비로그인은 로그인 화면으로 (D-289)");
}

/// sameAs(P2): 관리자가 프로필 URL을 저장하면 홈 Organization JSON-LD에 실린다.
/// http(s)가 아닌 줄은 걸러진다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sameas_appears_in_home_organization_jsonld() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let admin = app.register_admin().await;

    let res = app
        .post_form(
            &admin.client,
            "/admin/geo/sameas",
            "/admin/geo",
            &[("urls", "https://github.com/ondol\njavascript:alert(1)\nhttps://x.com/ondol")],
        )
        .await;
    assert_eq!(res.status(), 303);

    let home = app.get_text("/").await;
    assert!(home.contains("sameAs"), "Organization에 sameAs 주입");
    assert!(home.contains("github.com/ondol") && home.contains("x.com/ondol"));
    assert!(!home.contains("javascript:alert"), "비 http(s) URL은 거부");

    app.set_setting("geo_org_sameas", "[]").await; // 복구 — 빈 배열이면 키 생략
    let home = app.get_text("/").await;
    assert!(!home.contains("sameAs"), "비면 sameAs 키 자체가 없음");
}

/// FAQPage(P2): FAQ가 있으면 구조화 데이터가 실리고, 답변 HTML은 평문으로 들어간다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn faq_page_has_faqpage_jsonld() {
    let Some(app) = TestApp::spawn().await else { return };
    let q = format!("질문{}", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO faqs (question, answer, sort_order) VALUES ($1, '<p>답변 <b>본문</b></p>', 0)",
    )
    .bind(&q)
    .execute(&app.pool)
    .await
    .unwrap();

    let html = app.get_text("/faq").await;
    assert!(html.contains("FAQPage"), "FAQPage 스키마 포함");
    assert!(html.contains("acceptedAnswer"));
    assert!(!html.contains(r#""text":"<p>"#), "답변은 태그 제거된 평문");
}

/// 마크다운 뷰(P2): 공개 글은 /post/{id}.md로 클린 마크다운 제공, 비밀글은 404로 은닉.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn post_markdown_view_serves_public_and_hides_secret() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await;
    let title = format!("md글{}", uniq());
    let id = app.write_post(&u, &slug, &title, "<p>본문 문단</p>").await;
    ondol_core::sqlx::query("UPDATE posts SET summary = '한 줄 요약' WHERE id = $1")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();

    let res = app.get(&format!("/post/{id}.md")).await;
    assert_eq!(res.status(), 200);
    assert_eq!(
        res.headers().get("content-type").unwrap().to_str().unwrap(),
        "text/markdown; charset=utf-8"
    );
    let md = res.text().await.unwrap();
    assert!(md.starts_with(&format!("# {title}")), "H1 제목:\n{md}");
    assert!(md.contains("> 한 줄 요약"), "요약 인용문");
    assert!(md.contains("본문 문단") && !md.contains("<p>"), "태그 제거 본문");
    assert!(md.contains(&format!("/post/{id}")), "원문 URL 명시");

    // 비밀글은 존재를 숨긴다
    ondol_core::sqlx::query("UPDATE posts SET is_secret = true WHERE id = $1")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();
    let res = app.get(&format!("/post/{id}.md")).await;
    assert_eq!(res.status(), 404, "비밀글 .md는 404");
}

/// TL;DR(P2): 요약 입력란이 일반(비블로그) 게시판 글쓰기에도 노출되고, 저장 시 상세에 표시된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn summary_field_available_on_all_boards_and_displayed() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await; // 기본 스킨(비블로그)

    let form_html = app.cget_text(&u.client, &format!("/board/{slug}/write")).await;
    assert!(form_html.contains(r#"name="summary""#), "일반 게시판에도 요약란 노출");

    let id = app.write_post(&u, &slug, &format!("요약글{}", uniq()), "본문").await;
    ondol_core::sqlx::query("UPDATE posts SET summary = 'TLDR-표시확인' WHERE id = $1")
        .bind(id)
        .execute(&app.pool)
        .await
        .unwrap();
    let html = app.cget_text(&u.client, &format!("/post/{id}")).await;
    assert!(html.contains("post-summary") && html.contains("TLDR-표시확인"), "상세 상단 요약 박스");
}

/// 점검기(P3): AI 프리셋 미배정이면 503 안내, 비관리자는 차단.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn geo_audit_requires_model_and_admin() {
    // 배정을 바꾸는 시험이 도는 동안에는 읽지 않는다.
    let _gate = common::lock_read(common::LOCK_AI_ASSIGNMENTS).await;
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let u = app.register().await;
    let slug = app.create_board().await;
    let id = app.write_post(&u, &slug, &format!("감사{}", uniq()), "본문").await;

    // 관리자 + 모델 미배정 → 503 (테스트 DB에는 admin_assist 배정 없음)
    let res = app
        .post_form(&admin.client, "/admin/geo/audit", "/admin/geo", &[("post_id", &id.to_string())])
        .await;
    assert_eq!(res.status(), 503, "모델 미배정 안내");

    // 비관리자 → 홈으로 차단 (RequireCap)
    let res = app
        .post_form(&u.client, "/admin/geo/audit", "/", &[("post_id", &id.to_string())])
        .await;
    assert_eq!(res.status(), 303);
}

/// AI 통계(P3): AI 봇 UA·AI 서비스 referrer 방문이 접속자 통계에 분리 집계된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn visitors_page_segments_ai_crawls_and_referrals() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    for (ua, referer) in [
        ("Mozilla/5.0 (compatible; GPTBot/1.1)", ""),
        ("Mozilla/5.0 (Macintosh)", "https://chatgpt.com/c/abc"),
    ] {
        ondol_core::sqlx::query(
            "INSERT INTO visitor_log (visit_date, visitor_key, ip, user_agent, referer)
             VALUES (CURRENT_DATE, $1, '127.0.0.1', $2, $3) ON CONFLICT DO NOTHING",
        )
        .bind(uniq())
        .bind(ua)
        .bind(referer)
        .execute(&app.pool)
        .await
        .unwrap();
    }

    let html = app.cget_text(&admin.client, "/admin/visitors").await;
    assert!(html.contains("GPTBot"), "AI 봇 크롤링 표에 봇 이름");
    assert!(html.contains("ChatGPT"), "AI 유입 표에 서비스명");
}

/// 강제 차단(WAF 연동)을 켜면 차단 봇 UA는 일반 경로에서도 403.
/// robots 지시자 전용 봇(Google-Extended)은 UA가 없어 강제 대상이 아니다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enforce_blocks_ai_bot_user_agent() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    reset(&app).await;
    let admin = app.register_admin().await;

    // GPTBot 차단 + 강제 켜기
    let res = app
        .post_form(
            &admin.client,
            "/admin/geo/bots",
            "/admin/geo",
            &[("blocked", "GPTBot"), ("enforce", "1")],
        )
        .await;
    assert_eq!(res.status(), 303);

    let c = new_client();
    // GPTBot UA → 강제 차단으로 403
    let res = c
        .get(format!("{}/", app.base))
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0 (compatible; GPTBot/1.1)")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403, "강제 차단된 봇 UA는 일반 경로도 403");

    // 일반 브라우저 UA는 영향 없음
    let res = c
        .get(format!("{}/", app.base))
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0 (Macintosh)")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200, "일반 방문자는 정상");

    reset(&app).await;
}
