//! 신고 · 차단 API (§11-3, D-171).
//!
//! 둘을 한 파일에 두는 이유: **짝으로 가는 기능**이다. 신고만 있으면 처리될 때까지 계속 당하고,
//! 차단만 있으면 가해자가 다음 사람에게 간다 — 앱도 같은 시트에서 함께 제안한다.
//!
//! ## 접수 사실만 돌려준다
//!
//! 신고 응답에 처리 결과나 대상 정보를 담지 않는다. 담으면 신고가 **상대의 상태를 조회하는
//! 수단**이 되고, 처리 진행을 알려 주면 관리자의 판단이 신고자에게 협상 대상이 된다.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Extension;
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::application::moderation_chat::{
    ChatModerationRepository, ChatModerationService, ReportError, ReportInput,
};
use crate::infrastructure::moderation_chat_repository::chat_moderation_repository;
use crate::AppState;
use super::*;

fn service(state: &AppState) -> ChatModerationService<impl ChatModerationRepository> {
    ChatModerationService::new(chat_moderation_repository(state.pool.clone()))
}

#[derive(Deserialize)]
pub struct ReportBody {
    /// 클라이언트가 보내지만 **믿지 않는다** — 대상 회원은 서버가 메시지에서 알아낸다.
    /// 계약 호환을 위해 받되 무시한다(앱 `ReportInput` 이 이 필드를 보낸다).
    #[serde(default)]
    pub reported_user_id: Option<i64>,
    #[serde(default)]
    pub conversation_id: Option<i64>,
    #[serde(default)]
    pub message_id: Option<i64>,
    pub reason: String,
    #[serde(default)]
    pub detail: String,
}

/// POST /api/v1/chat/reports — 신고 접수.
pub async fn create_report(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Json(body): Json<ReportBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    // 보낸 대상 id 는 **쓰지 않는다** — 믿으면 남을 지목해 신고할 수 있다.
    // 계약 호환을 위해 받되(앱이 보낸다) 서버가 메시지에서 실제 작성자를 알아낸다.
    let _ = body.reported_user_id;

    let outcome = service(&state)
        .report(
            me,
            ReportInput {
                conversation_id: body.conversation_id,
                message_id: body.message_id,
                reason: body.reason,
                detail: body.detail,
            },
        )
        .await
        .map_err(infra_500)?;

    match outcome {
        // 접수 사실만 — 처리 결과나 대상 정보를 담지 않는다.
        Ok(r) => Ok(Json(json!({
            "data": { "id": r.id, "created_at": r.created_at.to_rfc3339() }
        }))
        .into_response()),
        Err(e) => Err(report_err(e)),
    }
}

/// 거부 사유 → HTTP. 사유마다 코드를 고정한다 — 클라이언트가 "다시 시도"와 "할 수 없다"를
/// 구분해야 한다.
fn report_err(e: ReportError) -> axum::response::Response {
    let (status, code, msg) = match e {
        ReportError::UnknownReason => {
            (StatusCode::BAD_REQUEST, "unknown_reason", "Unknown report reason.")
        }
        ReportError::NotReportable => (
            StatusCode::BAD_REQUEST,
            "not_reportable",
            "This message cannot be reported.",
        ),
        // 403 이 아니라 **404** 다: 참여하지 않은 대화의 존재 자체를 알려 주지 않는다.
        ReportError::NotAParticipant => {
            (StatusCode::NOT_FOUND, "not_found", "Conversation not found.")
        }
        ReportError::Duplicate => (
            StatusCode::CONFLICT,
            "already_reported",
            "You have already reported this message.",
        ),
    };
    err_json(status, code, msg)
}

/// GET /api/v1/chat/blocks — 내가 차단한 목록 (설정 화면).
pub async fn blocks(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let rows = service(&state).list_blocks(me).await.map_err(infra_500)?;
    Ok(Json(json!({
        "data": rows.iter().map(|b| json!({
            "user": { "id": b.user_id, "name": b.name, "avatar": b.avatar },
            "created_at": b.created_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
    }))
    .into_response())
}

#[derive(Deserialize)]
pub struct BlockBody {
    pub user_id: i64,
}

/// POST /api/v1/chat/blocks — 차단. 친구였다면 관계도 해제된다.
pub async fn create_block(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Json(body): Json<BlockBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let ok = service(&state).block(me, body.user_id).await.map_err(infra_500)?;
    if !ok {
        return Err(err_json(StatusCode::BAD_REQUEST, "cannot_block_self", "You cannot block yourself."));
    }
    // **차단 사실을 상대에게 알리지 않는다** — 알리면 우회 계정을 만드는 신호가 된다.
    // 그래서 알림도, 이벤트 팬아웃도 없다.
    Ok(Json(json!({ "data": { "blocked": true } })).into_response())
}

/// DELETE /api/v1/chat/blocks/{user_id} — 차단 해제.
///
/// **없는 차단을 해제해도 성공이다**(멱등) — 두 번 눌렀거나 다른 기기에서 이미 해제한 경우인데,
/// 404 를 주면 화면이 "실패"를 그리고 사용자는 아직 차단 중이라고 여긴다.
pub async fn delete_block(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(user_id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    service(&state).unblock(me, user_id).await.map_err(infra_500)?;
    Ok(Json(json!({ "data": { "unblocked": true } })).into_response())
}
