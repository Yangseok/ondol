//! 원고에서 찾은 설정 카드 — `/studio/{id}/node/{nid}/extract`, `/studio/{id}/proposals*` (D-325).
//!
//! 원고에서 설정을 뽑는 모델 호출은 제안 카드만 만든다. 설정 자료에 넣는 것은 작가가 카드를 한 장씩 눌렀을 때뿐이고,
//! 그 규칙은 [`crate::infrastructure::studio_proposals`] 가 갖는다. 여기서는 요청을 읽고 결과를 JSON 으로 옮긴다.
//! 모델이 낸 글은 어느 길에서도 HTML 로 내보내지 않는다 — 카드의 글은 JSON 으로만 가고 화면이 글자로 넣는다.

use axum::extract::rejection::FormRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::nodes::{json, json_auth};
use super::*;
use crate::book::{self, payload_text, ProposalKind};
use crate::domain::quote::quote_found;
use crate::error::Result;
use crate::handlers::{page_context, render};
use crate::infrastructure::studio_proposals::{self as store, CardId, Decision, PendingCard};
use crate::AppState;

fn error(status: StatusCode, code: &str) -> Response {
    json(status, serde_json::json!({ "error": code }))
}

#[derive(Deserialize, Default)]
pub struct ExtractForm {
    /// 켜면 모델을 부르지 않고 보낼 글의 크기만 답한다.
    #[serde(default, deserialize_with = "super::outline::checkbox_on")]
    pub estimate: bool,
}

/// (제목, 확정된 본문, 본문의 판) — 이 책의 절일 때만.
async fn section_text(state: &AppState, id: i64, nid: i64) -> Result<Option<(String, String, i64)>> {
    Ok(sqlx::query_as("SELECT title, content, content_version FROM book_nodes WHERE id=$1 AND project_id=$2 AND kind='section'")
        .bind(nid)
        .bind(id)
        .fetch_optional(&state.pool)
        .await?)
}

/// POST .../node/{nid}/extract — 확정된 본문에서 설정을 찾아 카드로 쌓는다. **설정 자료와 원고는 건드리지 않는다.**
///
/// 요청이 잘못됐으면 4xx, 모델 쪽 사정(ai·quota·fail·parse)은 200 의 `error` 로 답한다(`assist` 와 같다).
pub async fn proposals_extract(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
    form: std::result::Result<Form<ExtractForm>, FormRejection>,
) -> Result<Response> {
    let Some((user, project)) = guard_project(&state, &session, id).await? else {
        return Ok(json_auth());
    };
    let estimate = form.map(|Form(f)| f.estimate).unwrap_or(false);
    let Some((title, content, version)) = section_text(&state, id, nid).await? else {
        return Ok(error(StatusCode::NOT_FOUND, "not_found"));
    };
    if content.trim().is_empty() {
        return Ok(error(StatusCode::UNPROCESSABLE_ENTITY, "empty"));
    }
    if state.sections().node_busy(id, nid).await? {
        return Ok(error(StatusCode::CONFLICT, "busy"));
    }
    let Some(preset) = studio_preset_opt(&state, "planner").await else {
        return Ok(error(StatusCode::OK, "ai"));
    };
    // 설정 자료는 여기서만 읽는다 — 작가가 숨긴 항목은 이 값에 없다 (D-324).
    let bible = book::PromptBible::load(&state.pool, id).await?;
    let (text, unread) = book::readable(&content, preset.context_window);
    let (system, prompt) = book::build_extract_prompt(&title, text, &bible, preset.context_window);
    let system = book::with_lang(system, &project.writing_lang); // D-094
    if estimate {
        let sent = crate::domain::ai_cost::estimate_tokens(&format!("{system}\n{prompt}"));
        return Ok(json(
            StatusCode::OK,
            serde_json::json!({ "estimate": { "in_low": sent.low, "in_high": sent.high, "calls": 1 }, "unread": unread }),
        ));
    }
    let writer = studio_writer(&state, &preset, user.id); // D-149: 사용자 일일 예산
    let raw = match writer.generate_json(&system, &prompt, preset.max_tokens(), book::extract_schema()).await {
        Ok(raw) => raw,
        Err(e) if crate::ai::is_quota_exceeded(&e) => return Ok(error(StatusCode::OK, "quota")),
        Err(e) => {
            tracing::warn!("[studio] 설정 뽑기 실패(node {nid}): {e}");
            return Ok(error(StatusCode::OK, "fail"));
        }
    };
    let Some(found) = book::parse_extract(&raw) else {
        return Ok(error(StatusCode::OK, "parse"));
    };
    // 근거 구절이 원고에 있는지는 모델의 말이 아니라 여기서 본다. 읽지 못한 뒤쪽까지 포함한 본문 전체와 견준다.
    let items = found.items.into_iter().map(|item| { let seen = quote_found(&content, &item.quote); (item, seen) }).collect();
    let added = store::record(&state.pool, id, nid, version, items, &bible).await?;
    Ok(json(StatusCode::OK, serde_json::json!({ "added": added, "dropped": found.dropped, "unread": unread })))
}

#[derive(Serialize)]
struct Card {
    id: String,
    kind: String,
    title: String,
    /// (칸 이름, 값) — 값이 있는 칸만.
    fields: Vec<(&'static str, String)>,
    quote: String,
    /// `found` 원고에 있다 · `missing` 뽑을 때부터 없었다 · `gone` 그 뒤 원고에서 사라졌다 · `none` 근거 구절이 없는 카드.
    quote_state: &'static str,
    /// 뽑은 뒤 원고가 바뀌었다.
    stale: bool,
}

fn card_view(card: PendingCard, content: &str, version: i64) -> Card {
    let kind = ProposalKind::parse(&card.kind);
    let text = |name: &str| payload_text(&card.payload, name).to_string();
    let stale = card.content_version.is_some_and(|v| v != version);
    let quote_state = match card.quote_found {
        None => "none",
        Some(false) => "missing",
        Some(true) if !stale || quote_found(content, &card.quote) => "found",
        Some(true) => "gone",
    };
    Card {
        id: card.id.to_string(),
        title: kind.map(|k| text(k.title_field())).unwrap_or_default(),
        fields: kind
            .map(|k| k.detail_fields().iter().map(|f| (*f, text(f))).filter(|(_, v)| !v.is_empty()).collect())
            .unwrap_or_default(),
        kind: card.kind,
        quote: card.quote,
        quote_state,
        stale,
    }
}

/// GET .../node/{nid}/proposals — 그 회차의 남은 카드와 뽑은 적이 있는지. 읽기만 한다.
pub async fn node_proposals(
    State(state): State<AppState>,
    session: Session,
    Path((id, nid)): Path<(i64, i64)>,
) -> Result<Response> {
    if guard_project(&state, &session, id).await?.is_none() {
        return Ok(json_auth());
    }
    let Some((_, content, version)) = section_text(&state, id, nid).await? else {
        return Ok(error(StatusCode::NOT_FOUND, "not_found"));
    };
    let cards: Vec<Card> =
        store::pending_cards(&state.pool, id, nid).await?.into_iter().map(|c| card_view(c, &content, version)).collect();
    // 단추 문구("원고에서 찾기"/"다시 찾기")는 카드가 아니라 찾아본 일을 본다.
    let ran = store::ever_extracted(&state.pool, id, nid).await?;
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], axum::Json(serde_json::json!({ "cards": cards, "ran": ran }))).into_response())
}

async fn decide(state: &AppState, session: &Session, id: i64, card: &str, accept: bool) -> Result<Response> {
    if guard_project(state, session, id).await?.is_none() {
        return Ok(json_auth());
    }
    let Some(card) = CardId::parse(card) else {
        return Ok(error(StatusCode::NOT_FOUND, "not_found"));
    };
    let decision = if accept { store::accept(&state.pool, id, card).await? } else { store::dismiss(&state.pool, id, card).await? };
    Ok(match decision {
        Decision::Done => json(StatusCode::OK, serde_json::json!({ "ok": true })),
        Decision::Already => json(StatusCode::OK, serde_json::json!({ "ok": true, "already": true })),
        Decision::Dismissed => error(StatusCode::CONFLICT, "dismissed"),
        Decision::Accepted => error(StatusCode::CONFLICT, "accepted"),
        Decision::Duplicate => error(StatusCode::CONFLICT, "duplicate"),
        Decision::MissingCharacter => error(StatusCode::CONFLICT, "character"),
        Decision::NotFound => error(StatusCode::NOT_FOUND, "not_found"),
    })
}

/// POST .../proposals/{card}/accept — 카드 한 장을 설정 자료에 넣는다. 두 번 눌러도 한 번만 들어간다.
pub async fn proposal_accept(State(state): State<AppState>, session: Session, Path((id, card)): Path<(i64, String)>) -> Result<Response> {
    decide(&state, &session, id, &card, true).await
}

/// POST .../proposals/{card}/dismiss — 카드 한 장을 버린다. 설정 자료는 그대로다.
pub async fn proposal_dismiss(State(state): State<AppState>, session: Session, Path((id, card)): Path<(i64, String)>) -> Result<Response> {
    decide(&state, &session, id, &card, false).await
}

#[derive(Deserialize, Default)]
pub struct ProposalsQuery {
    /// 볼 회차. 이 책의 절이 아니면 무시한다.
    #[serde(default)]
    pub node: Option<String>,
}

#[derive(Serialize)]
struct EpisodeRow {
    id: i64,
    /// 절이면 몇 번째 절인가, 권·장이면 0.
    no: usize,
    title: String,
    has_text: bool,
    /// 남은 카드 수.
    cards: i64,
}

/// GET /studio/{id}/proposals — 원고에서 설정 찾기. 회차 목록과 남은 장수만 그린다. 카드의 글은 화면이 따로 받는다.
pub async fn proposals_page(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
    Query(q): Query<ProposalsQuery>,
) -> Result<Response> {
    let id = project.id;
    let nodes: Vec<(i64, String, String, String, bool)> =
        sqlx::query_as("SELECT id, kind, title, status, btrim(content, E' \\t\\n\\r') <> '' FROM book_nodes WHERE project_id=$1 ORDER BY order_index")
            .bind(id)
            .fetch_all(&state.pool)
            .await?;
    let sections = nodes.iter().filter(|(_, kind, ..)| kind == "section");
    let list_all = sections.clone().count();
    let list_done = sections.filter(|(_, _, _, status, _)| crate::book::is_complete_status(status)).count();
    let counts: std::collections::HashMap<i64, i64> = store::pending_counts(&state.pool, id).await?.into_iter().collect();
    let mut no = 0;
    let rows: Vec<EpisodeRow> = nodes
        .into_iter()
        .map(|(node_id, kind, title, _, has_text)| {
            let section = kind == "section";
            no += usize::from(section);
            EpisodeRow { id: node_id, no: if section { no } else { 0 }, title, has_text, cards: counts.get(&node_id).copied().unwrap_or(0) }
        })
        .collect();
    let sections = || rows.iter().filter(|r| r.no > 0);
    let asked = q.node.as_deref().and_then(|s| s.parse::<i64>().ok());
    // 고른 회차 → 카드가 남은 첫 회차 → 글이 있는 첫 회차 → 첫 회차.
    let current = sections()
        .find(|r| Some(r.id) == asked)
        .or_else(|| sections().find(|r| r.cards > 0))
        .or_else(|| sections().find(|r| r.has_text))
        .or_else(|| sections().next());
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("episodes", &rows);
    ctx.insert("list_all", &list_all);
    ctx.insert("list_done", &list_done);
    ctx.insert("cards_total", &counts.values().sum::<i64>());
    ctx.insert("current", &current);
    let ran = match current {
        Some(row) => store::ever_extracted(&state.pool, id, row.id).await?,
        None => false,
    };
    ctx.insert("ran", &ran);
    ctx.insert("studio_screen", "proposals");
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], render(&state, "studio/proposals.html", &ctx)?).into_response())
}
