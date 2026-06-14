//! 위키 (D-038): 제목 식별 문서 + 편집 이력 + [[위키링크]].
//! 조회/저장은 유스케이스(WikiService)에 위임하고, 이력/최근변경/목록 등 읽기 전용은
//! 단순 sqlx 핸들러로 둔다(D-036). 편집은 회원(설정 레벨) 이상, 본문은 ammonia 정화.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::application::wiki::{SaveRequest, WikiService};
use crate::auth::{current_user, CurrentUser};
use crate::domain::wiki::{normalize_title, WikiError};
use crate::error::Result;
use crate::infrastructure::wiki_repository::SqlxWikiRepository;
use crate::AppState;

use super::{find_banned_word, page_context, render, setting_value};

fn service(state: &AppState) -> WikiService<SqlxWikiRepository> {
    WikiService::new(SqlxWikiRepository::new(state.pool.clone()))
}

/// 편집 가능 여부: 관리자 또는 레벨 ≥ wiki_edit_level (기본 2 = 회원)
async fn can_edit(state: &AppState, user: &Option<CurrentUser>) -> Result<bool> {
    let Some(u) = user else { return Ok(false) };
    if u.is_admin {
        return Ok(true);
    }
    let level: i64 = setting_value(state, "wiki_edit_level", "2").await?.parse().unwrap_or(2);
    Ok(u.level >= level)
}

/// GET /wiki — 최근 변경 + 문서 목록
pub async fn index(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;

    #[derive(Serialize, sqlx::FromRow)]
    struct Recent {
        title: String,
        rev_id: i64,
        editor_name: String,
        comment: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let recent: Vec<Recent> = sqlx::query_as(
        r#"SELECT p.title, r.id AS rev_id, r.editor_name, r.comment, r.created_at
           FROM wiki_revisions r JOIN wiki_pages p ON p.id = r.page_id
           ORDER BY r.id DESC LIMIT 30"#,
    )
    .fetch_all(&state.pool)
    .await?;
    let titles: Vec<String> =
        sqlx::query_scalar("SELECT title FROM wiki_pages ORDER BY title")
            .fetch_all(&state.pool)
            .await?;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("recent", &recent);
    ctx.insert("titles", &titles);
    ctx.insert("can_edit", &can_edit(&state, &user).await?);
    // SEO (D-042): 위키 인덱스 canonical
    ctx.insert("og_title", "위키");
    ctx.insert("og_url", &format!("{}/wiki", state.config.site_url));
    Ok(render(&state, "wiki/index.html", &ctx)?.into_response())
}

/// GET /wiki/{title} — 문서 보기 (없으면 생성 안내)
pub async fn view(
    State(state): State<AppState>,
    session: Session,
    Path(title): Path<String>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let title = normalize_title(&title);
    let editable = can_edit(&state, &user).await?;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("title", &title);
    ctx.insert("can_edit", &editable);
    ctx.insert("site_url", &state.config.site_url);

    // SEO (D-041): OG/Twitter 공용 메타. 위키는 대표 이미지가 없어 image는 비움.
    let canonical = format!("{}/wiki/{}", state.config.site_url, title);
    ctx.insert("og_title", &title);
    ctx.insert("og_desc", &format!("위키 문서: {title}"));
    ctx.insert("og_type", "article");
    ctx.insert("og_url", &canonical);
    ctx.insert("og_image", "");

    match service(&state).load(&title).await? {
        Some(rendered) => {
            // 백링크 (이 문서를 가리키는 문서)
            let backlinks: Vec<String> = sqlx::query_scalar(
                r#"SELECT title FROM wiki_pages
                   WHERE title <> $1 AND (content LIKE '%[[' || $1 || ']]%' OR content LIKE '%[[' || $1 || '|%')
                   ORDER BY title LIMIT 50"#,
            )
            .bind(&title)
            .fetch_all(&state.pool)
            .await?;
            // Article + BreadcrumbList JSON-LD (존재하는 문서만 색인 대상)
            let graph = serde_json::json!({
                "@context": "https://schema.org",
                "@graph": [
                    {
                        "@type": "Article",
                        "headline": title,
                        "url": canonical,
                        "mainEntityOfPage": canonical,
                        "dateModified": rendered.page.updated_at.to_rfc3339(),
                    },
                    {
                        "@type": "BreadcrumbList",
                        "itemListElement": [
                            { "@type": "ListItem", "position": 1, "name": "위키", "item": format!("{}/wiki", state.config.site_url) },
                            { "@type": "ListItem", "position": 2, "name": title, "item": canonical },
                        ],
                    },
                ],
            });
            ctx.insert("jsonld", &crate::seo::ld_json(&graph));
            ctx.insert("page", &rendered.page);
            ctx.insert("content_html", &rendered.html);
            ctx.insert("backlinks", &backlinks);
            ctx.insert("exists", &true);
        }
        None => {
            ctx.insert("exists", &false);
        }
    }
    Ok(render(&state, "wiki/view.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct EditFormParams {
    pub error: Option<String>,
}

/// GET /wiki/{title}/edit — 편집 폼
pub async fn edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(title): Path<String>,
    axum::extract::Query(params): axum::extract::Query<EditFormParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if !can_edit(&state, &user).await? {
        return Ok(Redirect::to("/login").into_response());
    }
    let title = normalize_title(&title);
    let existing: Option<String> =
        sqlx::query_scalar("SELECT content FROM wiki_pages WHERE title = $1")
            .bind(&title)
            .fetch_optional(&state.pool)
            .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("title", &title);
    ctx.insert("content", &existing.unwrap_or_default());
    if params.error.as_deref() == Some("banned") {
        ctx.insert("error", "금지어가 포함되어 저장할 수 없습니다.");
    }
    Ok(render(&state, "wiki/edit.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct EditForm {
    pub content: String,
    #[serde(default)]
    pub comment: String,
}

/// POST /wiki/{title}/edit — 저장 (리비전 기록)
pub async fn edit(
    State(state): State<AppState>,
    session: Session,
    Path(title): Path<String>,
    Form(form): Form<EditForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !can_edit(&state, &user).await? {
        return Ok(Redirect::to("/login"));
    }
    let title = normalize_title(&title);
    let content = super::post::sanitize_html(form.content.trim());

    // 금지어 (D-021)
    let banned = setting_value(&state, "banned_words", "").await?;
    if find_banned_word(&banned, &[&title, &content]).is_some() {
        return Ok(Redirect::to(&format!("/wiki/{}/edit?error=banned", urlencode(&title))));
    }

    let editor_name = user.as_ref().map(|u| u.nickname.clone()).unwrap_or_default();
    let request = SaveRequest {
        title: title.clone(),
        content,
        editor_id: user.as_ref().map(|u| u.id),
        editor_name,
        comment: form.comment.trim().chars().take(200).collect(),
    };
    match service(&state).save(request).await? {
        Ok(_) => Ok(Redirect::to(&format!("/wiki/{}", urlencode(&title)))),
        Err(WikiError::EmptyContent) | Err(WikiError::EmptyTitle) => {
            Ok(Redirect::to(&format!("/wiki/{}/edit", urlencode(&title))))
        }
    }
}

/// GET /wiki/{title}/history — 편집 이력
pub async fn history(
    State(state): State<AppState>,
    session: Session,
    Path(title): Path<String>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let title = normalize_title(&title);

    #[derive(Serialize, sqlx::FromRow)]
    struct Rev {
        id: i64,
        editor_name: String,
        comment: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let revs: Vec<Rev> = sqlx::query_as(
        r#"SELECT r.id, r.editor_name, r.comment, r.created_at
           FROM wiki_revisions r JOIN wiki_pages p ON p.id = r.page_id
           WHERE p.title = $1 ORDER BY r.id DESC"#,
    )
    .bind(&title)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("title", &title);
    ctx.insert("revisions", &revs);
    ctx.insert("can_edit", &can_edit(&state, &user).await?);
    Ok(render(&state, "wiki/history.html", &ctx)?.into_response())
}

/// GET /wiki/{title}/rev/{id} — 특정 리비전 보기
pub async fn revision(
    State(state): State<AppState>,
    session: Session,
    Path((title, rev_id)): Path<(String, i64)>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let title = normalize_title(&title);

    #[derive(sqlx::FromRow)]
    struct RevDetail {
        content: String,
        editor_name: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let Some(rev): Option<RevDetail> = sqlx::query_as(
        r#"SELECT r.content, r.editor_name, r.created_at
           FROM wiki_revisions r JOIN wiki_pages p ON p.id = r.page_id
           WHERE r.id = $1 AND p.title = $2"#,
    )
    .bind(rev_id)
    .bind(&title)
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(Redirect::to(&format!("/wiki/{}/history", urlencode(&title))).into_response());
    };

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("title", &title);
    ctx.insert("rev_id", &rev_id);
    ctx.insert("content_html", &rev.content);
    ctx.insert("editor_name", &rev.editor_name);
    ctx.insert("created_at", &rev.created_at);
    ctx.insert("can_edit", &can_edit(&state, &user).await?);
    Ok(render(&state, "wiki/revision.html", &ctx)?.into_response())
}

/// POST /wiki/{title}/revert/{id} — 특정 리비전으로 되돌리기 (새 리비전 생성)
pub async fn revert(
    State(state): State<AppState>,
    session: Session,
    Path((title, rev_id)): Path<(String, i64)>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !can_edit(&state, &user).await? {
        return Ok(Redirect::to("/login"));
    }
    let title = normalize_title(&title);
    let content: Option<String> = sqlx::query_scalar(
        r#"SELECT r.content FROM wiki_revisions r JOIN wiki_pages p ON p.id = r.page_id
           WHERE r.id = $1 AND p.title = $2"#,
    )
    .bind(rev_id)
    .bind(&title)
    .fetch_optional(&state.pool)
    .await?;
    if let Some(content) = content {
        let editor_name = user.as_ref().map(|u| u.nickname.clone()).unwrap_or_default();
        let _ = service(&state)
            .save(SaveRequest {
                title: title.clone(),
                content,
                editor_id: user.as_ref().map(|u| u.id),
                editor_name,
                comment: format!("r{rev_id} 판으로 되돌림"),
            })
            .await?;
    }
    Ok(Redirect::to(&format!("/wiki/{}", urlencode(&title))))
}

/// 리다이렉트 Location용 경로 세그먼트 인코딩
fn urlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}
