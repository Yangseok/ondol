//! ⑦ 캠페인 (D-259, Phase 2.5) — `/admin/social/campaigns`.
//!
//! 캠페인은 발행 글 여럿을 하나로 묶고 `utm_source`/`utm_campaign` 기본값을 준다.
//! 그 기본값을 **실제로 링크에 붙이는 규칙**은 `application::social_publish` 에 있다 —
//! 여기는 목록·생성·보관뿐이다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

#[derive(Serialize, sqlx::FromRow)]
struct CampaignRow {
    id: i64,
    name: String,
    utm_source: String,
    utm_campaign: String,
    starts_on: Option<chrono::NaiveDate>,
    ends_on: Option<chrono::NaiveDate>,
    is_archived: bool,
    post_count: i64,
}

#[derive(Deserialize)]
pub struct CampaignForm {
    pub name: String,
    #[serde(default)]
    pub utm_source: String,
    #[serde(default)]
    pub utm_campaign: String,
    #[serde(default)]
    pub starts_on: String,
    #[serde(default)]
    pub ends_on: String,
}

/// GET /admin/social/campaigns — 목록 + 생성 폼.
pub async fn page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
) -> Result<Response> {
    let rows = sqlx::query_as::<_, CampaignRow>(
        "SELECT c.id, c.name, c.utm_source, c.utm_campaign, c.starts_on, c.ends_on, c.is_archived,
                (SELECT COUNT(*) FROM social_posts p WHERE p.campaign_id = c.id) AS post_count
           FROM social_campaigns c ORDER BY c.id DESC",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("campaigns", &rows);
    Ok(render(&state, "admin/social_campaigns.html", &ctx)?.into_response())
}

/// POST /admin/social/campaigns — 생성(작성 화면의 "+ 새 캠페인" 인라인 생성도 이 경로).
pub async fn create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Form(form): Form<CampaignForm>,
) -> Result<Redirect> {
    let name = form.name.trim();
    if name.is_empty() {
        return Ok(Redirect::to("/admin/social/campaigns?error=input"));
    }
    sqlx::query(
        "INSERT INTO social_campaigns (name, utm_source, utm_campaign, starts_on, ends_on)
         VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(name)
    .bind(form.utm_source.trim())
    .bind(form.utm_campaign.trim())
    .bind(chrono::NaiveDate::parse_from_str(form.starts_on.trim(), "%Y-%m-%d").ok())
    .bind(chrono::NaiveDate::parse_from_str(form.ends_on.trim(), "%Y-%m-%d").ok())
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/social/campaigns?ok=1"))
}

/// POST /admin/social/campaigns/{id}/archive — 보관(삭제 아님, 과거 포스트의 집계 기준이라 남긴다).
pub async fn archive(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("UPDATE social_campaigns SET is_archived = NOT is_archived WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/social/campaigns?ok=1"))
}
