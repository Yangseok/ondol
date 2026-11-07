//! 게시판/게시물 핸들러 (갓 파일 분해 — D-080과 동일 패턴).
//! 서브모듈: list(목록) / view(보기) / write(작성·수정·삭제) / attach(첨부) /
//! actions(추천·스크랩·신고). 공용(정화·게시판 조회·소유 검사·목록 SELECT)은
//! 이 mod에 두고, 기존 `post::*` 경로는 재노출로 유지한다.

mod actions;
mod attach;
mod list;
mod translate;
mod view;
mod write;

pub use actions::*;
pub use attach::*;
pub use list::*;
pub use translate::*;
pub use view::*;
pub use write::*;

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
use crate::security::{captcha_challenge, captcha_verify};


const PER_PAGE: i64 = 15;

// 목록 카드/행 공통 SELECT (블로그 요약·대표이미지 포함). 뒤에 JOIN/WHERE를 붙여 재사용한다.
const LIST_SELECT: &str = r#"SELECT p.id, p.title, p.hit, p.category, p.is_notice, p.is_secret, p.likes,
              p.reply_depth, p.created_at, p.summary, p.cover_image, p.user_id,
              COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
              (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count,
              (SELECT a.stored_name FROM attachments a
                WHERE a.post_id = p.id AND a.deleted_at IS NULL
                  AND (a.filename ILIKE '%.jpg' OR a.filename ILIKE '%.jpeg'
                       OR a.filename ILIKE '%.png' OR a.filename ILIKE '%.gif'
                       OR a.filename ILIKE '%.webp')
                ORDER BY a.id LIMIT 1) AS thumb
       FROM posts p LEFT JOIN users u ON u.id = p.user_id"#;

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

/// 본문 HTML 정화 (D-008): 웹 에디터 출력에서 스크립트 등 위험 요소를 제거한다.
/// 에디터의 붙여넣기 이미지(base64 data URL)를 허용하기 위해 data 스킴을 추가한다.
pub fn sanitize_html(html: &str) -> String {
    let mut builder = ammonia::Builder::default();
    builder.url_schemes(["http", "https", "mailto", "data"].into_iter().collect());
    builder.clean(html).to_string()
}

pub fn board_categories(board: &boards::Model) -> Vec<String> {
    board
        .categories
        .split('|')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// slug로 게시판을 찾되, **관리자 전용 게시판(D-246)에 권한이 없으면 없는 것으로 본다**.
///
/// 게이트를 호출부마다 흩어 놓으면 새 핸들러에서 빠뜨리는 순간 내부 게시판이 열린다.
/// 그래서 조회 함수 자체가 `user`를 받게 해 — 컴파일러가 모든 호출부에 게이트 통과를 강제한다.
/// 반환이 `None` 이면 기존의 "게시판 없음" 경로(홈으로 리다이렉트)를 그대로 탄다.
pub async fn find_board(
    state: &AppState,
    slug: &str,
    user: &Option<crate::auth::CurrentUser>,
) -> Result<Option<boards::Model>> {
    let board = boards::Entity::find()
        .filter(boards::Column::Slug.eq(slug))
        .one(&state.db)
        .await?;
    Ok(board.filter(|b| crate::auth::can_enter_board(user, b)))
}

/// id로 게시판을 찾되 관리자 전용 게시판 게이트를 통과시킨다 (D-246) — [`find_board`]의 id 판.
/// 글/댓글/첨부처럼 `post.board_id` 로 게시판을 되짚는 경로가 전부 이 함수를 지난다.
pub async fn load_board(
    state: &AppState,
    id: i64,
    user: &Option<crate::auth::CurrentUser>,
) -> Result<Option<boards::Model>> {
    let board = boards::Entity::find_by_id(id).one(&state.db).await?;
    Ok(board.filter(|b| crate::auth::can_enter_board(user, b)))
}

pub async fn fetch_detail(state: &AppState, id: i64, lang: &str) -> Result<Option<PostDetail>> {
    let gs = crate::i18n::translate(lang, "common.guest_suffix");
    Ok(sqlx::query_as::<_, PostDetail>(
        &r#"SELECT p.id, p.board_id, p.user_id, p.title, p.content, p.hit, p.category,
                  p.is_notice, p.is_secret, p.likes, p.dislikes, p.is_draft,
                  p.created_at, p.updated_at, p.summary, p.cover_image,
                  COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                  COALESCE(u.avatar, '') AS avatar
           FROM posts p LEFT JOIN users u ON u.id = p.user_id WHERE p.id = $1"#
            .replace(" (손님)", &gs),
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
    let lang = crate::handlers::ui_lang(state, session).await;
    let Some(post) = fetch_detail(state, id, &lang).await? else {
        return Ok(None);
    };
    let Some(board) = load_board(state, post.board_id, &user).await? else {
        return Ok(None);
    };
    // 본인 글(회원)이거나 전체 관리자/게시판 부관리자 (D-019). 비회원 글은 관리자만
    if post.user_id != Some(u.id) && !is_board_admin(&user, &board) {
        return Ok(None);
    }
    Ok(Some((post, board)))
}

/// 게시판/게시물 라우트 — `core_router()`가 merge한다 (라우트 분산).
/// 댓글 신고(report_comment)는 핸들러가 이 모듈에 있어 여기서 등록한다.
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/board/{slug}", get(list))
        .route("/board/{slug}/tag/{tag}", get(tag_list))
        .route("/board/{slug}/write", get(write_form).post(write))
        // {id}는 "123" 또는 "123.md"(마크다운 뷰, D-110) — view_dispatch가 분기
        .route("/post/{id}", get(view_dispatch))
        .route("/post/{id}/edit", get(edit_form).post(edit))
        // 글 번역 (D-290) — 원문을 고칠 수 있는 사람이 언어별 제목·요약·본문을 둔다
        .route("/post/{id}/translate", get(translate_form).post(translate_save))
        .route("/post/{id}/translate/ai", post(translate_ai))
        .route("/post/{id}/delete", post(delete))
        .route("/post/{id}/guest-delete", post(guest_delete))
        .route("/post/{id}/vote", post(vote))
        .route("/post/{id}/scrap", post(scrap_toggle))
        .route("/post/{id}/report", post(report_post))
        .route("/comment/{id}/report", post(report_comment))
        .route("/attachment/{id}", get(attachment_download))
        .route("/attachment/{id}/delete", post(attachment_delete))
        .route("/scraps", get(scraps_page))
        .route("/drafts", get(drafts_page))
}
