//! 에디터 이미지 업로드 API (D-027): Toast UI 에디터의 addImageBlobHook이 호출한다.
//! 본문에 base64로 인라인되던 이미지를 파일로 저장하고 URL을 돌려준다.
//! 회원 전용 — 비회원은 템플릿에서 기존 base64 방식으로 폴백한다.
//! 게시판 글 에디터는 `board` slug를 함께 보내 uploads/<slug>/editor/에 저장한다 (D-065).
//! 위키 등 게시판이 없는 곳은 board 없이 호출 → 기존 uploads/editor/.

use axum::extract::{Multipart, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::AppState;

const EDITOR_IMAGE_MAX: usize = 8 * 1024 * 1024;
const IMAGE_EXTS: [&str; 5] = ["jpg", "jpeg", "png", "gif", "webp"];

#[derive(Deserialize)]
pub struct EditorImageQuery {
    /// 게시판 글 에디터일 때의 board slug (위키 등은 없음)
    #[serde(default)]
    pub board: String,
}

fn json_error(status: StatusCode, msg: &str) -> Response {
    (status, Json(serde_json::json!({ "error": msg }))).into_response()
}

pub async fn editor_image(
    State(state): State<AppState>,
    session: Session,
    Query(q): Query<EditorImageQuery>,
    mut multipart: Multipart,
) -> Result<Response> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(json_error(StatusCode::UNAUTHORIZED, "로그인이 필요합니다."));
    };

    let mut data: Option<(String, axum::body::Bytes)> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.name() == Some("image") {
            let name = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    data = Some((name, bytes));
                }
            }
        }
    }
    let Some((filename, bytes)) = data else {
        return Ok(json_error(StatusCode::BAD_REQUEST, "이미지가 없습니다."));
    };
    let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
    if !IMAGE_EXTS.contains(&ext.as_str()) {
        return Ok(json_error(StatusCode::BAD_REQUEST, "지원하지 않는 이미지 형식입니다."));
    }
    if bytes.len() > EDITOR_IMAGE_MAX {
        return Ok(json_error(StatusCode::PAYLOAD_TOO_LARGE, "이미지는 8MB 이하만 가능합니다."));
    }

    // 게시판 slug가 유효하면 uploads/<slug>/editor/, 아니면(위키 등) uploads/editor/ (D-065).
    // DB에 존재하는 slug만 폴더로 사용 → 경로 조작 방지(slug는 [a-z0-9-_]·불변).
    let board = q.board.trim();
    let folder = if !board.is_empty()
        && sqlx::query_scalar::<_, i64>("SELECT id FROM boards WHERE slug = $1")
            .bind(board)
            .fetch_optional(&state.pool)
            .await?
            .is_some()
    {
        format!("{board}/editor")
    } else {
        "editor".to_string()
    };
    let upload_dir = std::path::Path::new(&state.config.upload_dir);
    tokio::fs::create_dir_all(upload_dir.join(&folder)).await.map_err(anyhow::Error::from)?;
    let stored = format!("{folder}/{}.{}", uuid::Uuid::new_v4(), ext);
    tokio::fs::write(upload_dir.join(&stored), &bytes)
        .await
        .map_err(anyhow::Error::from)?;

    // 고아 파일 정리용 추적 (D-028): 본문 어디에서도 참조되지 않으면
    // 24시간 후 maintenance 스케줄러가 파일과 함께 삭제한다
    sqlx::query("INSERT INTO editor_images (stored_name, user_id) VALUES ($1, $2)")
        .bind(&stored)
        .bind(user.id)
        .execute(&state.pool)
        .await?;

    Ok(Json(serde_json::json!({ "url": format!("/uploads/{stored}") })).into_response())
}

/// 에디터 이미지 업로드 라우트 (D-027) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    axum::Router::new().route("/upload/editor-image", axum::routing::post(editor_image))
}
