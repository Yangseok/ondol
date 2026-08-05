//! 초대 링크 · 공개 채널 API (§11-5, D-171).
//!
//! ## 미리보기만 "나" 없이 부를 수 있다
//!
//! 채팅의 다른 모든 엔드포인트는 [`actor`] 로 사용자 위임 토큰을 요구한다. 미리보기는
//! 예외다 — 앱이 링크를 열었을 때 **어디에 들어가는 것인지를 먼저 보여 주기 위한 것**이라,
//! 로그인을 요구하면 사용자는 무엇에 로그인하는지 모른 채 로그인해야 한다.
//!
//! 대신 돌려주는 것을 좁힌다: 대화명·인원수·만료·쓸 수 있는지까지다. 참여자 명단도 메시지도
//! 담지 않는다 — 링크를 주운 사람에게 대화를 보여 주면 링크가 곧 열람권이 된다.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Extension;
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::application::chat_invites::{
    ChannelCard, ChannelSort, Invite, InviteRepository, InviteService, RandomCode,
};
use crate::infrastructure::chat_invite_repository::invite_repository;
use crate::realtime::ChatEvent;
use crate::AppState;
use super::*;

fn service(state: &AppState) -> InviteService<impl InviteRepository, RandomCode> {
    InviteService::new(invite_repository(state.pool.clone()), RandomCode)
}

/// 링크 전체 주소 — **도메인은 설정에서 온다** (`SITE_URL`). 하드코딩하면 파생 사이트가
/// 이 저장소의 주소로 초대를 뿌리게 된다 (D-026 이식성).
fn invite_url(state: &AppState, code: &str) -> String {
    format!("{}/chat/invite/{code}", state.config.site_url.trim_end_matches('/'))
}

fn invite_json(state: &AppState, i: &Invite) -> serde_json::Value {
    json!({
        "code": i.code,
        "url": invite_url(state, &i.code),
        "expires_at": i.expires_at.to_rfc3339(),
        "max_uses": i.max_uses,
        "used_count": i.used_count,
        "revoked_at": i.revoked_at.map(|t| t.to_rfc3339()),
        "created_at": i.created_at.to_rfc3339(),
    })
}

fn channel_json(c: &ChannelCard) -> serde_json::Value {
    json!({
        "id": c.id,
        "slug": c.slug,
        "title": c.title,
        "participant_count": c.participant_count,
        "read_only": c.read_only,
        "joined": c.joined,
        "max_members": c.max_members,
        "locked": c.locked,
        "created_at": c.created_at.to_rfc3339(),
    })
}

#[derive(Deserialize)]
pub struct CreateInviteBody {
    /// 유효기간(일). 없으면 기본 7일, 상한을 넘으면 상한으로 눌린다.
    #[serde(default)]
    pub ttl_days: Option<i64>,
    /// 사용 횟수 상한. 없거나 0 이하면 무제한.
    #[serde(default)]
    pub max_uses: Option<i32>,
}

/// POST /api/v1/chat/conversations/{id}/invites — 링크 발급(방장).
pub async fn create_invite(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Json(body): Json<CreateInviteBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let inv = service(&state)
        .create(me, id, body.ttl_days, body.max_uses)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": invite_json(&state, &inv) }))).into_response())
}

/// GET /api/v1/chat/conversations/{id}/invites — 링크 목록(방장).
pub async fn invites(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let rows = service(&state).list(me, id).await.map_err(infra_500)?.map_err(chat_err)?;
    Ok(Json(json!({
        "data": rows.iter().map(|i| invite_json(&state, i)).collect::<Vec<_>>(),
    }))
    .into_response())
}

/// DELETE /api/v1/chat/conversations/{id}/invites/{code} — 폐기(방장).
///
/// 대화 id 를 경로에 두는 이유: 코드만으로 폐기되면 남의 대화 링크를 코드 추측으로 없앨 수 있다.
pub async fn revoke_invite(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path((id, code)): Path<(i64, String)>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    service(&state)
        .revoke(me, id, &code)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    Ok(Json(json!({ "data": { "revoked": true } })).into_response())
}

/// GET /api/v1/chat/invites/{code} — 미리보기. **사용자 토큰이 없어도 된다.**
pub async fn invite_preview(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(code): Path<String>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    // `actor` 를 부르지 않는다 — 앱 토큰(client_credentials)으로도 볼 수 있어야 한다.
    // 로그인한 사람이면 차단 여부까지 반영된 `usable` 을 받는다.
    let viewer = auth.user_id;
    let p = service(&state)
        .preview(&code, viewer)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    Ok(Json(json!({
        "data": {
            "code": p.code,
            "conversation_title": p.conversation_title,
            "conversation_kind": p.conversation_kind,
            "participant_count": p.participant_count,
            "expires_at": p.expires_at.to_rfc3339(),
            "usable": p.usable,
        }
    }))
    .into_response())
}

/// POST /api/v1/chat/invites/{code}/accept — 링크로 참여.
pub async fn accept_invite(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(code): Path<String>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let out = service(&state)
        .accept(me, &code)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    announce_join(&state, out.conversation_id, me, out.joined);
    let status = if out.joined { StatusCode::CREATED } else { StatusCode::OK };
    Ok((
        status,
        Json(json!({ "data": { "conversation_id": out.conversation_id, "joined": out.joined } })),
    )
        .into_response())
}

/// POST /api/v1/chat/conversations/{id}/join — 공개 채널 참여.
#[derive(Deserialize, Default)]
pub struct JoinBody {
    /// 비밀방(§16-3-A)에서만 뜻이 있다 — 잠기지 않은 방에는 안 보내도 된다.
    #[serde(default)]
    pub password: Option<String>,
}

pub async fn join_channel(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    // 원래 몸통이 없는 POST 였다(비밀방이 생기기 전엔 보낼 게 없었다) — `Json<JoinBody>`로
    // 바꾸면 `Content-Type` 없이 부르던 기존 호출이 전부 415 로 깨진다. 원시 바이트로 받아
    // 몸통이 비어 있으면(기존 호출) 조용히 기본값으로, 있으면 JSON 으로 파싱한다.
    raw_body: axum::body::Bytes,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let body: JoinBody = if raw_body.is_empty() {
        JoinBody::default()
    } else {
        serde_json::from_slice(&raw_body).map_err(|_| {
            err_json(StatusCode::BAD_REQUEST, "invalid_json", "Request body must be valid JSON.")
        })?
    };
    let out = service(&state)
        .join(me, id, body.password.as_deref())
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    announce_join(&state, out.conversation_id, me, out.joined);
    let status = if out.joined { StatusCode::CREATED } else { StatusCode::OK };
    Ok((
        status,
        Json(json!({ "data": { "conversation_id": out.conversation_id, "joined": out.joined } })),
    )
        .into_response())
}

/// 참여를 접속 중인 사람들에게 알린다. **새로 들어왔을 때만** — 두 번 연 것뿐인데
/// 남들 화면에 "들어왔습니다"가 두 번 뜨면 안 된다 (D-199 재시도 규칙과 같은 이유).
fn announce_join(state: &AppState, conversation_id: i64, user_id: i64, joined: bool) {
    if joined {
        state.chat_realtime.publish(ChatEvent::Participant {
            conversation_id,
            action: "joined".into(),
            user_id,
        });
    }
}

#[derive(Deserialize, Default)]
pub struct ChannelQuery {
    #[serde(default)]
    pub q: String,
    /// `popular`(기본) | `recent` — 모르는 값은 인기순으로 본다(§16-3-F).
    #[serde(default)]
    pub sort: String,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

/// GET /api/v1/chat/channels?q=&sort= — 공개 채널 디렉터리.
pub async fn channels(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<ChannelQuery>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let pq = PageQuery { page: q.page, per_page: q.per_page, ..Default::default() };
    let (page, per, offset) = paging(&pq);
    let sort = ChannelSort::parse(&q.sort);
    let (rows, total) = service(&state)
        .channels(me, q.q.trim(), sort, per, offset)
        .await
        .map_err(infra_500)?;
    Ok(Json(json!({
        "data": rows.iter().map(channel_json).collect::<Vec<_>>(),
        "page": { "page": page, "per_page": per, "total": total },
    }))
    .into_response())
}
