//! 감사 로그 조회 (D-138, D-160 분해) — 되돌릴 수 없는 관리 행위의 추적면.

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;


// ── 감사 로그 조회 (D-138) ────────────────────────────────────────────────────

#[derive(Serialize, sqlx::FromRow)]
struct AuditRow {
    id: i64,
    actor_name: String,
    action: String,
    target_kind: String,
    target_id: Option<i64>,
    target_name: String,
    detail: String,
    ip: String,
    created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
pub struct AuditQuery {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub page: Option<i64>,
}

/// GET /admin/audit — 권한·금전 조작 이력.
///
/// 기록만 있고 볼 수 없으면 감사가 아니다 — 목록·조작종류 필터·페이지네이션을 갖춘다.
/// 열람은 `Roles`(권한 관리) 권한 — 감사 대상이 권한·금전이므로 회원관리보다 좁게 잡는다.
pub async fn audit_log(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Roles>,
    axum::extract::Query(q): axum::extract::Query<AuditQuery>,
) -> Result<Response> {
    let action = q.action.unwrap_or_default();
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM admin_audit_log WHERE ($1 = '' OR action = $1)",
    )
    .bind(&action)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(q.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, AuditRow>(
        "SELECT id, actor_name, action, target_kind, target_id, target_name, detail, ip, created_at
         FROM admin_audit_log
         WHERE ($1 = '' OR action = $1)
         ORDER BY id DESC LIMIT $2 OFFSET $3",
    )
    .bind(&action)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("entries", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("action", &action);
    ctx.insert(
        "actions",
        &[
            "admin_grant",
            "admin_revoke",
            "member_delete",
            "member_merge",
            "point_adjust",
            "role_caps_change",
        ],
    );
    Ok(render(&state, "admin/audit.html", &ctx)?.into_response())
}
