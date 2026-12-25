//! 절(section) 화면과 조작 — `/studio/{id}/node/{nid}/*`.
//!
//! 판정은 여기 없다 (D-263). 다섯 조작(편집·재생성·비우기·되돌리기·승인)이 공유하는
//! 불변식 — 워커가 쓰는 중이면 손대지 않는다 · 리비전을 남긴다 · 하류가 stale 이 된다 —
//! 은 [`crate::application::studio_section`] 이 갖고, 여기서는 `state.sections()` 를 부른 뒤
//! 결과를 리다이렉트로 옮기기만 한다.
//!
//! 목차 구조 편집은 [`super::outline_edit`], 집필 제어는 [`super::write`] 로 갈랐다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::*;
use crate::application::studio_section::SectionOutcome;
use crate::error::Result;
use crate::handlers::{page_context, render};
use crate::AppState;

#[derive(Serialize, sqlx::FromRow)]
struct NodeView {
    id: i64,
    title: String,
    brief: String,
    content: String,
    summary: String,
    status: String,
    char_count: i64,
    target_chars: i64,
    order_index: i64,
    /// needs_review 사유 (D-105) — key␟params 원문. 표시는 humanize를 거친 별도 컨텍스트로.
    review_reason: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct RevRow {
    id: i64,
    source: String,
    reason: String,
    chars: i64,
    /// 지금 본문이 이 버전인가 — 최신 버전이라고 다 본문은 아니다(종료 뒤 늦게 도착한 결과).
    current: bool,
    created_at: chrono::DateTime<chrono::Utc>,
}

const NODE_COLUMNS: &str = "id, title, brief, content, summary, status, char_count,
                            target_chars, order_index, review_reason";

async fn load_node(state: &AppState, id: i64, nid: i64) -> Result<Option<NodeView>> {
    Ok(sqlx::query_as::<_, NodeView>(&format!(
        "SELECT {NODE_COLUMNS} FROM book_nodes WHERE id=$1 AND project_id=$2"
    ))
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?)
}

async fn load_revisions(state: &AppState, ui: &str, nid: i64) -> Result<Vec<RevRow>> {
    let mut revs = sqlx::query_as::<_, RevRow>(
        "SELECT id, source, reason, char_length(content)::bigint AS chars, created_at,
                COALESCE(id = (SELECT MAX(r.id) FROM book_node_revisions r
                                JOIN book_nodes n ON n.id = r.node_id AND n.content = r.content
                               WHERE r.node_id = $1), false) AS current
         FROM book_node_revisions WHERE node_id=$1 ORDER BY id DESC",
    )
    .bind(nid)
    .fetch_all(&state.pool)
    .await?;
    // 버전 사유를 표시 언어 문장으로(st.rev.* 키 → humanize, 레거시 원문은 그대로. D-093/D-105).
    for r in revs.iter_mut() {
        r.reason = crate::i18n::humanize(ui, &r.reason);
    }
    Ok(revs)
}

/// needs_review 사유(key␟params)를 표시 언어 문장으로. 해당 없으면 None.
fn humanized_reason(ui: &str, status: &str, raw: &str) -> Option<String> {
    (status == "needs_review" && !raw.is_empty()).then(|| crate::i18n::humanize(ui, raw))
}

#[derive(Deserialize, Default)]
pub struct NodeViewQuery {
    /// 직전 동작의 실패 사유 (D-156) — 현재는 `busy` 하나.
    #[serde(default)]
    pub err: Option<String>,
}

pub async fn node_view(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
    Path((id, nid)): Path<(i64, i64)>,
    axum::extract::Query(q): axum::extract::Query<NodeViewQuery>,
) -> Result<Response> {
    let Some(node) = load_node(&state, id, nid).await? else {
        return Ok(Redirect::to(&format!("/studio/{id}/outline")).into_response());
    };
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let revs = load_revisions(&state, &ui, nid).await?;
    let reason_h = humanized_reason(&ui, &node.status, &node.review_reason);
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("revs", &revs);
    ctx.insert("review_reason_h", &reason_h);
    // 진행 중이라 거부된 동작을 알린다 (D-156) — 조용히 무시하면 "저장했는데 안 됐다"가 된다.
    if q.err.as_deref() == Some("busy") {
        ctx.insert("err_msg", &crate::i18n::translate(&ui, "st.banner.node_busy"));
    }
    ctx.insert("studio_screen", "node");
    Ok(render(&state, "studio/node.html", &ctx)?.into_response())
}

/// GET /studio/{id}/node/{nid}/panel — 모달용 본문 fragment(base 미상속).
/// 목차 화면의 레이어 팝업이 fetch로 가져온다. 폼은 같은 핸들러(edit/regenerate/approve/revert)를 쓴다.
pub async fn node_panel(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Response> {
    let ui = crate::handlers::ui_lang(&state, &session).await;
    // 여기도 추출기를 쓰지 않는다 (D-231) — 이 응답은 모달에 그대로 꽂히는 **HTML 조각**이라
    // (`base.html` 의 `refresh()` 가 `r.text()` 로 읽어 innerHTML 에 넣는다) 리다이렉트를
    // 돌려주면 모달 안에 로그인 페이지가 통째로 그려진다. 짧은 번역 문구로 답한다.
    let Some((user, project)) = guard_project(&state, &session, id).await? else {
        return Ok((
            axum::http::StatusCode::FORBIDDEN,
            crate::i18n::translate(&ui, "st.err.forbidden"),
        )
            .into_response());
    };
    let Some(node) = load_node(&state, id, nid).await? else {
        return Ok((
            axum::http::StatusCode::NOT_FOUND,
            crate::i18n::translate(&ui, "st.err.no_section"),
        )
            .into_response());
    };
    let revs = load_revisions(&state, &ui, nid).await?;
    let reason_h = humanized_reason(&ui, &node.status, &node.review_reason);
    // 가장 최근 퇴고 잡이 실패(failed)로 끝났으면 모달에 사유 노출 → 백그라운드 실패가 묻히지
    // 않게. (이후 성공한 퇴고가 있으면 최신 잡이 done이라 표시 안 됨 = 잔상 방지.)
    let review_error: Option<String> = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT status, last_error FROM book_jobs WHERE node_id=$1 AND kind='review'
         ORDER BY id DESC LIMIT 1",
    )
    .bind(nid)
    .fetch_optional(&state.pool)
    .await?
    .filter(|(st, _)| st == "failed")
    .and_then(|(_, err)| err);
    // csrf_token이 필요해 page_context를 재사용(나머지 컨텍스트는 fragment에서 미사용).
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("revs", &revs);
    ctx.insert("review_error", &review_error);
    ctx.insert("review_reason_h", &reason_h);
    Ok(render(&state, "studio/node_panel.html", &ctx)?.into_response())
}

/// 절 화면으로 — 진행 중이라 거부됐으면 `?err=busy` 를 달아 사람이 이유를 안다.
fn back_to_node(outcome: SectionOutcome, id: i64, nid: i64) -> Redirect {
    match outcome {
        SectionOutcome::Busy => Redirect::to(&format!("/studio/{id}/node/{nid}?err=busy")),
        _ => Redirect::to(&format!("/studio/{id}/node/{nid}")),
    }
}

#[derive(Deserialize)]
pub struct NodeContent {
    #[serde(default)]
    pub content: String,
}

/// POST .../edit — 사람이 본문 직접 수정. 버전 보관 + 하류 stale.
pub async fn node_edit(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
    Form(form): Form<NodeContent>,
) -> Result<Redirect> {
    let outcome = state.sections().edit(id, nid, &form.content).await?;
    Ok(back_to_node(outcome, id, nid))
}

#[derive(Deserialize)]
pub struct RegenForm {
    /// "outline"이면 목차로 복귀(목차의 절별 "집필" 버튼, D-105). 기본은 절 화면.
    #[serde(default)]
    pub from: Option<String>,
}

/// POST .../regenerate — 이 절만 (다시) 집필(잡 적재). 하류 stale.
/// 목차의 절별 "▶ 집필" 버튼도 이 핸들러를 쓴다(본문 유무 무관 — pending/실패 절 포함).
pub async fn node_regenerate(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
    Form(form): Form<RegenForm>,
) -> Result<Redirect> {
    let outcome = state.sections().regenerate(id, nid).await?;
    let from_outline = form.from.as_deref() == Some("outline");
    Ok(match (outcome, from_outline) {
        (SectionOutcome::Busy, true) => Redirect::to(&format!("/studio/{id}/outline?err=busy")),
        (SectionOutcome::Busy, false) => {
            Redirect::to(&format!("/studio/{id}/node/{nid}?err=busy"))
        }
        (_, true) => Redirect::to(&format!("/studio/{id}/outline")),
        (_, false) => Redirect::to(&format!("/studio/{id}/node/{nid}")),
    })
}

/// POST .../clear — 본문 비우기(D-105). 삭제가 아니라 "리비전 보관 → 비움 → pending".
/// AI 호출 없이 절만 비워 두는 용도. 목차 구조(제목·brief)는 유지되고 하류는 stale.
pub async fn node_clear(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
) -> Result<Redirect> {
    let outcome = state.sections().clear(id, nid).await?;
    Ok(match outcome {
        SectionOutcome::Busy => Redirect::to(&format!("/studio/{id}/outline?err=busy")),
        _ => Redirect::to(&format!("/studio/{id}/outline")),
    })
}

#[derive(Deserialize)]
pub struct NodeReviewForm {
    /// 이 절 퇴고의 방향 지시(선택).
    #[serde(default)]
    pub directive: Option<String>,
}

/// POST .../review — 이 절만 AI 퇴고(절별, 잡 적재). 작가 지시(directive) 반영.
pub async fn node_review(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
    Form(form): Form<NodeReviewForm>,
) -> Result<Redirect> {
    let directive = form.directive.as_deref().unwrap_or("");
    crate::book::enqueue_review_one(&state.pool, id, nid, directive, "human").await?;
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

/// POST .../approve — 검토 완료(approved). 본문이 있는 절만 승인된다.
pub async fn node_approve(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    StudioProject { .. }: StudioProject,
) -> Result<Redirect> {
    state.sections().approve(id, nid).await?;
    Ok(Redirect::to(&format!("/studio/{id}/node/{nid}")))
}

/// GET .../revision/{rev} — 지정 버전의 본문을 평문으로(되돌리기 전에 내용 확인용).
/// 페이로드 절약을 위해 버전 목록엔 본문을 안 싣고, 펼칠 때만 이 엔드포인트로 가져온다.
pub async fn node_revision(
    State(state): State<AppState>,
    Path((id, nid, rev)): Path<(i64, i64, i64)>,
    StudioProject { .. }: StudioProject,
) -> Result<Response> {
    // 추출기는 경로의 프로젝트만 확인한다 — 절이 그 프로젝트의 것인지는 여기서 본다.
    let content: Option<String> = sqlx::query_scalar(
        "SELECT r.content FROM book_node_revisions r JOIN book_nodes n ON n.id = r.node_id
          WHERE r.id=$1 AND r.node_id=$2 AND n.project_id=$3",
    )
    .bind(rev)
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    if let Some(c) = content {
        return Ok((
            [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            c,
        )
            .into_response());
    }
    Ok(axum::http::StatusCode::NOT_FOUND.into_response())
}

/// POST .../revert/{rev} — 지정 버전으로 되돌리기(새 버전으로 기록).
/// 되돌리기는 '복원'이므로 하류를 stale로 만들지 않고, 직전 변경으로 생긴 하류 stale을 해제한다.
pub async fn node_revert(
    State(state): State<AppState>,
    Path((id, nid, rev)): Path<(i64, i64, i64)>,
    StudioProject { .. }: StudioProject,
) -> Result<Redirect> {
    let outcome = state.sections().revert(id, nid, rev).await?;
    Ok(back_to_node(outcome, id, nid))
}
