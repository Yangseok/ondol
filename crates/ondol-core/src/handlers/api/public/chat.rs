//! 채팅 공개 API (D-169, 기획 D-137 §5-C/5-D) — 대화·메시지·참여자 + 실시간 WebSocket.
//!
//! 모바일 앱(`apps/chat`)의 백엔드다. 세션 쿠키가 아니라 **사용자 위임 토큰**
//! (OAuth2 authorization_code + PKCE)으로 인증하므로, 행위 주체는 항상
//! `ApiAuth.user_id` 다 — 앱 토큰(client_credentials)에는 "나"가 없어 채팅에 쓸 수 없다.
//!
//! 응답은 **전용 DTO** 로 좁힌다 (D-165): 애플리케이션 타입을 그대로 직렬화하면
//! 내부 필드 추가가 공개 계약을 조용히 바꾼다.

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::application::chat::{
    ChatRepository, Conversation, ConversationCard, Message, Participant,
};
use crate::domain::chat::{ChatError, Kind};
use crate::realtime::ChatEvent;
use crate::AppState;
use super::super::*;
use super::{paging, PageQuery};

/// 메시지 페이지 크기 상한 — 무한 스크롤 한 화면 분량.
const MAX_MESSAGE_LIMIT: i64 = 100;
/// 회원 검색 결과 상한.
const MAX_SEARCH_LIMIT: i64 = 30;

/// 인프라 오류(DB 등) → 500. 원인은 로그로만 남기고 클라이언트에는 일반화된 메시지를 준다
/// (`db_500` 과 같은 정책이지만 서비스 계층의 [`crate::error::AppError`] 를 받는다).
fn infra_500(e: crate::error::AppError) -> Response {
    tracing::error!("[api/chat] {e:?}");
    err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Internal server error.")
}

/// 채팅의 행위 주체 — **사용자 토큰만** 허용한다.
///
/// `actor_user_id`(클라이언트의 서비스 회원으로 대체)를 쓰지 않는 이유: 그러면 앱 토큰
/// 하나로 서비스 계정이 남의 대화에 글을 쓰게 된다. 채팅에서 "누가 보냈는가"는
/// 위임된 사용자 본인이어야 한다.
// Err에 완성된 JSON 응답을 담는 것이 이 계층의 관례다 (`require_scope` 와 동일).
#[allow(clippy::result_large_err)]
fn actor(auth: &ApiAuth) -> std::result::Result<i64, Response> {
    auth.user_id.ok_or_else(|| {
        err_json(
            StatusCode::FORBIDDEN,
            "user_token_required",
            "Chat requires a user-delegated token (authorization_code).",
        )
    })
}

/// 도메인 거부 → HTTP 응답. 거부 사유마다 상태코드와 기계 판독 코드를 고정한다
/// (클라이언트가 "권한 없음"과 "입력 오류"를 구분해 다르게 처리할 수 있어야 한다).
fn chat_err(e: ChatError) -> Response {
    use ChatError::*;
    let (status, code, msg) = match e {
        EmptyContent => (StatusCode::BAD_REQUEST, "empty_content", "Message content is required."),
        ContentTooLong => (StatusCode::BAD_REQUEST, "content_too_long", "Message is too long."),
        TitleTooLong => (StatusCode::BAD_REQUEST, "title_too_long", "Title is too long."),
        NotParticipant => (StatusCode::FORBIDDEN, "not_participant", "You are not in this conversation."),
        NotOwner => (StatusCode::FORBIDDEN, "not_owner", "Only the conversation owner can do this."),
        DirectHasFixedParticipants => (
            StatusCode::BAD_REQUEST,
            "direct_fixed_participants",
            "Direct conversations have fixed participants.",
        ),
        DirectNeedsOnePeer => (
            StatusCode::BAD_REQUEST,
            "direct_needs_one_peer",
            "A direct conversation needs exactly one other member.",
        ),
        GroupNeedsPeer => (StatusCode::BAD_REQUEST, "group_needs_peer", "A group needs at least one other member."),
        TooManyParticipants => (StatusCode::BAD_REQUEST, "too_many_participants", "Too many participants."),
        SelfConversation => (StatusCode::BAD_REQUEST, "self_conversation", "You cannot chat with yourself."),
        UnknownParticipant => (StatusCode::BAD_REQUEST, "unknown_participant", "Unknown member."),
    };
    err_json(status, code, msg)
}

fn conversation_json(c: &Conversation) -> serde_json::Value {
    json!({
        "id": c.id,
        "kind": c.kind,
        "title": c.title,
        "created_at": c.created_at,
        "updated_at": c.updated_at,
    })
}

fn participant_json(p: &Participant) -> serde_json::Value {
    json!({ "user_id": p.user_id, "name": p.name, "role": p.role, "joined_at": p.joined_at })
}

fn message_json(m: &Message) -> serde_json::Value {
    json!({
        "id": m.id,
        "conversation_id": m.conversation_id,
        "sender_id": m.sender_id,
        "sender_name": m.sender_name,
        "content": m.content,
        "created_at": m.created_at,
    })
}

fn card_json(c: &ConversationCard) -> serde_json::Value {
    let mut v = conversation_json(&c.conversation);
    let obj = v.as_object_mut().expect("object");
    obj.insert(
        "participants".into(),
        serde_json::Value::Array(c.participants.iter().map(participant_json).collect()),
    );
    obj.insert(
        "last_message".into(),
        c.last_message.as_ref().map(message_json).unwrap_or(serde_json::Value::Null),
    );
    obj.insert("unread".into(), json!(c.unread));
    obj.insert("my_role".into(), json!(c.my_role));
    v
}

// ───────────────────── 대화 ─────────────────────

/// GET /api/v1/chat/conversations — 내 대화 목록(참여자·마지막 메시지·안읽음).
pub async fn conversations(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<PageQuery>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let (page, per, offset) = paging(&q);
    let svc = state.chats();
    let cards = svc.list(me, per, offset).await.map_err(infra_500)?;
    let total = svc.count(me).await.map_err(infra_500)?;
    Ok(Json(json!({
        "data": cards.iter().map(card_json).collect::<Vec<_>>(),
        "page": { "page": page, "per_page": per, "total": total },
    }))
    .into_response())
}

#[derive(Deserialize)]
pub struct CreateConversationBody {
    /// "direct" | "group"
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub participant_ids: Vec<i64>,
}

/// POST /api/v1/chat/conversations — 대화 생성. direct 는 기존 대화를 재사용한다.
pub async fn create_conversation(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Json(body): Json<CreateConversationBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let Some(kind) = Kind::parse(&body.kind) else {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_kind", "kind must be 'direct' or 'group'."));
    };
    let svc = state.chats();
    let out = svc
        .create(me, kind, &body.title, &body.participant_ids)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    let detail = svc
        .detail(me, out.id)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;

    if out.created {
        // 초대된 사람들이 이미 접속 중이면 목록이 즉시 갱신되도록 알린다.
        for p in detail.participants.iter().filter(|p| p.user_id != me) {
            state.chat_realtime.publish(ChatEvent::Participant {
                conversation_id: out.id,
                action: "joined".into(),
                user_id: p.user_id,
            });
        }
    }
    let mut v = conversation_json(&detail.conversation);
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "participants".into(),
            serde_json::Value::Array(detail.participants.iter().map(participant_json).collect()),
        );
        obj.insert("my_role".into(), json!(detail.my_role));
        // false = 이미 있던 direct 대화를 돌려줬다(클라이언트가 화면 전환만 하면 된다).
        obj.insert("created".into(), json!(out.created));
    }
    let status = if out.created { StatusCode::CREATED } else { StatusCode::OK };
    Ok((status, Json(json!({ "data": v }))).into_response())
}

/// GET /api/v1/chat/conversations/{id} — 대화 상세(참여자·내 역할·안읽음).
pub async fn conversation_detail(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let detail = state
        .chats()
        .detail(me, id)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    let mut v = conversation_json(&detail.conversation);
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "participants".into(),
            serde_json::Value::Array(detail.participants.iter().map(participant_json).collect()),
        );
        obj.insert("my_role".into(), json!(detail.my_role));
        obj.insert("unread".into(), json!(detail.unread));
    }
    Ok(Json(json!({ "data": v })).into_response())
}

// ───────────────────── 메시지 ─────────────────────

#[derive(Deserialize)]
pub struct MessagesQuery {
    /// 커서 — 이 id 보다 **이전(작은)** 메시지를 최신순으로.
    pub before: Option<i64>,
    pub limit: Option<i64>,
}

/// GET /api/v1/chat/conversations/{id}/messages?before&limit — 커서 페이지네이션.
pub async fn messages(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Query(q): Query<MessagesQuery>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let limit = q.limit.unwrap_or(30).clamp(1, MAX_MESSAGE_LIMIT);
    let rows = state
        .chats()
        .messages(me, id, q.before, limit)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    // 다음 커서는 이 페이지의 가장 오래된 id — 더 없으면 null.
    let next = if rows.len() as i64 == limit { rows.last().map(|m| m.id) } else { None };
    Ok(Json(json!({
        "data": rows.iter().map(message_json).collect::<Vec<_>>(),
        "page": { "limit": limit, "next_before": next },
    }))
    .into_response())
}

#[derive(Deserialize)]
pub struct SendBody {
    pub content: String,
}

/// POST /api/v1/chat/conversations/{id}/messages — 전송 + 실시간 브로드캐스트.
pub async fn send_message(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Json(body): Json<SendBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let msg = state
        .chats()
        .send(me, id, &body.content)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    // 저장이 끝난 뒤에만 알린다 — 실시간이 먼저 가면 재조회로 확인되지 않는 유령 메시지가 뜬다.
    state.chat_realtime.publish(ChatEvent::Message {
        conversation_id: msg.conversation_id,
        id: msg.id,
        sender_id: msg.sender_id,
        sender_name: msg.sender_name.clone(),
        content: msg.content.clone(),
        created_at: msg.created_at,
    });
    Ok((StatusCode::CREATED, Json(json!({ "data": message_json(&msg) }))).into_response())
}

#[derive(Deserialize)]
pub struct ReadBody {
    pub up_to_message_id: i64,
}

/// POST /api/v1/chat/conversations/{id}/read — 읽음 커서 전진.
pub async fn mark_read(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Json(body): Json<ReadBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let cursor = state
        .chats()
        .mark_read(me, id, body.up_to_message_id)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    if let Some(up_to) = cursor {
        state.chat_realtime.publish(ChatEvent::Read {
            conversation_id: id,
            user_id: me,
            up_to_message_id: up_to,
        });
    }
    Ok(Json(json!({ "data": { "conversation_id": id, "last_read_message_id": cursor } })).into_response())
}

/// GET /api/v1/chat/unread_count — 전체 안읽음 배지.
pub async fn unread_count(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let n = state.chats().unread_total(me).await.map_err(infra_500)?;
    Ok(Json(json!({ "data": { "unread": n } })).into_response())
}

// ───────────────────── 참여자 ─────────────────────

#[derive(Deserialize)]
pub struct InviteBody {
    pub user_ids: Vec<i64>,
}

/// POST /api/v1/chat/conversations/{id}/participants — 초대(그룹 방장).
pub async fn invite_participants(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Json(body): Json<InviteBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let added = state
        .chats()
        .invite(me, id, &body.user_ids)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    for uid in &added {
        state.chat_realtime.publish(ChatEvent::Participant {
            conversation_id: id,
            action: "joined".into(),
            user_id: *uid,
        });
    }
    Ok(Json(json!({ "data": { "added": added } })).into_response())
}

/// DELETE /api/v1/chat/conversations/{id}/participants/{user_id} — 나가기/내보내기.
pub async fn remove_participant(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path((id, target)): Path<(i64, i64)>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let out = state
        .chats()
        .remove_participant(me, id, target)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    if !out.conversation_deleted {
        state.chat_realtime.publish(ChatEvent::Participant {
            conversation_id: id,
            action: "left".into(),
            user_id: target,
        });
    }
    Ok(Json(json!({
        "data": {
            "removed": target,
            "left": out.removal == crate::domain::chat::Removal::Leave,
            "new_owner": out.new_owner,
            "conversation_deleted": out.conversation_deleted,
        }
    }))
    .into_response())
}

#[derive(Deserialize)]
pub struct UserSearchQuery {
    #[serde(default)]
    pub q: String,
    pub limit: Option<i64>,
}

/// GET /api/v1/users/search?q= — 상대 찾기(닉네임/아이디 부분일치).
pub async fn search_users(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<UserSearchQuery>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    // 회원 목록은 검색어가 있을 때만 조금씩 — 토큰 하나로 회원 명부를 통째로 긁을 수 없게 한다.
    let limit = q.limit.unwrap_or(20).clamp(1, MAX_SEARCH_LIMIT);
    let rows = state.chats().search_users(&q.q, limit).await.map_err(infra_500)?;
    Ok(Json(json!({
        "data": rows.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
    }))
    .into_response())
}

#[derive(Deserialize)]
pub struct PushTokenBody {
    pub token: String,
    #[serde(default)]
    pub platform: String,
}

/// POST /api/v1/chat/push_token — EAS 푸시 토큰 등록.
pub async fn register_push_token(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Json(body): Json<PushTokenBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let ok = state
        .chats()
        .register_push_token(me, &body.token, &body.platform)
        .await
        .map_err(infra_500)?;
    if !ok {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_token", "Push token is required."));
    }
    Ok(Json(json!({ "data": { "registered": true } })).into_response())
}

// ───────────────────── 실시간 (WebSocket) ─────────────────────

/// GET /api/v1/chat/ws — 내가 속한 대화들의 이벤트 스트림.
///
/// 인증은 REST 와 같은 Bearer 토큰 미들웨어가 이미 마쳤다. 업그레이드 후에는 **읽기 전용**이다:
/// 전송·읽음은 REST 로만 받는다. 소켓으로 쓰기를 허용하면 스코프·멱등·감사 로그를 지나지 않는
/// 두 번째 쓰기 경로가 생긴다(D-084 "규칙 단일 경로화").
pub async fn chat_ws(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let rx = state.chat_realtime.subscribe();
    Ok(ws.on_upgrade(move |socket| ws_loop(socket, state, me, rx)))
}

/// 참여 여부 캐시 수명 — 이 시간이 지나면 다시 확인한다.
///
/// 매 이벤트마다 DB 를 치면 그룹 대화 하나가 참여자 수만큼 쿼리를 만든다. 반대로 캐시만
/// 믿으면 **내보내진 사람이 그 뒤 메시지를 계속 받는다** — 짧은 만료로 둘을 절충한다.
const MEMBERSHIP_TTL: std::time::Duration = std::time::Duration::from_secs(30);

async fn ws_loop(
    mut socket: axum::extract::ws::WebSocket,
    state: AppState,
    me: i64,
    mut rx: tokio::sync::broadcast::Receiver<ChatEvent>,
) {
    use axum::extract::ws::Message as WsMessage;
    use std::collections::HashMap;

    // conversation_id → (참여 여부, 마지막 확인 시각)
    let mut membership: HashMap<i64, (bool, std::time::Instant)> = HashMap::new();

    loop {
        tokio::select! {
            // 클라이언트가 닫거나 끊으면 정리한다(핑/퐁은 axum 이 처리).
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(_)) => continue,
                    _ => break,
                }
            }
            event = rx.recv() => {
                let event = match event {
                    Ok(e) => e,
                    // 느린 소켓이 밀렸다 — 유실분은 재조회로 메운다는 계약이므로 계속 진행한다.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::debug!(target: "ondol_core::worker", "[chat-ws] {n}건 유실(느린 구독자)");
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                let conv = event.conversation_id();
                let fresh = membership
                    .get(&conv)
                    .filter(|(_, at)| at.elapsed() < MEMBERSHIP_TTL)
                    .map(|(ok, _)| *ok);
                let allowed = match fresh {
                    Some(ok) => ok,
                    None => {
                        let ok = state
                            .chats()
                            .repo()
                            .membership(conv, me)
                            .await
                            .map(|m| m.is_some())
                            .unwrap_or(false);
                        membership.insert(conv, (ok, std::time::Instant::now()));
                        ok
                    }
                };
                if !allowed {
                    continue;
                }
                let Ok(text) = serde_json::to_string(&event) else { continue };
                if socket.send(WsMessage::Text(text.into())).await.is_err() {
                    break;
                }
            }
        }
    }
}
