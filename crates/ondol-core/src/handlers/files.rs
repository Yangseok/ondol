//! 관리자 업로드 파일 관리 (D-069, 채팅·프로필 탭은 D-212 잔여).
//!
//! 네 갈래를 갤러리로 보고, 사용처를 확인하며 삭제한다. 삭제 정책이 갈래마다 다르다:
//! - **에디터 이미지**: 파일+추적행을 지운다. 본문 URL은 그대로 두고, 파일이 없으면
//!   `/uploads` 폴백이 '삭제된 이미지입니다' 플레이스홀더를 보여준다(엑박 방지).
//! - **첨부파일**(게시글): 행은 남기고(deleted_at) 물리 파일만 지운다 — 글 첨부 목록에
//!   '삭제된 파일입니다'로 흔적을 남긴다(소프트 삭제).
//! - **채팅 첨부**(`chat_attachments`): `deleted_at` 컬럼이 없다 — 메시지 자체가 이미
//!   소프트 삭제되므로(§11-4 2-2) 첨부까지 이중으로 남길 이유가 없어, 에디터 이미지와
//!   같은 하드 삭제(파일+행)로 둔다. **지금 그룹 아바타로 쓰이는 파일은 지울 수 없게 막는다**
//!   — D-212 가 붙인 자동 정리(교체 시 옛 파일 삭제) 경로를 벗어나 관리자가 지우면
//!   그 그룹의 아바타가 방금 깨진다. 바꾸려면 앱에서 방장이 바꾸게 한다.
//! - **프로필 아바타**(`users.avatar`): 업로드 추적 테이블이 없다 — 회원 한 명당 값 하나뿐이라
//!   "지운다"는 그 값을 비우고 파일을 지우는 것이다(프로필 재업로드 시 자동 정리와 같은 동작,
//!   `handlers/user/profile.rs::avatar_upload`).
//!
//! **경로 접두사가 갈래마다 다르다** — D-212 가 실제로 여기서 발이 걸렸던 지뢰다.
//! `editor_images.stored_name`/`attachments.stored_name`/`users.avatar` 는 업로드 루트
//! 아래 **상대 경로**(`avatar/x.jpg`)로 저장되고, `chat_attachments.path` 는 화면이 그대로
//! 쓰는 **`/uploads/` 접두 URL**(`/uploads/chat/avatar/x.jpg`)로 저장된다. `FileStore` 는
//! 전자의 모양만 받는다 — 채팅 쪽만 접두사를 떼고 넘겨야 한다.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::handlers::guard::{caps, RequireCap};
use super::{page_context, paginate, render, ADMIN_PER_PAGE};
use crate::error::Result;
use crate::AppState;

#[derive(Deserialize)]
pub struct UploadsQuery {
    /// editor | attach | chat | avatar (기본 editor). `chat` 은 `feature = "chat"` 빌드에서만
    /// 실제로 선택된다 — 아니면 `chat_attachments` 테이블 자체가 없다(`db.rs` 마이그레이션
    /// 등록과 같은 기준, `cfg!` 로 판정).
    pub tab: Option<String>,
    pub page: Option<i64>,
    /// 채팅 내역(D-213)에서 "첨부 파일 관리"로 넘어올 때 붙는 필터 — `chat` 탭에서만 쓰인다.
    pub conversation_id: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct EditorItem {
    id: i64,
    stored_name: String,
    created_at: chrono::DateTime<chrono::Utc>,
    uploader: Option<String>,
    /// 본문에서 이 이미지를 참조하는 글(있으면 사용 중)
    used_post_id: Option<i64>,
    used_post_title: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct AttachItem {
    id: i64,
    post_id: i64,
    filename: String,
    stored_name: String,
    size: i64,
    created_at: chrono::DateTime<chrono::Utc>,
    deleted_at: Option<chrono::DateTime<chrono::Utc>>,
    post_title: Option<String>,
    is_image: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct ChatAttachmentItem {
    id: i64,
    /// `/uploads/` 접두 URL — 다른 갈래의 `stored_name` 과 달리 그대로 `<img src>` 에 쓴다.
    path: String,
    mime: String,
    size: i64,
    created_at: chrono::DateTime<chrono::Utc>,
    uploader: Option<String>,
    /// 메시지에 안 붙었으면(전송 전에 끊겼거나, 그룹 아바타로만 쓰인 업로드) null.
    message_id: Option<i64>,
    conversation_title: Option<String>,
    /// 채팅 내역 열람(D-213)으로 넘어가는 링크 근거 — 메시지가 없으면 대화도 없다.
    conversation_id: Option<i64>,
    is_image: bool,
    /// 어느 대화의 **현재** 아바타로 걸려 있는가 — 그렇다면 지우기를 막는다(위 모듈 문서 참고).
    is_current_avatar: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct AvatarItem {
    id: i64,
    username: String,
    nickname: String,
    /// 상대 경로(`avatar/x.jpg`) — 접두사 없이 저장된다, 다른 회원 목록과 같은 관례.
    avatar: String,
    withdrawing: bool,
}

/// GET /admin/uploads — 업로드 갤러리(탭: 에디터 이미지 / 첨부파일).
pub async fn page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Boards>,
    Query(q): Query<UploadsQuery>,
) -> Result<Response> {
    let tab = match q.tab.as_deref() {
        Some("attach") => "attach",
        // `chat` 빌드가 아니면 이 가드가 항상 거짓이라 아래로 흘러 `editor` 로 떨어진다 —
        // `chat_attachments` 테이블이 없는 빌드에서 그 SQL 이 실행되는 경로 자체가 없다.
        Some("chat") if cfg!(feature = "chat") => "chat",
        Some("avatar") => "avatar",
        _ => "editor",
    };
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("tab", tab);
    ctx.insert("chat_feature", &cfg!(feature = "chat"));

    if tab == "attach" {
        let (total,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM attachments").fetch_one(&state.pool).await?;
        let pager = paginate(q.page.unwrap_or(1), total, ADMIN_PER_PAGE);
        let rows = sqlx::query_as::<_, AttachItem>(
            r#"SELECT a.id, a.post_id, a.filename, a.stored_name, a.size, a.created_at, a.deleted_at,
                      p.title AS post_title,
                      (a.filename ILIKE '%.jpg' OR a.filename ILIKE '%.jpeg' OR a.filename ILIKE '%.png'
                       OR a.filename ILIKE '%.gif' OR a.filename ILIKE '%.webp') AS is_image
               FROM attachments a LEFT JOIN posts p ON p.id = a.post_id
               ORDER BY a.id DESC LIMIT $1 OFFSET $2"#,
        )
        .bind(pager.per_page)
        .bind(pager.offset)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("attachments", &rows);
        ctx.insert("pager", &pager);
    } else if tab == "chat" {
        // 채팅 내역(D-213)에서 "이 대화의 첨부만" 눌러 넘어오면 대화 하나로 좁힌다.
        //
        // 대화 소속은 **두 경로**로 정해진다: 메시지에 붙은 첨부는 `chat_messages.conversation_id`
        // 를 따라가고, 그룹 아바타로만 쓰인 업로드는 `message_id`가 NULL이라 그 경로가 없다 —
        // `chat_conversations.avatar = ca.path`로 직접 맞대야 한다. 전자만 보면 아바타 전용
        // 업로드는 어느 필터·"대화 보기" 링크에서도 영영 안 걸린다(실제로 걸렸던 자리).
        let (total,): (i64,) = sqlx::query_as(
            r#"SELECT COUNT(*) FROM chat_attachments ca
               LEFT JOIN chat_messages m ON m.id = ca.message_id
               LEFT JOIN chat_conversations avc ON avc.avatar = ca.path
               WHERE $1::bigint IS NULL OR m.conversation_id = $1 OR avc.id = $1"#,
        )
        .bind(q.conversation_id)
        .fetch_one(&state.pool)
        .await?;
        let pager = paginate(q.page.unwrap_or(1), total, ADMIN_PER_PAGE);
        let rows = sqlx::query_as::<_, ChatAttachmentItem>(
            r#"SELECT ca.id, ca.path, ca.mime, ca.size, ca.created_at,
                      u.nickname AS uploader, ca.message_id,
                      COALESCE(c.title, avc.title) AS conversation_title,
                      COALESCE(c.id, avc.id) AS conversation_id,
                      (ca.mime LIKE 'image/%') AS is_image,
                      (avc.id IS NOT NULL) AS is_current_avatar
               FROM chat_attachments ca
               LEFT JOIN users u ON u.id = ca.uploader_id
               LEFT JOIN chat_messages m ON m.id = ca.message_id
               LEFT JOIN chat_conversations c ON c.id = m.conversation_id
               LEFT JOIN chat_conversations avc ON avc.avatar = ca.path
               WHERE $3::bigint IS NULL OR m.conversation_id = $3 OR avc.id = $3
               ORDER BY ca.id DESC LIMIT $1 OFFSET $2"#,
        )
        .bind(pager.per_page)
        .bind(pager.offset)
        .bind(q.conversation_id)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("chat_attachments", &rows);
        ctx.insert("pager", &pager);
        ctx.insert("conversation_id", &q.conversation_id);
    } else if tab == "avatar" {
        let (total,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM users WHERE avatar <> ''").fetch_one(&state.pool).await?;
        let pager = paginate(q.page.unwrap_or(1), total, ADMIN_PER_PAGE);
        let rows = sqlx::query_as::<_, AvatarItem>(
            r#"SELECT id, username, nickname, avatar, (deleted_at IS NOT NULL) AS withdrawing
               FROM users WHERE avatar <> '' ORDER BY id DESC LIMIT $1 OFFSET $2"#,
        )
        .bind(pager.per_page)
        .bind(pager.offset)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("avatars", &rows);
        ctx.insert("pager", &pager);
    } else {
        let (total,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM editor_images").fetch_one(&state.pool).await?;
        let pager = paginate(q.page.unwrap_or(1), total, ADMIN_PER_PAGE);
        // 사용처는 본문 LIKE로 1건만 찾는다(진실의 원천 = 본문, D-028과 동일 기준).
        let rows = sqlx::query_as::<_, EditorItem>(
            r#"SELECT e.id, e.stored_name, e.created_at, u.nickname AS uploader,
                      (SELECT p.id    FROM posts p WHERE p.content LIKE '%' || e.stored_name || '%' ORDER BY p.id LIMIT 1) AS used_post_id,
                      (SELECT p.title  FROM posts p WHERE p.content LIKE '%' || e.stored_name || '%' ORDER BY p.id LIMIT 1) AS used_post_title
               FROM editor_images e LEFT JOIN users u ON u.id = e.user_id
               ORDER BY e.id DESC LIMIT $1 OFFSET $2"#,
        )
        .bind(pager.per_page)
        .bind(pager.offset)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("images", &rows);
        ctx.insert("pager", &pager);
    }
    Ok(render(&state, "admin/uploads.html", &ctx)?.into_response())
}

/// POST /admin/uploads/editor/{id}/delete — 에디터 이미지 삭제(파일+추적행).
/// 본문 URL은 두고 파일만 지운다 → 폴백 플레이스홀더가 처리(D-069).
pub async fn editor_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT stored_name FROM editor_images WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((stored,)) = row {
        let _ = state.files.delete(&stored).await;
        sqlx::query("DELETE FROM editor_images WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/uploads?tab=editor"))
}

/// POST /admin/uploads/attachment/{id}/delete — 첨부 소프트 삭제(파일만 삭제, 행은 deleted_at).
pub async fn attachment_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT stored_name FROM attachments WHERE id = $1 AND deleted_at IS NULL")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((stored,)) = row {
        let _ = state.files.delete(&stored).await;
        sqlx::query("UPDATE attachments SET deleted_at = now() WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/uploads?tab=attach"))
}

/// POST /admin/uploads/chat/{id}/delete — 채팅 첨부 하드 삭제(파일+행, 모듈 문서 참고).
/// **지금 어느 대화의 아바타로도 걸려 있지 않을 때만** 지운다 — 걸려 있으면 조용히
/// 넘어간다(에러로 막지 않는다, 다른 삭제 버튼들과 같은 관용: 이미 없는 것/못 지우는 것을
/// 다시 눌러도 리다이렉트로 끝난다).
///
/// `chat` 빌드에서만 존재한다 — `chat_attachments` 테이블 자체가 그 빌드에만 있다
/// (`admin::chat_routes()` 의 채팅 신고 큐와 같은 기준). `page()` 의 `tab` 판정과 달리
/// 여기는 URL 로 직접 두드리는 것도 막아야 해서 함수·라우트 등록 둘 다 `cfg` 로 없앤다.
#[cfg(feature = "chat")]
pub async fn chat_attachment_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(String,)> = sqlx::query_as(
        r#"SELECT ca.path FROM chat_attachments ca
           WHERE ca.id = $1 AND NOT EXISTS(
               SELECT 1 FROM chat_conversations cc WHERE cc.avatar = ca.path
           )"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    if let Some((path,)) = row {
        // `chat_attachments.path` 만 `/uploads/` 접두 URL 이다 — `FileStore` 는 그 아래
        // 상대 경로를 받으므로 여기서 떼어 낸다(D-212 가 같은 실수로 발이 걸렸던 자리).
        if let Some(rel) = path.strip_prefix("/uploads/") {
            let _ = state.files.delete(rel).await;
        }
        sqlx::query("DELETE FROM chat_attachments WHERE id = $1").bind(id).execute(&state.pool).await?;
    }
    Ok(Redirect::to("/admin/uploads?tab=chat"))
}

/// POST /admin/uploads/avatar/{user_id}/clear — 프로필 아바타 비우기(파일 삭제 + 컬럼 초기화).
/// 재업로드 시 자동 정리(`profile.rs::avatar_upload`)와 같은 삭제 대상, 다만 여기는
/// 비울 뿐 새 파일을 안 놓는다.
pub async fn avatar_clear(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Boards>,
    Path(user_id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT avatar FROM users WHERE id = $1 AND avatar <> ''")
            .bind(user_id)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((avatar,)) = row {
        let _ = state.files.delete(&avatar).await;
        sqlx::query("UPDATE users SET avatar = '' WHERE id = $1").bind(user_id).execute(&state.pool).await?;
    }
    Ok(Redirect::to("/admin/uploads?tab=avatar"))
}

/// 업로드 파일 관리 라우트 (D-069) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    let r = axum::Router::new()
        .route("/admin/uploads", get(page))
        .route("/admin/uploads/editor/{id}/delete", post(editor_delete))
        .route("/admin/uploads/attachment/{id}/delete", post(attachment_delete))
        .route("/admin/uploads/avatar/{user_id}/clear", post(avatar_clear));
    #[cfg(feature = "chat")]
    let r = r.route("/admin/uploads/chat/{id}/delete", post(chat_attachment_delete));
    r
}
