//! 헤드리스 책 읽기 API (D-112/D-149, D-160 분해).
//!
//! 공개 범위 판정은 리더(`/books/{id}`)와 **같은 도메인 함수** 하나를 지난다 —
//! 규칙을 두 번 적으면 한쪽만 고쳐지고, 그 한쪽이 미완성 원고를 공개한다.

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::json;

use crate::AppState;
use super::super::*;

/// GET /api/v1/books — 공개 서가(읽을 수 있는 절 수 포함). books.rs `shelf` 쿼리 재사용.
pub async fn books_shelf(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
) -> ApiResult {
    require_scope(&auth, "book:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct B {
        id: i64,
        title: String,
        genre: String,
        logline: String,
        readable: i64,
        total: i64,
    }
    // 공개 조건은 리더(D-108 2단계)와 동일 — 발행(published)된 책만 노출한다.
    let mut rows = sqlx::query_as::<_, B>(
        "SELECT p.id, p.title, p.genre, p.logline, 0::bigint AS readable,
             (SELECT COUNT(*) FROM book_nodes n WHERE n.project_id=p.id AND n.kind='section') AS total
         FROM book_projects p WHERE p.status = 'published' ORDER BY p.id DESC",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    // 읽을 수 있는 절 수는 **리더와 같은 규칙**으로 센다 (D-149) — 예전에는 "본문 있는 절"을
    // 그대로 세서, 검토 필요·미완성 절까지 공개분으로 광고했다.
    for b in &mut rows {
        b.readable = public_readable_nodes(&state, b.id).await?.len() as i64;
    }
    Ok(Json(json!({ "data": rows })).into_response())
}

/// 익명 API 독자에게 공개되는 절 id 집합 — 리더(`/books/{id}`)와 **같은 규칙** (D-149).
///
/// 규칙을 두 번 적으면 한쪽만 고쳐진다. 판정은 도메인 함수 하나
/// ([`crate::book::readable_for_viewer`])가 하고, 여기서는 입력만 모은다.
async fn public_readable_nodes(
    state: &AppState,
    project_id: i64,
) -> std::result::Result<std::collections::HashSet<i64>, Response> {
    let upto: Option<i64> =
        sqlx::query_scalar("SELECT published_upto FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(db_500)?
            .flatten();
    let rows: Vec<(i64, bool, String)> = sqlx::query_as(
        "SELECT id, content <> '', status FROM book_nodes
         WHERE project_id=$1 AND kind='section' ORDER BY order_index, id",
    )
    .bind(project_id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    let sections: Vec<crate::book::ReaderSection> = rows
        .into_iter()
        .map(|(id, has_body, status)| crate::book::ReaderSection { id, has_body, status })
        .collect();
    Ok(crate::book::readable_for_viewer(&sections, false, upto).into_iter().collect())
}

/// GET /api/v1/books/{id} — 표지 + 노드 트리(권/장/절).
pub async fn book_detail(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "book:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct P {
        id: i64,
        title: String,
        genre: String,
        logline: String,
    }
    // 발행된 책만 (리더와 동일 공개 조건, D-108 2단계)
    let proj = sqlx::query_as::<_, P>(
        "SELECT id, title, genre, logline FROM book_projects WHERE id=$1 AND status='published'",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    let Some(proj) = proj else {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Book not found."));
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct N {
        id: i64,
        kind: String,
        title: String,
        depth: i64,
        has_content: bool,
    }
    let mut nodes = sqlx::query_as::<_, N>(
        "SELECT id, kind, title, depth, (content <> '') AS has_content
         FROM book_nodes WHERE project_id=$1 ORDER BY order_index, id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(db_500)?;
    // 본문 유무는 **공개 규칙 기준**으로 답한다 (D-149) — 클라이언트는 이 값으로 링크를 그리므로
    // 실제로는 404 가 나는 절을 "읽을 수 있음"으로 표시하면 안 된다.
    let readable = public_readable_nodes(&state, id).await?;
    for n in &mut nodes {
        if n.kind == "section" {
            n.has_content = readable.contains(&n.id);
        }
    }
    Ok(Json(json!({ "data": proj, "nodes": nodes })).into_response())
}

/// GET /api/v1/books/{id}/nodes/{node} — 절 본문.
pub async fn book_node(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path((id, node)): Path<(i64, i64)>,
) -> ApiResult {
    require_scope(&auth, "book:read")?;
    #[derive(Serialize, sqlx::FromRow)]
    struct C {
        id: i64,
        title: String,
        kind: String,
        content: String,
    }
    // 발행된 책의 노드만 (리더와 동일 공개 조건, D-108 2단계)
    let row = sqlx::query_as::<_, C>(
        "SELECT n.id, n.title, n.kind, n.content FROM book_nodes n
         JOIN book_projects p ON p.id = n.project_id
         WHERE n.id=$1 AND n.project_id=$2 AND p.status='published'",
    )
    .bind(node)
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_500)?;
    // 발행됐어도 **공개 구간 밖의 절**은 없는 것으로 답한다 (D-149).
    if let Some(c) = &row {
        if c.kind == "section" && !public_readable_nodes(&state, id).await?.contains(&c.id) {
            return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Section not found."));
        }
    }
    match row {
        Some(c) => Ok(Json(json!({ "data": c })).into_response()),
        None => Err(err_json(StatusCode::NOT_FOUND, "not_found", "Node not found.")),
    }
}
