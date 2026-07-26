use axum::extract::{Path, State};
use axum::response::Redirect;
use axum::Form;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter};
use serde::Deserialize;
use tower_sessions::Session;

use crate::application::write_comment::{CommentRequest, WriteCommentService};
use crate::auth::{current_user, is_board_admin};
use crate::domain::comment::{CommentAuthor, CommentError};
use crate::entities::{boards, comments, posts};
use crate::error::Result;
use crate::handlers::guard;
use crate::infrastructure::comment_repository::SeaOrmCommentRepository;
use crate::security::captcha_verify;
use crate::{points, AppState};

use super::{check_write_interval, find_banned_word, mark_write, setting_value};

#[derive(Deserialize)]
pub struct CommentForm {
    pub content: String,
    /// 대댓글이면 부모 댓글 id (빈 문자열이면 최상위 댓글)
    #[serde(default)]
    pub parent_id: String,
    // 비회원 댓글 (D-021)
    #[serde(default)]
    pub guest_name: String,
    #[serde(default)]
    pub guest_password: String,
    #[serde(default)]
    pub captcha: String,
    /// Turnstile 위젯 토큰 (D-091)
    #[serde(rename = "cf-turnstile-response", default)]
    pub turnstile: String,
    /// 비밀댓글 (D-022)
    #[serde(default)]
    pub is_secret: Option<String>,
}

pub async fn create(
    State(state): State<AppState>,
    session: Session,
    Path(post_id): Path<i64>,
    Form(form): Form<CommentForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let back = |key: &str| Redirect::to(&format!("/post/{}?cerror={}#comment-form", post_id, key));

    if form.content.trim().is_empty() {
        return Ok(Redirect::to(&format!("/post/{}", post_id)));
    }
    let Some(post) = posts::Entity::find_by_id(post_id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(board) = boards::Entity::find_by_id(post.board_id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };

    // ── 횡단 정책(인증/스팸)은 컨트롤러가 거른다 ──
    // 권한 (D-019/D-021): 비회원은 comment_level 1 게시판 + 캡차, 회원은 레벨 검사
    match &user {
        None => {
            if board.comment_level > 1 {
                return Ok(Redirect::to("/login"));
            }
            if !captcha_verify(&state, &session, &form.captcha, &form.turnstile).await? {
                return Ok(back("captcha"));
            }
            if form.guest_name.trim().is_empty() || form.guest_password.len() < 4 {
                return Ok(back("guest"));
            }
        }
        Some(u) => {
            if u.level < board.comment_level && !is_board_admin(&user, &board) {
                return Ok(Redirect::to(&format!("/post/{}", post_id)));
            }
        }
    }
    let is_admin_user = user.as_ref().map(|u| u.is_admin).unwrap_or(false);
    if !is_admin_user && !check_write_interval(&state, &session).await? {
        return Ok(back("interval"));
    }
    let banned = setting_value(&state, "banned_words", "").await?;
    if find_banned_word(&banned, &[form.content.trim()]).is_some() {
        return Ok(back("banned"));
    }

    // 작성자(도메인) 구성 — 비회원 비밀번호는 인프라 직전에 해시
    let (author, writer_display) = match &user {
        Some(u) => (CommentAuthor::Member { id: u.id }, u.nickname.clone()),
        None => (
            CommentAuthor::Guest {
                name: form.guest_name.trim().to_string(),
                password_hash: crate::pwhash::hash(&form.guest_password).await?,
            },
            format!("{}{}", form.guest_name.trim(), crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "common.guest_suffix")),
        ),
    };

    // ── 유스케이스 위임 (DDD, D-036): 깊이/알림 수신자 계산은 도메인, 저장·포인트·알림은 리포지토리 ──
    let service = WriteCommentService::new(SeaOrmCommentRepository::new(state.db.clone()));
    let request = CommentRequest {
        post_id,
        post_author: post.user_id,
        post_title: post.title.clone(),
        point_comment: board.point_comment,
        author,
        writer_display,
        parent_id_raw: form.parent_id.clone(),
        is_secret: form.is_secret.is_some(),
        content: form.content.clone(),
    };
    match service.create(request).await? {
        Ok(comment_id) => {
            mark_write(&session).await?;
            // 자동 등업 평가 (D-058) — 회원 댓글로 포인트/댓글수가 올랐으니 점검. best-effort.
            if let Some(u) = &user {
                if let Err(e) = crate::application::promote_member::evaluate(&state, u.id).await {
                    tracing::warn!("[promotion] 평가 실패(user {}): {}", u.id, e.message);
                }
            }
            // AI 스팸 판정 (D-136) — 글과 동일. 'classify_method' 설정 시에만, 기록만/차단 없음. best-effort.
            {
                let st = state.clone();
                let author_id = user.as_ref().map(|u| u.id);
                let guest_name = if user.is_none() {
                    form.guest_name.trim().to_string()
                } else {
                    String::new()
                };
                let (board_id, content) = (board.id, form.content.clone());
                tokio::spawn(async move {
                    crate::moderation::classify_and_record(
                        &st, "comment", comment_id, Some(board_id), author_id, &guest_name, "",
                        &content,
                    )
                    .await;
                });
            }
            Ok(Redirect::to(&format!("/post/{}#comments", post_id)))
        }
        Err(CommentError::EmptyContent) => Ok(Redirect::to(&format!("/post/{}", post_id))),
    }
}

pub async fn delete(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(u): guard::Member,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = Some(u.clone());
    let Some(comment) = comments::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    // 삭제 권한: 본인(회원), 전체 관리자, 게시판 부관리자 (D-019). 비회원 댓글은 관리자만
    let board = match posts::Entity::find_by_id(comment.post_id).one(&state.db).await? {
        Some(post) => boards::Entity::find_by_id(post.board_id).one(&state.db).await?,
        None => None,
    };
    let Some(board) = board else {
        return Ok(Redirect::to("/"));
    };
    if comment.user_id == Some(u.id) || is_board_admin(&user, &board) {
        // ML 라벨 보존(D-136): 삭제 직전 스냅샷. 본인 삭제는 author_delete, 관리자 삭제는 admin_delete.
        let is_author = comment.user_id == Some(u.id);
        crate::moderation::record(
            &state.db,
            "comment",
            comment.id,
            crate::moderation::delete_action(is_author),
            Some(u.id),
            Some(board.id),
            comment.user_id,
            &comment.guest_name,
            "",
            &comment.content,
            "",
        )
        .await;
        // 하위 답글은 FK ON DELETE CASCADE로 함께 삭제된다
        comments::Entity::delete_by_id(id).exec(&state.db).await?;
        if let Some(author_id) = comment.user_id {
            // 회수는 **그때 준 만큼**(스냅샷) — 현재 설정으로 회수하면 관리자가 요율을 바꾼 뒤
            // 예전 댓글을 지울 때 준 적 없는 포인트가 빠져나간다 (D-152).
            points::give(&state.db, author_id, -comment.points_earned, "pt.comment_delete").await?;
        }
    }
    Ok(Redirect::to(&format!("/post/{}#comments", comment.post_id)))
}

// ----- 댓글 좋아요 (D-022): 1인 1회, 본인 댓글 불가 -----

pub async fn like(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(u): guard::Member,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(comment) = comments::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    if comment.user_id == Some(u.id) {
        return Ok(Redirect::to(&format!("/post/{}#comment-{}", comment.post_id, id)));
    }
    let already = crate::entities::comment_votes::Entity::find()
        .filter(crate::entities::comment_votes::Column::CommentId.eq(id))
        .filter(crate::entities::comment_votes::Column::UserId.eq(u.id))
        .one(&state.db)
        .await?;
    if already.is_none() {
        crate::entities::comment_votes::ActiveModel {
            comment_id: Set(id),
            user_id: Set(u.id),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
        comments::Entity::update_many()
            .col_expr(
                comments::Column::Likes,
                sea_orm::sea_query::Expr::col(comments::Column::Likes).add(1),
            )
            .filter(comments::Column::Id.eq(id))
            .exec(&state.db)
            .await?;
    }
    Ok(Redirect::to(&format!("/post/{}#comment-{}", comment.post_id, id)))
}

/// 댓글 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::post;
    axum::Router::new()
        .route("/post/{id}/comment", post(create))
        .route("/comment/{id}/delete", post(delete))
        .route("/comment/{id}/like", post(like))
}
