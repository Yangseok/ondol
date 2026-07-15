//! SEO 강화 기능 테스트 (D-041) — OG/Twitter 메타, JSON-LD, robots, sitemap, 검색엔진 인증.

mod common;
use common::{uniq, TestApp};
use ondol_core::tokio::sync::Mutex;

static GATE: Mutex<()> = Mutex::const_new(());

/// 게시물 상세: OG/Twitter 메타 + canonical + Article JSON-LD + 색인 허용.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn post_detail_has_rich_meta() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await;
    let title = format!("SEO글{}", uniq());
    let id = app.write_post(&u, &slug, &title, "본문 내용입니다.").await;

    let html = app.get_text(&format!("/post/{id}")).await;
    assert!(html.contains(r#"property="og:title""#), "OG 타이틀");
    assert!(html.contains(r#"property="og:type" content="article""#), "OG type=article");
    assert!(html.contains(r#"name="twitter:card""#), "트위터 카드");
    assert!(html.contains(r#"rel="canonical""#), "canonical");
    assert!(html.contains(r#"property="og:site_name""#), "og:site_name (SNS 공통)");
    assert!(html.contains("application/ld+json"), "JSON-LD 스크립트");
    assert!(html.contains(r#""@type":"Article""#), "Article 구조화 데이터");
    assert!(html.contains(r#""@type":"BreadcrumbList""#), "BreadcrumbList");
    assert!(html.contains(r#"content="index,follow""#), "공개 글은 색인 허용");
}

/// 상품 상세: Product JSON-LD(가격/통화/재고) + og:type=product.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn product_detail_has_product_jsonld() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid = app.create_product(15000, 3).await;

    let html = app.get_text(&format!("/shop/item/{pid}")).await;
    assert!(html.contains(r#"property="og:type" content="product""#), "OG type=product");
    assert!(html.contains(r#""@type":"Product""#), "Product 구조화 데이터");
    assert!(html.contains(r#""priceCurrency":"KRW""#), "통화 KRW");
    assert!(html.contains("schema.org/InStock"), "재고 있음 표시");
    assert!(html.contains("application/ld+json"));
}

/// 위키: 존재 문서는 Article JSON-LD+색인, 없는 문서는 noindex.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wiki_detail_seo_and_missing_noindex() {
    let Some(app) = TestApp::spawn().await else { return };
    // 없는 문서 → noindex
    let missing = app.get_text(&format!("/wiki/Nope{}", uniq())).await;
    assert!(missing.contains(r#"content="noindex,follow""#), "없는 위키는 색인 제외");

    // 문서 생성 후 → Article JSON-LD + 색인 (작성은 관리자/우수회원 이상, D-047)
    let u = app.register_admin().await;
    let title = format!("WikiSEO{}", uniq());
    let csrf = app.csrf(&u.client, &format!("/wiki/{title}/edit")).await;
    let res = u
        .client
        .post(format!("{}/wiki/{title}/edit", app.base))
        .form(&[("csrf_token", csrf.as_str()), ("content", "<p>위키 본문</p>"), ("comment", "edit")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);

    let html = app.get_text(&format!("/wiki/{title}")).await;
    assert!(html.contains(r#""@type":"Article""#), "위키 Article 구조화 데이터");
    assert!(html.contains(r#"rel="canonical""#));
    assert!(html.contains(r#"content="index,follow""#), "존재 문서는 색인 허용");
}

/// robots.txt: sitemap 안내 + 관리/기능 경로 제외.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn robots_txt_served() {
    let Some(app) = TestApp::spawn().await else { return };
    let res = app.get("/robots.txt").await;
    assert_eq!(res.status(), 200);
    let body = res.text().await.unwrap();
    assert!(body.contains("Sitemap:"), "sitemap 위치 안내");
    assert!(body.contains("/sitemap.xml"));
    assert!(body.contains("Disallow: /admin"), "관리 경로 크롤링 제외");
}

/// sitemap.xml: 게시물/상품/위키 + 공개 섹션 인덱스(FAQ·상점·위키·예약) URL 포함.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sitemap_includes_content() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let slug = app.create_board().await;
    let id = app.write_post(&u, &slug, &format!("맵글{}", uniq()), "본문").await;
    let pid = app.create_product(1000, 1).await;

    let xml = app.get_text("/sitemap.xml").await;
    assert!(xml.contains(&format!("/post/{id}")), "게시물 URL 포함");
    assert!(xml.contains(&format!("/shop/item/{pid}")), "상품 URL 포함");
    assert!(xml.contains("<lastmod>"), "게시물 lastmod");
    // 공개 섹션 인덱스 (D-110) — 비공개인 /books(D-108 1단계)는 제외
    for path in ["/faq</loc>", "/shop</loc>", "/wiki</loc>", "/reserve</loc>"] {
        assert!(xml.contains(path), "공개 섹션 인덱스 포함: {path}");
    }
    assert!(!xml.contains("/books</loc>"), "비공개 서재는 미포함");
}

/// 홈: WebSite(+사이트링크 검색창) / Organization 구조화 데이터.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn home_has_website_jsonld() {
    let Some(app) = TestApp::spawn().await else { return };
    let html = app.get_text("/").await;
    assert!(html.contains(r#""@type":"WebSite""#), "WebSite 구조화 데이터");
    assert!(html.contains(r#""@type":"SearchAction""#), "사이트링크 검색창");
    assert!(html.contains(r#""@type":"Organization""#), "Organization");
    assert!(html.contains(r#"property="og:title""#), "홈도 OG 기본 적용");
}

/// 목록(게시판): 필터/페이지와 무관하게 정리 URL로 canonical (중복 색인 방지).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_pages_have_clean_canonical() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board().await;
    // 쿼리 파라미터가 붙어도 canonical은 정리된 /board/{slug} (Tera가 /를 &#x2F;로 이스케이프)
    let html = app.get_text(&format!("/board/{slug}?page=2&q=foo")).await;
    assert!(html.contains(r#"rel="canonical""#), "canonical 존재");
    assert!(html.contains(&format!("board&#x2F;{slug}")), "정리된 게시판 URL로 canonical");
    assert!(!html.contains("q=foo"), "canonical/OG에 쿼리 파라미터 미포함");
    assert!(html.contains(r#"content="index,follow""#), "공개 목록은 색인 허용");
}

/// 자유 페이지(페이지 기능): OG/canonical 적용.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn free_page_has_og() {
    let Some(app) = TestApp::spawn().await else { return };
    // db::init이 terms/privacy 페이지를 시드한다
    let html = app.get_text("/page/terms").await;
    assert!(html.contains(r#"property="og:type" content="article""#), "페이지 OG type=article");
    assert!(html.contains(r#"rel="canonical""#), "페이지 canonical 존재");
    assert!(html.contains("page&#x2F;terms"), "페이지 canonical/OG URL");
}

/// 사적/기능 페이지는 색인에서 제외(noindex).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn private_pages_are_noindex() {
    let Some(app) = TestApp::spawn().await else { return };
    for path in ["/login", "/register"] {
        let html = app.get_text(path).await;
        assert!(html.contains(r#"content="noindex,follow""#), "{path} 는 noindex 여야 함");
    }
}

/// 검색엔진 사이트 인증 메타는 설정값이 있을 때만 렌더된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn verification_meta_renders_when_set() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = GATE.lock().await;
    let code = format!("gverify{}", uniq());
    app.set_setting("google_site_verification", &code).await;

    let html = app.get_text("/").await;
    assert!(
        html.contains(&format!(r#"name="google-site-verification" content="{code}""#)),
        "구글 인증 메타 렌더"
    );

    app.set_setting("google_site_verification", "").await; // 복구
    let html2 = app.get_text("/").await;
    assert!(!html2.contains("google-site-verification"), "빈 값이면 렌더 안 함");
}
