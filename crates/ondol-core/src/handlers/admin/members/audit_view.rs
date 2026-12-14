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
    // `($1 = '' OR action = $1)` 은 플랜 시점에 $1 을 몰라 **인덱스를 못 쓴다** (D-165).
    // 필터가 있을 때만 조건을 붙여 `idx_admin_audit_log_action` 이 실제로 쓰이게 한다.
    let (total,): (i64,) = if action.is_empty() {
        sqlx::query_as("SELECT COUNT(*) FROM admin_audit_log")
            .fetch_one(&state.pool)
            .await?
    } else {
        sqlx::query_as("SELECT COUNT(*) FROM admin_audit_log WHERE action = $1")
            .bind(&action)
            .fetch_one(&state.pool)
            .await?
    };
    let pager = crate::handlers::paginate(q.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    const COLS: &str =
        "id, actor_name, action, target_kind, target_id, target_name, detail, ip, created_at";
    let rows = if action.is_empty() {
        sqlx::query_as::<_, AuditRow>(&format!(
            "SELECT {COLS} FROM admin_audit_log ORDER BY id DESC LIMIT $1 OFFSET $2"
        ))
        .bind(pager.per_page)
        .bind(pager.offset)
        .fetch_all(&state.pool)
        .await?
    } else {
        sqlx::query_as::<_, AuditRow>(&format!(
            "SELECT {COLS} FROM admin_audit_log WHERE action = $1 ORDER BY id DESC LIMIT $2 OFFSET $3"
        ))
        .bind(&action)
        .bind(pager.per_page)
        .bind(pager.offset)
        .fetch_all(&state.pool)
        .await?
    };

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
            "chat_report_resolve",
            "chat_conversation_view",
            "member_email_change",
        ],
    );
    Ok(render(&state, "admin/audit.html", &ctx)?.into_response())
}
