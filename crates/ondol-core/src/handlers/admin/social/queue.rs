//! ⑧ 슬롯 큐 + 재활용 + Tier D 반자동 브리지 (D-260, Phase 3) — `/admin/social/queue`.
//!
//! 슬롯 채움은 워커(`socialpub::worker::evaluate_slots`)가 한다 — 여기는 슬롯 CRUD, 재활용
//! 큐 관리(에버그린 표시/해제), Tier D 반자동 브리지(§6-3)의 "완료 처리"만 다룬다.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::{flash_error, FlashQuery};
use crate::domain::social;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

/// 재활용 후보로 보여줄 최소 경과일 — §10-4 "M개월 뒤"의 M. 정확한 성과 지표(§9-4가 이미
/// "social_metrics는 아직 없다"고 명시)가 없어 **경과일 + 링크 보유**로만 추린다 — 진짜
/// 성과 기반 추천은 post 단위 유입 집계가 생긴 뒤의 후속 과제다(D-260, 정직하게 스코프 컷).
const RECYCLE_MIN_AGE_DAYS: i64 = 90;

#[derive(Serialize, sqlx::FromRow)]
struct SlotRow {
    id: i64,
    trigger_spec: String,
    account_ids: String,
    is_active: bool,
    last_filled_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct EvergreenRow {
    id: i64,
    body: String,
    link_url: String,
    evergreen_recycled_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct RecycleCandidateRow {
    id: i64,
    body: String,
    link_url: String,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct ManualPendingRow {
    delivery_id: i64,
    post_id: i64,
    body: String,
    link_url: String,
    kind: String,
    label: String,
    /// 반자동 브리지 채널의 `credential` = 글쓰기 페이지 URL(§6-3, 자격증명이 아니다).
    write_url: String,
}

#[derive(Deserialize)]
pub struct SlotForm {
    pub trigger_spec: String,
    #[serde(default)]
    pub account_ids: Vec<i64>,
}

/// GET /admin/social/queue — 슬롯·재활용 큐·반자동 브리지 대기열.
pub async fn page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(q): Query<FlashQuery>,
) -> Result<Response> {
    let slots = sqlx::query_as::<_, SlotRow>(
        "SELECT id, trigger_spec, account_ids, is_active, last_filled_at
           FROM social_slots ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await?;
    let queue = sqlx::query_as::<_, EvergreenRow>(
        "SELECT id, body, link_url, evergreen_recycled_at FROM social_posts
          WHERE is_evergreen AND status = 'done' ORDER BY evergreen_recycled_at NULLS FIRST, id",
    )
    .fetch_all(&state.pool)
    .await?;
    let candidates = sqlx::query_as::<_, RecycleCandidateRow>(
        "SELECT id, body, link_url, created_at FROM social_posts
          WHERE status = 'done' AND NOT is_evergreen AND link_url <> ''
            AND created_at <= now() - ($1 || ' days')::interval
          ORDER BY created_at DESC LIMIT 20",
    )
    .bind(RECYCLE_MIN_AGE_DAYS.to_string())
    .fetch_all(&state.pool)
    .await?;

    let manual_rows: Vec<(i64, i64, String, String, String, String, String)> = sqlx::query_as(
        "SELECT d.id, p.id, p.body, p.link_url, a.kind, a.label, a.credential
           FROM social_deliveries d
           JOIN social_posts p ON p.id = d.post_id
           JOIN social_accounts a ON a.id = d.account_id
          WHERE d.status = $1 ORDER BY d.id",
    )
    .bind(social::MANUAL_PENDING)
    .fetch_all(&state.pool)
    .await?;
    let manual: Vec<ManualPendingRow> = manual_rows
        .into_iter()
        .map(|(delivery_id, post_id, body, link_url, kind, label, enc)| {
            let write_url = crate::crypto::decrypt(&state.config.app_secret, &enc).unwrap_or_default();
            ManualPendingRow { delivery_id, post_id, body, link_url, kind, label, write_url }
        })
        .collect();

    let accounts = state.social().active_accounts().await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("slots", &slots);
    ctx.insert("queue", &queue);
    ctx.insert("candidates", &candidates);
    ctx.insert("manual", &manual);
    ctx.insert("accounts", &accounts);
    if let Some(e) = flash_error(q.error.as_deref(), &["input"]) {
        ctx.insert("error", e);
    }
    ctx.insert("ok", &q.ok.is_some());
    Ok(render(&state, "admin/social_queue.html", &ctx)?.into_response())
}

/// POST /admin/social/queue/slots — 슬롯 생성. `trigger_spec`은 규칙과 같은 형식이라
/// `domain::social_rule::parse_schedule`로 미리 검증한다 — 여기서 안 걸러지면 워커가
/// 매 틱 조용히 파싱 실패만 로그로 남기고 그 슬롯은 영원히 안 채워진다.
pub async fn slot_create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<SlotForm>,
) -> Result<Redirect> {
    if crate::domain::social_rule::parse_schedule(form.trigger_spec.trim()).is_none()
        || form.account_ids.is_empty()
    {
        return Ok(Redirect::to("/admin/social/queue?error=input"));
    }
    let account_ids = form.account_ids.iter().map(i64::to_string).collect::<Vec<_>>().join(" ");
    sqlx::query("INSERT INTO social_slots (trigger_spec, account_ids) VALUES ($1, $2)")
        .bind(form.trigger_spec.trim())
        .bind(&account_ids)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

pub async fn slot_toggle(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_slots SET is_active = NOT is_active WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

pub async fn slot_delete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM social_slots WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

/// POST /admin/social/queue/evergreen/{id}/add — 재활용 큐에 추가. **이 클릭이 §10-4가
/// 말하는 L1이다** — 사람이 이 글을 "다시 써도 좋다"고 판단한 순간.
pub async fn evergreen_add(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_posts SET is_evergreen = TRUE WHERE id = $1 AND status = 'done'")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

pub async fn evergreen_remove(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_posts SET is_evergreen = FALSE WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}

/// POST /admin/social/queue/manual/{id}/complete — Tier D 반자동 브리지(§6-3)의 마지막
/// 확인. 사람이 붙여넣고 발행 버튼을 실제로 눌렀다는 자기 신고다 — 우리가 검증할 방법이
/// 없다(공식 API가 없는 채널이라는 게 애초 전제).
pub async fn manual_complete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query(
        "UPDATE social_deliveries SET status = 'sent', sent_at = now()
          WHERE id = $1 AND status = $2",
    )
    .bind(id)
    .bind(social::MANUAL_PENDING)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/social/queue?ok=1"))
}
