//! 책 리더 (D-108 1단계) — 서재(/books) · 표지 · 절 읽기. **홈페이지 영역**(사이트 공통
//! 레이아웃, 스튜디오 셸 아님). 작가용/독자용 리더 구분이 없다: 같은 화면·같은 경로이고
//! [`crate::book::readable_sections`]가 뷰어별 "보이는 절"만 가른다 — 1단계엔 공개 기능이
//! 없어 작가(소유자)/관리자만 자기 책을 본다. 2단계(대중 공개)는 그 함수의 분기 +
//! visibility 스위치로 확장한다(BOOK-READER.md §4).
//!
//! 리더는 **순수 감상**(v3): 편집 도구·집필 상태 표시·자리표시 없음. 한 화면 = 한 절,
//! ←/→는 절 단위(장 경계 자동 통과). 이어읽기는 localStorage(작가 1인 열람 — 서버 저장은
//! 공개 단계에서 독자용으로 도입).

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Serialize;
use tower_sessions::Session;

use crate::auth::{current_user, CurrentUser};
use crate::error::Result;
use crate::AppState;

use super::{page_context, render};

/// 이 책을 "작가 자격"으로 보는가 — 소유자 또는 관리자(스튜디오 can_access와 동일 규칙).
fn is_author(created_by: Option<i64>, user: &Option<CurrentUser>) -> bool {
    match user {
        Some(u) => u.is_admin || (created_by.is_some() && created_by == Some(u.id)),
        None => false,
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct ShelfBook {
    id: i64,
    title: String,
    genre: String,
    logline: String,
    readable: i64,
    total: i64,
}

/// GET /books — 서재(책 선택). 보이는 책 = (2단계: 공개 책) ∪ (내가 작가/관리자인 책).
/// 1단계엔 앞항이 공집합이라 내 책만 — 비로그인/무관 회원에겐 빈 서재.
pub async fn shelf(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let books: Vec<ShelfBook> = match &user {
        Some(u) => {
            sqlx::query_as(
                r#"SELECT p.id, p.title, p.genre, p.logline,
                     (SELECT COUNT(*) FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section' AND n.content<>'') AS readable,
                     (SELECT COUNT(*) FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section') AS total
                   FROM book_projects p
                   WHERE $1 OR p.created_by = $2 OR p.status = 'published'
                   ORDER BY p.id DESC"#,
            )
            .bind(u.is_admin)
            .bind(u.id)
            .fetch_all(&state.pool)
            .await?
        }
        // 공개 리더 (D-108 2단계, D-112): 비로그인 방문자에게도 발행된 책은 보인다.
        None => {
            sqlx::query_as(
                r#"SELECT p.id, p.title, p.genre, p.logline,
                     (SELECT COUNT(*) FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section' AND n.content<>'') AS readable,
                     (SELECT COUNT(*) FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section') AS total
                   FROM book_projects p
                   WHERE p.status = 'published'
                   ORDER BY p.id DESC"#,
            )
            .fetch_all(&state.pool)
            .await?
        }
    };
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("books", &books);
    ctx.insert("og_url", &format!("{}/books", state.config.site_url));
    Ok(render(&state, "books/index.html", &ctx)?.into_response())
}

#[derive(Serialize)]
struct CoverSection {
    id: i64,
    title: String,
    readable: bool,
}
#[derive(Serialize)]
struct CoverChapter {
    title: String,
    sections: Vec<CoverSection>,
    readable: i64,
}
#[derive(Serialize)]
struct CoverVolume {
    /// 권 제목 — 권 구분자가 없는 책은 빈 문자열(무명 권 하나, 헤더 미표시).
    title: String,
    /// 권 표지 이미지 URL(D-108 ③, 없으면 None — 글자 헤더만).
    cover: Option<String>,
    chapters: Vec<CoverChapter>,
}

/// 절 편평 목록의 한 항목 — 서사 순서, 소속 장·권(D-108) 제목/id 포함.
struct FlatSection {
    id: i64,
    title: String,
    chapter: String,
    chapter_id: Option<i64>,
    part: String,
    part_id: Option<i64>,
    has_body: bool,
    /// 절 상태 — 공개 독자에게 보일지 가르는 기준 (D-149).
    status: String,
}

/// 편평 목록 → 리더 접근 판정 입력 (D-149).
fn reader_sections(flat: &[FlatSection]) -> Vec<crate::book::ReaderSection> {
    flat.iter()
        .map(|s| crate::book::ReaderSection {
            id: s.id,
            has_body: s.has_body,
            status: s.status.clone(),
        })
        .collect()
}

/// 책의 절들을 서사 순서로 편평하게 가져온다. 장/권 앞의 고아 절은 빈 제목으로 묶인다
/// (outline 그룹핑과 동일 규칙 — 권은 구분자라 이후 절들의 소속 라벨만 바꾼다).
async fn flat_sections(state: &AppState, project_id: i64) -> Result<Vec<FlatSection>> {
    let nodes: Vec<(i64, String, String, bool, String)> = sqlx::query_as(
        "SELECT id, kind, title, content <> '', status FROM book_nodes
         WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    let mut out = Vec::new();
    let mut chapter = (String::new(), None::<i64>);
    let mut part = (String::new(), None::<i64>);
    for (id, kind, title, has_body, status) in nodes {
        match kind.as_str() {
            "part" => {
                part = (title, Some(id));
                chapter = (String::new(), None); // 새 권의 첫 장 전 고아 절은 무명 장
            }
            "chapter" => chapter = (title, Some(id)),
            _ => out.push(FlatSection {
                id,
                title,
                chapter: chapter.0.clone(),
                chapter_id: chapter.1,
                part: part.0.clone(),
                part_id: part.1,
                has_body,
                status,
            }),
        }
    }
    Ok(out)
}

/// 프로젝트 미디어(D-108 ③) → 표지 url 맵 + BGM (url, 원본명) 맵. 키 None = 책 레벨.
type MediaMaps = (
    std::collections::HashMap<Option<i64>, String>,
    std::collections::HashMap<Option<i64>, (String, String)>,
);
async fn media_maps(state: &AppState, project_id: i64) -> Result<MediaMaps> {
    let rows: Vec<(Option<i64>, String, String, String)> = sqlx::query_as(
        "SELECT node_id, kind, stored_name, orig_name FROM book_node_media WHERE project_id=$1",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await?;
    let mut images = std::collections::HashMap::new();
    let mut audios = std::collections::HashMap::new();
    for (node_id, kind, stored, orig) in rows {
        let url = format!("/uploads/{stored}");
        if kind == "image" {
            images.insert(node_id, url);
        } else {
            audios.insert(node_id, (url, orig));
        }
    }
    Ok((images, audios))
}

/// GET /books/{id} — 표지: 제목·진행 + 장 아코디언 목차(펼치면 절 선택).
pub async fn cover(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    #[derive(sqlx::FromRow)]
    struct CoverProject {
        id: i64,
        title: String,
        genre: String,
        kind: String,
        logline: String,
        created_by: Option<i64>,
        status: String,
        /// 작가가 정한 공개 절 수 (D-149) — NULL = 완성 구간까지 전부.
        published_upto: Option<i64>,
    }
    let project: Option<CoverProject> = sqlx::query_as(
        "SELECT id, title, genre, kind, logline, created_by, status, published_upto
         FROM book_projects WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(CoverProject {
        id: pid, title, genre, kind, logline, created_by, status, published_upto,
    }) = project
    else {
        return Ok(axum::http::StatusCode::NOT_FOUND.into_response());
    };
    let author = is_author(created_by, &user);
    // 공개 리더 (D-108 2단계, D-112): 발행된 책은 비작가도 읽을 수 있다.
    // 미발행 책은 작가 외에는 존재 자체를 숨긴다.
    if !author && status != "published" {
        return Ok(axum::http::StatusCode::NOT_FOUND.into_response());
    }
    let flat = flat_sections(&state, pid).await?;
    // 공개 독자에게는 완성 구간의 접두사만 — 발행이 곧 원고 전부 공개가 아니다 (D-149).
    let readable = crate::book::readable_for_viewer(&reader_sections(&flat), author, published_upto);
    let readable_set: std::collections::HashSet<i64> = readable.iter().copied().collect();
    let (images, _audios) = media_maps(&state, pid).await?;
    // 권 › 장 아코디언 목차 — 서사 순서 그대로 묶음(권 없으면 무명 권 하나). 경계는 id 기준.
    let mut volumes: Vec<CoverVolume> = Vec::new();
    let mut cur_part: Option<Option<i64>> = None;
    let mut cur_chapter: Option<Option<i64>> = None;
    for s in &flat {
        let is_readable = readable_set.contains(&s.id);
        if cur_part != Some(s.part_id) {
            cur_part = Some(s.part_id);
            cur_chapter = None;
            volumes.push(CoverVolume {
                title: s.part.clone(),
                cover: s.part_id.and_then(|p| images.get(&Some(p)).cloned()),
                chapters: Vec::new(),
            });
        }
        let vol = volumes.last_mut().expect("직전에 push됨");
        if cur_chapter != Some(s.chapter_id) {
            cur_chapter = Some(s.chapter_id);
            vol.chapters.push(CoverChapter { title: s.chapter.clone(), sections: Vec::new(), readable: 0 });
        }
        let last = vol.chapters.last_mut().expect("직전에 push됨");
        last.sections.push(CoverSection { id: s.id, title: s.title.clone(), readable: is_readable });
        if is_readable {
            last.readable += 1;
        }
    }
    let total_chars: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(char_count),0)::bigint FROM book_nodes WHERE project_id=$1 AND kind='section' AND content<>''",
    )
    .bind(pid)
    .fetch_one(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("book_id", &pid);
    ctx.insert("book_title", &title);
    ctx.insert("book_genre", &genre);
    ctx.insert("book_kind", &kind);
    ctx.insert("book_logline", &logline);
    ctx.insert("volumes", &volumes);
    ctx.insert("book_cover", &images.get(&None));
    ctx.insert("readable_count", &(readable.len() as i64));
    ctx.insert("total_count", &(flat.len() as i64));
    ctx.insert("total_chars", &total_chars);
    ctx.insert("first_readable", &readable.first());
    ctx.insert("og_url", &format!("{}/books/{id}", state.config.site_url));
    Ok(render(&state, "books/cover.html", &ctx)?.into_response())
}

/// GET /books/{id}/{node} — 절 읽기(한 화면 = 한 절). ←/→는 읽기 가능 절 사이만 이동.
pub async fn section(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let project: Option<(String, Option<i64>, String, Option<i64>)> = sqlx::query_as(
        "SELECT title, created_by, status, published_upto FROM book_projects WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((book_title, created_by, status, published_upto)) = project else {
        return Ok(axum::http::StatusCode::NOT_FOUND.into_response());
    };
    let author = is_author(created_by, &user);
    // 공개 리더 (D-108 2단계, D-112): 발행된 책은 비작가도 읽을 수 있다.
    // 미발행 책은 작가 외에는 존재 자체를 숨긴다 — 절 판정보다 **먼저** 막는다 (D-149).
    if !author && status != "published" {
        return Ok(axum::http::StatusCode::NOT_FOUND.into_response());
    }
    let flat = flat_sections(&state, id).await?;
    let readable = crate::book::readable_for_viewer(&reader_sections(&flat), author, published_upto);
    let Some(pos) = readable.iter().position(|sid| *sid == nid) else {
        // 볼 수 없는 절(미작성·권한 없음) — 비작가에겐 404, 작가는 표지로.
        if author {
            return Ok(Redirect::to(&format!("/books/{id}")).into_response());
        }
        return Ok(axum::http::StatusCode::NOT_FOUND.into_response());
    };
    let content: String = sqlx::query_scalar("SELECT content FROM book_nodes WHERE id=$1")
        .bind(nid)
        .fetch_one(&state.pool)
        .await?;
    let cur = flat.iter().find(|s| s.id == nid).expect("readable에 있으면 flat에도 있음");
    // 브레드크럼: 같은 (권,장) 안에서의 순번(n/N — 읽기 가능 여부 무관, 목차상 위치).
    let in_chapter: Vec<&FlatSection> =
        flat.iter().filter(|s| s.chapter == cur.chapter && s.part == cur.part).collect();
    let chapter_pos = in_chapter.iter().position(|s| s.id == nid).unwrap_or(0) + 1;
    // 이전/다음 = 읽기 가능 절 목록에서의 이웃(장 경계 자동 통과).
    let neighbor = |p: Option<usize>| -> Option<(i64, String)> {
        p.and_then(|i| readable.get(i)).map(|sid| {
            let s = flat.iter().find(|x| x.id == *sid).expect("readable ⊆ flat");
            (*sid, s.title.clone())
        })
    };
    let prev = neighbor(pos.checked_sub(1));
    let next = neighbor(Some(pos + 1));
    // 장의 첫 절이면 장 표지(글자 표지)를 머리에 — v3: 장 표지는 첫 절에서만.
    let chapter_first = in_chapter.first().map(|s| s.id) == Some(nid);
    // 표지·BGM(D-108 ③): 장 표지 이미지 + BGM은 절→장→권→책 순 가장 가까운 조상 상속.
    let (images, audios) = media_maps(&state, id).await?;
    let chapter_cover = cur.chapter_id.and_then(|c| images.get(&Some(c)).cloned());
    let mut chain: Vec<Option<i64>> = vec![Some(nid)];
    if let Some(c) = cur.chapter_id {
        chain.push(Some(c));
    }
    if let Some(p) = cur.part_id {
        chain.push(Some(p));
    }
    chain.push(None);
    let bgm = chain.iter().find_map(|k| audios.get(k).map(|v| (k, v)));
    let (bgm_url, bgm_name, bgm_inherited) = match bgm {
        Some((k, (url, name))) => (Some(url.clone()), name.clone(), *k != Some(nid)),
        None => (None, String::new(), false),
    };

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("book_id", &id);
    ctx.insert("book_title", &book_title);
    ctx.insert("node_id", &nid);
    ctx.insert("section_title", &cur.title);
    ctx.insert("chapter_title", &cur.chapter);
    ctx.insert("part_title", &cur.part);
    ctx.insert("chapter_pos", &chapter_pos);
    ctx.insert("chapter_total", &in_chapter.len());
    ctx.insert("chapter_first", &chapter_first);
    ctx.insert("body_html", &crate::book::content_html(&content));
    ctx.insert("prev", &prev);
    ctx.insert("next", &next);
    ctx.insert("chapter_cover", &chapter_cover);
    ctx.insert("bgm_url", &bgm_url);
    ctx.insert("bgm_name", &bgm_name);
    ctx.insert("bgm_inherited", &bgm_inherited);
    Ok(render(&state, "books/section.html", &ctx)?.into_response())
}

/// 책 리더 라우트 (D-108) — `core_router()`가 merge한다.
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::get;
    axum::Router::new()
        .route("/books", get(shelf))
        .route("/books/{id}", get(cover))
        .route("/books/{id}/{node}", get(section))
}
