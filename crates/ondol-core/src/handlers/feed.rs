//! RSS / 사이트맵 (D-022): 공개(list_level 1) 게시판의 비밀글 아닌 글만 노출

use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};

use crate::error::Result;
use crate::AppState;

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[derive(sqlx::FromRow)]
struct FeedRow {
    id: i64,
    title: String,
    content: String,
    created_at: DateTime<Utc>,
}

pub async fn rss(State(state): State<AppState>, Path(slug): Path<String>) -> Result<Response> {
    let board: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT id, name, description FROM boards WHERE slug = $1 AND list_level <= 1 AND audience = 'site'",
    )
    .bind(&slug)
    .fetch_optional(&state.pool)
    .await?;
    let Some((board_id, name, description)) = board else {
        // RSS는 비인증 — 세션이 없어 사이트 기본 언어로 안내 (D-093 후속)
        let msg = crate::i18n::translate(&state.config.default_lang, "feed.err.no_board");
        return Ok((axum::http::StatusCode::NOT_FOUND, msg).into_response());
    };

    let rows = sqlx::query_as::<_, FeedRow>(
        r#"SELECT id, title, content, created_at FROM posts
           WHERE board_id = $1 AND NOT is_secret AND NOT is_draft
           ORDER BY id DESC LIMIT 20"#,
    )
    .bind(board_id)
    .fetch_all(&state.pool)
    .await?;

    let site = &state.config.site_url;
    let mut items = String::new();
    for r in &rows {
        // 본문은 태그를 제거한 요약 200자
        let text = ammonia::Builder::empty().clean(&r.content).to_string();
        let summary: String = text.chars().take(200).collect();
        items.push_str(&format!(
            "<item><title>{}</title><link>{site}/post/{}</link><guid>{site}/post/{}</guid><pubDate>{}</pubDate><description>{}</description></item>",
            xml_escape(&r.title), r.id, r.id, r.created_at.to_rfc2822(), xml_escape(&summary),
        ));
    }
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel><title>{}</title><link>{site}/board/{}</link><description>{}</description>{}</channel></rss>"#,
        xml_escape(&name), slug, xml_escape(&description), items,
    );
    Ok(([(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")], xml).into_response())
}

pub async fn sitemap(State(state): State<AppState>) -> Result<Response> {
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
    let site = &state.config.site_url;
    let mut urls = vec![format!("<url><loc>{site}/</loc></url>")];

    let boards: Vec<(String,)> =
        sqlx::query_as("SELECT slug FROM boards WHERE list_level <= 1 AND audience = 'site' ORDER BY id")
            .fetch_all(&state.pool)
            .await?;
    for (slug,) in &boards {
        urls.push(format!("<url><loc>{site}/board/{slug}</loc></url>"));
    }
    let pages: Vec<(String,)> = sqlx::query_as("SELECT slug FROM pages ORDER BY id")
        .fetch_all(&state.pool)
        .await?;
    for (slug,) in &pages {
        urls.push(format!("<url><loc>{site}/page/{slug}</loc></url>"));
    }
    // 공개 섹션 인덱스 (D-110): FAQ·상점·위키·예약·서재.
    // /books는 D-108 2단계(발행 책 공개 리더, D-112)로 대중 공개되어 포함한다.
    for path in ["/faq", "/shop", "/wiki", "/reserve", "/books"] {
        urls.push(format!("<url><loc>{site}{path}</loc></url>"));
    }
    // 공개(발행) 책 표지 (D-108 2단계/D-112) — 초안(planning 등)은 제외
    let books: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM book_projects WHERE status = 'published' ORDER BY id DESC LIMIT 500",
    )
    .fetch_all(&state.pool)
    .await?;
    for (id,) in &books {
        urls.push(format!("<url><loc>{site}/books/{id}</loc></url>"));
    }
    // 게시물 — lastmod(수정 또는 작성일)
    let posts: Vec<(i64, DateTime<Utc>)> = sqlx::query_as(
        r#"SELECT p.id, COALESCE(p.updated_at, p.created_at) FROM posts p JOIN boards b ON b.id = p.board_id
           WHERE b.list_level <= 1 AND b.audience = 'site' AND NOT p.is_secret AND NOT p.is_draft ORDER BY p.id DESC LIMIT 500"#,
    )
    .fetch_all(&state.pool)
    .await?;
    for (id, dt) in &posts {
        urls.push(format!("<url><loc>{site}/post/{id}</loc><lastmod>{}</lastmod></url>", dt.format("%Y-%m-%d")));
    }
    // 상품 (D-041)
    let products: Vec<(i64,)> =
        sqlx::query_as("SELECT id FROM shop_products WHERE is_active ORDER BY id DESC LIMIT 500")
            .fetch_all(&state.pool)
            .await?;
    for (id,) in &products {
        urls.push(format!("<url><loc>{site}/shop/item/{id}</loc></url>"));
    }
    // 위키 — 제목은 퍼센트 인코딩(NON_ALPHANUMERIC이 <>& 등도 인코딩) (D-041)
    let wikis: Vec<(String, DateTime<Utc>)> =
        sqlx::query_as("SELECT title, updated_at FROM wiki_pages ORDER BY updated_at DESC LIMIT 500")
            .fetch_all(&state.pool)
            .await?;
    for (title, dt) in &wikis {
        let enc = utf8_percent_encode(title, NON_ALPHANUMERIC).to_string();
        urls.push(format!("<url><loc>{site}/wiki/{enc}</loc><lastmod>{}</lastmod></url>", dt.format("%Y-%m-%d")));
    }

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">{}</urlset>"#,
        urls.join(""),
    );
    Ok(([(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response())
}

/// robots.txt (D-041 → D-110): 사적/기능성 경로 크롤링 제외 + AI 크롤러 차단 정책 반영.
/// 차단 정책(`geo_bot_blocked`)이 비면 D-041 출력과 바이트 동일(회귀 없음).
pub async fn robots(State(state): State<AppState>) -> Response {
    use crate::domain::geo;
    let blocked = crate::handlers::setting_value(&state, "geo_bot_blocked", "[]")
        .await
        .unwrap_or_else(|_| "[]".into());
    let policy = geo::BotPolicy::from_json(&blocked);
    let body = geo::render_robots(&policy, geo::DEFAULT_DISALLOW, &state.config.site_url);
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response()
}

/// llms.txt (D-110): 생성형 AI를 위한 마크다운 사이트 안내서(신흥 표준). sitemap과 같은
/// 공개성 기준(list_level ≤ 1 게시판·공개 페이지 + 공개 섹션 인덱스)으로 자동 조립하고,
/// 관리자 소개/추가 마크다운을 앞뒤에 붙인다. `geo_llms_enabled=0`이면 404.
pub async fn llms_txt(State(state): State<AppState>) -> Result<Response> {
    use crate::domain::geo::{compose_llms_txt, LlmsSection};
    let sv = |k: &'static str, d: &'static str| crate::handlers::setting_value(&state, k, d);
    if sv("geo_llms_enabled", "1").await? != "1" {
        return Ok((axum::http::StatusCode::NOT_FOUND, "Not Found").into_response());
    }
    let site = state.config.site_url.clone();
    let site_name = sv("site_name", "Ondol").await?;
    let description = sv("site_description", "").await?;
    let intro = sv("geo_llms_intro", "").await?;
    let extra = sv("geo_llms_extra", "").await?;

    // 게시판(공개) — 이름 링크
    let boards: Vec<(String, String)> =
        sqlx::query_as("SELECT name, slug FROM boards WHERE list_level <= 1 AND audience = 'site' ORDER BY id")
            .fetch_all(&state.pool)
            .await?;
    let board_links = boards
        .into_iter()
        .map(|(name, slug)| (name, format!("{site}/board/{slug}")))
        .collect();
    // 자유 페이지
    let pages: Vec<(String, String)> = sqlx::query_as("SELECT title, slug FROM pages ORDER BY id")
        .fetch_all(&state.pool)
        .await?;
    let page_links = pages
        .into_iter()
        .map(|(title, slug)| (title, format!("{site}/page/{slug}")))
        .collect();
    // 공개 섹션 인덱스 (sitemap과 동일 집합, D-110) — 라벨은 i18n 비의존 고정 영문
    let section_links = vec![
        ("FAQ".to_string(), format!("{site}/faq")),
        ("Shop".to_string(), format!("{site}/shop")),
        ("Wiki".to_string(), format!("{site}/wiki")),
        ("Reservations".to_string(), format!("{site}/reserve")),
    ];

    let sections = [
        LlmsSection { heading: "Boards", links: board_links },
        LlmsSection { heading: "Pages", links: page_links },
        LlmsSection { heading: "Sections", links: section_links },
    ];
    let body = compose_llms_txt(&site_name, &description, &intro, &sections, &extra);
    Ok(([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], body).into_response())
}

/// RSS/사이트맵/robots/llms 라우트 (D-041, D-110) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::get;
    axum::Router::new()
        .route("/rss/{slug}", get(rss))
        .route("/sitemap.xml", get(sitemap))
        .route("/robots.txt", get(robots))
        .route("/llms.txt", get(llms_txt))
}
