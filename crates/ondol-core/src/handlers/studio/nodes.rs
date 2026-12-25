//! 절(section) 화면과 조작 — `/studio/{id}/node/{nid}/*`.
//!
//! 판정은 여기 없다 (D-263). 다섯 조작(편집·재생성·비우기·되돌리기·승인)이 공유하는
//! 불변식 — 워커가 쓰는 중이면 손대지 않는다 · 리비전을 남긴다 · 하류가 stale 이 된다 —
//! 은 [`crate::application::studio_section`] 이 갖고, 여기서는 `state.sections()` 를 부른 뒤
//! 결과를 리다이렉트로 옮기기만 한다.
//!
//! 목차 구조 편집은 [`super::outline_edit`], 집필 제어는 [`super::write`] 로 갈랐다.

use axum::extract::rejection::FormRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::*;
use crate::application::studio_draft::{AutosaveRequest, DraftOutcome, KeepReplaced};
use crate::application::studio_section::{EditOrigin, EditRequest, SectionOutcome};
use crate::domain::text::normalize_newlines;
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
    /// 본문의 판 — 편집 폼이 되돌려 보내 "그 사이 바뀌었는가"를 판정한다 (D-313).
    content_version: i64,
    updated_at: chrono::DateTime<chrono::Utc>,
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
                            target_chars, order_index, review_reason, content_version, updated_at";

async fn load_node(state: &AppState, id: i64, nid: i64) -> Result<Option<NodeView>> {
    Ok(sqlx::query_as::<_, NodeView>(&format!(
        "SELECT {NODE_COLUMNS} FROM book_nodes WHERE id=$1 AND project_id=$2"
    ))
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?)
}

/// 이 절을 고쳐 확정하면 독자 화면에서 내려가는 뒤 절의 수 (D-315). 공개 중인 책이 아니면 0.
async fn hidden_after_edit(state: &AppState, project: &ProjectFull, nid: i64) -> Result<usize> {
    if project.status != "published" {
        return Ok(0);
    }
    let sections = sqlx::query_as::<_, (i64, bool, String)>(
        "SELECT id, content <> '', status FROM book_nodes
          WHERE project_id=$1 AND kind='section' ORDER BY order_index, id",
    )
    .bind(project.id)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|(id, has_body, status)| crate::book::ReaderSection { id, has_body, status })
    .collect();
    Ok(crate::book::hidden_after_edit(sections, nid, project.published_upto))
}

/// 확정하지 않은 초안 (D-314) — `base_version` 이 본문의 판과 다르면 그사이 본문이 바뀐 것이다.
#[derive(Serialize, sqlx::FromRow)]
struct DraftView {
    content: String,
    base_version: i64,
    draft_version: i64,
    updated_at: chrono::DateTime<chrono::Utc>,
}

async fn load_draft(state: &AppState, nid: i64) -> Result<Option<DraftView>> {
    Ok(sqlx::query_as("SELECT content, base_version, draft_version, updated_at FROM book_node_drafts WHERE node_id=$1")
        .bind(nid)
        .fetch_optional(&state.pool)
        .await?)
}

/// 가장 최근 퇴고 잡이 실패(failed)로 끝났으면 그 사유 — 백그라운드 실패가 묻히지 않게.
/// (이후 성공한 퇴고가 있으면 최신 잡이 done이라 표시 안 됨 = 잔상 방지.)
async fn load_review_error(state: &AppState, ui: &str, nid: i64) -> Result<Option<String>> {
    Ok(sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT status, last_error FROM book_jobs WHERE node_id=$1 AND kind='review'
         ORDER BY id DESC LIMIT 1",
    )
    .bind(nid)
    .fetch_optional(&state.pool)
    .await?
    .filter(|(st, _)| st == "failed")
    .and_then(|(_, err)| err)
    // 숨김 때문에 버린 퇴고는 문구 키로 남아 있다 (D-324).
    .map(|err| if err == crate::book::REVIEW_DROPPED_HIDDEN { crate::i18n::translate(ui, &err) } else { err }))
}

/// 아직 거두지 않은 복선 — `planted_no` 는 심은 절이 책에서 몇 번째인가.
#[derive(Serialize, sqlx::FromRow)]
struct OpenThread {
    label: String,
    planted_no: Option<i64>,
    /// 작가에게는 보이고 모델에는 가지 않는다 (D-324).
    ai_hidden: bool,
}

async fn load_open_threads(state: &AppState, id: i64) -> Result<Vec<OpenThread>> {
    Ok(sqlx::query_as(
        "SELECT t.label, s.no AS planted_no, t.ai_hidden FROM book_threads t
           LEFT JOIN (SELECT id, row_number() OVER (ORDER BY order_index) AS no
                        FROM book_nodes WHERE project_id=$1 AND kind='section') s ON s.id = t.planted_node
          WHERE t.project_id=$1 AND t.status='open' ORDER BY t.id",
    )
    .bind(id)
    .fetch_all(&state.pool)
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
    /// 직전 동작의 실패 사유 (D-156) — `busy` | `conflict` | `revert_conflict` | `empty`.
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
    let hidden = hidden_after_edit(&state, &project, nid).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("hidden_after_edit", &hidden);
    ctx.insert("revs", &revs);
    ctx.insert("review_reason_h", &reason_h);
    // 진행 중이라 거부된 동작을 알린다 (D-156) — 조용히 무시하면 "저장했는데 안 됐다"가 된다.
    let err_key = match q.err.as_deref() {
        Some("busy") => Some("st.banner.node_busy"),
        Some("conflict") => Some("st.banner.node_conflict"),
        Some("revert_conflict") => Some("st.banner.revert_conflict"),
        Some("empty") => Some("st.banner.node_empty"),
        _ => None,
    };
    if let Some(key) = err_key {
        ctx.insert("err_msg", &crate::i18n::translate(&ui, key));
    }
    // 한 화면 집필(S1-C) — 목차 목록·작가용 바이블·확정하지 않은 초안.
    ctx.insert("volumes", &group_volumes(&load_outline(&state, &ui, id).await?));
    ctx.insert("bible", &load_author_bible(&state, id).await?);
    ctx.insert("threads", &load_open_threads(&state, id).await?);
    // "AI가 함께 읽는 것" — 이 회차를 쓸 때 실제로 보내는 관계·사건의 수 (D-326). 모델에 보내는 것과 같은 곳에서 센다.
    let sent = crate::book::PromptBible::load(&state.pool, id).await?;
    // 글자 상한에 걸려 빠지는 것은 세지 않는다. 배정된 모델이 없으면 상한도 없다(0).
    let cap = studio_preset_opt(&state, "writer").await.map_or(0, |p| crate::book::budget_for(p.context_window).story_cap);
    ctx.insert("sent_relations", &crate::book::capped_lines(sent.relations_at(node.order_index), cap).0.len());
    ctx.insert("sent_events", &crate::book::capped_lines(sent.events_at(node.order_index), cap).0.len());
    ctx.insert("review_error", &load_review_error(&state, &ui, nid).await?);
    ctx.insert("draft", &load_draft(&state, nid).await?);
    // 설정 제안 (D-325) — 장수만 싣는다. 카드의 글은 화면이 따로 받는다.
    let proposals = crate::infrastructure::studio_proposals::pending_cards(&state.pool, id, nid).await?.len();
    ctx.insert("proposal_count", &proposals);
    ctx.insert("proposal_ran", &crate::infrastructure::studio_proposals::ever_extracted(&state.pool, id, nid).await?);
    ctx.insert("studio_screen", "node");
    // 뒤로 와도 새로 받게 한다 — 브라우저가 담아 둔 옛 글에 이어 쓰면 자기 초안과 충돌한다.
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], render(&state, "studio/node.html", &ctx)?).into_response())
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
    let review_error = load_review_error(&state, &ui, nid).await?;
    // csrf_token이 필요해 page_context를 재사용(나머지 컨텍스트는 fragment에서 미사용).
    let hidden = hidden_after_edit(&state, &project, nid).await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("node", &node);
    ctx.insert("hidden_after_edit", &hidden);
    ctx.insert("revs", &revs);
    ctx.insert("review_error", &review_error);
    ctx.insert("review_reason_h", &reason_h);
    Ok(render(&state, "studio/node_panel.html", &ctx)?.into_response())
}

/// 절 화면으로 — 거부됐으면 `?err=` 를 달아 사람이 이유를 안다.
fn back_to_node(outcome: SectionOutcome, id: i64, nid: i64) -> Redirect {
    let query = match outcome {
        SectionOutcome::Busy => "?err=busy",
        SectionOutcome::Conflict { .. } => "?err=conflict",
        SectionOutcome::EmptyRejected => "?err=empty",
        SectionOutcome::Done
        | SectionOutcome::Skipped
        | SectionOutcome::Saved { .. }
        | SectionOutcome::Reverted { .. }
        | SectionOutcome::Unchanged { .. } => "",
    };
    Redirect::to(&format!("/studio/{id}/node/{nid}{query}"))
}

pub(super) fn json(status: StatusCode, body: serde_json::Value) -> Response {
    (status, axum::Json(body)).into_response()
}

/// JSON 으로 답하는 요청의 인가 실패 — 리다이렉트를 주면 화면의 `r.json()` 이 깨진다 (D-231).
pub(super) fn json_auth() -> Response {
    json(StatusCode::FORBIDDEN, serde_json::json!({ "error": "auth" }))
}

/// 칸이 빠졌거나 숫자가 아닌 요청 — 추출기의 맨 글 대신 JSON 으로 답한다.
fn json_bad_form(rejection: FormRejection) -> Response {
    json(rejection.status(), serde_json::json!({ "error": "form" }))
}

#[derive(Deserialize)]
pub struct NodeContent {
    #[serde(default)]
    pub content: String,
    /// 편집을 시작한 본문의 판. 안 보내면 방금 읽은 판을 쓴다(옛 폼).
    #[serde(default)]
    pub base_version: Option<i64>,
    /// 이 확정에 쓰인 초안의 판 — 저장되면 그 초안을 지운다.
    #[serde(default)]
    pub draft_version: Option<i64>,
    /// `ai` = 작가가 AI 제안을 골라 넣은 글.
    #[serde(default)]
    pub origin: String,
    /// 켜면 뒤 회차를 stale 로 만들지 않는다 (D-315).
    #[serde(default, deserialize_with = "super::outline::checkbox_on")]
    pub no_downstream_impact: bool,
}

/// POST .../edit — 사람이 본문 직접 수정(확정 저장). 버전 보관 + 하류 stale.
/// fetch 제출이면 JSON, 아니면 절 화면으로 리다이렉트.
pub async fn node_edit(
    State(state): State<AppState>,
    Path((id, nid)): Path<(i64, i64)>,
    project: std::result::Result<StudioProject, Response>,
    headers: axum::http::HeaderMap,
    form: std::result::Result<Form<NodeContent>, FormRejection>,
) -> Result<Response> {
    let fetch = is_fetch(&headers);
    if let Err(denied) = project {
        return Ok(if fetch { json_auth() } else { denied });
    }
    let form = match form {
        Ok(Form(form)) => form,
        Err(bad) => return Ok(if fetch { json_bad_form(bad) } else { bad.into_response() }),
    };
    if form.base_version.is_none() {
        tracing::warn!(project = id, node = nid, "본문의 판 없이 저장 — 다른 탭의 글을 덮을 수 있다. 편집 폼에 base_version 을 넣어야 한다");
    }
    let req = EditRequest {
        content: &form.content,
        base_version: form.base_version,
        draft_version: form.draft_version,
        origin: if form.origin == "ai" { EditOrigin::AiApplied } else { EditOrigin::Human },
        keep_downstream: form.no_downstream_impact,
    };
    let outcome = state.sections().edit(id, nid, &req).await?;
    if !fetch {
        return Ok(back_to_node(outcome, id, nid).into_response());
    }
    use serde_json::json as j;
    Ok(match outcome {
        SectionOutcome::Saved { version } => json(StatusCode::OK, j!({ "ok": true, "unchanged": false, "content_version": version })),
        SectionOutcome::Unchanged { version } => json(StatusCode::OK, j!({ "ok": true, "unchanged": true, "content_version": version })),
        SectionOutcome::Conflict { current_version } => json(StatusCode::CONFLICT, j!({ "error": "conflict", "current_version": current_version })),
        SectionOutcome::Busy => json(StatusCode::CONFLICT, j!({ "error": "busy" })),
        SectionOutcome::EmptyRejected => json(StatusCode::UNPROCESSABLE_ENTITY, j!({ "error": "empty" })),
        SectionOutcome::Done | SectionOutcome::Reverted { .. } | SectionOutcome::Skipped => json(StatusCode::NOT_FOUND, j!({ "error": "not_found" })),
    })
}

#[derive(Deserialize)]
pub struct DraftForm {
    #[serde(default)]
    pub content: String,
    pub base_version: i64,
    /// 마지막으로 본 초안의 판. 0 = 초안 없음.
    #[serde(default)]
    pub draft_version: i64,
    /// 덮이는 초안을 버전 기록에 남긴다. `1` = 충돌을 풀며 저장한다, `draft` = 지운 글을 되살린 뒤 처음 저장한다.
    #[serde(default)]
    pub keep_replaced: String,
}

fn draft_response(outcome: DraftOutcome) -> Response {
    use serde_json::json as j;
    match outcome {
        DraftOutcome::Saved { draft_version } => json(StatusCode::OK, j!({ "ok": true, "draft_version": draft_version })),
        DraftOutcome::Conflict { current_version, current_draft_version } => json(
            StatusCode::CONFLICT,
            j!({ "error": "conflict", "current_version": current_version, "current_draft_version": current_draft_version }),
        ),
        DraftOutcome::EmptyRejected => json(StatusCode::UNPROCESSABLE_ENTITY, j!({ "error": "empty" })),
        DraftOutcome::Skipped => json(StatusCode::NOT_FOUND, j!({ "error": "not_found" })),
    }
}

/// POST .../draft — 자동 저장. 본문·버전·하류·잡은 바꾸지 않는다 (D-314). 언제나 JSON.
pub async fn node_draft(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    form: std::result::Result<Form<DraftForm>, FormRejection>,
) -> Result<Response> {
    let Some((user, _)) = guard_project(&state, &session, id).await? else {
        return Ok(json_auth());
    };
    let form = match form {
        Ok(Form(form)) => form,
        Err(bad) => return Ok(json_bad_form(bad)),
    };
    let req = AutosaveRequest {
        content: &form.content,
        base_version: form.base_version,
        draft_version: form.draft_version,
        keep_replaced: match form.keep_replaced.as_str() {
            "1" => KeepReplaced::Conflict,
            "draft" => KeepReplaced::Draft,
            _ => KeepReplaced::No,
        },
    };
    Ok(draft_response(state.drafts().autosave(id, nid, user.id, &req).await?))
}

#[derive(Deserialize)]
pub struct DraftDiscardForm {
    pub draft_version: i64,
}

/// POST .../draft/discard — 내가 본 그 초안을 버린다. 그 뒤에 저장된 초안이 있으면 409.
pub async fn node_draft_discard(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    form: std::result::Result<Form<DraftDiscardForm>, FormRejection>,
) -> Result<Response> {
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(json_auth());
    }
    let form = match form {
        Ok(Form(form)) => form,
        Err(bad) => return Ok(json_bad_form(bad)),
    };
    Ok(draft_response(state.drafts().discard(id, nid, form.draft_version).await?))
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
        SectionOutcome::Done
        | SectionOutcome::Skipped
        | SectionOutcome::Saved { .. }
        | SectionOutcome::Reverted { .. }
        | SectionOutcome::Unchanged { .. }
        | SectionOutcome::Conflict { .. }
        | SectionOutcome::EmptyRejected => Redirect::to(&format!("/studio/{id}/outline")),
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

#[derive(Deserialize, Default)]
pub struct DiffQuery {
    /// `draft` = 확정하지 않은 초안이 있으면 본문 대신 그것과 견준다.
    #[serde(default)]
    pub with: String,
}

/// 조각이 수만 개일 수 있어 `serde_json::Value` 를 거치지 않고 바로 적는다.
#[derive(Serialize)]
struct DiffBody<'a> {
    revision_id: i64,
    content_version: i64,
    draft_version: i64,
    too_large: bool,
    #[serde(flatten)]
    result: DiffResultBody<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum DiffResultBody<'a> {
    Parts { changed: usize, parts: Vec<crate::domain::text_diff::DiffPart> },
    TooLarge { old: &'a str, new: &'a str },
}

/// GET .../revision/{rev}/diff — 고른 버전(옛 글)과 지금 글을 문단으로 견준다 (D-319). 언제나 JSON.
/// 확정 저장과 같이 줄바꿈 표기와 앞뒤 공백의 차이는 보지 않는다.
pub async fn node_revision_diff(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid, rev)): Path<(i64, i64, i64)>,
    axum::extract::Query(q): axum::extract::Query<DiffQuery>,
) -> Result<Response> {
    use crate::domain::text_diff::{changed_paragraphs, diff_paragraphs, DiffResult};
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(json_auth());
    }
    let row: Option<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT r.content, COALESCE(d.content, n.content), n.content_version, COALESCE(d.draft_version, 0)
           FROM book_node_revisions r JOIN book_nodes n ON n.id = r.node_id
           LEFT JOIN book_node_drafts d ON d.node_id = n.id AND $4
          WHERE r.id=$1 AND r.node_id=$2 AND n.project_id=$3",
    )
    .bind(rev)
    .bind(nid)
    .bind(id)
    .bind(q.with == "draft")
    .fetch_optional(&state.pool)
    .await?;
    let Some((old, new, content_version, draft_version)) = row else {
        return Ok(json(StatusCode::NOT_FOUND, serde_json::json!({ "error": "not_found" })));
    };
    let (old, new) = (normalize_newlines(&old), normalize_newlines(&new));
    let (old, new) = (old.trim(), new.trim());
    let result = match diff_paragraphs(old, new) {
        DiffResult::Parts(parts) => DiffResultBody::Parts { changed: changed_paragraphs(&parts), parts },
        DiffResult::TooLarge => DiffResultBody::TooLarge { old, new },
    };
    let too_large = matches!(result, DiffResultBody::TooLarge { .. });
    Ok(axum::Json(DiffBody { revision_id: rev, content_version, draft_version, too_large, result }).into_response())
}

#[derive(Deserialize)]
pub struct RevertForm {
    /// 화면이 본 본문의 판. 안 보내면 방금 읽은 판을 쓴다(옛 폼).
    #[serde(default)]
    pub base_version: Option<i64>,
}

/// POST .../revert/{rev} — 지정 버전으로 되돌리기(새 버전으로 기록).
/// 되돌리기는 '복원'이므로 하류를 stale로 만들지 않고, 직전 변경으로 생긴 하류 stale을 해제한다.
/// 화면이 본 판이 아니면 되돌리지 않고, 확정하지 않은 초안은 버전으로 남긴다 (D-320).
/// fetch 제출이면 JSON, 아니면 절 화면으로 리다이렉트.
pub async fn node_revert(
    State(state): State<AppState>,
    Path((id, nid, rev)): Path<(i64, i64, i64)>,
    project: std::result::Result<StudioProject, Response>,
    headers: axum::http::HeaderMap,
    form: std::result::Result<Form<RevertForm>, FormRejection>,
) -> Result<Response> {
    use serde_json::json as j;
    let fetch = is_fetch(&headers);
    if let Err(denied) = project {
        return Ok(if fetch { json_auth() } else { denied });
    }
    let form = match form {
        Ok(Form(form)) => form,
        Err(bad) => return Ok(if fetch { json_bad_form(bad) } else { bad.into_response() }),
    };
    let outcome = state.sections().revert(id, nid, rev, form.base_version).await?;
    if !fetch {
        // 저장 충돌의 안내("보낸 글은 버전 기록에")는 보낸 글이 없는 되돌리기에 맞지 않는다.
        if matches!(outcome, SectionOutcome::Conflict { .. }) {
            return Ok(Redirect::to(&format!("/studio/{id}/node/{nid}?err=revert_conflict")).into_response());
        }
        return Ok(back_to_node(outcome, id, nid).into_response());
    }
    Ok(match outcome {
        SectionOutcome::Reverted { version, kept_draft } => {
            // 버전의 글은 바뀌지 않으므로 다시 읽어도 되돌린 그 글이다.
            let content: String = sqlx::query_scalar("SELECT content FROM book_node_revisions WHERE id=$1")
                .bind(rev)
                .fetch_one(&state.pool)
                .await?;
            json(StatusCode::OK, j!({ "ok": true, "content_version": version, "content": content, "draft_revision_id": kept_draft }))
        }
        SectionOutcome::Conflict { current_version } => json(StatusCode::CONFLICT, j!({ "error": "conflict", "current_version": current_version })),
        SectionOutcome::Busy => json(StatusCode::CONFLICT, j!({ "error": "busy" })),
        _ => json(StatusCode::NOT_FOUND, j!({ "error": "not_found" })),
    })
}

#[derive(Deserialize)]
pub struct AssistForm {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub selection: String,
    #[serde(default)]
    pub before: String,
    #[serde(default)]
    pub after: String,
    #[serde(default)]
    pub directive: String,
    /// 고른 글이 놓인 본문의 판 — 그사이 바뀌었으면 모델을 부르지 않는다.
    pub base_version: i64,
    #[serde(default, deserialize_with = "super::outline::checkbox_on")]
    pub estimate: bool,
}

/// POST .../assist — 고른 글·이어쓰기의 AI 제안 (D-317). **원고에는 아무것도 쓰지 않는다** —
/// 적용은 작가가 누른 `edit`(origin=ai)이 한다. 언제나 JSON.
///
/// 요청이 잘못됐으면 4xx, 모델 쪽 사정(ai·quota·fail·parse)은 `suggest` 처럼 200 의 `error` 로 답한다.
pub async fn node_assist(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    form: std::result::Result<Form<AssistForm>, FormRejection>,
) -> Result<Response> {
    use crate::book::{self, AssistError, AssistInput, AssistMode, OutputFit};
    let error = |status, code: &str| Ok(json(status, serde_json::json!({ "error": code })));

    let Some((user, project)) = guard_project(&state, &session, id).await? else {
        return Ok(json_auth());
    };
    let form = match form {
        Ok(Form(form)) => form,
        Err(bad) => return Ok(json_bad_form(bad)),
    };
    let node: Option<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT title, brief, order_index, content_version FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='section'",
    )
    .bind(nid)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((title, brief, order_index, version)) = node else {
        return error(StatusCode::NOT_FOUND, "not_found");
    };
    let Some(mode) = AssistMode::parse(&form.mode) else {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "mode");
    };
    let [selection, before, after, directive] =
        [&form.selection, &form.before, &form.after, &form.directive].map(|s| normalize_newlines(s));
    let input = AssistInput {
        mode,
        selection: &selection,
        before: &before,
        after: &after,
        directive: &directive,
        title: &title,
        brief: &brief,
        tone: &project.tone,
        pov: &project.pov,
        synopsis: &project.synopsis,
    };
    match book::validate_assist(&input) {
        Ok(()) => {}
        Err(AssistError::Empty) => return error(StatusCode::UNPROCESSABLE_ENTITY, "empty"),
        Err(AssistError::TooLong) => return error(StatusCode::UNPROCESSABLE_ENTITY, "too_long"),
    }
    if form.base_version != version {
        return Ok(json(StatusCode::CONFLICT, serde_json::json!({ "error": "conflict", "current_version": version })));
    }
    if state.sections().node_busy(id, nid).await? {
        return error(StatusCode::CONFLICT, "busy");
    }
    let Some(preset) = studio_preset_opt(&state, "writer").await else {
        return error(StatusCode::OK, "ai");
    };
    let fit = book::output_fit(mode, &selection, preset.output_cap());
    if fit == OutputFit::Exceeds {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "output_limit");
    }

    // 임베딩 없이 찾는다 — 예상과 실제 호출이 같은 글을 보내야 예상이 맞는다.
    let query = format!("{brief} {}", if mode == AssistMode::Continue { &before } else { &selection });
    let budget = book::budget_for(preset.context_window);
    let source = book::ContextSource::load(&state.pool, id).await?;
    let ctx = book::load_writing_context(&state, &source, nid, order_index, &query, &budget, false).await?;
    let (system, prompt) = book::build_assist_prompt(&input, &ctx);
    let system = book::with_lang(system, &project.writing_lang); // D-094
    if form.estimate {
        let sent = crate::domain::ai_cost::estimate_tokens(&format!("{system}\n{prompt}"));
        return Ok(json(
            StatusCode::OK,
            serde_json::json!({
                "estimate": {
                    "in_low": sent.low, "in_high": sent.high, "out_high": preset.output_cap(), "calls": 1,
                    "may_exceed_output": fit == OutputFit::MayExceed,
                },
                "omitted": ctx.omitted,
            }),
        ));
    }
    let writer = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산
    match writer.generate_json(&system, &prompt, preset.max_tokens(), book::assist_schema()).await {
        Ok(raw) => match book::parse_assist(&raw, mode, &selection, &before) {
            Some(text) => Ok(json(StatusCode::OK, serde_json::json!({ "text": text, "omitted": ctx.omitted }))),
            None => error(StatusCode::OK, "parse"),
        },
        Err(e) if crate::ai::is_quota_exceeded(&e) => error(StatusCode::OK, "quota"),
        Err(e) => {
            tracing::warn!("[studio] 문장 제안 실패(node {nid}): {e}");
            error(StatusCode::OK, "fail")
        }
    }
}
