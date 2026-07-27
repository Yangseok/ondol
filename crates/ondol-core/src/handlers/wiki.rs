//! 위키 (D-038): 제목 식별 문서 + 편집 이력 + [[위키링크]].
//! 조회/저장은 유스케이스(WikiService)에 위임하고, 이력/최근변경/목록 등 읽기 전용은
//! 단순 sqlx 핸들러로 둔다(D-036). 편집은 회원(설정 레벨) 이상, 본문은 ammonia 정화.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::application::wiki::{SaveRequest, WikiService};
use crate::auth::{current_user, has_cap, CurrentUser};
use crate::domain::access::Capability;
use crate::domain::wiki::{normalize_title, WikiError};
use crate::error::Result;
use crate::infrastructure::wiki_repository::SqlxWikiRepository;
use crate::AppState;

use super::{find_banned_word, page_context, render, setting_value};

fn service(state: &AppState) -> WikiService<SqlxWikiRepository> {
    WikiService::new(SqlxWikiRepository::new(state.pool.clone()))
}

// ----- 위키 접근제어 (D-047): 작성/편집 레벨 분리 + 문서 잠금 + 승인 -----

/// 위키 관리자(전체관리자 또는 '위키 관리' 권한 보유) — 잠금/승인 우회·관리 큐 접근 (D-048)
pub(crate) fn can_manage_wiki(user: &Option<CurrentUser>) -> bool {
    has_cap(user, Capability::Wiki)
}
fn user_level(user: &Option<CurrentUser>) -> i64 {
    user.as_ref().map(|u| u.level).unwrap_or(1)
}

/// (새 문서 작성 레벨, 기존 문서 편집 레벨)
async fn wiki_levels(state: &AppState) -> Result<(i64, i64)> {
    let create = setting_value(state, "wiki_create_level", "5").await?.parse().unwrap_or(5);
    let edit = setting_value(state, "wiki_edit_level", "2").await?.parse().unwrap_or(2);
    Ok((create, edit))
}

/// 새 문서를 만들 수 있는가 (작성 레벨)
async fn can_create(state: &AppState, user: &Option<CurrentUser>) -> Result<bool> {
    if can_manage_wiki(user) {
        return Ok(true);
    }
    let (create, _) = wiki_levels(state).await?;
    Ok(user_level(user) >= create)
}

/// 특정 문서를 저장할 수 있는가 — 잠금/존재여부/레벨 종합.
/// 잠긴 문서는 관리자만, 그 외엔 기존=편집레벨 / 신규=작성레벨.
pub(crate) async fn may_save(
    state: &AppState,
    user: &Option<CurrentUser>,
    exists: bool,
    is_locked: bool,
) -> Result<bool> {
    if can_manage_wiki(user) {
        return Ok(true);
    }
    if is_locked {
        return Ok(false);
    }
    let (create, edit) = wiki_levels(state).await?;
    Ok(user_level(user) >= if exists { edit } else { create })
}

pub(crate) async fn approval_required(state: &AppState) -> Result<bool> {
    Ok(setting_value(state, "wiki_require_approval", "0").await? == "1")
}

/// 문서 잠금 상태 조회 (없으면 false)
async fn page_locked(state: &AppState, title: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>("SELECT is_locked FROM wiki_pages WHERE title = $1")
        .bind(title)
        .fetch_optional(&state.pool)
        .await?
        .unwrap_or(false))
}

/// GET /wiki — 최근 변경 + 문서 목록
#[derive(serde::Deserialize)]
pub struct IndexParams {
    pub q: Option<String>,
}

pub async fn index(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<IndexParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let q = params.q.unwrap_or_default().trim().to_string();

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

    // 위키 전용 검색 (D-056) — 헤더의 통합검색과 별개로, 위키 문서만 대상
    #[derive(Serialize, sqlx::FromRow)]
    struct Hit {
        title: String,
        updated_at: chrono::DateTime<chrono::Utc>,
    }
    let search_results: Vec<Hit> = if q.is_empty() {
        Vec::new()
    } else {
        let like = format!("%{}%", q);
        sqlx::query_as(
            "SELECT title, updated_at FROM wiki_pages
             WHERE title ILIKE $1 OR content ILIKE $1
             ORDER BY updated_at DESC LIMIT 50",
        )
        .bind(&like)
        .fetch_all(&state.pool)
        .await?
    };

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("recent", &recent);
    ctx.insert("titles", &titles);
    ctx.insert("q", &q);
    ctx.insert("search_results", &search_results);
    ctx.insert("can_edit", &can_create(&state, &user).await?);
    // SEO (D-042): 위키 인덱스 canonical — og 제목도 UI 언어 (D-093 후속)
    ctx.insert("og_title", &crate::i18n::translate(&super::ui_lang(&state, &session).await, "wiki.title"));
    ctx.insert("og_url", &format!("{}/wiki", state.config.site_url));
    Ok(render(&state, "wiki/index.html", &ctx)?.into_response())
}

/// GET /wiki/{title} — 문서 보기 (없으면 생성 안내)
pub async fn view(
    State(state): State<AppState>,
    session: Session,
    Path(title): Path<String>,
    axum::extract::Query(params): axum::extract::Query<ViewParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let title = normalize_title(&title);

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("title", &title);
    ctx.insert("site_url", &state.config.site_url);
    ctx.insert("can_lock", &can_manage_wiki(&user)); // 관리자는 잠금/해제 가능
    if params.error.as_deref() == Some("locked") {
        ctx.insert("notice_error", &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "wiki.err.locked"));
    }
    if params.pending.is_some() {
        ctx.insert("notice", &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "wiki.msg.approval_queued"));
    }

    // SEO (D-041): OG/Twitter 공용 메타. 위키는 대표 이미지가 없어 image는 비움.
    let canonical = format!("{}/wiki/{}", state.config.site_url, title);
    ctx.insert("og_title", &title);
    ctx.insert(
        "og_desc",
        &format!("{}{title}", crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "wiki.doc_meta_prefix")),
    );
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
                            { "@type": "ListItem", "position": 1, "name": crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "wiki.title"), "item": format!("{}/wiki", state.config.site_url) },
                            { "@type": "ListItem", "position": 2, "name": title, "item": canonical },
                        ],
                    },
                ],
            });
            ctx.insert("jsonld", &crate::seo::ld_json(&graph));
            let locked = rendered.page.is_locked;
            ctx.insert("is_locked", &locked);
            ctx.insert("page", &rendered.page);
            ctx.insert("content_html", &rendered.html);
            ctx.insert("backlinks", &backlinks);
            ctx.insert("exists", &true);
            ctx.insert("can_edit", &may_save(&state, &user, true, locked).await?);
        }
        None => {
            ctx.insert("exists", &false);
            ctx.insert("is_locked", &false);
            ctx.insert("can_edit", &can_create(&state, &user).await?);
        }
    }
    Ok(render(&state, "wiki/view.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ViewParams {
    pub error: Option<String>,
    pub pending: Option<String>,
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
    let title = normalize_title(&title);
    let row: Option<(String, bool)> =
        sqlx::query_as("SELECT content, is_locked FROM wiki_pages WHERE title = $1")
            .bind(&title)
            .fetch_optional(&state.pool)
            .await?;
    let exists = row.is_some();
    let locked = row.as_ref().map(|r| r.1).unwrap_or(false);
    if !may_save(&state, &user, exists, locked).await? {
        // 잠긴 문서는 안내, 그 외엔 로그인/권한 부족
        if locked && !can_manage_wiki(&user) {
            return Ok(Redirect::to(&format!("/wiki/{}?error=locked", urlencode(&title))).into_response());
        }
        return Ok(Redirect::to("/login").into_response());
    }
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("is_new", &false);
    ctx.insert("title", &title);
    ctx.insert("exists", &exists);
    ctx.insert("content", &row.map(|r| r.0).unwrap_or_default());
    // 비관리자의 기존 문서 편집이 승인 대기로 가는 경우 안내
    ctx.insert("approval", &(exists && !can_manage_wiki(&user) && approval_required(&state).await?));
    if params.error.as_deref() == Some("banned") {
        ctx.insert("error", &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "wiki.err.banned"));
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
    let title = normalize_title(&title);
    let row: Option<(i64, bool)> =
        sqlx::query_as("SELECT id, is_locked FROM wiki_pages WHERE title = $1")
            .bind(&title)
            .fetch_optional(&state.pool)
            .await?;
    let exists = row.is_some();
    let locked = row.as_ref().map(|r| r.1).unwrap_or(false);
    if !may_save(&state, &user, exists, locked).await? {
        if locked && !can_manage_wiki(&user) {
            return Ok(Redirect::to(&format!("/wiki/{}?error=locked", urlencode(&title))));
        }
        return Ok(Redirect::to("/login"));
    }
    let content = super::post::sanitize_html(form.content.trim());

    // 금지어 (D-021)
    let banned = setting_value(&state, "banned_words", "").await?;
    if find_banned_word(&banned, &[&title, &content]).is_some() {
        return Ok(Redirect::to(&format!("/wiki/{}/edit?error=banned", urlencode(&title))));
    }

    let editor_name = user.as_ref().map(|u| u.nickname.clone()).unwrap_or_default();

    // 승인 워크플로 (D-047): 비관리자의 기존 문서 편집은 대기 리비전으로 접수(본문 미반영).
    // 새 문서 작성은 작성 레벨(기본 우수회원)로 이미 제한되므로 즉시 반영한다.
    if exists && !can_manage_wiki(&user) && approval_required(&state).await? {
        if content.trim().is_empty() {
            return Ok(Redirect::to(&format!("/wiki/{}/edit", urlencode(&title))));
        }
        let page_id = row.expect("exists").0;
        sqlx::query(
            r#"INSERT INTO wiki_revisions (page_id, content, editor_id, editor_name, comment, pending)
               VALUES ($1, $2, $3, $4, $5, true)"#,
        )
        .bind(page_id)
        .bind(&content)
        .bind(user.as_ref().map(|u| u.id))
        .bind(&editor_name)
        .bind(form.comment.trim().chars().take(200).collect::<String>())
        .execute(&state.pool)
        .await?;
        return Ok(Redirect::to(&format!("/wiki/{}?pending=1", urlencode(&title))));
    }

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

/// 위키 저장 유스케이스를 크레이트 내부에 노출한다 (D-138).
///
/// 스튜디오 발행(`studio::publish`)이 `wiki_pages`에 직접 upsert 하면서 리비전을 남기지 않던 것을
/// 이 경로로 모은다 — **저장 규칙이 갈라지지 않게 하는 단일 진입점**.
/// 권한·잠금·승인·금지어 검사는 호출자가 먼저 수행한다(경로마다 판정 시점이 달라서).
/// 스튜디오의 위키 발행이 쓰는 저장 경로 (D-138) — 잠금·레벨·승인·금지어·리비전을
/// 전부 거치게 하려고 뽑아 둔 것이다. 위키 자체 화면은 자기 핸들러에서 저장하므로,
/// **스튜디오가 꺼져 있으면 호출부가 없다** (D-163).
#[cfg(feature = "studio")]
pub(crate) async fn save_via_service(
    state: &AppState,
    request: crate::application::wiki::SaveRequest,
) -> Result<()> {
    // 빈 제목·본문은 유스케이스가 걸러낸다(발행 경로에선 정상 입력이므로 무시해도 안전)
    let _ = service(state).save(request).await?;
    Ok(())
}

/// 새 문서 프리필(제목/내용) — AI 묶음 작성기 등이 결과를 넘길 때 사용 (D-064)
#[derive(Deserialize)]
pub struct NewPrefill {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
}

/// GET /wiki/new — 새 문서 에디터 (제목 입력란 포함, D-056).
/// 제목을 URL로 먼저 정하지 않고 에디터에서 제목+내용을 함께 입력한다.
/// `?title=&content=` 쿼리로 프리필 가능(검토 후 저장 — 자동 생성 아님).
pub async fn new_form(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(pre): axum::extract::Query<NewPrefill>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if !may_save(&state, &user, false, false).await? {
        return Ok(Redirect::to("/login").into_response());
    }
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("is_new", &true);
    ctx.insert("exists", &false);
    ctx.insert("title", &pre.title);
    ctx.insert("content", &pre.content);
    Ok(render(&state, "wiki/edit.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct NewForm {
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub comment: String,
}

/// 새 문서 에디터를 에러와 함께 다시 보여준다(입력값 보존).
async fn new_error(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
    form: &NewForm,
    msg: &str,
) -> Result<Response> {
    let mut ctx = page_context(state, session, user).await?;
    ctx.insert("is_new", &true);
    ctx.insert("exists", &false);
    ctx.insert("title", &form.title);
    ctx.insert("content", &form.content);
    ctx.insert("error", msg);
    Ok(render(state, "wiki/edit.html", &ctx)?.into_response())
}

/// POST /wiki/new — 제목+내용으로 새 문서 생성 (D-056)
pub async fn create(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<NewForm>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if !may_save(&state, &user, false, false).await? {
        return Ok(Redirect::to("/login").into_response());
    }
    let title = normalize_title(&form.title);
    // 'new'는 라우트 예약어라 문서 제목으로 쓸 수 없다
    if title.is_empty() || title.eq_ignore_ascii_case("new") {
        return new_error(&state, &session, &user, &form, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "wiki.err.title_reserved")).await;
    }
    // 이미 있으면 중복 생성 대신 그 문서 편집으로 안내
    let dup: Option<(i64,)> = sqlx::query_as("SELECT id FROM wiki_pages WHERE title = $1")
        .bind(&title)
        .fetch_optional(&state.pool)
        .await?;
    if dup.is_some() {
        return Ok(Redirect::to(&format!("/wiki/{}/edit", urlencode(&title))).into_response());
    }
    let content = super::post::sanitize_html(form.content.trim());
    let banned = setting_value(&state, "banned_words", "").await?;
    if find_banned_word(&banned, &[&title, &content]).is_some() {
        return new_error(&state, &session, &user, &form, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "wiki.err.banned")).await;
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
        Ok(_) => Ok(Redirect::to(&format!("/wiki/{}", urlencode(&title))).into_response()),
        Err(WikiError::EmptyContent) | Err(WikiError::EmptyTitle) => {
            new_error(&state, &session, &user, &form, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "wiki.err.title_content")).await
        }
    }
}

/// POST /wiki/{title}/lock — 문서 보호 토글 (관리자 전용, D-047)
pub async fn toggle_lock(
    State(state): State<AppState>,
    session: Session,
    Path(title): Path<String>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !can_manage_wiki(&user) {
        return Ok(Redirect::to("/wiki"));
    }
    let title = normalize_title(&title);
    sqlx::query("UPDATE wiki_pages SET is_locked = NOT is_locked WHERE title = $1")
        .bind(&title)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to(&format!("/wiki/{}", urlencode(&title))))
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
    ctx.insert("can_edit", &may_save(&state, &user, true, page_locked(&state, &title).await?).await?);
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
    ctx.insert("can_edit", &may_save(&state, &user, true, page_locked(&state, &title).await?).await?);
    Ok(render(&state, "wiki/revision.html", &ctx)?.into_response())
}

/// POST /wiki/{title}/revert/{id} — 특정 리비전으로 되돌리기 (새 리비전 생성)
pub async fn revert(
    State(state): State<AppState>,
    session: Session,
    Path((title, rev_id)): Path<(String, i64)>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let title = normalize_title(&title);
    if !may_save(&state, &user, true, page_locked(&state, &title).await?).await? {
        return Ok(Redirect::to("/login"));
    }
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
        // 도메인 검증 실패(빈 내용 등)를 성공처럼 삼키지 않는다 (D-086) — 기존 판 내용이라
        // 사실상 발생하지 않지만, 발생하면 편집 화면과 같은 오류 안내로 돌려보낸다.
        if let Err(e) = service(&state)
            .save(SaveRequest {
                title: title.clone(),
                content,
                editor_id: user.as_ref().map(|u| u.id),
                editor_name,
                comment: format!("r{rev_id} 판으로 되돌림"),
            })
            .await?
        {
            tracing::warn!("[wiki] 되돌리기 검증 실패({title}): {e:?}");
            return Ok(Redirect::to(&format!("/wiki/{}?error=revert", urlencode(&title))));
        }
    }
    Ok(Redirect::to(&format!("/wiki/{}", urlencode(&title))))
}

// ----- 관리자 승인 큐 (D-047) -----

/// GET /admin/wiki — 승인 대기 편집 + 잠긴 문서 (관리자 전용)
pub async fn admin_queue(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    if !can_manage_wiki(&user) {
        return Ok(Redirect::to("/").into_response());
    }
    #[derive(Serialize, sqlx::FromRow)]
    struct Pending {
        id: i64,
        title: String,
        editor_name: String,
        comment: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    // 예전에는 `LIMIT 200` 고정이라 대기가 몰리면 201번째부터 **에러 없이 사라졌다** (D-165).
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM wiki_revisions WHERE pending")
            .fetch_one(&state.pool)
            .await?;
    let pager = crate::handlers::paginate(
        params.page.unwrap_or(1),
        total,
        crate::handlers::ADMIN_PER_PAGE,
    );
    let pending: Vec<Pending> = sqlx::query_as(
        r#"SELECT r.id, p.title, r.editor_name, r.comment, r.created_at
           FROM wiki_revisions r JOIN wiki_pages p ON p.id = r.page_id
           WHERE r.pending ORDER BY r.id DESC LIMIT $1 OFFSET $2"#,
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let locked: Vec<String> =
        sqlx::query_scalar("SELECT title FROM wiki_pages WHERE is_locked ORDER BY title")
            .fetch_all(&state.pool)
            .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("pending", &pending);
    ctx.insert("pager", &pager);
    ctx.insert("locked", &locked);
    Ok(render(&state, "admin/wiki.html", &ctx)?.into_response())
}

/// POST /admin/wiki/rev/{id}/approve — 대기 편집을 본문에 반영
pub async fn approve(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !can_manage_wiki(&user) {
        return Ok(Redirect::to("/"));
    }
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT page_id, content FROM wiki_revisions WHERE id = $1 AND pending")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((page_id, content)) = row {
        sqlx::query("UPDATE wiki_pages SET content = $1, updated_at = now() WHERE id = $2")
            .bind(&content)
            .bind(page_id)
            .execute(&state.pool)
            .await?;
        sqlx::query("UPDATE wiki_revisions SET pending = false WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/wiki"))
}

/// POST /admin/wiki/rev/{id}/reject — 대기 편집 폐기
pub async fn reject(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    if !can_manage_wiki(&user) {
        return Ok(Redirect::to("/"));
    }
    sqlx::query("DELETE FROM wiki_revisions WHERE id = $1 AND pending")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/wiki"))
}

/// 리다이렉트 Location용 경로 세그먼트 인코딩
fn urlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// 위키 라우트 (공개 + 승인 큐 관리, D-038/D-047) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/wiki", get(index))
        .route("/wiki/new", get(new_form).post(create))
        .route("/wiki/{title}", get(view))
        .route("/wiki/{title}/edit", get(edit_form).post(edit))
        .route("/wiki/{title}/history", get(history))
        .route("/wiki/{title}/rev/{id}", get(revision))
        .route("/wiki/{title}/revert/{id}", post(revert))
        .route("/wiki/{title}/lock", post(toggle_lock))
        // 위키 승인 큐 (D-047)
        .route("/admin/wiki", get(admin_queue))
        .route("/admin/wiki/rev/{id}/approve", post(approve))
        .route("/admin/wiki/rev/{id}/reject", post(reject))
}
