//! 친구 API (§11-2, D-171) — 승인제.
//!
//! ## 요청 결과는 **오류가 아니라 값**이다
//!
//! 교차 요청으로 즉시 친구가 되거나, 이미 친구이거나, 거절 유예 중이거나 — 전부 정상 흐름이고
//! 화면이 각각 다른 문구를 보여줘야 한다. HTTP 오류로 던지면 그 구분이 상태코드로 뭉개진다.
//! 그래서 `200 { outcome: "..." }` 로 돌려주고, 화면이 `outcome` 으로 분기한다
//! (앱 `friendClient.request()` 가 `FriendRequestOutcome` 을 받는 이유).
//!
//! ## 판정이 어디 있는가
//!
//! 순서(자기 자신 → 차단 → 기존 관계 → 상한)는 [`crate::domain::chat::friend_request_outcome`],
//! 그 결론을 어떻게 적용하는가(교차 성립은 갱신, 유예 지난 재요청은 되살리기)는
//! [`crate::application::friends::FriendService`] 에 있다. 이 파일은 **배선과 표현**만 한다.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Extension;
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::application::friends::{FriendFilter, FriendRow, FriendService};
use crate::infrastructure::friend_repository::friend_repository;
use crate::AppState;
use super::*;

/// 한 번에 돌려주는 최대 건수 — 친구 상한(2000)보다 작다. 목록은 페이지로 읽는 것이 정상이고,
/// 상한 전체를 한 응답에 담으면 느린 기기에서 목록이 멈춘다.
const MAX_FRIEND_LIMIT: i64 = 200;

fn service(state: &AppState) -> FriendService<impl crate::application::friends::FriendRepository> {
    FriendService::new(friend_repository(state.pool.clone()))
}

#[derive(Deserialize)]
pub struct FriendListQuery {
    #[serde(default)]
    pub status: String,
    pub limit: Option<i64>,
}

/// GET /api/v1/chat/friends?status=accepted|incoming|outgoing
pub async fn friends(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<FriendListQuery>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let limit = q.limit.unwrap_or(100).clamp(1, MAX_FRIEND_LIMIT);
    let rows = service(&state)
        .list(me, FriendFilter::parse(&q.status), limit)
        .await
        .map_err(infra_500)?;
    Ok(Json(json!({ "data": rows.iter().map(friend_json).collect::<Vec<_>>() })).into_response())
}

/// GET /api/v1/chat/friends/pending_count — 요청함 배지.
pub async fn friends_pending_count(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let n = service(&state).incoming_count(me).await.map_err(infra_500)?;
    Ok(Json(json!({ "data": { "pending": n } })).into_response())
}

#[derive(Deserialize)]
pub struct FriendRequestBody {
    pub user_id: i64,
}

/// POST /api/v1/chat/friends — 친구 요청.
///
/// **쓰기 스코프를 요구한다**: 요청은 상대에게 알림이 가는 행위다. 읽기 토큰으로 남에게
/// 알림을 보낼 수 있으면 스코프 구분의 뜻이 없어진다.
pub async fn friend_request(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Json(body): Json<FriendRequestBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let outcome = service(&state)
        .request(me, body.user_id, chrono::Utc::now().timestamp())
        .await
        .map_err(infra_500)?;
    // 결과 코드는 **오류가 아니라 값**이다 — 화면이 문구를 고를 수 있어야 한다.
    Ok(Json(json!({ "data": { "outcome": outcome.as_str() } })).into_response())
}

/// POST /api/v1/chat/friends/{user_id}/accept
pub async fn friend_accept(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(user_id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let ok = service(&state).accept(me, user_id).await.map_err(infra_500)?;
    respond_to_request(ok)
}

/// POST /api/v1/chat/friends/{user_id}/reject
pub async fn friend_reject(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(user_id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let ok = service(&state).reject(me, user_id).await.map_err(infra_500)?;
    respond_to_request(ok)
}

/// DELETE /api/v1/chat/friends/{user_id} — 친구 끊기 · 보낸 요청 취소.
///
/// **없는 관계를 지워도 성공이다**(멱등). 두 번 눌렀거나 다른 기기에서 이미 끊은 경우인데,
/// 404 를 주면 화면이 "실패"를 그리고 사용자는 아직 친구라고 여긴다.
pub async fn friend_remove(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(user_id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    service(&state).remove(me, user_id).await.map_err(infra_500)?;
    Ok(Json(json!({ "data": { "removed": true } })).into_response())
}

/// 응답할 수 없는 요청(내가 보낸 것, 이미 끝난 것, 없는 것)은 **409** 다.
///
/// 404 가 아닌 이유: 관계 자체는 있을 수 있고(내가 보낸 요청), 문제는 "지금 그 동작을 할 수
/// 없다"는 것이다. 400 이 아닌 이유: 요청 형식은 옳다.
// Err 에 완성된 JSON 응답을 담는 것이 이 계층의 관례다(`require_scope` 와 같은 이유).
#[allow(clippy::result_large_err)]
fn respond_to_request(ok: bool) -> ApiResult {
    if ok {
        Ok(Json(json!({ "data": { "ok": true } })).into_response())
    } else {
        Err(err_json(
            StatusCode::CONFLICT,
            "not_pending",
            "There is no incoming request from this member.",
        ))
    }
}

/// 앱 계약(`Friend`)의 모양 — `user` 를 중첩해 준다(화면이 `friend.user.name` 으로 읽는다).
fn friend_json(r: &FriendRow) -> serde_json::Value {
    json!({
        "user": { "id": r.user_id, "name": r.name, "avatar": r.avatar },
        "status": r.status.as_str(),
        "outgoing": r.outgoing,
        "created_at": r.created_at.to_rfc3339(),
        "responded_at": r.responded_at.map(|t| t.to_rfc3339()),
    })
}
