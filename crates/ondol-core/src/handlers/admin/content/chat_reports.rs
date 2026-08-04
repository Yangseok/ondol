//! 채팅 신고 관리 큐 (§16-2, D-171 스냅샷 위에 배선) — 목록·상세(스냅샷 뷰)·처리.
//!
//! 게시판 신고(`content::reports`)와 짝이지만 대상이 다르다: 원본 메시지가 지워지거나
//! 대화가 사라져도 판단할 수 있어야 해서(D-198) 상세 화면은 실시간 대화가 아니라
//! **신고 시점 스냅샷**만 보여준다 — 대화 전체를 열람하지 않는 것이 프라이버시 경계다.

use axum::extract::{ConnectInfo, Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use tower_sessions::Session;

use crate::application::moderation_chat::SnapshotMessage;
use crate::audit::{self, AuditAction, AuditEntry};
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

#[derive(Serialize, sqlx::FromRow)]
struct ChatReportRow {
    id: i64,
    reason: String,
    status: String,
    created_at: DateTime<Utc>,
    /// 없으면 시스템(AI 판정) 등재 — 신고한 사람이 없다 (§16-2, D-136 연결).
    reporter: Option<String>,
    reported: Option<String>,
    conversation_title: Option<String>,
}

/// GET /admin/chat/reports — 미처리 먼저, 최신순
/// (스키마의 `idx_chat_reports_queue` 와 같은 순서, D-036).
pub async fn chat_reports_list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reports>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    // 채팅 내역(D-213)에서 "이 대화의 신고만" 눌러 넘어오면 대화 하나로 좁힌다.
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM chat_reports WHERE $1::bigint IS NULL OR conversation_id = $1",
    )
    .bind(params.conversation_id)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, ChatReportRow>(
        r#"SELECT r.id, r.reason, r.status, r.created_at,
                  ru.username AS reporter, tu.username AS reported,
                  c.title AS conversation_title
           FROM chat_reports r
           LEFT JOIN users ru ON ru.id = r.reporter_id
           LEFT JOIN users tu ON tu.id = r.reported_user_id
           LEFT JOIN chat_conversations c ON c.id = r.conversation_id
           WHERE $3::bigint IS NULL OR r.conversation_id = $3
           ORDER BY (r.status = 'open') DESC, r.id DESC
           LIMIT $1 OFFSET $2"#,
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .bind(params.conversation_id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("reports", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("conversation_id", &params.conversation_id);
    Ok(render(&state, "admin/chat_reports.html", &ctx)?.into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct ChatReportDetailRow {
    id: i64,
    reason: String,
    detail: String,
    status: String,
    // 화면은 파싱된 `snapshot`(아래) 변수를 쓴다 — 원본 JSON을 컨텍스트에 중복으로 싣지 않는다.
    #[serde(skip_serializing)]
    snapshot: serde_json::Value,
    created_at: DateTime<Utc>,
    handled_at: Option<DateTime<Utc>>,
    conversation_id: Option<i64>,
    /// 없으면 시스템(AI 판정) 등재.
    reporter: Option<String>,
    reported: Option<String>,
    conversation_title: Option<String>,
    handled_by_name: Option<String>,
}

/// GET /admin/chat/reports/{id} — 스냅샷 뷰.
pub async fn chat_report_detail(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reports>,
    Path(id): Path<i64>,
) -> Result<Response> {
    let row = sqlx::query_as::<_, ChatReportDetailRow>(
        r#"SELECT r.id, r.reason, r.detail, r.status, r.snapshot, r.created_at, r.handled_at,
                  r.conversation_id, ru.username AS reporter, tu.username AS reported,
                  c.title AS conversation_title, hu.username AS handled_by_name
           FROM chat_reports r
           LEFT JOIN users ru ON ru.id = r.reporter_id
           LEFT JOIN users tu ON tu.id = r.reported_user_id
           LEFT JOIN chat_conversations c ON c.id = r.conversation_id
           LEFT JOIN users hu ON hu.id = r.handled_by
           WHERE r.id = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        return Ok(Redirect::to("/admin/chat/reports").into_response());
    };
    let snapshot: Vec<SnapshotMessage> = serde_json::from_value(row.snapshot.clone()).unwrap_or_default();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("r", &row);
    ctx.insert("snapshot", &snapshot);
    Ok(render(&state, "admin/chat_report_detail.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ChatReportResolveForm {
    /// "spam" = 조치(악성 확정), 그 외 = 기각.
    #[serde(default)]
    pub verdict: String,
}

/// POST /admin/chat/reports/{id}/resolve — 처리 + 조정 아카이브(D-136 라벨) + 감사 로그.
///
/// 스냅샷을 열람할 수 있는 조작이라 **누가 언제 처리했는지**가 남아야 한다 — `admin_audit_log`가
/// 그 역할이고, `moderation_events`는 별개로 학습 라벨을 쌓는다(둘은 대체 관계가 아니다).
pub async fn chat_report_resolve(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reports>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<ChatReportResolveForm>,
) -> Result<Redirect> {
    let row: Option<(Option<i64>, Option<i64>, serde_json::Value, String)> = sqlx::query_as(
        "SELECT message_id, reported_user_id, snapshot, status FROM chat_reports WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((message_id, reported_user_id, snapshot, status)) = row else {
        return Ok(Redirect::to("/admin/chat/reports"));
    };
    // 이미 처리된 신고의 재제출은 조용히 목록으로 — 라벨을 두 번 남기지 않는다.
    if status != "open" {
        return Ok(Redirect::to("/admin/chat/reports"));
    }
    let is_spam = form.verdict == "spam";

    if is_spam {
        let snapshot: Vec<SnapshotMessage> = serde_json::from_value(snapshot).unwrap_or_default();
        // 신고 대상 그 메시지의 본문 — 대화 전체가 아니라 신고된 한 건만 라벨로 남긴다.
        let body = snapshot.iter().find(|m| m.target).map(|m| m.content.clone()).unwrap_or_default();
        crate::moderation::record(
            &state.db,
            "chat_message",
            message_id.unwrap_or(id),
            crate::moderation::report_resolution_action(true),
            Some(user.id),
            None,
            reported_user_id,
            "",
            "",
            &body,
            "report",
        )
        .await;
    }

    sqlx::query("UPDATE chat_reports SET status = $1, handled_by = $2, handled_at = now() WHERE id = $3")
        .bind(crate::moderation::chat_report_status_value(is_spam))
        .bind(user.id)
        .bind(id)
        .execute(&state.pool)
        .await?;

    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    audit::record(
        &state,
        &user,
        AuditEntry {
            action: AuditAction::ChatReportResolve,
            target_kind: "chat_report",
            target_id: Some(id),
            target_name: "",
            detail: if is_spam { "actioned" } else { "dismissed" },
            ip: &ip,
        },
    )
    .await;

    Ok(Redirect::to("/admin/chat/reports"))
}
