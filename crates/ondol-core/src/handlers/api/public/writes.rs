//! 공개 쓰기 API — 글·댓글 작성 (`board:write`, D-160 분해).
//!
//! 서버 렌더 경로와 **같은 권한·정책**을 거친다(레벨 검사·금칙어·도배 간격).
//! 재시도 중복은 멱등키 선점이 막는다 (D-148).

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::AppState;
use super::super::*;

// ───────────────────── 개발자 셀프서비스 + 관리자 오버사이트 (HTML, Phase 1b) ─────────────────────

#[derive(Deserialize)]
pub struct CreatePost {
    pub title: String,
    pub content: String,
}

/// POST /api/v1/boards/{slug}/posts (board:write)
pub async fn create_post(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    headers: axum::http::HeaderMap,
    Path(slug): Path<String>,
    Json(body): Json<CreatePost>,
) -> ApiResult {
    require_scope(&auth, "board:write")?;
    let endpoint = format!("POST /api/v1/boards/{slug}/posts");
    let key = idem_key(&headers);
    with_idempotency(&state, auth.client_db_id, &endpoint, key, || async {
        let Some(actor) = actor_user_id(&state, &auth).await else {
            return Err(err_json(StatusCode::FORBIDDEN, "no_actor", "Cannot determine the author (app mode requires a service member)."));
        };
        let board: Option<(i64, i64)> = sqlx::query_as("SELECT id, write_level FROM boards WHERE slug = $1")
            .bind(&slug)
            .fetch_optional(&state.pool)
            .await
            .map_err(db_500)?;
        let Some((board_id, write_level)) = board else {
            return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Board not found."));
        };
        let (actor_level,): (i64,) = sqlx::query_as("SELECT level FROM users WHERE id = $1")
            .bind(actor)
            .fetch_one(&state.pool)
            .await
            .map_err(db_500)?;
        if actor_level < write_level {
            return Err(err_json(StatusCode::FORBIDDEN, "forbidden", "You don't have permission to post on this board."));
        }
        let title = body.title.trim();
        if title.is_empty() {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "A title is required."));
        }
        let content = crate::handlers::post::sanitize_html(&body.content);
        let (pid,): (i64,) = sqlx::query_as(
            "INSERT INTO posts(board_id, user_id, title, content) VALUES($1,$2,$3,$4) RETURNING id",
        )
        .bind(board_id)
        .bind(actor)
        .bind(title)
        .bind(&content)
        .fetch_one(&state.pool)
        .await
        .map_err(db_500)?;
        crate::events::emit_event(&state, "post.created", json!({ "id": pid, "board": slug, "title": title })).await;
        Ok((StatusCode::CREATED, json!({ "data": { "id": pid } }).to_string()))
    })
    .await
}

#[derive(Deserialize)]
pub struct CreateComment {
    pub content: String,
}

/// POST /api/v1/posts/{id}/comments (board:write)
pub async fn create_comment(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    headers: axum::http::HeaderMap,
    Path(post_id): Path<i64>,
    Json(body): Json<CreateComment>,
) -> ApiResult {
    require_scope(&auth, "board:write")?;
    let endpoint = format!("POST /api/v1/posts/{post_id}/comments");
    let key = idem_key(&headers);
    with_idempotency(&state, auth.client_db_id, &endpoint, key, || async {
        let Some(actor) = actor_user_id(&state, &auth).await else {
            return Err(err_json(StatusCode::FORBIDDEN, "no_actor", "Cannot determine the author."));
        };
        let content = body.content.trim();
        if content.is_empty() {
            return Err(err_json(StatusCode::BAD_REQUEST, "invalid_request", "Content is required."));
        }
        // 글 존재 + 게시판 권한 (D-138).
        //
        // 예전에는 `NOT is_draft`만 봐서 `create_post`보다 한 겹 약했다 — board:write 토큰으로
        // **읽을 수 없는 글에 댓글을 달 수 있었다**(읽기는 read_level 이 막고 쓰기는 무검사).
        // 읽기(read_level)와 댓글(comment_level)을 모두 요구하고, 비밀글은 작성자만 허용한다.
        let row: Option<(i64, i64, bool, Option<i64>)> = sqlx::query_as(
            "SELECT b.read_level, b.comment_level, p.is_secret, p.user_id
             FROM posts p JOIN boards b ON b.id = p.board_id
             WHERE p.id = $1 AND NOT p.is_draft",
        )
        .bind(post_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(db_500)?;
        let Some((read_level, comment_level, is_secret, author_id)) = row else {
            return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Post not found."));
        };
        let (actor_level,): (i64,) = sqlx::query_as("SELECT level FROM users WHERE id = $1")
            .bind(actor)
            .fetch_one(&state.pool)
            .await
            .map_err(db_500)?;
        if actor_level < read_level || actor_level < comment_level {
            return Err(err_json(
                StatusCode::FORBIDDEN,
                "forbidden",
                "You don't have permission to comment on this post.",
            ));
        }
        // 비밀글은 작성자만 — 읽을 수 없는 글에 쓰는 경로를 남기지 않는다
        if is_secret && author_id != Some(actor) {
            return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Post not found."));
        }
        let (cid,): (i64,) = sqlx::query_as(
            "INSERT INTO comments(post_id, user_id, content) VALUES($1,$2,$3) RETURNING id",
        )
        .bind(post_id)
        .bind(actor)
        .bind(content)
        .fetch_one(&state.pool)
        .await
        .map_err(db_500)?;
        crate::events::emit_event(&state, "comment.created", json!({ "id": cid, "post_id": post_id })).await;
        Ok((StatusCode::CREATED, json!({ "data": { "id": cid } }).to_string()))
    })
    .await
}
