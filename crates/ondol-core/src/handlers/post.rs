use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder,
};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;
use uuid::Uuid;

use crate::application::edit_post::{
    DeletePostService, EditPostRequest, EditPostService,
};
use crate::application::write_post::{PostRequest, WritePostService};
use crate::auth::{current_user, is_board_admin, level_of};
use crate::domain::post::PostAuthor;
use crate::entities::{attachments, boards, post_votes, posts, reports, scraps, users};
use crate::error::Result;
use crate::infrastructure::post_repository::SeaOrmPostRepository;
use crate::{points, AppState};

use super::{check_write_interval, find_banned_word, mark_write, page_context, render, setting_value};
use crate::security::{new_captcha, verify_captcha};

const PER_PAGE: i64 = 15;

// 목록 카드/행 공통 SELECT (블로그 요약·대표이미지 포함). 뒤에 JOIN/WHERE를 붙여 재사용한다.
const LIST_SELECT: &str = r#"SELECT p.id, p.title, p.hit, p.category, p.is_notice, p.is_secret, p.likes,
              p.reply_depth, p.created_at, p.summary, p.cover_image,
              COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
              (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count,
              (SELECT a.stored_name FROM attachments a
                WHERE a.post_id = p.id AND a.deleted_at IS NULL
                  AND (a.filename ILIKE '%.jpg' OR a.filename ILIKE '%.jpeg'
                       OR a.filename ILIKE '%.png' OR a.filename ILIKE '%.gif'
                       OR a.filename ILIKE '%.webp')
                ORDER BY a.id LIMIT 1) AS thumb
       FROM posts p LEFT JOIN users u ON u.id = p.user_id"#;

// 목록은 작성자 닉네임 조인 + 댓글 수/썸네일 집계 + 검색 + 카테고리 + 페이지네이션이 섞인
// 복잡한 쿼리라 sqlx 원시 SQL을 사용한다 (D-003).
#[derive(Serialize, sqlx::FromRow)]
struct PostRow {
    id: i64,
    title: String,
    hit: i64,
    category: String,
    is_notice: bool,
    is_secret: bool,
    likes: i64,
    reply_depth: i64,
    created_at: DateTime<Utc>,
    nickname: String,
    comment_count: i64,
    thumb: Option<String>,
    // 블로그 스킨 (D-037)
    summary: String,
    cover_image: String,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct PostDetail {
    pub id: i64,
    pub board_id: i64,
    pub user_id: Option<i64>,
    pub title: String,
    pub content: String,
    pub hit: i64,
    pub category: String,
    pub is_notice: bool,
    pub is_secret: bool,
    pub likes: i64,
    pub dislikes: i64,
    pub is_draft: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: Option<DateTime<Utc>>,
    pub nickname: String,
    pub avatar: String,
    pub summary: String,
    pub cover_image: String,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct CommentRow {
    pub id: i64,
    pub user_id: Option<i64>,
    pub parent_id: Option<i64>,
    pub depth: i64,
    pub content: String,
    pub likes: i64,
    pub is_secret: bool,
    pub created_at: DateTime<Utc>,
    pub nickname: String,
    pub avatar: String,
}

#[derive(Deserialize)]
pub struct ListParams {
    pub page: Option<i64>,
    pub q: Option<String>,
    pub cat: Option<String>,
    pub error: Option<String>,
}

#[derive(Deserialize)]
pub struct ViewParams {
    pub reply: Option<i64>,
    /// 댓글 작성 실패 사유 (captcha/guest/interval/banned)
    pub cerror: Option<String>,
}

#[derive(Deserialize)]
pub struct FormParams {
    pub error: Option<String>,
    /// 답변글 대상 원글 id (D-022)
    pub reply_to: Option<i64>,
}

/// 멀티파트 글 폼 (제목/내용/카테고리/공지/비밀글/비회원 정보 + 첨부파일)
struct PostInput {
    title: String,
    content: String,
    category: String,
    is_notice: bool,
    is_secret: bool,
    guest_name: String,
    guest_password: String,
    captcha: String,
    reply_to: String,
    save_draft: bool,
    // 블로그 스킨 (D-037)
    summary: String,
    cover_image: String,
    tags: String,
    files: Vec<(String, Bytes)>,
}

async fn parse_post_multipart(mut multipart: Multipart) -> Result<PostInput> {
    let mut input = PostInput {
        title: String::new(),
        content: String::new(),
        category: String::new(),
        is_notice: false,
        is_secret: false,
        guest_name: String::new(),
        guest_password: String::new(),
        captcha: String::new(),
        reply_to: String::new(),
        save_draft: false,
        summary: String::new(),
        cover_image: String::new(),
        tags: String::new(),
        files: Vec::new(),
    };
    while let Some(field) = multipart.next_field().await.map_err(anyhow::Error::from)? {
        match field.name().unwrap_or("") {
            "title" => input.title = field.text().await.map_err(anyhow::Error::from)?,
            "content" => input.content = field.text().await.map_err(anyhow::Error::from)?,
            "category" => input.category = field.text().await.map_err(anyhow::Error::from)?,
            "is_notice" => input.is_notice = true,
            "is_secret" => input.is_secret = true,
            "guest_name" => input.guest_name = field.text().await.map_err(anyhow::Error::from)?,
            "guest_password" => input.guest_password = field.text().await.map_err(anyhow::Error::from)?,
            "captcha" => input.captcha = field.text().await.map_err(anyhow::Error::from)?,
            "reply_to" => input.reply_to = field.text().await.map_err(anyhow::Error::from)?,
            "save_draft" => input.save_draft = true,
            "summary" => input.summary = field.text().await.map_err(anyhow::Error::from)?,
            "cover_image" => input.cover_image = field.text().await.map_err(anyhow::Error::from)?,
            "tags" => input.tags = field.text().await.map_err(anyhow::Error::from)?,
            "files" => {
                let filename = field.file_name().unwrap_or("").to_string();
                if !filename.is_empty() {
                    let data = field.bytes().await.map_err(anyhow::Error::from)?;
                    if !data.is_empty() {
                        input.files.push((filename, data));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(input)
}

/// 본문 HTML 정화 (D-008): 웹 에디터 출력에서 스크립트 등 위험 요소를 제거한다.
/// 에디터의 붙여넣기 이미지(base64 data URL)를 허용하기 위해 data 스킴을 추가한다.
pub fn sanitize_html(html: &str) -> String {
    let mut builder = ammonia::Builder::default();
    builder.url_schemes(["http", "https", "mailto", "data"].into_iter().collect());
    builder.clean(html).to_string()
}

async fn save_attachments(
    state: &AppState,
    post_id: i64,
    board_slug: &str,
    files: &[(String, Bytes)],
) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    // 게시판별 하위 폴더 (D-065): uploads/<slug>/attach/. slug는 [a-z0-9-_]·불변이라 안전.
    // stored_name에 상대경로로 저장되므로 과거 루트/attach/에 저장된 파일도 그대로 호환된다.
    let dir = format!("{board_slug}/attach");
    let upload_dir = std::path::Path::new(&state.config.upload_dir);
    tokio::fs::create_dir_all(upload_dir.join(&dir)).await.map_err(anyhow::Error::from)?;
    for (filename, data) in files {
        let ext: String = filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect::<String>()
            .to_lowercase();
        let stored = if ext.is_empty() {
            format!("{dir}/{}", Uuid::new_v4())
        } else {
            format!("{dir}/{}.{}", Uuid::new_v4(), ext)
        };
        tokio::fs::write(upload_dir.join(&stored), data)
            .await
            .map_err(anyhow::Error::from)?;
        attachments::ActiveModel {
            post_id: Set(post_id),
            filename: Set(filename.clone()),
            stored_name: Set(stored),
            size: Set(data.len() as i64),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(())
}

pub fn board_categories(board: &boards::Model) -> Vec<String> {
    board
        .categories
        .split('|')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub async fn find_board(state: &AppState, slug: &str) -> Result<Option<boards::Model>> {
    Ok(boards::Entity::find()
        .filter(boards::Column::Slug.eq(slug))
        .one(&state.db)
        .await?)
}

pub async fn list(
    State(state): State<AppState>,
    session: Session,
    Path(slug): Path<String>,
    Query(params): Query<ListParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(board) = find_board(&state, &slug).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    // 목록 권한 (D-019)
    if level_of(&user) < board.list_level {
        return Ok(Redirect::to("/").into_response());
    }

    let q = params.q.unwrap_or_default();
    let cat = params.cat.unwrap_or_default();
    let like = format!("%{}%", q);
    let page = params.page.unwrap_or(1).max(1);

    // 검색 시 비밀글은 검색 대상에서 제외 (제목/본문 유출 방지, 관리 권한자는 예외)
    let privileged = is_board_admin(&user, &board);
    let searching = !q.is_empty();

    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM posts p
           WHERE p.board_id = $1 AND (p.title ILIKE $2 OR p.content ILIKE $2)
             AND ($3 = '' OR p.category = $3)
             AND NOT p.is_notice AND NOT p.is_draft
             AND (NOT $4 OR $5 OR NOT p.is_secret)"#,
    )
    .bind(board.id)
    .bind(&like)
    .bind(&cat)
    .bind(searching)
    .bind(privileged)
    .fetch_one(&state.pool)
    .await?;
    let total_pages = ((total + PER_PAGE - 1) / PER_PAGE).max(1);
    let page = page.min(total_pages);

    // 공지 고정글: 페이지와 무관하게 목록 상단에 항상 표시
    let notices = sqlx::query_as::<_, PostRow>(&format!(
        "{LIST_SELECT} WHERE p.board_id = $1 AND p.is_notice AND NOT p.is_draft ORDER BY p.id DESC"
    ))
    .bind(board.id)
    .fetch_all(&state.pool)
    .await?;

    let posts = sqlx::query_as::<_, PostRow>(&format!(
        r#"{LIST_SELECT}
           WHERE p.board_id = $1 AND (p.title ILIKE $2 OR p.content ILIKE $2)
             AND ($3 = '' OR p.category = $3)
             AND NOT p.is_notice AND NOT p.is_draft
             AND (NOT $6 OR $7 OR NOT p.is_secret)
           ORDER BY COALESCE(p.reply_root, p.id) DESC, p.id ASC LIMIT $4 OFFSET $5"#
    ))
    .bind(board.id)
    .bind(&like)
    .bind(&cat)
    .bind(PER_PAGE)
    .bind((page - 1) * PER_PAGE)
    .bind(searching)
    .bind(privileged)
    .fetch_all(&state.pool)
    .await?;

    let can_write = user.is_some() && level_of(&user) >= board.write_level;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("board", &board);
    ctx.insert("categories", &board_categories(&board));
    ctx.insert("posts", &posts);
    ctx.insert("total", &total);
    ctx.insert("page", &page);
    ctx.insert("total_pages", &total_pages);
    ctx.insert("q", &q);
    ctx.insert("cat", &cat);
    ctx.insert("can_write", &can_write);
    ctx.insert("notices", &notices);
    // 블로그 스킨 (D-037): 사이드바 인기 태그 클라우드
    if board.skin == "blog" {
        #[derive(Serialize, sqlx::FromRow)]
        struct TagCount {
            tag: String,
            count: i64,
        }
        let cloud: Vec<TagCount> = sqlx::query_as(
            r#"SELECT pt.tag, COUNT(*) AS count FROM post_tags pt
               JOIN posts p ON p.id = pt.post_id
               WHERE p.board_id = $1 AND NOT p.is_draft
               GROUP BY pt.tag ORDER BY count DESC, pt.tag LIMIT 30"#,
        )
        .bind(board.id)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("tag_cloud", &cloud);
    }
    match params.error.as_deref() {
        Some("read") => ctx.insert("error_msg", &format!("이 게시판의 글을 읽으려면 레벨 {} 이상이 필요합니다.", board.read_level)),
        Some("secret") => ctx.insert("error_msg", "비밀글은 작성자와 관리자만 열람할 수 있습니다."),
        _ => {}
    }
    // SEO (D-042): 목록은 검색/페이지/카테고리 필터와 무관하게 정리된 URL로 canonical → 중복 색인 방지
    ctx.insert("og_title", &board.name);
    if !board.description.is_empty() {
        ctx.insert("og_desc", &board.description);
    }
    ctx.insert("og_url", &format!("{}/board/{}", state.config.site_url, board.slug));
    // 스킨 패키지(D-066): skins/<skin>/board.html 설치 시 사용, 없으면 코어 board.html
    let tmpl = crate::handlers::skin_template(&state, &board.skin, "board.html");
    Ok(render(&state, &tmpl, &ctx)?.into_response())
}

/// GET /board/{slug}/tag/{tag} — 블로그 태그별 글 목록 (board.html 블로그 카드 재사용)
pub async fn tag_list(
    State(state): State<AppState>,
    session: Session,
    Path((slug, tag)): Path<(String, String)>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(board) = find_board(&state, &slug).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    if level_of(&user) < board.list_level {
        return Ok(Redirect::to("/").into_response());
    }
    let privileged = is_board_admin(&user, &board);
    let posts = sqlx::query_as::<_, PostRow>(&format!(
        r#"{LIST_SELECT}
           JOIN post_tags pt ON pt.post_id = p.id
           WHERE p.board_id = $1 AND pt.tag = $2
             AND NOT p.is_notice AND NOT p.is_draft
             AND (NOT $3 OR NOT p.is_secret)
           ORDER BY p.id DESC LIMIT 100"#
    ))
    .bind(board.id)
    .bind(&tag)
    .bind(!privileged)
    .fetch_all(&state.pool)
    .await?;

    let can_write = user.is_some() && level_of(&user) >= board.write_level;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("board", &board);
    ctx.insert("categories", &Vec::<String>::new());
    ctx.insert("posts", &posts);
    ctx.insert("notices", &Vec::<PostRow>::new());
    ctx.insert("total", &(posts.len() as i64));
    ctx.insert("page", &1i64);
    ctx.insert("total_pages", &1i64);
    ctx.insert("q", &"");
    ctx.insert("cat", &"");
    ctx.insert("can_write", &can_write);
    ctx.insert("active_tag", &tag);
    // SEO (D-042): 태그 목록 canonical
    ctx.insert("og_title", &format!("{} · {}", tag, board.name));
    ctx.insert("og_url", &format!("{}/board/{}/tag/{}", state.config.site_url, board.slug, tag));
    let tmpl = crate::handlers::skin_template(&state, &board.skin, "board.html");
    Ok(render(&state, &tmpl, &ctx)?.into_response())
}

fn form_error_message(key: &str, max_upload_mb: usize) -> Option<String> {
    match key {
        "upload" => Some(format!("업로드에 실패했습니다. 첨부파일 총 용량이 {}MB를 넘지 않는지 확인하세요.", max_upload_mb)),
        "captcha" => Some("자동등록 방지 답이 올바르지 않습니다. 다시 시도해 주세요.".to_string()),
        "guest" => Some("비회원 글쓰기는 이름과 4자 이상의 비밀번호가 필요합니다.".to_string()),
        "interval" => Some("도배 방지: 잠시 후 다시 작성해 주세요.".to_string()),
        "banned" => Some("금지어가 포함되어 등록할 수 없습니다.".to_string()),
        _ => None,
    }
}

pub async fn write_form(
    State(state): State<AppState>,
    session: Session,
    Path(slug): Path<String>,
    Query(params): Query<FormParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(board) = find_board(&state, &slug).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    // 비회원은 write_level이 1인 게시판만 (D-021), 회원은 레벨 검사 (D-019)
    if user.is_none() && board.write_level > 1 {
        return Ok(Redirect::to("/login").into_response());
    }
    if user.is_some() && level_of(&user) < board.write_level {
        return Ok(Redirect::to(&format!("/board/{}", slug)).into_response());
    }

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("board", &board);
    ctx.insert("categories", &board_categories(&board));
    ctx.insert("mode", "write");
    ctx.insert("can_notice", &is_board_admin(&user, &board));
    if user.is_none() {
        ctx.insert("captcha_q", &new_captcha(&session).await?);
    }
    // 답변글 (D-022): 같은 게시판의 원글에만
    if let Some(rid) = params.reply_to {
        if let Some(parent) = posts::Entity::find_by_id(rid)
            .one(&state.db)
            .await?
            .filter(|p| p.board_id == board.id)
        {
            ctx.insert("reply_to", &parent.id);
            ctx.insert("reply_title", &format!("Re: {}", parent.title));
        }
    }
    if let Some(msg) = params.error.as_deref().and_then(|k| form_error_message(k, state.config.max_upload_mb)) {
        ctx.insert("error", &msg);
    }
    Ok(render(&state, "post_form.html", &ctx)?.into_response())
}

pub async fn write(
    State(state): State<AppState>,
    session: Session,
    Path(slug): Path<String>,
    multipart: Multipart,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(board) = find_board(&state, &slug).await? else {
        return Ok(Redirect::to("/"));
    };
    if user.is_none() && board.write_level > 1 {
        return Ok(Redirect::to("/login"));
    }
    if user.is_some() && level_of(&user) < board.write_level {
        return Ok(Redirect::to(&format!("/board/{}", slug)));
    }
    let back = |key: &str| Redirect::to(&format!("/board/{}/write?error={}", slug, key));

    // 파싱 실패(업로드 용량 초과 등)는 500 대신 작성 폼으로 되돌린다
    let Ok(input) = parse_post_multipart(multipart).await else {
        return Ok(back("upload"));
    };

    // 비회원: 캡차 + 이름/비밀번호 필수 (D-021)
    if user.is_none() {
        if !verify_captcha(&session, &input.captcha).await? {
            return Ok(back("captcha"));
        }
        if input.guest_name.trim().is_empty() || input.guest_password.len() < 4 {
            return Ok(back("guest"));
        }
    }
    // 도배 방지 (관리자 제외, D-021)
    let is_admin_user = user.as_ref().map(|u| u.is_admin).unwrap_or(false);
    if !is_admin_user && !check_write_interval(&state, &session).await? {
        return Ok(back("interval"));
    }

    let title = input.title.trim().to_string();
    let content = sanitize_html(input.content.trim());
    if title.is_empty() || content.is_empty() {
        return Ok(Redirect::to(&format!("/board/{}/write", slug)));
    }
    // 금지어 (D-021)
    let banned = setting_value(&state, "banned_words", "").await?;
    if find_banned_word(&banned, &[&title, &content]).is_some() {
        return Ok(back("banned"));
    }

    // 작성자(도메인) 구성 — 비회원 비밀번호는 인프라 직전에 해시
    let (author, writer_display) = match &user {
        Some(u) => (PostAuthor::Member { id: u.id }, u.nickname.clone()),
        None => (
            PostAuthor::Guest {
                name: input.guest_name.trim().to_string(),
                password_hash: crate::pwhash::hash(&input.guest_password).await?,
            },
            format!("{} (손님)", input.guest_name.trim()),
        ),
    };

    // ── 유스케이스 위임 (DDD, D-036): 카테고리/공지/답변스레드/임시저장 규칙은 도메인,
    //    저장·포인트·답변알림은 리포지토리. 첨부 저장과 세션 마킹은 컨트롤러가 한다. ──
    let service = WritePostService::new(SeaOrmPostRepository::new(state.db.clone()));
    let request = PostRequest {
        board_id: board.id,
        author,
        writer_display,
        title,
        sanitized_content: content,
        category: input.category.clone(),
        allowed_categories: board_categories(&board),
        is_secret: input.is_secret,
        requested_notice: input.is_notice,
        can_notice: is_board_admin(&user, &board),
        reply_to_raw: input.reply_to.clone(),
        requested_draft: input.save_draft,
        point_write: board.point_write,
        summary: input.summary.clone(),
        cover_image: input.cover_image.clone(),
        tags_raw: input.tags.clone(),
    };
    let outcome = match service.create(request).await? {
        Ok(o) => o,
        Err(_) => return Ok(Redirect::to(&format!("/board/{}/write", slug))),
    };

    save_attachments(&state, outcome.post_id, &board.slug, &input.files).await?;
    // 임시저장 (D-023): 포인트/알림/도배기록 없이 초안함으로
    if outcome.is_draft {
        return Ok(Redirect::to("/drafts"));
    }
    mark_write(&session).await?;
    // 웹훅 발행 (D-066 P3) — 헤드리스 프론트(Next 등)의 온디맨드 재검증 트리거. best-effort.
    crate::handlers::api::emit_event(
        &state,
        "post.created",
        serde_json::json!({ "id": outcome.post_id, "board": board.slug, "title": input.title }),
    )
    .await;
    // 자동 등업 평가 (D-058) — 회원 글 작성으로 포인트/글수가 올랐으니 점검. best-effort.
    if let Some(u) = &user {
        if let Err(e) = crate::application::promote_member::evaluate(&state, u.id).await {
            tracing::warn!("[promotion] 평가 실패(user {}): {}", u.id, e.message);
        }
    }
    Ok(Redirect::to(&format!("/post/{}", outcome.post_id)))
}

/// 댓글 트리 정렬: 부모 바로 아래에 자식들이 오도록 DFS 순서로 펼친다 (D-010)
pub fn order_comment_tree(rows: Vec<CommentRow>) -> Vec<CommentRow> {
    let mut children: HashMap<i64, Vec<CommentRow>> = HashMap::new();
    let mut roots: Vec<CommentRow> = Vec::new();
    for row in rows {
        match row.parent_id {
            None => roots.push(row),
            Some(p) => children.entry(p).or_default().push(row),
        }
    }
    fn dfs(node: CommentRow, children: &mut HashMap<i64, Vec<CommentRow>>, out: &mut Vec<CommentRow>) {
        let id = node.id;
        out.push(node);
        if let Some(kids) = children.remove(&id) {
            for kid in kids {
                dfs(kid, children, out);
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        dfs(root, &mut children, &mut out);
    }
    // 부모가 누락된 잔여 댓글(이론상 없음)도 잃지 않고 덧붙인다
    let mut leftovers: Vec<CommentRow> = children.into_values().flatten().collect();
    leftovers.sort_by_key(|c| c.id);
    out.extend(leftovers);
    out
}

pub async fn view(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(params): Query<ViewParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;

    // 조회수 중복 방지 (D-018): 세션에 본 글 목록을 기록해 새로고침으로 늘지 않게 한다
    let mut viewed: Vec<i64> = session.get("viewed_posts").await?.unwrap_or_default();
    if !viewed.contains(&id) {
        posts::Entity::update_many()
            .col_expr(posts::Column::Hit, Expr::col(posts::Column::Hit).add(1))
            .filter(posts::Column::Id.eq(id))
            .exec(&state.db)
            .await?;
        viewed.push(id);
        if viewed.len() > 200 {
            viewed.remove(0);
        }
        session.insert("viewed_posts", &viewed).await?;
    }

    let Some(post) = fetch_detail(&state, id).await? else {
        return Ok(Redirect::to("/").into_response());
    };

    let board = boards::Entity::find_by_id(post.board_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("게시판이 없습니다"))?;

    // 읽기 권한 (D-019): 부족하면 목록으로 돌려보내며 안내
    if level_of(&user) < board.read_level && !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/board/{}?error=read", board.slug)).into_response());
    }
    // 비밀글 (D-020): 작성자(회원)/게시판 관리 권한자만 열람
    let is_author = post.user_id.is_some() && user.as_ref().map(|u| u.id) == post.user_id;
    if post.is_secret && !is_author && !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/board/{}?error=secret", board.slug)).into_response());
    }
    // 임시저장 글 (D-023): 작성자/관리 권한자만
    if post.is_draft && !is_author && !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/board/{}", board.slug)).into_response());
    }

    let comments = sqlx::query_as::<_, CommentRow>(
        r#"SELECT c.id, c.user_id, c.parent_id, c.depth, c.content, c.likes, c.is_secret, c.created_at,
                  COALESCE(u.nickname, c.guest_name || ' (손님)') AS nickname,
                  COALESCE(u.avatar, '') AS avatar
           FROM comments c LEFT JOIN users u ON u.id = c.user_id
           WHERE c.post_id = $1 ORDER BY c.id"#,
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut comments = order_comment_tree(comments);

    // 비밀댓글 마스킹 (D-022): 관리 권한자/글 작성자/댓글 작성자만 내용 열람
    let viewer_id = user.as_ref().map(|u| u.id);
    let admin_view = is_board_admin(&user, &board);
    let post_author_view = post.user_id.is_some() && viewer_id == post.user_id;
    for c in comments.iter_mut() {
        let comment_author_view = c.user_id.is_some() && viewer_id == c.user_id;
        if c.is_secret && !admin_view && !post_author_view && !comment_author_view {
            c.content = "🔒 비밀댓글입니다.".to_string();
        }
    }

    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(id))
        .order_by_asc(attachments::Column::Id)
        .all(&state.db)
        .await?;

    // ?reply=댓글ID 로 들어오면 해당 댓글에 대한 답글 폼을 보여준다
    let reply_to = params
        .reply
        .and_then(|rid| comments.iter().find(|c| c.id == rid))
        .map(|c| (c.id, c.nickname.clone()));

    let can_edit = match &user {
        Some(u) => post.user_id == Some(u.id) || is_board_admin(&user, &board),
        None => false,
    };
    // 댓글 권한 (D-019): 회원이면서 comment_level 이상
    let can_comment = user.is_some()
        && (level_of(&user) >= board.comment_level || is_board_admin(&user, &board));
    // 다운로드 권한: 템플릿에서 안내용으로 사용
    let can_download = level_of(&user) >= board.download_level || is_board_admin(&user, &board);

    // 내 추천/스크랩 상태 (D-020)
    let (my_vote, scrapped) = match &user {
        Some(u) => (
            post_votes::Entity::find()
                .filter(post_votes::Column::PostId.eq(id))
                .filter(post_votes::Column::UserId.eq(u.id))
                .one(&state.db)
                .await?
                .map(|v| v.value),
            scraps::Entity::find()
                .filter(scraps::Column::PostId.eq(id))
                .filter(scraps::Column::UserId.eq(u.id))
                .one(&state.db)
                .await?
                .is_some(),
        ),
        None => (None, false),
    };

    // 글 이동 (D-022): 관리 권한자에게 게시판 목록 제공
    let move_boards = if is_board_admin(&user, &board) {
        boards::Entity::find()
            .order_by_asc(boards::Column::Id)
            .all(&state.db)
            .await?
    } else {
        Vec::new()
    };

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("my_vote", &my_vote);
    ctx.insert("scrapped", &scrapped);
    ctx.insert("move_boards", &move_boards);
    // 비회원 댓글용 캡차 (D-021)
    if user.is_none() && board.comment_level <= 1 {
        ctx.insert("captcha_q", &new_captcha(&session).await?);
    }
    if let Some(msg) = params.cerror.as_deref().and_then(|k| form_error_message(k, state.config.max_upload_mb)) {
        ctx.insert("comment_error", &msg);
    }
    ctx.insert("post", &post);
    ctx.insert("board", &board);
    ctx.insert("comments", &comments);
    ctx.insert("attachments", &files);
    ctx.insert("can_edit", &can_edit);
    ctx.insert("can_comment", &can_comment);
    ctx.insert("can_download", &can_download);
    if let Some((rid, rnick)) = reply_to {
        ctx.insert("reply_id", &rid);
        ctx.insert("reply_nick", &rnick);
    }

    // 블로그 스킨 (D-037): 태그 · 이전/다음 글 · 관련 글 · OG 메타
    let tags: Vec<String> = sqlx::query_scalar("SELECT tag FROM post_tags WHERE post_id = $1 ORDER BY tag")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    ctx.insert("tags", &tags);
    ctx.insert("site_url", &state.config.site_url);
    if board.skin == "blog" {
        #[derive(Serialize, sqlx::FromRow)]
        struct NavPost {
            id: i64,
            title: String,
        }
        // 같은 게시판의 발행글 기준 이전(더 오래된)/다음(더 최신) 글
        let prev: Option<NavPost> = sqlx::query_as(
            "SELECT id, title FROM posts WHERE board_id = $1 AND id < $2 AND NOT is_draft AND NOT is_notice ORDER BY id DESC LIMIT 1",
        )
        .bind(board.id)
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
        let next: Option<NavPost> = sqlx::query_as(
            "SELECT id, title FROM posts WHERE board_id = $1 AND id > $2 AND NOT is_draft AND NOT is_notice ORDER BY id ASC LIMIT 1",
        )
        .bind(board.id)
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
        ctx.insert("prev_post", &prev);
        ctx.insert("next_post", &next);

        // 관련 글: 태그를 공유하는 같은 게시판의 다른 글(없으면 같은 카테고리)
        #[derive(Serialize, sqlx::FromRow)]
        struct RelatedPost {
            id: i64,
            title: String,
            cover_image: String,
            created_at: DateTime<Utc>,
        }
        let related: Vec<RelatedPost> = sqlx::query_as(
            r#"SELECT DISTINCT p.id, p.title, p.cover_image, p.created_at
               FROM posts p JOIN post_tags pt ON pt.post_id = p.id
               WHERE p.board_id = $1 AND p.id <> $2 AND NOT p.is_draft AND NOT p.is_secret
                 AND pt.tag IN (SELECT tag FROM post_tags WHERE post_id = $2)
               ORDER BY p.id DESC LIMIT 4"#,
        )
        .bind(board.id)
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("related", &related);
    }

    // SEO (D-041): OG/Twitter 공용 메타 + Article/BreadcrumbList JSON-LD
    let canonical = format!("{}/post/{}", state.config.site_url, post.id);
    let og_image = crate::seo::abs_url(&state.config.site_url, &post.cover_image);
    ctx.insert("og_title", &post.title);
    ctx.insert("og_desc", &post.summary);
    ctx.insert("og_type", "article");
    ctx.insert("og_url", &canonical);
    ctx.insert("og_image", &og_image);

    let mut article = serde_json::json!({
        "@type": "Article",
        "headline": post.title,
        "url": canonical,
        "mainEntityOfPage": canonical,
        "datePublished": post.created_at.to_rfc3339(),
        "author": { "@type": "Person", "name": post.nickname },
    });
    if !post.summary.is_empty() {
        article["description"] = post.summary.clone().into();
    }
    if !og_image.is_empty() {
        article["image"] = og_image.clone().into();
    }
    if let Some(u) = post.updated_at {
        article["dateModified"] = u.to_rfc3339().into();
    }
    let breadcrumb = serde_json::json!({
        "@type": "BreadcrumbList",
        "itemListElement": [
            { "@type": "ListItem", "position": 1, "name": board.name,
              "item": format!("{}/board/{}", state.config.site_url, board.slug) },
            { "@type": "ListItem", "position": 2, "name": post.title, "item": canonical },
        ],
    });
    let graph = serde_json::json!({ "@context": "https://schema.org", "@graph": [article, breadcrumb] });
    ctx.insert("jsonld", &crate::seo::ld_json(&graph));

    Ok(render(&state, "post_view.html", &ctx)?.into_response())
}

pub async fn fetch_detail(state: &AppState, id: i64) -> Result<Option<PostDetail>> {
    Ok(sqlx::query_as::<_, PostDetail>(
        r#"SELECT p.id, p.board_id, p.user_id, p.title, p.content, p.hit, p.category,
                  p.is_notice, p.is_secret, p.likes, p.dislikes, p.is_draft,
                  p.created_at, p.updated_at, p.summary, p.cover_image,
                  COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                  COALESCE(u.avatar, '') AS avatar
           FROM posts p LEFT JOIN users u ON u.id = p.user_id WHERE p.id = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?)
}

async fn owned_post(
    state: &AppState,
    session: &Session,
    id: i64,
) -> Result<Option<(PostDetail, boards::Model)>> {
    let user = current_user(&state.db, session).await?;
    let Some(u) = &user else { return Ok(None) };
    let Some(post) = fetch_detail(state, id).await? else {
        return Ok(None);
    };
    let Some(board) = boards::Entity::find_by_id(post.board_id).one(&state.db).await? else {
        return Ok(None);
    };
    // 본인 글(회원)이거나 전체 관리자/게시판 부관리자 (D-019). 비회원 글은 관리자만
    if post.user_id != Some(u.id) && !is_board_admin(&user, &board) {
        return Ok(None);
    }
    Ok(Some((post, board)))
}

pub async fn edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(params): Query<FormParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some((post, board)) = owned_post(&state, &session, id).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)).into_response());
    };
    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(id))
        .order_by_asc(attachments::Column::Id)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("board", &board);
    ctx.insert("categories", &board_categories(&board));
    ctx.insert("post", &post);
    ctx.insert("attachments", &files);
    ctx.insert("mode", "edit");
    ctx.insert("can_notice", &is_board_admin(&user, &board));
    // 블로그 태그 프리필 (D-037)
    let tags: Vec<String> = sqlx::query_scalar("SELECT tag FROM post_tags WHERE post_id = $1 ORDER BY tag")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    ctx.insert("tags_str", &tags.join(", "));
    if params.error.as_deref() == Some("upload") {
        ctx.insert("error", &format!("업로드에 실패했습니다. 첨부파일 총 용량이 {}MB를 넘지 않는지 확인하세요.", state.config.max_upload_mb));
    }
    Ok(render(&state, "post_form.html", &ctx)?.into_response())
}

pub async fn edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    multipart: Multipart,
) -> Result<Redirect> {
    let Some((post, board)) = owned_post(&state, &session, id).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    };
    let Ok(input) = parse_post_multipart(multipart).await else {
        return Ok(Redirect::to(&format!("/post/{}/edit?error=upload", id)));
    };
    let content = sanitize_html(input.content.trim());
    let user = current_user(&state.db, &session).await?;

    // 재검증·초안발행·포인트는 유스케이스에 위임 (DDD, D-036)
    let service = EditPostService::new(SeaOrmPostRepository::new(state.db.clone()));
    let result = service
        .edit(EditPostRequest {
            post_id: post.id,
            author_id: post.user_id,
            point_write: board.point_write,
            title: input.title.clone(),
            sanitized_content: content,
            category: input.category.clone(),
            allowed_categories: board_categories(&board),
            is_secret: input.is_secret,
            requested_notice: input.is_notice,
            can_notice: is_board_admin(&user, &board),
            was_notice: post.is_notice,
            was_draft: post.is_draft,
            requested_save_draft: input.save_draft,
            summary: input.summary.clone(),
            cover_image: input.cover_image.clone(),
            tags_raw: input.tags.clone(),
        })
        .await?;
    let outcome = match result {
        Ok(o) => o,
        Err(_) => return Ok(Redirect::to(&format!("/post/{}/edit", id))),
    };

    save_attachments(&state, post.id, &board.slug, &input.files).await?;
    if outcome.keep_draft {
        return Ok(Redirect::to("/drafts"));
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

pub async fn delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some((post, board)) = owned_post(&state, &session, id).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    };
    // 업로드 파일은 디스크에서도 지운다 (DB 행은 삭제 시 CASCADE)
    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(post.id))
        .all(&state.db)
        .await?;
    for f in &files {
        let _ = tokio::fs::remove_file(std::path::Path::new(&state.config.upload_dir).join(&f.stored_name)).await;
    }
    // 삭제 + 포인트 회수는 유스케이스에 위임 (DDD, D-036)
    DeletePostService::new(SeaOrmPostRepository::new(state.db.clone()))
        .delete(post.id, post.user_id, board.point_write)
        .await?;
    Ok(Redirect::to(&format!("/board/{}", board.slug)))
}

pub async fn attachment_download(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(att) = attachments::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    // 소프트 삭제된 첨부(D-069): 물리 파일이 없으므로 410으로 안내(500 방지).
    if att.deleted_at.is_some() {
        return Ok((axum::http::StatusCode::GONE, "삭제된 파일입니다.").into_response());
    }
    let user = current_user(&state.db, &session).await?;
    let Some(post) = fetch_detail(&state, att.post_id).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let board = boards::Entity::find_by_id(post.board_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("게시판이 없습니다"))?;

    let privileged = is_board_admin(&user, &board)
        || (post.user_id.is_some() && user.as_ref().map(|u| u.id) == post.user_id);

    // 다운로드 레벨 (D-019)
    if !privileged && level_of(&user) < board.download_level {
        return Ok((
            axum::http::StatusCode::FORBIDDEN,
            format!("다운로드하려면 레벨 {} 이상이 필요합니다.", board.download_level),
        )
            .into_response());
    }

    // 다운로드 포인트 차감 (D-019): 작성자/관리자는 무료, 같은 세션 재다운로드는 중복 차감 없음
    if !privileged && board.point_download > 0 {
        let Some(u) = &user else {
            return Ok(Redirect::to("/login").into_response());
        };
        let mut downloaded: Vec<i64> = session.get("downloaded_atts").await?.unwrap_or_default();
        if !downloaded.contains(&att.id) {
            let me = users::Entity::find_by_id(u.id)
                .one(&state.db)
                .await?
                .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;
            if me.point < board.point_download {
                return Ok((
                    axum::http::StatusCode::FORBIDDEN,
                    format!(
                        "포인트가 부족합니다. 다운로드에 {}포인트가 필요합니다 (보유: {}).",
                        board.point_download, me.point
                    ),
                )
                    .into_response());
            }
            points::give(&state.db, u.id, -board.point_download, &format!("첨부 다운로드: {}", att.filename)).await?;
            downloaded.push(att.id);
            if downloaded.len() > 500 {
                downloaded.remove(0);
            }
            session.insert("downloaded_atts", &downloaded).await?;
        }
    }

    let data = tokio::fs::read(std::path::Path::new(&state.config.upload_dir).join(&att.stored_name))
        .await
        .map_err(anyhow::Error::from)?;
    let encoded = utf8_percent_encode(&att.filename, NON_ALPHANUMERIC).to_string();
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename*=UTF-8''{}", encoded),
            ),
        ],
        data,
    )
        .into_response())
}

pub async fn attachment_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(att) = attachments::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    // 글 소유자 또는 관리자만 삭제 가능
    let Some((post, _)) = owned_post(&state, &session, att.post_id).await? else {
        return Ok(Redirect::to(&format!("/post/{}", att.post_id)));
    };
    let _ = tokio::fs::remove_file(std::path::Path::new(&state.config.upload_dir).join(&att.stored_name)).await;
    attachments::Entity::delete_by_id(att.id).exec(&state.db).await?;
    Ok(Redirect::to(&format!("/post/{}/edit", post.id)))
}

// ----- 추천/비추천 (D-020) -----

#[derive(Deserialize)]
pub struct VoteForm {
    pub value: i64,
}

pub async fn vote(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<VoteForm>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let value = if form.value >= 0 { 1 } else { -1 };
    let Some(post) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    // 본인 글, 중복 투표 불가
    if post.user_id == Some(u.id) {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    }
    let already = post_votes::Entity::find()
        .filter(post_votes::Column::PostId.eq(id))
        .filter(post_votes::Column::UserId.eq(u.id))
        .one(&state.db)
        .await?;

    let inc = |col: posts::Column| {
        posts::Entity::update_many()
            .col_expr(col, Expr::col(col).add(1))
            .filter(posts::Column::Id.eq(id))
    };
    let dec = |col: posts::Column| {
        posts::Entity::update_many()
            .col_expr(col, Expr::col(col).sub(1))
            .filter(posts::Column::Id.eq(id))
    };
    let col_of = |v: i64| if v > 0 { posts::Column::Likes } else { posts::Column::Dislikes };

    match already {
        // 첫 투표
        None => {
            post_votes::ActiveModel {
                post_id: Set(id),
                user_id: Set(u.id),
                value: Set(value),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
            inc(col_of(value)).exec(&state.db).await?;
        }
        // 같은 버튼 다시 누름 → 투표 취소
        Some(v) if v.value == value => {
            post_votes::Entity::delete_by_id(v.id).exec(&state.db).await?;
            dec(col_of(value)).exec(&state.db).await?;
        }
        // 다른 버튼 누름 → 추천↔비추천 변경
        Some(v) => {
            let old = v.value;
            let mut am: post_votes::ActiveModel = v.into();
            am.value = Set(value);
            am.update(&state.db).await?;
            dec(col_of(old)).exec(&state.db).await?;
            inc(col_of(value)).exec(&state.db).await?;
        }
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

// ----- 스크랩 (D-020): 토글 방식 -----

pub async fn scrap_toggle(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    if posts::Entity::find_by_id(id).one(&state.db).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let existing = scraps::Entity::find()
        .filter(scraps::Column::PostId.eq(id))
        .filter(scraps::Column::UserId.eq(u.id))
        .one(&state.db)
        .await?;
    match existing {
        Some(s) => {
            scraps::Entity::delete_by_id(s.id).exec(&state.db).await?;
        }
        None => {
            scraps::ActiveModel {
                user_id: Set(u.id),
                post_id: Set(id),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

#[derive(Serialize, sqlx::FromRow)]
struct ScrapRow {
    scrap_id: i64,
    post_id: i64,
    title: String,
    board_name: String,
    nickname: String,
    created_at: DateTime<Utc>,
}

pub async fn scraps_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = &user else {
        return Ok(Redirect::to("/login").into_response());
    };
    let rows = sqlx::query_as::<_, ScrapRow>(
        r#"SELECT s.id AS scrap_id, p.id AS post_id, p.title, b.name AS board_name,
                  COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname, s.created_at
           FROM scraps s
           JOIN posts p ON p.id = s.post_id
           JOIN boards b ON b.id = p.board_id
           LEFT JOIN users u ON u.id = p.user_id
           WHERE s.user_id = $1 ORDER BY s.id DESC LIMIT 100"#,
    )
    .bind(u.id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("scraps", &rows);
    Ok(render(&state, "scraps.html", &ctx)?.into_response())
}

// ----- 신고 (D-020) -----

#[derive(Deserialize)]
pub struct ReportForm {
    pub reason: String,
}

pub async fn report_post(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<ReportForm>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let reason = form.reason.trim();
    if !reason.is_empty() && posts::Entity::find_by_id(id).one(&state.db).await?.is_some() {
        reports::ActiveModel {
            reporter_id: Set(u.id),
            post_id: Set(Some(id)),
            comment_id: Set(None),
            reason: Set(reason.to_string()),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

pub async fn report_comment(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<ReportForm>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let reason = form.reason.trim();
    let Some(comment) = crate::entities::comments::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    if !reason.is_empty() {
        reports::ActiveModel {
            reporter_id: Set(u.id),
            post_id: Set(None),
            comment_id: Set(Some(id)),
            reason: Set(reason.to_string()),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to(&format!("/post/{}#comments", comment.post_id)))
}

// ----- 비회원 글 비밀번호 삭제 (D-021) -----

#[derive(Deserialize)]
pub struct GuestDeleteForm {
    pub password: String,
}

pub async fn guest_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<GuestDeleteForm>,
) -> Result<Redirect> {
    let Some(post) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    // 회원 글이거나 비밀번호 불일치면 거부
    if post.user_id.is_some()
        || post.guest_password.is_empty()
        || !crate::pwhash::verify(&form.password, &post.guest_password).await
    {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    }
    let board = boards::Entity::find_by_id(post.board_id).one(&state.db).await?;
    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(post.id))
        .all(&state.db)
        .await?;
    for f in &files {
        let _ = tokio::fs::remove_file(std::path::Path::new(&state.config.upload_dir).join(&f.stored_name)).await;
    }
    posts::Entity::delete_by_id(post.id).exec(&state.db).await?;
    let _ = session.id(); // 세션 유지
    Ok(Redirect::to(&match board {
        Some(b) => format!("/board/{}", b.slug),
        None => "/".to_string(),
    }))
}

// ----- 글 이동 (D-022): 관리 권한자가 스레드 전체를 다른 게시판으로 -----

#[derive(Deserialize)]
pub struct MoveForm {
    pub board_id: i64,
}

pub async fn move_post(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<MoveForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(post) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(board) = boards::Entity::find_by_id(post.board_id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    if !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    }
    let Some(target) = boards::Entity::find_by_id(form.board_id).one(&state.db).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    };
    if target.id != board.id {
        // 스레드(원글+답변글) 전체 이동, 카테고리는 초기화 (게시판마다 다르므로)
        let root = post.reply_root.unwrap_or(post.id);
        sqlx::query(
            "UPDATE posts SET board_id = $1, category = '' WHERE id = $2 OR reply_root = $2",
        )
        .bind(target.id)
        .bind(root)
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

// ----- 임시저장 초안함 (D-023) -----

#[derive(Serialize, sqlx::FromRow)]
struct DraftRow {
    id: i64,
    title: String,
    board_name: String,
    updated_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

pub async fn drafts_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = &user else {
        return Ok(Redirect::to("/login").into_response());
    };
    let rows = sqlx::query_as::<_, DraftRow>(
        r#"SELECT p.id, p.title, b.name AS board_name, p.updated_at, p.created_at
           FROM posts p JOIN boards b ON b.id = p.board_id
           WHERE p.user_id = $1 AND p.is_draft ORDER BY p.id DESC"#,
    )
    .bind(u.id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("drafts", &rows);
    Ok(render(&state, "drafts.html", &ctx)?.into_response())
}

// ----- 글 복사 (D-023): 관리 권한자, 첨부파일 포함 단일 글 복사 -----

pub async fn copy_post(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<MoveForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(post) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(board) = boards::Entity::find_by_id(post.board_id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    if !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    }
    let Some(target) = boards::Entity::find_by_id(form.board_id).one(&state.db).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    };

    let copied = posts::ActiveModel {
        board_id: Set(target.id),
        user_id: Set(post.user_id),
        guest_name: Set(post.guest_name.clone()),
        guest_password: Set(post.guest_password.clone()),
        title: Set(post.title.clone()),
        content: Set(post.content.clone()),
        category: Set(String::new()),
        is_secret: Set(post.is_secret),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;

    // 첨부파일: 물리 파일을 새 이름으로 복사 (원본/사본이 독립적으로 삭제 가능)
    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(post.id))
        .all(&state.db)
        .await?;
    // 사본은 대상 게시판 폴더로 (D-065): uploads/<target.slug>/attach/.
    let attach_dir = format!("{}/attach", target.slug);
    let dir = std::path::Path::new(&state.config.upload_dir);
    tokio::fs::create_dir_all(dir.join(&attach_dir)).await.map_err(anyhow::Error::from)?;
    for f in &files {
        // stored_name이 ".../uuid.ext" 형태이므로 확장자는 마지막 '.' 뒤만 취한다
        let ext = f.stored_name.rsplit('.').next().unwrap_or("");
        let new_name = if ext.is_empty() || ext.contains('/') || ext == f.stored_name {
            format!("{attach_dir}/{}", Uuid::new_v4())
        } else {
            format!("{attach_dir}/{}.{}", Uuid::new_v4(), ext)
        };
        if tokio::fs::copy(dir.join(&f.stored_name), dir.join(&new_name)).await.is_ok() {
            attachments::ActiveModel {
                post_id: Set(copied.id),
                filename: Set(f.filename.clone()),
                stored_name: Set(new_name),
                size: Set(f.size),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to(&format!("/post/{}", copied.id)))
}

/// 게시판/게시물 라우트 — `core_router()`가 merge한다 (라우트 분산).
/// 댓글 신고(report_comment)는 핸들러가 이 모듈에 있어 여기서 등록한다.
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/board/{slug}", get(list))
        .route("/board/{slug}/tag/{tag}", get(tag_list))
        .route("/board/{slug}/write", get(write_form).post(write))
        .route("/post/{id}", get(view))
        .route("/post/{id}/edit", get(edit_form).post(edit))
        .route("/post/{id}/delete", post(delete))
        .route("/post/{id}/guest-delete", post(guest_delete))
        .route("/post/{id}/vote", post(vote))
        .route("/post/{id}/scrap", post(scrap_toggle))
        .route("/post/{id}/report", post(report_post))
        .route("/post/{id}/move", post(move_post))
        .route("/post/{id}/copy", post(copy_post))
        .route("/comment/{id}/report", post(report_comment))
        .route("/attachment/{id}", get(attachment_download))
        .route("/attachment/{id}/delete", post(attachment_delete))
        .route("/scraps", get(scraps_page))
        .route("/drafts", get(drafts_page))
}
