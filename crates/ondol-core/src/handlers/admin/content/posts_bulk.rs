//! 글 운영 (D-023/D-065, D-160 분해, D-287) — 조건 검색 + 일괄 삭제·이동·복사·공지.
//!
//! `boards` 권한자뿐 아니라 게시판 담당자(D-049)도 쓰는 화면이다. 그래서 가드는 `RequireCap` 이
//! 아니라 [`BoardDesk`] 이고, **이 파일의 모든 조회·처리는 가드가 준 `boards` 안에서만** 이뤄진다.
//! 처리 규칙과 요청 ids 재검증은 `application::post_bulk` 가 맡는다.

use axum::extract::State;
use sea_orm::{ColumnTrait, QueryFilter, QueryOrder};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::application::post_bulk::{BulkRequest, ManagedBoard, PostBulkService};
use crate::domain::board_admin::{BulkAction, BulkError};
use crate::error::Result;
use crate::handlers::guard::BoardDesk;
use crate::handlers::localize::{board_join, BOARD_NAME};
use crate::handlers::{page_context, render};
use crate::infrastructure::post_bulk_repository::SqlPostBulkRepository;
use crate::AppState;

/// 게시판 선택 값 — `0` 이면 운영 가능한 게시판 전체.
const ALL_BOARDS: i64 = 0;

#[derive(Deserialize)]
pub struct PostsPageParams {
    pub board_id: Option<i64>,
    pub q: Option<String>,
    pub page: Option<i64>,
    // 일괄 처리 결과 (리다이렉트로 돌아온다)
    pub done: Option<usize>,
    pub skipped: Option<usize>,
    pub err: Option<String>,
    /// 관리자 수정 화면에서 저장하고 돌아왔다 (D-293)
    pub saved: Option<String>,
}

#[derive(Deserialize)]
pub struct BulkForm {
    #[serde(default)]
    pub ids: Vec<i64>,
    pub board_id: Option<i64>,
    #[serde(default)]
    pub action: String,
    /// 빈 값이 정상 입력이라(대상 미선택) 문자열로 받는다.
    #[serde(default)]
    pub target_board_id: String,
    /// 글 상세(D-292)에서 한 글만 처리할 때 그 글 id — 처리 뒤 상세로 돌아간다.
    #[serde(default)]
    pub detail: Option<i64>,
}

/// 처리 뒤 돌아갈 곳 (D-292, 순수). 상세에서 **그 글 하나만** 처리했으면 상세로, 삭제했거나
/// 목록에서 왔으면 목록으로. 상세 id 가 처리 대상과 다르면 목록 — 폼 값만 믿고 남의 글 상세로 보내지 않는다.
pub fn bulk_return_path(list: &str, detail: Option<i64>, ids: &[i64], action: &str) -> String {
    match detail {
        Some(d) if ids == [d] && action != "delete" => format!("/admin/posts/{d}?"),
        _ => format!("{list}&"),
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct BoardOption {
    id: i64,
    name: String,
}

pub async fn posts_manage(
    State(state): State<AppState>,
    session: Session,
    BoardDesk { user, boards }: BoardDesk,
    axum::extract::Query(params): axum::extract::Query<PostsPageParams>,
) -> Result<Response> {
    #[derive(Serialize, sqlx::FromRow)]
    struct ManageRow {
        id: i64,
        board_id: i64,
        title: String,
        nickname: String,
        is_draft: bool,
        is_notice: bool,
        reply_root: Option<i64>,
        created_at: DateTime<Utc>,
        comment_count: i64,
        #[sqlx(default)]
        board_name: String,
    }
    let lang = crate::handlers::ui_lang(&state, &session).await;
    let manageable: Vec<i64> = boards.iter().map(|b| b.id).collect();
    let options: Vec<BoardOption> = sqlx::query_as(&format!(
        "SELECT b.id, {BOARD_NAME} AS name FROM boards b{bjoin} WHERE b.id = ANY($2) ORDER BY b.id",
        bjoin = board_join(1),
    ))
    .bind(&lang)
    .bind(&manageable)
    .fetch_all(&state.pool)
    .await?;
    // 운영 범위 밖의 board_id 는 없는 값으로 본다 — 조회 범위는 언제나 `manageable` 의 부분집합이다.
    let board_id = params.board_id.filter(|id| manageable.contains(id)).unwrap_or(ALL_BOARDS);
    let scope: Vec<i64> = if board_id == ALL_BOARDS { manageable.clone() } else { vec![board_id] };
    // 검색: 제목/글쓴이 (D-043)
    let q = params.q.unwrap_or_default();
    let q = q.trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = ANY($1)
             AND ($2 = '' OR p.title ILIKE $3 OR u.nickname ILIKE $3 OR p.guest_name ILIKE $3)"#,
    )
    .bind(&scope)
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let gs = crate::i18n::translate(&lang, "common.guest_suffix");
    let mut rows = sqlx::query_as::<_, ManageRow>(
        &r#"SELECT p.id, p.board_id, p.title, COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                  p.is_draft, p.is_notice, p.reply_root, p.created_at,
                  (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count
           FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = ANY($1)
             AND ($2 = '' OR p.title ILIKE $3 OR u.nickname ILIKE $3 OR p.guest_name ILIKE $3)
           ORDER BY p.id DESC LIMIT $4 OFFSET $5"#
            .replace(" (손님)", &gs),
    )
    .bind(&scope)
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    for row in &mut rows {
        if let Some(option) = options.iter().find(|o| o.id == row.board_id) {
            row.board_name.clone_from(&option.name);
        }
    }
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("boards", &options);
    ctx.insert("sel_board", &board_id);
    ctx.insert("posts", &rows);
    ctx.insert("q", &q);
    ctx.insert("pager", &pager);
    if let Some(key) = params.err.as_deref().and_then(error_key) {
        ctx.insert("error", &crate::i18n::translate(&lang, key));
    }
    if let Some(done) = params.done {
        let message = crate::i18n::translate(&lang, "adm.posts_bulk_done")
            .replace("{done}", &done.to_string())
            .replace("{skipped}", &params.skipped.unwrap_or(0).to_string());
        ctx.insert("message", &message);
    }
    Ok(render(&state, "admin/posts.html", &ctx)?.into_response())
}

/// `?err=` → 카탈로그 키. 모르는 값은 무시한다(주소창 값을 그대로 화면에 내지 않는다).
fn error_key(code: &str) -> Option<&'static str> {
    match code {
        "action" => Some("adm.posts_bulk_err_action"),
        "target" => Some("adm.posts_bulk_err_target"),
        _ => None,
    }
}

fn error_code(err: BulkError) -> &'static str {
    match err {
        BulkError::UnknownAction => "action",
        BulkError::TargetDenied => "target",
    }
}

pub async fn posts_bulk(
    State(state): State<AppState>,
    BoardDesk { user, boards }: BoardDesk,
    axum_extra::extract::Form(form): axum_extra::extract::Form<BulkForm>,
) -> Result<Redirect> {
    let list = format!("/admin/posts?board_id={}", form.board_id.unwrap_or(ALL_BOARDS));
    if form.ids.is_empty() {
        return Ok(Redirect::to(&list));
    }
    // `back` 은 쿼리를 이어 붙일 수 있게 `?` 또는 `&` 로 끝난다.
    let back = bulk_return_path(&list, form.detail, &form.ids, form.action.trim());
    let action = match BulkAction::parse(form.action.trim(), form.target_board_id.trim().parse().ok()) {
        Ok(action) => action,
        Err(e) => return Ok(Redirect::to(&format!("{back}err={}", error_code(e)))),
    };
    let service = PostBulkService::new(SqlPostBulkRepository::new(
        state.db.clone(),
        state.pool.clone(),
        state.files.clone(),
    ));
    let outcome = service
        .run(BulkRequest {
            actor_id: user.id,
            action,
            ids: form.ids,
            boards: boards.into_iter().map(|b| ManagedBoard { id: b.id, slug: b.slug }).collect(),
        })
        .await?;
    Ok(Redirect::to(&match outcome {
        Ok(o) => format!("{back}done={}&skipped={}", o.done, o.skipped),
        Err(e) => format!("{back}err={}", error_code(e)),
    }))
}

/// GET /admin/posts/{id} — 글 한 건을 관리자 안에서 본다 (D-292). 공개 화면으로 가지 않고 본문·정보·댓글을
/// 확인하고, 그 글 하나만 공지·이동·복사·삭제한다(처리는 목록과 같은 `POST /admin/posts`).
/// **운영 범위 밖의 글은 없는 것으로 본다** — 가드가 준 `boards` 에 없으면 목록으로 돌려보낸다.
/// 비밀글·임시저장도 보인다: 운영자가 다루는 대상이고, 범위는 이미 게시판 운영 권한으로 좁혀져 있다.
pub async fn post_detail(
    State(state): State<AppState>,
    session: Session,
    BoardDesk { user, boards }: BoardDesk,
    axum::extract::Path(id): axum::extract::Path<i64>,
    axum::extract::Query(params): axum::extract::Query<PostsPageParams>,
) -> Result<Response> {
    let lang = crate::handlers::ui_lang(&state, &session).await;
    let Some(post) = crate::handlers::post::fetch_detail(&state, id, &lang).await? else {
        return Ok(Redirect::to("/admin/posts").into_response());
    };
    let Some(board) = boards.iter().find(|b| b.id == post.board_id) else {
        return Ok(Redirect::to("/admin/posts").into_response());
    };
    let manageable: Vec<i64> = boards.iter().map(|b| b.id).collect();
    let options: Vec<BoardOption> = sqlx::query_as(&format!(
        "SELECT b.id, {BOARD_NAME} AS name FROM boards b{bjoin} WHERE b.id = ANY($2) ORDER BY b.id",
        bjoin = board_join(1),
    ))
    .bind(&lang)
    .bind(&manageable)
    .fetch_all(&state.pool)
    .await?;
    let board_name = options.iter().find(|o| o.id == board.id).map(|o| o.name.clone()).unwrap_or_default();

    #[derive(Serialize, sqlx::FromRow)]
    struct CommentLine {
        id: i64,
        nickname: String,
        content: String,
        is_secret: bool,
        depth: i64,
        created_at: DateTime<Utc>,
    }
    let gs = crate::i18n::translate(&lang, "common.guest_suffix");
    let comments: Vec<CommentLine> = sqlx::query_as(
        &r#"SELECT c.id, COALESCE(u.nickname, c.guest_name || ' (손님)', '') AS nickname, c.content,
                  c.is_secret, c.depth, c.created_at
           FROM comments c LEFT JOIN users u ON u.id = c.user_id
           WHERE c.post_id = $1 ORDER BY c.id LIMIT 200"#
            .replace(" (손님)", &gs),
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    #[derive(Serialize, sqlx::FromRow)]
    struct FileLine {
        id: i64,
        filename: String,
        size: i64,
    }
    let files: Vec<FileLine> = sqlx::query_as(
        "SELECT id, filename, size FROM attachments WHERE post_id = $1 AND deleted_at IS NULL ORDER BY id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let tags: Vec<String> = sqlx::query_scalar("SELECT tag FROM post_tags WHERE post_id = $1 ORDER BY tag")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    let translated: Vec<String> = sqlx::query_scalar(
        "SELECT lang FROM post_translations WHERE post_id = $1 ORDER BY lang",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("post", &post);
    ctx.insert("board_name", &board_name);
    ctx.insert("board_slug", &board.slug);
    ctx.insert("boards", &options);
    ctx.insert("comments", &comments);
    ctx.insert("files", &files);
    ctx.insert("tags", &tags);
    ctx.insert("translated_langs", &translated);
    if let Some(key) = params.err.as_deref().and_then(error_key) {
        ctx.insert("error", &crate::i18n::translate(&lang, key));
    }
    if params.saved.is_some() {
        ctx.insert("message", &crate::i18n::translate(&lang, "adm.post_detail_saved"));
    }
    if let Some(done) = params.done {
        let key = if done > 0 { "adm.post_detail_done" } else { "adm.post_detail_skipped" };
        ctx.insert("message", &crate::i18n::translate(&lang, key));
    }
    Ok(render(&state, "admin/post_detail.html", &ctx)?.into_response())
}

/// GET /admin/posts/{id}/edit — 관리자 안에서 글을 고친다 (D-293). 폼은 공개 수정 화면과 같은 조각
/// (`partials/post_form_body.html`)이고, 저장은 같은 `POST /post/{id}/edit` 에 `back=admin` 을 실어 보낸다 —
/// 검증·초안 발행·포인트 규칙(EditPostService)이 두 갈래가 되지 않게. 저장 뒤에는 관리자 상세로 돌아온다.
pub async fn post_edit_form(
    State(state): State<AppState>,
    session: Session,
    BoardDesk { user, boards }: BoardDesk,
    axum::extract::Path(id): axum::extract::Path<i64>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::post::FormParams>,
) -> Result<Response> {
    let lang = crate::handlers::ui_lang(&state, &session).await;
    let Some(post) = crate::handlers::post::fetch_detail(&state, id, &lang).await? else {
        return Ok(Redirect::to("/admin/posts").into_response());
    };
    let Some(board) = boards.into_iter().find(|b| b.id == post.board_id) else {
        return Ok(Redirect::to("/admin/posts").into_response());
    };
    let files = <crate::entities::attachments::Entity as sea_orm::EntityTrait>::find()
        .filter(crate::entities::attachments::Column::PostId.eq(id))
        .order_by_asc(crate::entities::attachments::Column::Id)
        .all(&state.db)
        .await?;
    let tags: Vec<String> = sqlx::query_scalar("SELECT tag FROM post_tags WHERE post_id = $1 ORDER BY tag")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    let mut board = board;
    crate::handlers::localize::localize_board(&state.pool, &mut board, &lang).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("categories", &crate::handlers::localize::categories(&state.pool, &board, &lang).await?);
    ctx.insert("board", &board);
    ctx.insert("post", &post);
    ctx.insert("attachments", &files);
    ctx.insert("mode", "edit");
    ctx.insert("tags_str", &tags.join(", "));
    ctx.insert("form_action", &format!("/post/{id}/edit"));
    ctx.insert("form_back", "admin");
    ctx.insert("cancel_url", &format!("/admin/posts/{id}"));
    if params.error.as_deref() == Some("upload") {
        let msg = crate::i18n::translate(&lang, "post.err.upload")
            .replace("{mb}", &state.config.max_upload_mb.to_string());
        ctx.insert("error", &msg);
    }
    Ok(render(&state, "admin/post_edit.html", &ctx)?.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_post_actions_return_to_their_detail() {
        let list = "/admin/posts?board_id=3";
        assert_eq!(bulk_return_path(list, Some(7), &[7], "notice_on"), "/admin/posts/7?");
        assert_eq!(bulk_return_path(list, Some(7), &[7], "move"), "/admin/posts/7?");
    }

    #[test]
    fn deletes_and_list_actions_go_back_to_the_list() {
        let list = "/admin/posts?board_id=3";
        assert_eq!(bulk_return_path(list, Some(7), &[7], "delete"), "/admin/posts?board_id=3&");
        assert_eq!(bulk_return_path(list, None, &[7, 8], "notice_on"), "/admin/posts?board_id=3&");
        // 폼의 detail 이 처리 대상과 다르면 믿지 않는다.
        assert_eq!(bulk_return_path(list, Some(9), &[7], "notice_on"), "/admin/posts?board_id=3&");
    }

    #[test]
    fn every_bulk_error_has_a_catalog_key() {
        for err in [BulkError::UnknownAction, BulkError::TargetDenied] {
            assert!(error_key(error_code(err)).is_some(), "{err:?}");
        }
    }

    #[test]
    fn unknown_error_codes_from_the_query_string_are_ignored() {
        assert_eq!(error_key("<script>"), None);
    }
}
