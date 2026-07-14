//! 책 표지·BGM 업로드 (D-108 ③) — 책/권/장/절 어디에나 붙는 단일 모델(`book_node_media`).
//!
//! - 표지(image): 이미지 정규화 백스톱(D-099) 재사용 — 긴 변 2048·JPEG 재인코딩.
//! - BGM(audio): mp3/ogg만, 용량 상한. 리더가 절→장→권→책 순으로 상속 재생한다.
//! - 노드당 종류별 1개(교체 모델): 새 업로드가 이전 파일을 대체하고, 이전 파일은
//!   file_delete_jobs로 정리(잡큐 재사용, D-065 — kind='attachment' = 무조건 삭제).

use axum::extract::{Multipart, Path, State};
use axum::response::Redirect;
use serde::Serialize;
use tower_sessions::Session;

use crate::error::Result;
use crate::AppState;
use super::*;

/// BGM 허용 확장자·상한(재생 보편성 기준 — 기획 §6, 필요 시 파생에서 조정).
const AUDIO_EXTS: [&str; 2] = ["mp3", "ogg"];
const AUDIO_MAX: usize = 20 * 1024 * 1024;
const IMAGE_EXTS: [&str; 5] = ["jpg", "jpeg", "png", "gif", "webp"];
const IMAGE_MAX: usize = 10 * 1024 * 1024;

/// 미디어 한 건 — 템플릿 표시용.
#[derive(Serialize, sqlx::FromRow, Clone)]
pub(super) struct MediaRow {
    pub id: i64,
    pub node_id: Option<i64>,
    pub kind: String,
    pub stored_name: String,
    pub orig_name: String,
}

/// 프로젝트의 미디어 전부 → 템플릿 조회용 맵(키: node_id 문자열, 책 레벨은 "book").
/// 값: {"image": row, "audio": row} (있는 것만).
pub(super) async fn media_map(
    state: &AppState,
    project_id: i64,
) -> Result<std::collections::HashMap<String, std::collections::HashMap<String, MediaRow>>> {
    let rows: Vec<MediaRow> = sqlx::query_as(
        "SELECT id, node_id, kind, stored_name, orig_name FROM book_node_media WHERE project_id=$1",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    let mut map: std::collections::HashMap<String, std::collections::HashMap<String, MediaRow>> =
        std::collections::HashMap::new();
    for r in rows {
        let key = r.node_id.map(|n| n.to_string()).unwrap_or_else(|| "book".into());
        map.entry(key).or_default().insert(r.kind.clone(), r);
    }
    Ok(map)
}

/// 노드(들)의 미디어 파일을 삭제 잡큐에 적재 — 절/장/권/목차/프로젝트 삭제 시 고아 방지.
/// `node_ids`=None이면 노드 소속 전체, `include_book`이면 책 레벨(node NULL)까지
/// (프로젝트 삭제 시에만 — 목차 삭제는 책 표지·테마를 보존한다).
pub(super) async fn enqueue_media_files(
    pool: &sqlx::PgPool,
    project_id: i64,
    node_ids: Option<&[i64]>,
    include_book: bool,
) -> std::result::Result<(), sqlx::Error> {
    match node_ids {
        Some(ids) => {
            sqlx::query(
                "INSERT INTO file_delete_jobs (stored_name, kind)
                 SELECT stored_name, 'attachment' FROM book_node_media
                 WHERE project_id=$1 AND node_id = ANY($2)",
            )
            .bind(project_id)
            .bind(ids)
            .execute(pool)
            .await?;
        }
        None => {
            sqlx::query(
                "INSERT INTO file_delete_jobs (stored_name, kind)
                 SELECT stored_name, 'attachment' FROM book_node_media
                 WHERE project_id=$1 AND (node_id IS NOT NULL OR $2)",
            )
            .bind(project_id)
            .bind(include_book)
            .execute(pool)
            .await?;
        }
    }
    Ok(())
}

fn back_to(id: i64, back: &str, err: Option<&str>) -> Redirect {
    let base = match back {
        "plan" => format!("/studio/{id}/plan"),
        _ => format!("/studio/{id}/outline"),
    };
    match err {
        Some(e) => Redirect::to(&format!("{base}?err={e}")),
        None => Redirect::to(&base),
    }
}

/// POST /studio/{id}/media — 표지/BGM 업로드(multipart: back, node_id?, kind, file).
/// node_id 없으면 책 레벨. 같은 (노드, 종류)의 기존 파일은 교체(이전 파일은 잡큐로 정리).
pub async fn media_upload(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    mut mp: Multipart,
) -> Result<Redirect> {
    let Some(user) = gate(&state, &session).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(project) = load_project(&state, id).await? else {
        return Ok(Redirect::to("/studio"));
    };
    if !can_access(project.created_by, &user) {
        return Ok(Redirect::to("/studio"));
    }
    let mut back = String::from("outline");
    let mut node_id: Option<i64> = None;
    let mut kind = String::new();
    let mut filename = String::new();
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(field) = mp.next_field().await.map_err(|e| crate::error::AppError::bad_request(e.to_string()))? {
        match field.name().unwrap_or("") {
            "back" => back = field.text().await.unwrap_or_default(),
            "node_id" => {
                let t = field.text().await.unwrap_or_default();
                node_id = t.trim().parse().ok();
            }
            "kind" => kind = field.text().await.unwrap_or_default(),
            "file" => {
                filename = field.file_name().unwrap_or("").to_string();
                bytes = field
                    .bytes()
                    .await
                    .map_err(|e| crate::error::AppError::bad_request(e.to_string()))?
                    .to_vec();
            }
            _ => {}
        }
    }
    if bytes.is_empty() {
        return Ok(back_to(id, &back, Some("media_type")));
    }
    // 노드가 이 프로젝트 소속인지 확인(경로 조작 방지). 책 레벨(None)은 통과.
    if let Some(nid) = node_id {
        let ok: Option<i64> =
            sqlx::query_scalar("SELECT id FROM book_nodes WHERE id=$1 AND project_id=$2")
                .bind(nid)
                .bind(id)
                .fetch_optional(&state.pool)
                .await?;
        if ok.is_none() {
            return Ok(back_to(id, &back, Some("media_type")));
        }
    }
    let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
    let (store_bytes, ext) = match kind.as_str() {
        "image" => {
            if !IMAGE_EXTS.contains(&ext.as_str()) {
                return Ok(back_to(id, &back, Some("media_type")));
            }
            if bytes.len() > IMAGE_MAX {
                return Ok(back_to(id, &back, Some("media_size")));
            }
            // 표지도 정규화 백스톱(D-099) — 거대 원본을 그대로 저장하지 않는다.
            let normalized = if crate::media::is_raster(&filename) {
                let raw = bytes.clone();
                tokio::task::spawn_blocking(move || crate::media::shrink_to_jpeg(&raw))
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            match normalized {
                Some(jpeg) => (jpeg, "jpg".to_string()),
                None => (bytes, ext),
            }
        }
        "audio" => {
            if !AUDIO_EXTS.contains(&ext.as_str()) {
                return Ok(back_to(id, &back, Some("media_type")));
            }
            if bytes.len() > AUDIO_MAX {
                return Ok(back_to(id, &back, Some("media_size")));
            }
            (bytes, ext)
        }
        _ => return Ok(back_to(id, &back, Some("media_type"))),
    };
    let stored = format!("books/{id}/{}.{ext}", uuid::Uuid::new_v4());
    state.files.save(&stored, &store_bytes).await?;
    // 교체 모델: 기존 파일은 잡큐로 정리 후 행 갱신(UPSERT).
    sqlx::query(
        "INSERT INTO file_delete_jobs (stored_name, kind)
         SELECT stored_name, 'attachment' FROM book_node_media
         WHERE project_id=$1 AND node_id IS NOT DISTINCT FROM $2 AND kind=$3",
    )
    .bind(id)
    .bind(node_id)
    .bind(&kind)
    .execute(&state.pool)
    .await?;
    sqlx::query(
        "INSERT INTO book_node_media (project_id, node_id, kind, stored_name, orig_name)
         VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (project_id, node_id, kind)
         DO UPDATE SET stored_name=EXCLUDED.stored_name, orig_name=EXCLUDED.orig_name, created_at=now()",
    )
    .bind(id)
    .bind(node_id)
    .bind(&kind)
    .bind(&stored)
    .bind(filename.chars().take(200).collect::<String>())
    .execute(&state.pool)
    .await?;
    Ok(back_to(id, &back, None))
}

#[derive(serde::Deserialize)]
pub struct MediaDeleteForm {
    #[serde(default)]
    pub back: String,
}

/// POST /studio/{id}/media/{mid}/delete — 미디어 제거(파일은 잡큐로 정리).
pub async fn media_delete(
    State(state): State<AppState>,
    session: Session,
    Path((id, mid)): Path<(i64, i64)>,
    axum::Form(form): axum::Form<MediaDeleteForm>,
) -> Result<Redirect> {
    if let Some(user) = gate(&state, &session).await? {
        if let Some(project) = load_project(&state, id).await? {
            if can_access(project.created_by, &user) {
                sqlx::query(
                    "INSERT INTO file_delete_jobs (stored_name, kind)
                     SELECT stored_name, 'attachment' FROM book_node_media WHERE id=$1 AND project_id=$2",
                )
                .bind(mid)
                .bind(id)
                .execute(&state.pool)
                .await?;
                sqlx::query("DELETE FROM book_node_media WHERE id=$1 AND project_id=$2")
                    .bind(mid)
                    .bind(id)
                    .execute(&state.pool)
                    .await?;
            }
        }
    }
    Ok(back_to(id, &form.back, None))
}
