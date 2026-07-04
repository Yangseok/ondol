//! 관리자 업로드 파일 관리 (D-069).
//!
//! 에디터 본문 이미지(`editor_images`)와 게시글 첨부파일(`attachments`)을 갤러리로 보고,
//! 사용처(참조 글)를 확인하며 삭제한다. 삭제 정책은 두 종류가 다르다:
//! - **에디터 이미지**: 파일+추적행을 지운다. 본문 URL은 그대로 두고, 파일이 없으면
//!   `/uploads` 폴백이 '삭제된 이미지입니다' 플레이스홀더를 보여준다(엑박 방지).
//! - **첨부파일**: 행은 남기고(deleted_at) 물리 파일만 지운다 — 글 첨부 목록에
//!   '삭제된 파일입니다'로 흔적을 남긴다(소프트 삭제).

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::handlers::guard::{caps, RequireCap};
use super::{page_context, paginate, render, ADMIN_PER_PAGE};
use crate::error::Result;
use crate::AppState;

#[derive(Deserialize)]
pub struct UploadsQuery {
    /// editor | attach (기본 editor)
    pub tab: Option<String>,
    pub page: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct EditorItem {
    id: i64,
    stored_name: String,
    created_at: chrono::DateTime<chrono::Utc>,
    uploader: Option<String>,
    /// 본문에서 이 이미지를 참조하는 글(있으면 사용 중)
    used_post_id: Option<i64>,
    used_post_title: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct AttachItem {
    id: i64,
    post_id: i64,
    filename: String,
    stored_name: String,
    size: i64,
    created_at: chrono::DateTime<chrono::Utc>,
    deleted_at: Option<chrono::DateTime<chrono::Utc>>,
    post_title: Option<String>,
    is_image: bool,
}

/// GET /admin/uploads — 업로드 갤러리(탭: 에디터 이미지 / 첨부파일).
pub async fn page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Boards>,
    Query(q): Query<UploadsQuery>,
) -> Result<Response> {
    let tab = match q.tab.as_deref() {
        Some("attach") => "attach",
        _ => "editor",
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("tab", tab);

    if tab == "attach" {
        let (total,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM attachments").fetch_one(&state.pool).await?;
        let pager = paginate(q.page.unwrap_or(1), total, ADMIN_PER_PAGE);
        let rows = sqlx::query_as::<_, AttachItem>(
            r#"SELECT a.id, a.post_id, a.filename, a.stored_name, a.size, a.created_at, a.deleted_at,
                      p.title AS post_title,
                      (a.filename ILIKE '%.jpg' OR a.filename ILIKE '%.jpeg' OR a.filename ILIKE '%.png'
                       OR a.filename ILIKE '%.gif' OR a.filename ILIKE '%.webp') AS is_image
               FROM attachments a LEFT JOIN posts p ON p.id = a.post_id
               ORDER BY a.id DESC LIMIT $1 OFFSET $2"#,
        )
        .bind(pager.per_page)
        .bind(pager.offset)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("attachments", &rows);
        ctx.insert("pager", &pager);
    } else {
        let (total,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM editor_images").fetch_one(&state.pool).await?;
        let pager = paginate(q.page.unwrap_or(1), total, ADMIN_PER_PAGE);
        // 사용처는 본문 LIKE로 1건만 찾는다(진실의 원천 = 본문, D-028과 동일 기준).
        let rows = sqlx::query_as::<_, EditorItem>(
            r#"SELECT e.id, e.stored_name, e.created_at, u.nickname AS uploader,
                      (SELECT p.id    FROM posts p WHERE p.content LIKE '%' || e.stored_name || '%' ORDER BY p.id LIMIT 1) AS used_post_id,
                      (SELECT p.title  FROM posts p WHERE p.content LIKE '%' || e.stored_name || '%' ORDER BY p.id LIMIT 1) AS used_post_title
               FROM editor_images e LEFT JOIN users u ON u.id = e.user_id
               ORDER BY e.id DESC LIMIT $1 OFFSET $2"#,
        )
        .bind(pager.per_page)
        .bind(pager.offset)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("images", &rows);
        ctx.insert("pager", &pager);
    }
    Ok(render(&state, "admin/uploads.html", &ctx)?.into_response())
}

/// POST /admin/uploads/editor/{id}/delete — 에디터 이미지 삭제(파일+추적행).
/// 본문 URL은 두고 파일만 지운다 → 폴백 플레이스홀더가 처리(D-069).
pub async fn editor_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT stored_name FROM editor_images WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((stored,)) = row {
        let _ = tokio::fs::remove_file(
            std::path::Path::new(&state.config.upload_dir).join(&stored),
        )
        .await;
        sqlx::query("DELETE FROM editor_images WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/uploads?tab=editor"))
}

/// POST /admin/uploads/attachment/{id}/delete — 첨부 소프트 삭제(파일만 삭제, 행은 deleted_at).
pub async fn attachment_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT stored_name FROM attachments WHERE id = $1 AND deleted_at IS NULL")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((stored,)) = row {
        let _ = tokio::fs::remove_file(
            std::path::Path::new(&state.config.upload_dir).join(&stored),
        )
        .await;
        sqlx::query("UPDATE attachments SET deleted_at = now() WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/uploads?tab=attach"))
}

/// 업로드 파일 관리 라우트 (D-069) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/admin/uploads", get(page))
        .route("/admin/uploads/editor/{id}/delete", post(editor_delete))
        .route("/admin/uploads/attachment/{id}/delete", post(attachment_delete))
}
