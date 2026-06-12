use std::collections::HashSet;

use axum::extract::{Path, State};
use axum::response::Redirect;
use axum::Form;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::{current_user, is_board_admin};
use crate::entities::{boards, comments, notifications, posts, users};
use crate::error::Result;
use crate::security::verify_captcha;
use crate::{points, AppState};

use super::{check_write_interval, find_banned_word, mark_write, setting_value};

const MAX_DEPTH: i64 = 8;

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
    /// 비밀댓글 (D-022)
    #[serde(default)]
    pub is_secret: Option<String>,
}

async fn notify(
    state: &AppState,
    recipients: &HashSet<i64>,
    message: &str,
    post_id: i64,
) -> Result<()> {
    for &uid in recipients {
        notifications::ActiveModel {
            user_id: Set(uid),
            message: Set(message.to_string()),
            post_id: Set(Some(post_id)),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(())
}

pub async fn create(
    State(state): State<AppState>,
    session: Session,
    Path(post_id): Path<i64>,
    Form(form): Form<CommentForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let back = |key: &str| Redirect::to(&format!("/post/{}?cerror={}#comment-form", post_id, key));

    let content = form.content.trim();
    if content.is_empty() {
        return Ok(Redirect::to(&format!("/post/{}", post_id)));
    }
    let Some(post) = posts::Entity::find_by_id(post_id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(board) = boards::Entity::find_by_id(post.board_id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };

    // 권한 (D-019/D-021): 비회원은 comment_level 1 게시판 + 캡차, 회원은 레벨 검사
    match &user {
        None => {
            if board.comment_level > 1 {
                return Ok(Redirect::to("/login"));
            }
            if !verify_captcha(&session, &form.captcha).await? {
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
    // 도배 방지 (관리자 제외, D-021)
    let is_admin_user = user.as_ref().map(|u| u.is_admin).unwrap_or(false);
    if !is_admin_user && !check_write_interval(&state, &session).await? {
        return Ok(back("interval"));
    }
    // 금지어 (D-021)
    let banned = setting_value(&state, "banned_words", "").await?;
    if find_banned_word(&banned, &[content]).is_some() {
        return Ok(back("banned"));
    }

    // 대댓글: 부모는 같은 글의 댓글이어야 하며, 깊이는 부모+1 (상한 MAX_DEPTH)
    let parent = match form.parent_id.parse::<i64>() {
        Ok(pid) => comments::Entity::find_by_id(pid)
            .one(&state.db)
            .await?
            .filter(|p| p.post_id == post_id),
        Err(_) => None,
    };
    let (parent_id, depth, parent_author) = match &parent {
        Some(p) => (Some(p.id), (p.depth + 1).min(MAX_DEPTH), p.user_id),
        None => (None, 0, None),
    };

    let guest_pw = if user.is_none() {
        bcrypt::hash(&form.guest_password, bcrypt::DEFAULT_COST)?
    } else {
        String::new()
    };
    comments::ActiveModel {
        post_id: Set(post_id),
        user_id: Set(user.as_ref().map(|u| u.id)),
        guest_name: Set(if user.is_none() { form.guest_name.trim().to_string() } else { String::new() }),
        guest_password: Set(guest_pw),
        content: Set(content.to_string()),
        parent_id: Set(parent_id),
        depth: Set(depth),
        is_secret: Set(form.is_secret.is_some()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;

    if let Some(u) = &user {
        points::give(&state.db, u.id, board.point_comment, "댓글 작성").await?;
    }
    mark_write(&session).await?;

    // 알림 (D-011): 글 작성자(회원) + 부모 댓글 작성자(회원) + 관리자 (본인 제외, 중복 제거)
    let mut recipients: HashSet<i64> = HashSet::new();
    if let Some(author) = post.user_id {
        recipients.insert(author);
    }
    if let Some(pa) = parent_author {
        recipients.insert(pa);
    }
    let admins = users::Entity::find()
        .filter(users::Column::IsAdmin.eq(true))
        .all(&state.db)
        .await?;
    for a in admins {
        recipients.insert(a.id);
    }
    if let Some(u) = &user {
        recipients.remove(&u.id);
    }

    let writer_name = user
        .as_ref()
        .map(|u| u.nickname.clone())
        .unwrap_or_else(|| format!("{} (손님)", form.guest_name.trim()));
    let title_short: String = post.title.chars().take(30).collect();
    let message = if parent.is_some() {
        format!("{}님이 '{}' 글의 회원님 댓글에 답글을 남겼습니다.", writer_name, title_short)
    } else {
        format!("{}님이 '{}' 글에 댓글을 남겼습니다.", writer_name, title_short)
    };
    notify(&state, &recipients, &message, post_id).await?;

    Ok(Redirect::to(&format!("/post/{}#comments", post_id)))
}

pub async fn delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = &user else {
        return Ok(Redirect::to("/login"));
    };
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
        // 하위 답글은 FK ON DELETE CASCADE로 함께 삭제된다
        comments::Entity::delete_by_id(id).exec(&state.db).await?;
        if let Some(author_id) = comment.user_id {
            points::give(&state.db, author_id, -board.point_comment, "댓글 삭제 회수").await?;
        }
    }
    Ok(Redirect::to(&format!("/post/{}#comments", comment.post_id)))
}

// ----- 댓글 좋아요 (D-022): 1인 1회, 본인 댓글 불가 -----

pub async fn like(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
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
