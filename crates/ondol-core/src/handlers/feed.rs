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
        "SELECT id, name, description FROM boards WHERE slug = $1 AND list_level <= 1",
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
        sqlx::query_as("SELECT slug FROM boards WHERE list_level <= 1 ORDER BY id")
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
    // 게시물 — lastmod(수정 또는 작성일)
    let posts: Vec<(i64, DateTime<Utc>)> = sqlx::query_as(
        r#"SELECT p.id, COALESCE(p.updated_at, p.created_at) FROM posts p JOIN boards b ON b.id = p.board_id
           WHERE b.list_level <= 1 AND NOT p.is_secret AND NOT p.is_draft ORDER BY p.id DESC LIMIT 500"#,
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

/// robots.txt (D-041): 사적/기능성 경로는 크롤링 제외, sitemap 위치 안내
pub async fn robots(State(state): State<AppState>) -> Response {
    let site = &state.config.site_url;
    let body = format!(
        "User-agent: *\n\
         Allow: /\n\
         Disallow: /admin\n\
         Disallow: /profile\n\
         Disallow: /messages\n\
         Disallow: /notifications\n\
         Disallow: /search\n\
         Disallow: /shop/cart\n\
         Disallow: /shop/checkout\n\
         Disallow: /shop/orders\n\
         Disallow: /drafts\n\
         Disallow: /scraps\n\
         \n\
         Sitemap: {site}/sitemap.xml\n"
    );
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response()
}

/// RSS/사이트맵/robots 라우트 (D-041) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::get;
    axum::Router::new()
        .route("/rss/{slug}", get(rss))
        .route("/sitemap.xml", get(sitemap))
        .route("/robots.txt", get(robots))
}
