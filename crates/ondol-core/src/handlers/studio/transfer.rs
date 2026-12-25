//! 원고 가져오기와 TXT·EPUB·DOCX 내보내기 — `/studio/{id}/import*`, `/studio/{id}/export/*` (D-328).
//!
//! 가져오기는 두 번 묻는다: 미리보기는 나눈 결과만 답하고 아무것도 쓰지 않는다. 확정할 때 브라우저가 같은 파일을
//! 다시 보내고, 미리 본 파일의 지문(sha256)과 같을 때만 다시 나눠 넣는다 — 서버에 임시 파일을 두지 않는다.
//! 올린 파일은 저장하거나 압축을 풀지 않는다. 글자로 읽어 원고로만 쓴다.

use axum::extract::{Multipart, Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sha2::Digest;
use tower_sessions::Session;

use super::*;
use crate::domain::manuscript::{split_manuscript, SplitManuscript, SplitRule};
use crate::domain::text::text_counts;
use crate::error::{AppError, Result};
use crate::handlers::{page_context, render};
use crate::i18n::translate;
use crate::AppState;

const MAX_FILE_MB: usize = 5;
const MAX_FILE: usize = MAX_FILE_MB * 1024 * 1024;
const MAX_SECTIONS: usize = 1_000;
/// 회차 하나의 글자 수. 이보다 길면 집필 화면에서 고칠 수 없다.
const MAX_SECTION_CHARS: i64 = 100_000;
/// 파일 이름에서 가져오는 제목의 글자 수.
const MAX_NAME: usize = 100;
/// 미리보기 한 줄에 보일 글자 수.
const PREVIEW_CHARS: usize = 120;

/// 올린 파일을 나눈 결과.
struct Manuscript {
    sha256: String,
    encoding: &'static str,
    /// 새 장의 제목 — 파일 이름.
    /// 나눈 원고 — 빈 제목은 모두 채웠다.
    split: SplitManuscript,
    /// 파일 이름으로 만든 장 제목. 원고에 장 제목이 있어 쓰지 않았으면 None.
    file_chapter: Option<String>,
    /// 미리 본 파일의 지문 (확정할 때만 온다).
    seen: String,
}

fn refuse(code: StatusCode, body: Value) -> Response {
    (code, Json(body)).into_response()
}

/// 형식이 깨진 요청 — 서버 오류가 아니다.
fn broken(_: axum::extract::multipart::MultipartError) -> AppError {
    AppError::bad_request("")
}

/// 파일 이름 → 장 제목. 폴더와 확장자를 떼고 화면에 보이는 글자만 남긴다.
fn title_of(file_name: &str, lang: &str) -> String {
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let stem: String = stem.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    match stem.trim() {
        "" => translate(lang, "st.io.chapter"),
        t => t.to_string(),
    }
}

/// 요청을 읽어 나눈다. 받지 않는 파일이면 까닭을 담은 답을 준다.
async fn read_manuscript(mut form: Multipart, lang: &str) -> Result<std::result::Result<Manuscript, Response>> {
    let (mut file, mut rule, mut seen) = (None, None, String::new());
    while let Some(mut field) = form.next_field().await.map_err(broken)? {
        match field.name().unwrap_or_default() {
            "file" => {
                let name = field.file_name().unwrap_or_default().to_string();
                let (mut bytes, mut size) = (Vec::new(), 0usize);
                // 넘쳐도 끝까지 읽어 버린다 — 도중에 끊으면 브라우저가 답 대신 연결 오류를 본다 (D-098).
                while let Some(chunk) = field.chunk().await.map_err(broken)? {
                    size += chunk.len();
                    if size <= MAX_FILE {
                        bytes.extend_from_slice(&chunk);
                    }
                }
                file = Some((name, bytes, size));
            }
            "rule" => rule = SplitRule::parse(&field.text().await.map_err(broken)?),
            "sha256" => seen = field.text().await.map_err(broken)?,
            _ => {}
        }
    }
    let (Some((name, bytes, size)), Some(rule)) = (file, rule) else {
        return Ok(Err(refuse(StatusCode::BAD_REQUEST, json!({"error": "request"}))));
    };
    if size > MAX_FILE {
        return Ok(Err(refuse(StatusCode::PAYLOAD_TOO_LARGE, json!({"error": "size"}))));
    }
    let lang = lang.to_string();
    let read = tokio::task::spawn_blocking(move || {
        let no = |body: Value| Err((StatusCode::UNPROCESSABLE_ENTITY, body));
        let Ok((text, encoding)) = crate::book::decode_text(&bytes) else {
            // 무엇이 깨졌는지 눈으로 보게 앞부분을 돌려준다.
            let sample: String = String::from_utf8_lossy(&bytes[..bytes.len().min(400)]).chars().filter(|c| !c.is_control()).take(60).collect();
            return no(json!({"error": "decode", "sample": sample}));
        };
        let mut split = split_manuscript(&text, rule);
        let count = split.sections().count();
        if count == 0 {
            return no(json!({"error": "empty"}));
        }
        if count.max(split.chapters.len()) > MAX_SECTIONS {
            return no(json!({"error": "many", "count": count.max(split.chapters.len())}));
        }
        // 제목 없는 장과 토막은 맨 앞에만 있다 — 나누지 않은 글이거나 첫 제목 앞의 글이다.
        let first = &mut split.chapters[0];
        let file_chapter = first.title.is_empty().then(|| title_of(&name, &lang));
        if let Some(t) = &file_chapter {
            first.title.clone_from(t);
        }
        if let Some(s) = first.sections.first_mut().filter(|s| s.title.is_empty()) {
            s.title = if count == 1 { title_of(&name, &lang) } else { translate(&lang, "st.io.preamble") };
        }
        if let Some(s) = split.sections().find(|s| text_counts(&s.body).with_spaces > MAX_SECTION_CHARS) {
            return no(json!({"error": "long", "title": s.title}));
        }
        let sha256 = sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        Ok(Manuscript { sha256, encoding, split, file_chapter, seen })
    })
    .await
    .map_err(anyhow::Error::from)?;
    Ok(read.map_err(|(code, body)| refuse(code, body)))
}

/// AI 가 지금 쓰거나 다듬는 회차의 번호 — 번호를 모르면(목차 생성, 대기 중) `None`.
async fn working_no(state: &AppState, id: i64) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT no FROM (SELECT id, status, ROW_NUMBER() OVER (ORDER BY order_index, id) AS no
                           FROM book_nodes WHERE project_id=$1 AND kind='section') n
          WHERE n.status IN ('generating','reviewing')
             OR EXISTS (SELECT 1 FROM book_jobs j WHERE j.node_id=n.id AND j.status='running')
          ORDER BY no LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?)
}

/// GET /studio/{id}/import — 가져오기 · 내보내기 화면.
pub async fn import_page(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
) -> Result<Response> {
    let id = project.id;
    let busy = project_busy(&state, id).await?;
    // 확정하지 않은 초안은 파일에 들어가지 않는다 — 어느 회차인지 알린다.
    let drafts: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT n.id, n.no FROM (SELECT id, content, ROW_NUMBER() OVER (ORDER BY order_index, id) AS no
                                   FROM book_nodes WHERE project_id=$1 AND kind='section') n
           JOIN book_node_drafts d ON d.node_id=n.id AND d.content <> n.content
          ORDER BY n.no",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("busy", &busy);
    // 서버의 업로드 상한이 더 작으면 그것이 진짜 상한이다.
    ctx.insert("file_mb", &MAX_FILE_MB.min(state.config.max_upload_mb));
    ctx.insert("busy_no", &if busy { working_no(&state, id).await? } else { None });
    ctx.insert("drafts", &drafts);
    ctx.insert("project", &project);
    ctx.insert("studio_screen", "transfer");
    Ok(([(header::CACHE_CONTROL, "no-store")], render(&state, "studio/transfer.html", &ctx)?).into_response())
}

/// POST /studio/{id}/import/preview — 어떻게 나뉘는지만 답한다. 아무것도 쓰지 않는다.
pub async fn import_preview(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    form: Multipart,
) -> Result<Response> {
    let Some((_, project)) = guard_project(&state, &session, id).await? else {
        return Ok(refuse(StatusCode::FORBIDDEN, json!({"error": "auth"})));
    };
    let m = match read_manuscript(form, &project.writing_lang).await? {
        Ok(m) => m,
        Err(no) => return Ok(no),
    };
    let base = crate::book::import_base(&mut *state.pool.acquire().await?, id).await?;
    let sections: Vec<Value> = m
        .split
        .sections()
        .map(|s| {
            let head: String = s.body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().chars().take(PREVIEW_CHARS).collect();
            json!({"title": s.title, "chars": text_counts(&s.body).with_spaces, "head": head})
        })
        .collect();
    Ok(Json(json!({
        "sha256": m.sha256, "encoding": m.encoding, "total": sections.len(), "sections": sections,
        "chapters": m.split.chapters.iter().map(|c| json!({"title": c.title, "count": c.sections.len()})).collect::<Vec<_>>(),
        "file_chapter": m.file_chapter, "left_out": m.split.left_out,
        "base": base.sections, "public": base.public, "public_upto": base.public_upto,
    }))
    .into_response())
}

/// POST /studio/{id}/import — 미리 본 그 파일을 다시 나눠 목차 맨 끝에 붙인다.
pub async fn import_apply(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    form: Multipart,
) -> Result<Response> {
    let Some((_, project)) = guard_project(&state, &session, id).await? else {
        return Ok(refuse(StatusCode::FORBIDDEN, json!({"error": "auth"})));
    };
    let m = match read_manuscript(form, &project.writing_lang).await? {
        Ok(m) => m,
        Err(no) => return Ok(no),
    };
    if m.seen != m.sha256 {
        return Ok(refuse(StatusCode::CONFLICT, json!({"error": "changed"})));
    }
    let mut tx = state.pool.begin().await?;
    outline_edit::edit_outline(&mut tx, id).await?;
    crate::book::lock_for_import(&mut tx, id).await?;
    // 잠근 뒤에 본다 — 먼저 보면 그 사이 다른 탭이 집필을 시작할 수 있다.
    if crate::infrastructure::studio_repository::project_busy(&mut tx, id).await? {
        tx.rollback().await?;
        return Ok(refuse(StatusCode::CONFLICT, json!({"error": "busy", "no": working_no(&state, id).await?})));
    }
    let done = crate::book::import_sections(&mut tx, id, &m.split.chapters).await?;
    tx.commit().await?;
    let no_summary = m.split.sections().filter(|s| !s.body.is_empty()).count();
    Ok(Json(json!({
        "count": m.split.sections().count(), "first": done.first_no, "last": done.last_no,
        "no_summary": no_summary, "public": done.visibility.public, "public_upto": done.visibility.public_upto,
    }))
    .into_response())
}

/// 파일로 답한다. 이름은 책 제목이다 — 경로로 읽히거나 파일 이름에 쓸 수 없는 글자는 밑줄로 바꾼다.
fn download(title: &str, ext: &str, mime: &'static str, bytes: Vec<u8>) -> Response {
    let name: String = title.trim().chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).take(MAX_NAME).collect();
    let name = percent_encoding::utf8_percent_encode(&format!("{name}.{ext}"), percent_encoding::NON_ALPHANUMERIC).to_string();
    (
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"book.{ext}\"; filename*=UTF-8''{name}")),
            (header::CACHE_CONTROL, "private, no-store".to_string()),
        ],
        bytes,
    )
        .into_response()
}

/// GET .../export/txt
pub async fn export_txt(State(state): State<AppState>, StudioProject { project, .. }: StudioProject) -> Result<Response> {
    let book = crate::book::load_export_book(&state.pool, project.id).await?;
    Ok(download(&project.title, "txt", "text/plain; charset=utf-8", crate::book::render_txt(&book).into_bytes()))
}

/// GET .../export/epub
pub async fn export_epub(State(state): State<AppState>, StudioProject { project, .. }: StudioProject) -> Result<Response> {
    let book = crate::book::load_export_book(&state.pool, project.id).await?;
    let bytes = tokio::task::spawn_blocking(move || crate::book::render_epub(&book, chrono::Utc::now()))
        .await
        .map_err(anyhow::Error::from)??;
    Ok(download(&project.title, "epub", "application/epub+zip", bytes))
}

/// GET .../export/docx
pub async fn export_docx(State(state): State<AppState>, StudioProject { project, .. }: StudioProject) -> Result<Response> {
    let book = crate::book::load_export_book(&state.pool, project.id).await?;
    let bytes = tokio::task::spawn_blocking(move || crate::book::render_docx(&book)).await.map_err(anyhow::Error::from)??;
    Ok(download(&project.title, "docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document", bytes))
}
