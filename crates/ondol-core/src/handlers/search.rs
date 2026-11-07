use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::auth::{current_user, level_of};
use crate::error::Result;
use crate::AppState;

use super::{page_context, render};

#[derive(Deserialize)]
pub struct SearchParams {
    pub q: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct SearchRow {
    id: i64,
    title: String,
    nickname: String,
    board_name: String,
    board_slug: String,
    created_at: DateTime<Utc>,
    comment_count: i64,
    #[sqlx(skip)]
    #[sqlx(default)]
    title_hl: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct PopularKeyword {
    keyword: String,
    cnt: i64,
}

/// 위키 검색 결과 (D-055) — 위키는 공개 읽기라 행별 권한 필터 불필요
#[derive(Serialize, sqlx::FromRow)]
struct WikiHit {
    title: String,
    updated_at: DateTime<Utc>,
    #[sqlx(skip)]
    #[sqlx(default)]
    title_hl: String,
}

/// 검색어 강조 (D-022): HTML 이스케이프 후 <mark> 삽입
fn highlight(title: &str, q: &str) -> String {
    let escaped_title = tera::escape_html(title);
    let escaped_q = tera::escape_html(q);
    if escaped_q.is_empty() {
        return escaped_title;
    }
    escaped_title.replace(&escaped_q, &format!("<mark>{}</mark>", escaped_q))
}

/// 전체 게시판 통합검색 (D-021): 목록 권한이 있는 게시판만, 비밀글 제외
pub async fn search(
    State(state): State<AppState>,
    session: Session,
    Query(params): Query<SearchParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let q = params.q.unwrap_or_default().trim().to_string();

    let mut results: Vec<SearchRow> = Vec::new();
    let mut wiki_results: Vec<WikiHit> = Vec::new();
    if !q.is_empty() {
        // 인기검색어 집계용 로그 (D-022)
        sqlx::query("INSERT INTO search_log (keyword) VALUES ($1)")
            .bind(&q)
            .execute(&state.pool)
            .await?;
        let like = format!("%{}%", q);
        let lang = crate::handlers::ui_lang(&state, &session).await;
        let gs = crate::i18n::translate(&lang, "common.guest_suffix");
        results = sqlx::query_as::<_, SearchRow>(
            &format!(
                r#"SELECT p.id, p.title,
                      COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                      {bname} AS board_name, b.slug AS board_slug, p.created_at,
                      (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count
               FROM posts p
               JOIN boards b ON b.id = p.board_id
               LEFT JOIN users u ON u.id = p.user_id{bjoin}
               WHERE b.list_level <= $1 AND b.audience = 'site'
                 AND (p.title ILIKE $2 OR p.content ILIKE $2{tr_or})
                 AND (NOT p.is_secret OR (p.user_id IS NOT NULL AND p.user_id = $3))
                 AND NOT p.is_draft
               ORDER BY p.id DESC LIMIT 50"#,
                bname = crate::handlers::localize::BOARD_NAME,
                bjoin = crate::handlers::localize::board_join(4),
                // 번역문으로도 찾는다 (D-290)
                tr_or = crate::handlers::localize::post_search_or(2)
            )
            .replace(" (손님)", &gs),
        )
        .bind(level_of(&user))
        .bind(&like)
        .bind(user.as_ref().map(|u| u.id).unwrap_or(0))
        .bind(&lang)
        .fetch_all(&state.pool)
        .await?;
        crate::handlers::localize::overlay_posts(&state, &lang, &mut results, |r| r.id, |r, t| {
            r.title = crate::handlers::localize::pick_owned(&t.title, &r.title);
        })
        .await?;
        // 위키 문서도 통합검색에 포함 (D-055) — 위키는 공개 읽기(읽기 레벨 게이트 없음)
        wiki_results = sqlx::query_as::<_, WikiHit>(
            r#"SELECT title, updated_at FROM wiki_pages
               WHERE title ILIKE $1 OR content ILIKE $1
               ORDER BY updated_at DESC LIMIT 30"#,
        )
        .bind(&like)
        .fetch_all(&state.pool)
        .await?;
    }
    for r in results.iter_mut() {
        r.title_hl = highlight(&r.title, &q);
    }
    for w in wiki_results.iter_mut() {
        w.title_hl = highlight(&w.title, &q);
    }

    // 인기검색어 TOP 10 (최근 30일, D-022)
    let popular = sqlx::query_as::<_, PopularKeyword>(
        r#"SELECT keyword, COUNT(*) AS cnt FROM search_log
           WHERE created_at > now() - interval '30 days'
           GROUP BY keyword ORDER BY cnt DESC, keyword LIMIT 10"#,
    )
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("q", &q);
    ctx.insert("results", &results);
    ctx.insert("wiki_results", &wiki_results);
    ctx.insert("popular", &popular);
    Ok(render(&state, "search.html", &ctx)?.into_response())
}

/// 통합검색 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    axum::Router::new().route("/search", axum::routing::get(search))
}
