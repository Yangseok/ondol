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

/// 도메인 거부 → HTTP 응답. 거부 사유마다 상태코드와 기계 판독 코드를 고정한다
/// (클라이언트가 "권한 없음"과 "입력 오류"를 구분해 다르게 처리할 수 있어야 한다).
///
/// 초대·채널(`invites.rs`)이 **같은 표를 쓴다** — 두 파일에 각자 두면 같은 `ChatError` 가
/// 경로에 따라 다른 코드로 나가고, 앱의 오류 처리가 갈라진다.
pub(super) fn chat_err(e: ChatError) -> Response {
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
        ReadOnly => (
            StatusCode::FORBIDDEN,
            "read_only_conversation",
            "Only the owner can post in this conversation.",
        ),
        RateLimited => (
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Too many messages. Slow down.",
        ),
        // 참여하지 않은 대화의 것도 여기로 온다 — **없는 것으로 답한다**.
        NotFound => (StatusCode::NOT_FOUND, "not_found", "Not found."),
        Forbidden => (StatusCode::FORBIDDEN, "forbidden", "You cannot do that."),
        TitleRequired => (StatusCode::BAD_REQUEST, "title_required", "A channel needs a name."),
        SlugRequired => (
            StatusCode::BAD_REQUEST,
            "slug_required",
            "A public channel needs an address.",
        ),
        InvalidSlug => (
            StatusCode::BAD_REQUEST,
            "invalid_slug",
            "Address must be 3-30 lowercase letters, digits or hyphens.",
        ),
        SlugTaken => (StatusCode::CONFLICT, "slug_taken", "That address is already taken."),
        // 만료·폐기·상한 초과·차단을 **한 코드로** 답한다 — 나누면 링크를 주운 사람이
        // 자기가 차단됐다는 사실까지 알게 된다 (`domain::chat::can_accept_invite`).
        InviteUnusable => (
            StatusCode::GONE,
            "invite_unusable",
            "This invite link can no longer be used.",
        ),
        BlockedFromConversation => (
            StatusCode::FORBIDDEN,
            "blocked_from_conversation",
            "You cannot join this conversation.",
        ),
        NotJoinable => (
            StatusCode::NOT_FOUND,
            "not_joinable",
            "This conversation cannot be joined.",
        ),
        ChannelLevelTooLow => (
            StatusCode::FORBIDDEN,
            "channel_level_too_low",
            "Your member level is too low to create a public channel.",
        ),
        CapacityTooLow => (
            StatusCode::BAD_REQUEST,
            "capacity_too_low",
            "A room needs room for at least 2 people.",
        ),
        CapacityTooHigh => (
            StatusCode::BAD_REQUEST,
            "capacity_too_high",
            "Requested capacity exceeds the maximum.",
        ),
        // 방장이 아직 안 물어봤다는 뜻이라 400 이 아니라 "다시 물어보라"는 신호에 가깝다 —
        // 그래도 사용자가 낸 잘못된 요청은 아니므로 401/403 보다는 400 이 맞다.
        PasswordRequired => (
            StatusCode::BAD_REQUEST,
            "password_required",
            "This room requires a password.",
        ),
        WrongPassword => (StatusCode::FORBIDDEN, "wrong_password", "Incorrect room password."),
        PasswordTooShort => (
            StatusCode::BAD_REQUEST,
            "password_too_short",
            "Room password is too short.",
        ),
        PasswordTooLong => (
            StatusCode::BAD_REQUEST,
            "password_too_long",
            "Room password is too long.",
        ),
    };
    err_json(status, code, msg)
}

fn conversation_json(c: &Conversation) -> serde_json::Value {
    json!({
        "id": c.id,
        "kind": c.kind,
        "title": c.title,
        "avatar": c.avatar,
        "created_at": c.created_at,
        "updated_at": c.updated_at,
        "visibility": c.visibility,
        "slug": c.slug,
        "read_only": c.read_only,
        "history_visibility": c.history_visibility,
        // 정원 없으면 null(=전역 기본, `MAX_PARTICIPANTS`) — 해시는 절대 안 나간다, `locked`만.
        "max_members": c.max_members,
        "locked": c.locked,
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
        "sender_avatar": m.sender_avatar,
        // 삭제된 메시지의 본문은 이미 비어 있다(리포지토리가 한 곳에서 비운다) —
        // 여기서 다시 지우지 않는 이유: 두 곳에서 지우면 한 곳이 빠질 때 알 수 없다.
        "content": m.content,
        "created_at": m.created_at,
        "deleted_at": m.deleted_at,
        "deleted_by": m.deleted_by,
        "attachments": m.attachments.iter().map(attachment_json).collect::<Vec<_>>(),
        "client_message_id": m.client_message_id,
    })
}

fn attachment_json(a: &crate::application::chat::Attachment) -> serde_json::Value {
    json!({
        "id": a.id,
        "message_id": a.message_id,
        "path": a.path,
        "mime": a.mime,
        "size": a.size,
        "width": a.width,
        "height": a.height,
        "thumb_path": a.thumb_path,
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
    // 앱 계약(`ConversationCard.my_settings`)이 요구하는 필드다 — 응용 층은 이미 채워서
    // 돌려주는데(§11-4 2-6) 여기서 빠뜨리고 있었다. 빠지면 뮤트·고정·숨김이 전부 "꺼짐"으로
    // 읽혀, 화면은 이미 §11-4에서 완성했는데 실연결 순간 조용히 무너진다.
    obj.insert("my_settings".into(), settings_json(&c.my_settings));
    v
}

// ───────────────────── 정책 ─────────────────────

/// GET /api/v1/chat/policy — 사이트 전역 채팅 정책 (§11-6, D-209).
///
/// `chat_retention.rs` 워커가 읽는 것과 **같은 두 설정**을 읽는다 — 값이 갈리면 화면이
/// 보여주는 보존 안내와 실제로 지워지는 시점이 서로 다른 말을 하게 된다. 대화 응답에
/// 섞지 않고 한 번만 주는 이유는 `ChatPolicy` 타입 주석에 — 관리자가 바꿨을 때 무엇을
/// 무효화해야 하는지가 대화 수만큼 흩어지지 않게 하기 위해서다.
pub async fn chat_policy(State(state): State<AppState>, Extension(auth): Extension<ApiAuth>) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let days: i64 = crate::handlers::setting_value(&state, "chat_retention_days", "0")
        .await
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mode = crate::handlers::setting_value(&state, "chat_retention_mode", "anonymize")
        .await
        .unwrap_or_else(|_| "anonymize".to_string());
    Ok(Json(json!({ "data": { "retention_days": days, "retention_mode": mode } })).into_response())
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
    /// "direct" | "group" | "channel"
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub participant_ids: Vec<i64>,
    /// "private" | "public" (§11-5) — 채널에서만 뜻이 있다. 모르는 값은 private 으로 읽는다.
    #[serde(default)]
    pub visibility: String,
    /// 공개 채널 주소.
    #[serde(default)]
    pub slug: String,
    /// 공지형 — 방장만 쓴다.
    #[serde(default)]
    pub read_only: bool,
    /// 방 정원(§16-3-A) — 채널이 아니면 무시된다. 미지정=전역 기본.
    #[serde(default)]
    pub max_members: Option<i64>,
    /// 방 비밀번호(§16-3-A) — 채널이 아니면 무시된다. 미지정=자유 입장.
    #[serde(default)]
    pub password: Option<String>,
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
        return Err(err_json(
            StatusCode::BAD_REQUEST,
            "invalid_kind",
            "kind must be 'direct', 'group' or 'channel'.",
        ));
    };
    let req = crate::application::chat::CreateRequest {
        visibility: crate::domain::chat::Visibility::parse(&body.visibility),
        slug: body.slug.clone(),
        read_only: body.read_only,
        max_members: body.max_members,
        password: body.password.clone(),
    };
    let svc = state.chats();
    let out = svc
        .create(me, kind, &body.title, &body.participant_ids, &req)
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
        // `CreatedConversation`은 `ConversationDetail`을 확장한다 — 아래 세 필드가 빠지면
        // 방금 만든 대화 화면에서만 안읽음·설정·가입시각이 undefined 로 온다.
        obj.insert("unread".into(), json!(detail.unread));
        obj.insert("my_settings".into(), settings_json(&detail.my_settings));
        obj.insert("my_joined_at".into(), json!(detail.my_joined_at));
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
        // card_json 과 같은 누락 — 대화 상세도 my_settings·my_joined_at 을 안 실어 보내고 있었다
        // (history_visibility='since_join' 판정과 알림 설정 화면이 이 값을 그대로 쓴다).
        obj.insert("my_settings".into(), settings_json(&detail.my_settings));
        obj.insert("my_joined_at".into(), json!(detail.my_joined_at));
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
    /// 오프라인 큐 멱등키 (2-8) — 재시도해도 같은 메시지가 두 번 남지 않는다.
    #[serde(default)]
    pub client_message_id: Option<uuid::Uuid>,
    /// 먼저 올려 둔 첨부의 id (2-1 의 2단계). 내가 올렸고 아직 붙지 않은 것만 붙는다.
    #[serde(default)]
    pub attachment_ids: Vec<i64>,
    /// 첨부만 보내는 메시지는 본문이 없다 — 생략 가능해야 한다(2-1).
    #[serde(default)]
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
    let (msg, created) = state
        .chats()
        .send(me, id, &body.content, body.client_message_id, &body.attachment_ids)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    // **재시도는 다시 알리지 않는다** — 같은 메시지가 두 번 도착하면 화면에 두 줄이 뜬다.
    if created {
        // 저장이 끝난 뒤에만 알린다 — 실시간이 먼저 가면 재조회로 확인되지 않는 유령 메시지가 뜬다.
        state.chat_realtime.publish(ChatEvent::Message {
            conversation_id: msg.conversation_id,
            id: msg.id,
            sender_id: msg.sender_id,
            sender_name: msg.sender_name.clone(),
            content: msg.content.clone(),
            created_at: msg.created_at,
        });
        // AI 스팸 판정 (D-136 §16-2) — 'classify' 프리셋/모델 배정 시에만 동작, 기본은 기록만.
        // 저장·재시도 흐름을 막지 않도록 detach spawn. 재시도(created=false)는 다시 판정하지 않는다.
        if let Some(sender_id) = msg.sender_id {
            let st = state.clone();
            let (conversation_id, message_id, content) = (msg.conversation_id, msg.id, msg.content.clone());
            tokio::spawn(async move {
                crate::moderation::classify_chat_message_and_record(&st, conversation_id, message_id, sender_id, &content)
                    .await;
            });
        }
        // 푸시 발송 대기열에 적재 (§5-E, M5) — 실제 발송·수신자 계산은 백그라운드 워커가 한다.
        // 적재 실패는 전송 자체를 막지 않는다(알림 하나 못 보내는 것과 메시지 전송 실패는 별개).
        if let Err(e) = crate::chat_push::enqueue(&state.pool, msg.id).await {
            tracing::error!("[chat-push] 발송 큐 적재 실패 (message {}): {e}", msg.id);
        }
    }
    // 새로 만들었으면 201, 멱등키 재시도면 200 — 앱이 "이미 보냈다"를 구분할 수 있어야 한다.
    let status = if created { StatusCode::CREATED } else { StatusCode::OK };
    Ok((status, Json(json!({ "data": message_json(&msg) }))).into_response())
}

/// 보낸 필드만 바뀐다(§11-4 2-3) — 앱 `ConversationUpdatePatch` 와 같은 규약. `Option` 한 겹으로
/// 충분하다: 제목·아바타 둘 다 "지운다"는 뜻이 없다(빈 문자열 title 은 애초에 도메인이 거부하고,
/// 빈 아바타는 "사진 없음"이라 값으로 표현된다 — `null` 이 필요한 2-6 설정과 다르다).
#[derive(Deserialize, Default)]
pub struct UpdateConversationBody {
    pub title: Option<String>,
    pub avatar: Option<String>,
    /// `Option<Option<_>>`(§16-3-A, `SettingsBody`와 같은 규약) — 바깥 `None`은 "안 보냄",
    /// 안쪽 `None`은 "정원 해제(전역 기본으로)". 채널이 아니면 무시된다.
    #[serde(default, deserialize_with = "double_option")]
    pub max_members: Option<Option<i64>>,
    /// 안쪽 `None` = "비밀번호 제거(자유 입장으로)". 채널이 아니면 무시된다.
    #[serde(default, deserialize_with = "double_option")]
    pub password: Option<Option<String>>,
}

/// PATCH /api/v1/chat/conversations/{id} — 제목·아바타 변경 (2-3).
///
/// 제목은 **API 공백이었다**(생성 시에만 지정 가능했다, D-171). 아바타는 D-206 잔여였다 —
/// 앱은 그때 이미 화면을 다 만들어 뒀는데 서버에 컬럼이 없어 저장할 곳이 없었다(D-210).
pub async fn rename_conversation(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateConversationBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    // 교체 전 값을 먼저 봐 둔다 — 성공한 뒤에야 지운다(실패하면 옛 파일이 여전히 참조 중이다).
    let old_avatar = match &body.avatar {
        Some(_) => state.chats().repo().find(id).await.map_err(infra_500)?.map(|c| c.avatar),
        None => None,
    };
    state
        .chats()
        .update(
            me,
            id,
            body.title.as_deref(),
            body.avatar.as_deref(),
            body.max_members,
            body.password.as_ref().map(|inner| inner.as_deref()),
        )
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;

    // 나머지 참여자에게 알린다 — 이 이벤트가 없으면 **바꾼 기기 말고는 아무도 모른다**
    // (앱을 껐다 켜야 보였다). 갱신 후 값을 다시 읽어 싣는다: 제목은 도메인이 정규화하므로
    // 요청 본문의 값이 최종값이라는 보장이 없다.
    if let Some(after) = state.chats().repo().find(id).await.map_err(infra_500)? {
        state.chat_realtime.publish(ChatEvent::ConversationUpdated {
            conversation_id: id,
            title: after.title,
            avatar: after.avatar,
        });
    }
    // 아바타 교체 성공 후 옛 파일 정리 (프로필 사진 D-020과 같은 정책) — 안 지우면
    // 바꿀 때마다 uploads/chat/avatar/ 에 고아 파일이 쌓인다.
    //
    // **`/uploads/` 접두사를 떼야 한다**: DB 에는 화면이 그대로 쓸 수 있는 URL 경로
    // (`/uploads/chat/avatar/x.jpg`)로 저장되지만 `FileStore` 는 업로드 루트 **아래의
    // 상대 경로**를 받는다. 붙인 채로 넘기면 `root.join("/uploads/...")` 가 절대 경로로
    // 해석돼 루트를 통째로 갈아치우고, 없는 파일이라 조용히 성공한다(delete 는 멱등이다)
    // — 지운 줄 알았는데 안 지워지는 실패라 접두사를 못 떼면 아예 건드리지 않는다.
    if let (Some(new), Some(old)) = (&body.avatar, old_avatar) {
        if &old != new {
            if let Some(rel) = old.strip_prefix("/uploads/") {
                let _ = state.files.delete(rel).await;
            }
        }
    }
    Ok(Json(json!({ "data": { "title": body.title, "avatar": body.avatar } })).into_response())
}

/// 설정 부분 갱신의 요청 본문 (2-6).
///
/// 세 필드 모두 `Option<Option<String>>` 이다: 바깥은 "보냈는가", 안쪽은 "값이 있는가"다.
/// 한 겹이면 **"알림 켜기"(null 을 보냄)와 "이 필드는 안 보냈다"를 구분할 수 없다.**
#[derive(Deserialize)]
pub struct SettingsBody {
    #[serde(default, deserialize_with = "double_option")]
    pub muted_until: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub pinned_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub hidden_at: Option<Option<String>>,
}

/// `null` 과 "없음"을 구분해 받는다 — serde 기본값은 둘을 같게 만든다.
/// `SettingsBody`(String)와 `UpdateConversationBody`(정원은 i64)가 함께 쓴다.
fn double_option<'de, D, T>(d: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    serde::Deserialize::deserialize(d).map(Some)
}

/// ISO8601 → unix secs. 파싱 실패는 **비움으로 보지 않는다**(그러면 오타가 알림을 켜 버린다).
// Err 에 완성된 JSON 응답을 담는 것이 이 계층의 관례다(`require_scope` 와 같은 이유).
#[allow(clippy::result_large_err)]
fn parse_ts(v: &Option<Option<String>>) -> std::result::Result<Option<Option<i64>>, Response> {
    match v {
        None => Ok(None),
        Some(None) => Ok(Some(None)),
        Some(Some(raw)) => match chrono::DateTime::parse_from_rfc3339(raw) {
            Ok(t) => Ok(Some(Some(t.timestamp()))),
            Err(_) => Err(err_json(
                StatusCode::BAD_REQUEST,
                "invalid_timestamp",
                "Timestamps must be RFC 3339.",
            )),
        },
    }
}

/// PATCH /api/v1/chat/conversations/{id}/settings — 알림 끄기·고정·숨김 (2-6).
pub async fn update_settings(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Json(body): Json<SettingsBody>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let patch = crate::application::chat::SettingsPatch {
        muted_until: parse_ts(&body.muted_until)?,
        pinned_at: parse_ts(&body.pinned_at)?,
        hidden_at: parse_ts(&body.hidden_at)?,
    };
    let out = state
        .chats()
        .update_settings(me, id, patch)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    Ok(Json(json!({ "data": settings_json(&out) })).into_response())
}

fn settings_json(s: &crate::domain::chat::MySettings) -> serde_json::Value {
    let iso = |t: Option<i64>| {
        t.and_then(|v| chrono::DateTime::from_timestamp(v, 0)).map(|d| d.to_rfc3339())
    };
    json!({
        "muted_until": iso(s.muted_until),
        "pinned_at": iso(s.pinned_at),
        "hidden_at": iso(s.hidden_at),
    })
}

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub q: String,
    pub conversation_id: Option<i64>,
    pub limit: Option<i64>,
}

/// GET /api/v1/chat/search — 메시지 검색 (2-7).
///
/// **내가 참여한 대화만**, 삭제분 제외, 열람 범위(2-11) 준수. 빈 검색어는 빈 결과다 —
/// 실수로 빈 요청을 보냈을 때 대화 전문이 흘러나오면 안 된다.
pub async fn search_messages(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Query(q): Query<SearchQuery>,
) -> ApiResult {
    require_scope(&auth, "message:read")?;
    let me = actor(&auth)?;
    let limit = q.limit.unwrap_or(30).clamp(1, 50);
    let hits = state
        .chats()
        .search_messages(me, &q.q, q.conversation_id, limit)
        .await
        .map_err(infra_500)?;
    Ok(Json(json!({
        "data": hits.iter().map(|h| json!({
            "message": message_json(&h.message),
            "conversation_id": h.conversation_id,
            "conversation_title": h.conversation_title,
        })).collect::<Vec<_>>(),
    }))
    .into_response())
}

/// 채팅 첨부 상한 — 에디터 이미지와 같은 크기(10MB)로 둔다. 값이 갈리면 "웹에서는 올라가는데
/// 앱에서는 안 되는" 파일이 생긴다.
const ATTACHMENT_MAX: usize = 10 * 1024 * 1024;

/// POST /api/v1/chat/conversations/{id}/attachments — 업로드 (2-1 의 **1단계**).
///
/// 메시지 전송과 분리한 이유: 전송이 실패해 재시도할 때 **파일을 다시 올리지 않기 위해서다.**
/// 여기서 만든 id 를 전송 요청의 `attachment_ids` 에 담는다.
///
/// 대화 경로 아래에 두는 것은 **참여자만 올릴 수 있게** 하기 위해서다 — 대화와 무관한
/// 업로드 엔드포인트를 열면 토큰 하나로 우리 저장소에 파일을 쌓을 수 있다.
#[derive(Deserialize, Default)]
pub struct UploadAttachmentQuery {
    /// `avatar` | 생략(첨부). 그룹 아바타 변경(D-210)이 이 엔드포인트를 재사용하는데,
    /// 용도가 다른 파일을 같은 폴더에 섞어 두면 "이 그룹의 옛 아바타 몇 개가 아직도
    /// 참조되고 있나" 같은 질문에 폴더만 보고는 답할 수 없다 — 저장 경로를 갈라 둔다
    /// (D-212 폴더 세분화). 신뢰 경계를 옮기는 값이 아니라 그저 저장 위치 힌트라,
    /// 모르는 값은 첨부로 취급한다(화이트리스트가 아니라 인식 실패 시 안전한 기본값).
    pub purpose: Option<String>,
}

pub async fn upload_attachment(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
    Query(q): Query<UploadAttachmentQuery>,
    mut multipart: axum::extract::Multipart,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    // 참여 확인 — 아니면 **없는 것으로 답한다**(대화의 존재를 알려 주지 않는다).
    if state.chats().repo_membership(id, me).await.map_err(infra_500)?.is_none() {
        return Err(err_json(StatusCode::NOT_FOUND, "not_found", "Not found."));
    }

    let mut picked: Option<(String, axum::body::Bytes)> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.name() == Some("file") {
            let name = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    picked = Some((name, bytes));
                }
            }
        }
    }
    let Some((filename, bytes)) = picked else {
        return Err(err_json(StatusCode::BAD_REQUEST, "no_file", "A file is required."));
    };
    if bytes.len() > ATTACHMENT_MAX {
        return Err(err_json(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "File is too large."));
    }
    // 실행 가능 확장자 거부 (D-142) — 첨부는 URL 로 열리므로 `.svg`/`.html` 이 통과하면
    // 그 대화를 보는 모든 사람에게 스크립트가 실행된다.
    if crate::media::is_dangerous_upload_ext(&filename) {
        tracing::warn!(file = %filename, "실행 가능 확장자 채팅 첨부 거부");
        return Err(err_json(StatusCode::BAD_REQUEST, "bad_type", "This file type is not allowed."));
    }

    // 서버측 정규화 백스톱 (D-099) — 클라 축소를 우회한 큰 이미지를 줄인다. CPU 바운드라
    // 블로킹 풀에서 (D-062 동형).
    let ext = filename.rsplit('.').next().unwrap_or("bin").to_lowercase();
    let normalized: Option<Vec<u8>> = if crate::media::is_raster(&filename) {
        let raw = bytes.clone();
        tokio::task::spawn_blocking(move || crate::media::shrink_to_jpeg(&raw))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let (store_bytes, ext) = match &normalized {
        Some(jpeg) => (jpeg.as_slice(), "jpg".to_string()),
        None => (bytes.as_ref(), ext),
    };
    let folder = if q.purpose.as_deref() == Some("avatar") { "chat/avatar" } else { "chat/attach" };
    let stored = format!("{folder}/{}.{}", uuid::Uuid::new_v4(), ext);
    state.files.save(&stored, store_bytes).await.map_err(|e| {
        tracing::error!("[api/chat] 첨부 저장 실패: {e:?}");
        err_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Internal server error.")
    })?;

    let mime = crate::media::content_type_for(&stored);
    let att = state
        .chats()
        .upload_attachment(me, &format!("/uploads/{stored}"), mime, store_bytes.len() as i64, None, None)
        .await
        .map_err(infra_500)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": attachment_json(&att) }))).into_response())
}

/// DELETE /api/v1/chat/messages/{id} — 메시지 소프트 삭제 (2-2).
///
/// **자리를 남긴다**: 흔적 없이 사라지면 대화가 어긋난 것처럼 읽힌다. 응답은 삭제된 상태의
/// 메시지이고 본문은 비어 있다 — 화면이 "삭제된 메시지입니다"를 그린다.
pub async fn delete_message(
    State(state): State<AppState>,
    Extension(auth): Extension<ApiAuth>,
    Path(id): Path<i64>,
) -> ApiResult {
    require_scope(&auth, "message:write")?;
    let me = actor(&auth)?;
    let msg = state
        .chats()
        .delete_message(me, id)
        .await
        .map_err(infra_500)?
        .map_err(chat_err)?;
    state.chat_realtime.publish(ChatEvent::MessageDeleted {
        conversation_id: msg.conversation_id,
        id: msg.id,
        deleted_by: me,
    });
    Ok(Json(json!({ "data": message_json(&msg) })).into_response())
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
                // 친구 요청처럼 **회원 하나** 앞으로 가는 이벤트는 대화 참여 여부와 무관하다 —
                // 먼저 이걸로 가른다(참여자 캐시 조회 자체가 뜻이 없는 이벤트라 DB 도 안 친다).
                let allowed = if let Some(target) = event.target_user_id() {
                    target == me
                } else if let Some(conv) = event.conversation_id() {
                    let fresh = membership
                        .get(&conv)
                        .filter(|(_, at)| at.elapsed() < MEMBERSHIP_TTL)
                        .map(|(ok, _)| *ok);
                    match fresh {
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
                    }
                } else {
                    false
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
