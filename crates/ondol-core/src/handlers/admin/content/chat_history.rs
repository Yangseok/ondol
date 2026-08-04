//! 관리자 채팅 내역 열람 (D-213, D-198 번복) — 콘텐츠 > 채팅내역.
//!
//! D-198 은 "관리자는 대화 전체를 열람하지 않는다"를 프라이버시 경계로 세웠다. 그 경계를
//! 여기서 뒤집는다 — 채팅 첨부(`/admin/uploads?tab=chat`)와 신고 스냅샷(`chat_reports`)
//! 양쪽에서 "이 파일·이 신고가 어느 대화에서 왔는가"를 실제로 추적할 수단이 없어서다(D-213).
//!
//! 스냅샷의 존재 이유였던 다른 절반(원본이 지워져도 판단할 수 있어야 한다, §11-3, D-198)은
//! 그대로 유지한다 — 여기서도 삭제된 메시지는 본문이 비어 보인다(`chat_messages.deleted_at`,
//! `infrastructure::chat_repository`와 같은 규칙). 신고 시점의 원문은 여전히 `chat_reports.snapshot`
//! 에만 남아 있고, 이 화면은 "지금 시점"만 보여준다.
//!
//! 열람 자체가 되돌린 프라이버시 경계이므로 **상세를 열 때마다 감사 로그**를 남긴다
//! (`AuditAction::ChatConversationView`) — 신고 처리(§16-2)와 같은 최소 안전장치.

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::net::SocketAddr;
use tower_sessions::Session;

use crate::audit::{self, AuditAction, AuditEntry};
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, paginate, render, ListQuery, ADMIN_PER_PAGE};
use crate::AppState;

#[derive(Serialize, sqlx::FromRow)]
struct ConversationRow {
    id: i64,
    kind: String,
    title: String,
    created_at: DateTime<Utc>,
    last_message_at: Option<DateTime<Utc>>,
    participant_count: i64,
    message_count: i64,
    /// 그룹명이 비어 있는 1:1 대화의 표시용 대체 제목("participants_label").
    participants_label: Option<String>,
    /// `/uploads/` 접두 URL, `chat_attachments.path`와 같은 저장 관례(D-212) — 그대로 `<img src>`.
    avatar: String,
}

/// GET /admin/chat/conversations — 채팅방 목록(제목·참여자 닉네임 검색).
pub async fn chat_conversations_list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reports>,
    Query(params): Query<ListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM chat_conversations c
           WHERE ($1 = '' OR c.title ILIKE $2 OR EXISTS(
                     SELECT 1 FROM chat_participants p JOIN users u ON u.id = p.user_id
                      WHERE p.conversation_id = c.id AND u.nickname ILIKE $2))"#,
    )
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = paginate(params.page.unwrap_or(1), total, ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, ConversationRow>(
        r#"SELECT c.id, c.kind, c.title, c.created_at, c.last_message_at, c.avatar,
                  (SELECT COUNT(*) FROM chat_participants p WHERE p.conversation_id = c.id) AS participant_count,
                  (SELECT COUNT(*) FROM chat_messages m WHERE m.conversation_id = c.id) AS message_count,
                  (SELECT string_agg(u.nickname, ', ' ORDER BY u.nickname)
                     FROM chat_participants p JOIN users u ON u.id = p.user_id
                    WHERE p.conversation_id = c.id) AS participants_label
           FROM chat_conversations c
           WHERE ($1 = '' OR c.title ILIKE $2 OR EXISTS(
                     SELECT 1 FROM chat_participants p JOIN users u ON u.id = p.user_id
                      WHERE p.conversation_id = c.id AND u.nickname ILIKE $2))
           ORDER BY c.id DESC LIMIT $3 OFFSET $4"#,
    )
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("conversations", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    Ok(render(&state, "admin/chat_conversations.html", &ctx)?.into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct ConversationMeta {
    id: i64,
    kind: String,
    title: String,
    created_at: DateTime<Utc>,
    /// `/uploads/` 접두 URL, 비었으면 화면이 이름 첫 글자로 대신 그린다(D-210의 `users.avatar` 규약).
    avatar: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct ParticipantRow {
    id: i64,
    nickname: String,
    username: String,
    role: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct MessageRow {
    id: i64,
    sender_id: Option<i64>,
    sender_name: Option<String>,
    created_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
    /// 삭제된 메시지는 빈 문자열 — `infrastructure::chat_repository`가 앱 API에 주는 것과 같은 규칙.
    content: String,
    /// `jsonb_agg` 결과 그대로(`[{id,path,mime}, ...]`) — 템플릿이 바로 순회한다.
    attachments: serde_json::Value,
}

/// GET /admin/chat/conversations/{id} — 메시지 전체(최신순 페이지) + 참여자 + 첨부.
///
/// 조회 자체가 D-198 이 막았던 열람이라 **감사 로그를 남긴다** — 신고 처리(§16-2)와 같은 기준.
/// 페이지를 넘길 때마다 다시 기록한다 — "열어 봤다"가 아니라 "무엇을 봤는가"를 남기는 것이 목적이다.
pub async fn chat_conversation_detail(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Reports>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(params): Query<ListQuery>,
) -> Result<Response> {
    let Some(meta) = sqlx::query_as::<_, ConversationMeta>(
        "SELECT id, kind, title, created_at, avatar FROM chat_conversations WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(Redirect::to("/admin/chat/conversations").into_response());
    };

    let participants = sqlx::query_as::<_, ParticipantRow>(
        r#"SELECT u.id, u.nickname, u.username, p.role
           FROM chat_participants p JOIN users u ON u.id = p.user_id
           WHERE p.conversation_id = $1
           ORDER BY (p.role = 'owner') DESC, u.nickname"#,
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM chat_messages WHERE conversation_id = $1")
            .bind(id)
            .fetch_one(&state.pool)
            .await?;
    // 업로드 관리에서 "채팅글로 이동"을 누르면 `message_id`로 들어온다 — 목록은 최신순(id DESC)
    // 이라, 그 메시지보다 id가 큰(=더 최신인) 메시지 수를 세면 그 메시지가 몇 번째 줄인지 나오고,
    // 페이지 크기로 나누면 몇 쪽인지 나온다. `page`가 같이 오면(페이지네이션 링크) 그쪽을 따른다.
    let page = match params.message_id {
        Some(mid) if params.page.is_none() => {
            let (rank,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM chat_messages WHERE conversation_id = $1 AND id > $2",
            )
            .bind(id)
            .bind(mid)
            .fetch_one(&state.pool)
            .await?;
            rank / ADMIN_PER_PAGE + 1
        }
        _ => params.page.unwrap_or(1),
    };
    let pager = paginate(page, total, ADMIN_PER_PAGE);
    let messages = sqlx::query_as::<_, MessageRow>(
        r#"SELECT m.id, m.sender_id, u.nickname AS sender_name, m.created_at, m.deleted_at,
                  CASE WHEN m.deleted_at IS NOT NULL THEN '' ELSE m.content END AS content,
                  COALESCE(
                    (SELECT jsonb_agg(jsonb_build_object(
                              'id', ca.id, 'path', ca.path, 'mime', ca.mime,
                              'is_image', ca.mime LIKE 'image/%') ORDER BY ca.id)
                       FROM chat_attachments ca WHERE ca.message_id = m.id),
                    '[]'::jsonb) AS attachments
           FROM chat_messages m
           LEFT JOIN users u ON u.id = m.sender_id
           WHERE m.conversation_id = $1
           ORDER BY m.id DESC LIMIT $2 OFFSET $3"#,
    )
    .bind(id)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    audit::record(
        &state,
        &user,
        AuditEntry {
            action: AuditAction::ChatConversationView,
            target_kind: "chat_conversation",
            target_id: Some(id),
            target_name: &meta.title,
            detail: "",
            ip: &ip,
        },
    )
    .await;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("conv", &meta);
    ctx.insert("participants", &participants);
    ctx.insert("messages", &messages);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/chat_conversation_detail.html", &ctx)?.into_response())
}
