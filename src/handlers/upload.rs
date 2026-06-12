//! 에디터 이미지 업로드 API (D-027): Toast UI 에디터의 addImageBlobHook이 호출한다.
//! 본문에 base64로 인라인되던 이미지를 파일(uploads/editor/)로 저장하고 URL을 돌려준다.
//! 회원 전용 — 비회원은 템플릿에서 기존 base64 방식으로 폴백한다.

use axum::extract::{Multipart, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::AppState;

const EDITOR_IMAGE_MAX: usize = 8 * 1024 * 1024;
const IMAGE_EXTS: [&str; 5] = ["jpg", "jpeg", "png", "gif", "webp"];

fn json_error(status: StatusCode, msg: &str) -> Response {
    (status, Json(serde_json::json!({ "error": msg }))).into_response()
}

pub async fn editor_image(
    State(state): State<AppState>,
    session: Session,
    mut multipart: Multipart,
) -> Result<Response> {
    if current_user(&state.db, &session).await?.is_none() {
        return Ok(json_error(StatusCode::UNAUTHORIZED, "로그인이 필요합니다."));
    }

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

    let upload_dir = std::path::Path::new(&state.config.upload_dir);
    tokio::fs::create_dir_all(upload_dir.join("editor")).await.map_err(anyhow::Error::from)?;
    let stored = format!("editor/{}.{}", uuid::Uuid::new_v4(), ext);
    tokio::fs::write(upload_dir.join(&stored), &bytes)
        .await
        .map_err(anyhow::Error::from)?;

    Ok(Json(serde_json::json!({ "url": format!("/uploads/{stored}") })).into_response())
}
