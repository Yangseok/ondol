//! 목차 구조 편집 — `/studio/{id}/outline/add`, `.../node/{nid}/delete|move`.
//!
//! 절의 **내용**이 아니라 **자리**를 바꾸는 조작이다. 셋 다 같은 파급 규칙을 따른다:
//! 이야기의 앞이 바뀌면 뒤는 바뀐 맥락 위에 쓰인 글이므로 하류 완료 절이 stale 이 된다
//! (`state.sections().stale_after`). 워커가 `order_index` 기준으로 컨텍스트를 조립하므로
//! 진행 중에는 전부 거부한다.
//!
//! 공개 범위(`published_upto`)는 앞에서부터 센 절의 개수라, 자리를 바꾸면 같은 트랜잭션에서 다시 센다 (D-331).
//!
//! 순서 계산 자체는 순수 함수(`book::plan_move`·`first_changed_*`)가 갖고,
//! 여기서는 그 결과를 반영만 한다.

use axum::extract::{Path, State};
use axum::response::Redirect;
use axum::Form;
use serde::Deserialize;
use tower_sessions::Session;

use super::*;
use crate::error::Result;
use crate::AppState;

#[derive(Deserialize)]
pub struct NodeAddForm {
    /// "part" | "chapter" | "section"
    #[serde(default)]
    pub kind: String,
    /// section이면 소속 장 id
    #[serde(default)]
    pub parent_id: Option<i64>,
    /// 이 절 **바로 뒤에** 삽입(D-105 중간 삽입). parent는 그 절을 따른다(고아 절 포함).
    #[serde(default)]
    pub after: Option<i64>,
    /// part 전용: 이 장 **바로 위에** 권 구분자를 꽂는다("여기부터 새 권", D-108).
    #[serde(default)]
    pub before: Option<i64>,
    #[serde(default)]
    pub title: String,
}

/// 목차 조작을 책마다 한 줄로 세우는 advisory lock 네임스페이스.
const OUTLINE_LOCK_NS: i32 = 4114;

/// 이 책의 목차를 바꾸는 트랜잭션의 첫 문장 — 같은 책의 다른 목차 조작이 커밋되기를 기다린다 (D-321).
///
/// 자리 계산과 반영 사이에 다른 조작이 끼면 순서 번호가 겹치거나 앞의 이동이 사라진다. 절을 잠그는 것만으로는
/// 모자란다 — 빈 책에는 잠글 행이 없고, 기다리는 사이 순서가 바뀌면 옛 순서로 잠근다.
/// 다른 잠금(잡·절·초안·책)보다 먼저 잡는다. 책 행은 다른 트랜잭션이 절 다음에 잠그므로 여기 쓰지 못한다.
pub(super) async fn edit_outline(tx: &mut sqlx::PgConnection, project_id: i64) -> Result<()> {
    // 번호가 i32 를 넘으면 아래쪽만 남는다 — 겹쳐도 다른 책을 잠깐 기다릴 뿐이다.
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(OUTLINE_LOCK_NS)
        .bind(project_id as i32)
        .execute(tx)
        .await?;
    Ok(())
}

/// 여러 절을 바꾸거나 지우기 전에 책 전체를 목차 순서로 잠근다 — 확정 저장도 이 순서로 잠그므로(고친 절 →
/// 뒤 회차) 겹쳐도 서로를 기다리며 멈추지 않는다. [`edit_outline`] 다음에 부른다.
pub(super) async fn lock_nodes(tx: &mut sqlx::PgConnection, project_id: i64) -> Result<()> {
    sqlx::query("SELECT id FROM book_nodes WHERE project_id=$1 ORDER BY order_index, id FOR NO KEY UPDATE")
        .bind(project_id)
        .execute(tx)
        .await?;
    Ok(())
}

/// 절의 순서 — 공개 범위는 이 순서로 센다.
async fn section_order(tx: &mut sqlx::PgConnection, project_id: i64) -> Result<Vec<i64>> {
    Ok(sqlx::query_scalar("SELECT id FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index, id")
        .bind(project_id)
        .fetch_all(tx)
        .await?)
}

/// 목차를 바꾼 트랜잭션의 끝에서 공개 범위를 다시 맞춘다 (D-331) — 비공개이던 절이 앞당겨져 열리지 않게.
/// `before` 는 [`lock_nodes`] 다음에 읽은 순서다. 책 행은 절 다음에 잠근다. 범위가 줄었으면 (전, 뒤)를 준다.
async fn keep_boundary(tx: &mut sqlx::PgConnection, project_id: i64, before: &[i64]) -> Result<Option<(i64, i64)>> {
    let upto: Option<i64> = sqlx::query_scalar("SELECT published_upto FROM book_projects WHERE id=$1 FOR NO KEY UPDATE")
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
    let Some(upto) = upto else { return Ok(None) }; // 제한 없이 공개한 책
    let after = section_order(&mut *tx, project_id).await?;
    let kept = crate::book::boundary_after(before, &after, upto);
    if kept != upto {
        sqlx::query("UPDATE book_projects SET published_upto=$2 WHERE id=$1").bind(project_id).bind(kept).execute(tx).await?;
    }
    Ok((kept < upto).then_some((upto, kept)))
}

/// 목차 화면으로 돌아간다. 공개 범위가 줄었으면 화면이 몇 개에서 몇 개로 줄었는지 말한다 (D-332).
fn back_to_outline(project_id: i64, shrunk: Option<(i64, i64)>) -> Redirect {
    let note = shrunk.map(|(from, to)| format!("?upto_from={from}&upto_to={to}")).unwrap_or_default();
    Redirect::to(&format!("/studio/{project_id}/outline{note}"))
}

/// 새 노드가 들어갈 자리를 비운다 — `pos` 이후를 한 칸씩 민다.
async fn shift_from(tx: &mut sqlx::PgConnection, project_id: i64, pos: i64) -> Result<()> {
    lock_nodes(tx, project_id).await?;
    sqlx::query(
        "UPDATE book_nodes SET order_index = order_index + 1
          WHERE project_id=$1 AND order_index >= $2",
    )
    .bind(project_id)
    .bind(pos)
    .execute(tx)
    .await?;
    Ok(())
}

/// 목차 맨 끝 자리.
async fn tail_position(tx: &mut sqlx::PgConnection, project_id: i64) -> Result<i64> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT COALESCE(MAX(order_index), -1) + 1 FROM book_nodes WHERE project_id=$1",
    )
    .bind(project_id)
    .fetch_one(tx)
    .await?)
}

/// 비어 있으면 생성 시점 UI 언어의 기본 제목을 준다 (D-093 후속).
fn title_or_default(ui: &str, raw: &str, key: &str) -> String {
    let t = raw.trim();
    if t.is_empty() { crate::i18n::translate(ui, key) } else { t.to_string() }
}

/// POST /studio/{id}/outline/add — 권/장/절을 수동 추가.
/// `after`(절)=그 절 바로 뒤 삽입(D-105), `before`(권)=그 장 바로 위에 구분자(D-108).
pub async fn node_add(
    State(state): State<AppState>,
    session: Session,
    StudioProject { project, .. }: StudioProject,
    Form(form): Form<NodeAddForm>,
) -> Result<Redirect> {
    let id = project.id;
    let ui = crate::handlers::ui_lang(&state, &session).await;

    let mut tx = state.pool.begin().await?;
    edit_outline(&mut tx, id).await?;
    if form.kind == "part" {
        // 권 = 선형 흐름에 꽂는 구분자(책갈피, D-108). 소속은 위치가 결정하므로
        // "이 장부터 새 권" = 그 장 바로 위에 삽입. before 없으면 맨 끝.
        let pos: Option<i64> = match form.before {
            Some(anchor) => sqlx::query_scalar(
                "SELECT order_index FROM book_nodes
                 WHERE id=$1 AND project_id=$2 AND kind IN ('chapter','part')",
            )
            .bind(anchor)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?,
            None => Some(tail_position(&mut tx, id).await?),
        };
        if let Some(pos) = pos {
            shift_from(&mut tx, id, pos).await?;
            sqlx::query(
                "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
                 VALUES ($1, NULL, $2, 0, 'part', $3)",
            )
            .bind(id)
            .bind(pos)
            .bind(title_or_default(&ui, &form.title, "st.new_part"))
            .execute(&mut *tx)
            .await?;
        }
    } else if form.kind == "section" && form.after.is_some() {
        // 기준 절 바로 뒤 삽입 — parent(장/고아)를 기준 절에서 물려받는다.
        let anchor: Option<(i64, Option<i64>)> = sqlx::query_as(
            "SELECT order_index, parent_id FROM book_nodes
             WHERE id=$1 AND project_id=$2 AND kind='section'",
        )
        .bind(form.after)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((aoi, aparent)) = anchor {
            insert_section(&mut tx, id, aparent, aoi + 1, &ui, &form.title).await?;
        }
    } else if form.kind == "section" {
        // 소속 장이 이 프로젝트의 chapter인지 확인
        if let Some(chap) = form.parent_id {
            let chap_oi: Option<i64> = sqlx::query_scalar(
                "SELECT order_index FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='chapter'",
            )
            .bind(chap)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            if chap_oi.is_some() {
                // 그 장의 마지막 절 뒤 — 장 자체가 비었으면 장 바로 뒤.
                let pos: i64 = sqlx::query_scalar(
                    "SELECT COALESCE(MAX(order_index), (SELECT order_index FROM book_nodes WHERE id=$2)) + 1
                       FROM book_nodes WHERE project_id=$1 AND parent_id=$2",
                )
                .bind(id)
                .bind(chap)
                .fetch_one(&mut *tx)
                .await?;
                insert_section(&mut tx, id, Some(chap), pos, &ui, &form.title).await?;
            }
        }
    } else {
        // 새 장은 맨 끝
        let pos = tail_position(&mut tx, id).await?;
        sqlx::query(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
             VALUES ($1, NULL, $2, 0, 'chapter', $3)",
        )
        .bind(id)
        .bind(pos)
        .bind(title_or_default(&ui, &form.title, "st.new_chapter"))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Redirect::to(&format!("/studio/{id}/outline")))
}

async fn insert_section(
    tx: &mut sqlx::PgConnection,
    project_id: i64,
    parent_id: Option<i64>,
    pos: i64,
    ui: &str,
    title: &str,
) -> Result<()> {
    shift_from(&mut *tx, project_id, pos).await?;
    let before = section_order(&mut *tx, project_id).await?;
    sqlx::query(
        "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title,
                                 target_chars, status)
         VALUES ($1,$2,$3,1,'section',$4,2000,'pending')",
    )
    .bind(project_id)
    .bind(parent_id)
    .bind(pos)
    .bind(title_or_default(ui, title, "st.new_section"))
    .execute(&mut *tx)
    .await?;
    // 끼워 넣기는 범위를 줄이지 않는다.
    keep_boundary(tx, project_id, &before).await?;
    Ok(())
}

/// POST /studio/{id}/outline/node/{nid}/delete — 절/장 삭제(장이면 하위 절 CASCADE).
/// 중간 절/장을 지우면 그 뒤 완료 절들은 삭제된 맥락 위에 쓰인 글이 되므로 stale 표시(D-105
/// — 수정·재생성과 동일한 파급 규칙. 삭제만 표시가 없던 비일관 해소).
pub async fn node_delete(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
) -> Result<Redirect> {
    // 안전장치: 집필/퇴고 진행 중이면 삭제 거부(워커가 처리 중인 노드 보호).
    if project_busy(&state, id).await? {
        return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
    }
    let mut tx = state.pool.begin().await?;
    edit_outline(&mut tx, id).await?;
    // 잡 → 절 순서로 잠근다 — "이어가기"가 잡을 갈아 끼우는 순서와 다르면 서로 기다린다 (D-321).
    sqlx::query("SELECT id FROM book_jobs WHERE project_id=$1 ORDER BY id FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    lock_nodes(&mut tx, id).await?;
    // 권 구분자 삭제(D-108)는 내용 순서가 안 바뀌므로(책갈피만 뽑음) 파급 없음.
    let kind: Option<String> =
        sqlx::query_scalar("SELECT kind FROM book_nodes WHERE id=$2 AND project_id=$1")
            .bind(id)
            .bind(nid)
            .fetch_optional(&mut *tx)
            .await?;
    let is_part = kind.as_deref() == Some("part");
    // 삭제 전에 서브트리(장이면 하위 절 포함)의 마지막 order를 잡아 파급 기준으로.
    let max_oi: Option<i64> = sqlx::query_scalar(
        "SELECT MAX(order_index) FROM book_nodes WHERE project_id=$1 AND (id=$2 OR parent_id=$2)",
    )
    .bind(id)
    .bind(nid)
    .fetch_one(&mut *tx)
    .await?;
    // 서브트리에 붙은 표지·BGM 파일 정리(D-108 ③) — 행은 CASCADE로 사라지므로 먼저.
    let subtree: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM book_nodes WHERE project_id=$1 AND (id=$2 OR parent_id=$2)",
    )
    .bind(id)
    .bind(nid)
    .fetch_all(&mut *tx)
    .await?;
    enqueue_media_files(&mut *tx, id, Some(&subtree), false).await?;
    let before = section_order(&mut tx, id).await?;
    sqlx::query("DELETE FROM book_nodes WHERE id=$2 AND project_id=$1")
        .bind(id)
        .bind(nid)
        .execute(&mut *tx)
        .await?;
    let shrunk = keep_boundary(&mut tx, id, &before).await?;
    tx.commit().await?;
    if !is_part {
        if let Some(oi) = max_oi {
            state.sections().stale_after(id, oi).await?;
        }
    }
    Ok(back_to_outline(id, shrunk))
}

#[derive(Deserialize)]
pub struct MoveForm {
    /// "up" | "down"
    #[serde(default)]
    pub dir: String,
}

/// POST /studio/{id}/outline/node/{nid}/move — 절/장 순서 이동(D-105).
/// 규칙 계산은 순수 함수([`crate::book::plan_move`])가, 반영은 트랜잭션 renumber가 담당.
/// 이동 지점 이후 완료 절은 stale(순서가 바뀌면 이어쓰기 맥락도 달라지므로).
pub async fn node_move(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
    Form(form): Form<MoveForm>,
) -> Result<Redirect> {
    // 워커가 order_index 기반으로 컨텍스트를 조립하므로 진행 중 이동은 거부.
    if project_busy(&state, id).await? {
        return Ok(Redirect::to(&format!("/studio/{id}/outline?err=busy")));
    }
    // 자리 계산은 잠근 뒤의 목차로 한다 — 먼저 읽으면 그사이 끝난 조작을 되돌린다.
    let mut tx = state.pool.begin().await?;
    edit_outline(&mut tx, id).await?;
    lock_nodes(&mut tx, id).await?;
    let rows: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
        "SELECT id, kind, parent_id FROM book_nodes WHERE project_id=$1 ORDER BY order_index, id",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let items: Vec<crate::book::OutlineItem> = rows
        .into_iter()
        .map(|(nid, kind, parent_id)| crate::book::OutlineItem {
            id: nid,
            kind: crate::book::NodeKind::from_db(&kind),
            parent_id,
        })
        .collect();
    let Some(new_ids) = crate::book::plan_move(&items, nid, form.dir == "up") else {
        return Ok(Redirect::to(&format!("/studio/{id}/outline")));
    };
    let mut shrunk = None;
    if crate::book::first_changed_pos(&items, &new_ids).is_some() {
        let before = section_order(&mut tx, id).await?;
        for (pos, node_id) in new_ids.iter().enumerate() {
            sqlx::query("UPDATE book_nodes SET order_index=$3 WHERE id=$2 AND project_id=$1")
                .bind(id)
                .bind(node_id)
                .bind(pos as i64)
                .execute(&mut *tx)
                .await?;
        }
        shrunk = keep_boundary(&mut tx, id, &before).await?;
        tx.commit().await?;
        // 파급(stale)은 **절의 상대 순서**가 바뀐 경우에만 — 권 구분자만 움직인
        // 이동은 이야기 흐름이 그대로라 제외한다(D-108).
        if let Some(first) = crate::book::first_changed_section_pos(&items, &new_ids) {
            state.sections().stale_after(id, first as i64 - 1).await?;
        }
    }
    Ok(back_to_outline(id, shrunk))
}
