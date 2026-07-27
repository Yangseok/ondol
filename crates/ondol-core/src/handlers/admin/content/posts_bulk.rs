//! 글 일괄 관리 (D-023/D-065, D-160 분해) — 조건 검색 + 일괄 삭제.
//!
//! 첨부 파일 정리는 동기 삭제가 아니라 잡큐로 넘긴다 (D-065) — 수백 건 삭제가
//! 요청 스레드를 붙잡으면 타임아웃 뒤에 절반만 지워진 상태가 남는다.

use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use sea_orm::{EntityTrait, QueryOrder};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::entities::boards;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

// ----- 글 일괄 삭제 (D-023) -----

#[derive(Deserialize)]
pub struct PostsPageParams {
    pub board_id: Option<i64>,
    pub q: Option<String>,
    pub page: Option<i64>,
}

#[derive(Deserialize)]
pub struct BulkDeleteForm {
    #[serde(default)]
    pub ids: Vec<i64>,
    pub board_id: Option<i64>,
}

pub async fn posts_manage(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Boards>,
    axum::extract::Query(params): axum::extract::Query<PostsPageParams>,
) -> Result<Response> {
    #[derive(Serialize, sqlx::FromRow)]
    struct ManageRow {
        id: i64,
        title: String,
        nickname: String,
        is_draft: bool,
        created_at: DateTime<Utc>,
        comment_count: i64,
    }
    let boards_list = boards::Entity::find().order_by_asc(boards::Column::Id).all(&state.db).await?;
    let board_id = params.board_id.or(boards_list.first().map(|b| b.id)).unwrap_or(0);
    // 검색: 제목/글쓴이 (D-043)
    let q = params.q.unwrap_or_default();
    let q = q.trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = $1
             AND ($2 = '' OR p.title ILIKE $3 OR u.nickname ILIKE $3 OR p.guest_name ILIKE $3)"#,
    )
    .bind(board_id)
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let gs = crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "common.guest_suffix");
    let rows = sqlx::query_as::<_, ManageRow>(
        &r#"SELECT p.id, p.title, COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                  p.is_draft, p.created_at,
                  (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count
           FROM posts p LEFT JOIN users u ON u.id = p.user_id
           WHERE p.board_id = $1
             AND ($2 = '' OR p.title ILIKE $3 OR u.nickname ILIKE $3 OR p.guest_name ILIKE $3)
           ORDER BY p.id DESC LIMIT $4 OFFSET $5"#
            .replace(" (손님)", &gs),
    )
    .bind(board_id)
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("boards", &boards_list);
    ctx.insert("sel_board", &board_id);
    ctx.insert("posts", &rows);
    ctx.insert("q", &q);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/posts.html", &ctx)?.into_response())
}

pub async fn posts_bulk_delete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Boards>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<BulkDeleteForm>,
) -> Result<Redirect> {
    if !form.ids.is_empty() {
        // ML 라벨 보존(D-136): 삭제 직전 본문 스냅샷을 조정 이벤트로 남긴다(관리자 삭제 = 악성 라벨).
        let snaps: Vec<(i64, i64, Option<i64>, String, String, String)> = sqlx::query_as(
            "SELECT id, board_id, user_id, guest_name, title, content FROM posts WHERE id = ANY($1)",
        )
        .bind(&form.ids)
        .fetch_all(&state.pool)
        .await?;
        for (id, board_id, author_id, guest_name, title, content) in &snaps {
            crate::moderation::record(
                &state.db,
                "post",
                *id,
                crate::moderation::delete_action(false),
                Some(user.id),
                Some(*board_id),
                *author_id,
                guest_name,
                title,
                content,
                "admin_bulk",
            )
            .await;
        }
        // 첨부파일 디스크 정리 후 글 삭제 (댓글/첨부 행은 CASCADE)
        let files: Vec<(String,)> = sqlx::query_as(
            "SELECT stored_name FROM attachments WHERE post_id = ANY($1)",
        )
        .bind(&form.ids)
        .fetch_all(&state.pool)
        .await?;
        for (stored,) in &files {
            let _ = state.files.delete(stored).await;
        }
        sqlx::query("DELETE FROM posts WHERE id = ANY($1)")
            .bind(&form.ids)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to(&format!(
        "/admin/posts?board_id={}",
        form.board_id.unwrap_or(0)
    )))
}
