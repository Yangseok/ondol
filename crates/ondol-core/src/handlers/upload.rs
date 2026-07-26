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
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(json_error(StatusCode::UNAUTHORIZED, &crate::i18n::translate(&ui, "common.login_required")));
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
        return Ok(json_error(StatusCode::BAD_REQUEST, &crate::i18n::translate(&ui, "upload.err.no_image")));
    };
    let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
    if !IMAGE_EXTS.contains(&ext.as_str()) {
        return Ok(json_error(StatusCode::BAD_REQUEST, &crate::i18n::translate(&ui, "upload.err.bad_type")));
    }
    if bytes.len() > EDITOR_IMAGE_MAX {
        return Ok(json_error(StatusCode::PAYLOAD_TOO_LARGE, &crate::i18n::translate(&ui, "upload.err.too_large")));
    }

    // 실행 가능 확장자 거부 (D-142) — 에디터 업로드는 본문에 URL 로 박히므로,
    // `.svg`/`.html` 이 통과하면 그 글을 보는 모든 사람에게 스크립트가 실행된다.
    if crate::media::is_dangerous_upload_ext(&filename) {
        tracing::warn!(file = %filename, "실행 가능 확장자 에디터 업로드 거부");
        return Ok(json_error(StatusCode::BAD_REQUEST, &crate::i18n::translate(&ui, "upload.err.bad_type")));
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
    // 서버측 이미지 정규화 백스톱 (D-099): 붙여넣기 등 클라이언트 축소를 우회한 큰 이미지를
    // 긴 변 2048px로 축소 + JPEG 재인코딩. CPU 바운드라 blocking 풀(D-062 동형).
    let normalized: Option<Vec<u8>> = if crate::media::is_raster(&filename) {
        let raw = bytes.clone();
        tokio::task::spawn_blocking(move || crate::media::shrink_to_jpeg(&raw))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let (store_bytes, ext): (&[u8], String) = match &normalized {
        Some(jpeg) => (jpeg.as_slice(), "jpg".to_string()),
        None => (bytes.as_ref(), ext),
    };
    let stored = format!("{folder}/{}.{}", uuid::Uuid::new_v4(), ext);
    state.files.save(&stored, store_bytes).await?;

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
