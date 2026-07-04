//! 글 상호작용 — 추천/비추천·스크랩·신고·이동·복사.

use super::*;

#[derive(Deserialize)]
pub struct VoteForm {
    pub value: i64,
}

pub async fn vote(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<VoteForm>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let value = if form.value >= 0 { 1 } else { -1 };
    let Some(post) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    // 본인 글, 중복 투표 불가
    if post.user_id == Some(u.id) {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    }
    let already = post_votes::Entity::find()
        .filter(post_votes::Column::PostId.eq(id))
        .filter(post_votes::Column::UserId.eq(u.id))
        .one(&state.db)
        .await?;

    let inc = |col: posts::Column| {
        posts::Entity::update_many()
            .col_expr(col, Expr::col(col).add(1))
            .filter(posts::Column::Id.eq(id))
    };
    let dec = |col: posts::Column| {
        posts::Entity::update_many()
            .col_expr(col, Expr::col(col).sub(1))
            .filter(posts::Column::Id.eq(id))
    };
    let col_of = |v: i64| if v > 0 { posts::Column::Likes } else { posts::Column::Dislikes };

    match already {
        // 첫 투표
        None => {
            post_votes::ActiveModel {
                post_id: Set(id),
                user_id: Set(u.id),
                value: Set(value),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
            inc(col_of(value)).exec(&state.db).await?;
        }
        // 같은 버튼 다시 누름 → 투표 취소
        Some(v) if v.value == value => {
            post_votes::Entity::delete_by_id(v.id).exec(&state.db).await?;
            dec(col_of(value)).exec(&state.db).await?;
        }
        // 다른 버튼 누름 → 추천↔비추천 변경
        Some(v) => {
            let old = v.value;
            let mut am: post_votes::ActiveModel = v.into();
            am.value = Set(value);
            am.update(&state.db).await?;
            dec(col_of(old)).exec(&state.db).await?;
            inc(col_of(value)).exec(&state.db).await?;
        }
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

// ----- 스크랩 (D-020): 토글 방식 -----

pub async fn scrap_toggle(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    if posts::Entity::find_by_id(id).one(&state.db).await?.is_none() {
        return Ok(Redirect::to("/"));
    }
    let existing = scraps::Entity::find()
        .filter(scraps::Column::PostId.eq(id))
        .filter(scraps::Column::UserId.eq(u.id))
        .one(&state.db)
        .await?;
    match existing {
        Some(s) => {
            scraps::Entity::delete_by_id(s.id).exec(&state.db).await?;
        }
        None => {
            scraps::ActiveModel {
                user_id: Set(u.id),
                post_id: Set(id),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

#[derive(Deserialize)]
pub struct ReportForm {
    pub reason: String,
}

pub async fn report_post(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<ReportForm>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let reason = form.reason.trim();
    if !reason.is_empty() && posts::Entity::find_by_id(id).one(&state.db).await?.is_some() {
        reports::ActiveModel {
            reporter_id: Set(u.id),
            post_id: Set(Some(id)),
            comment_id: Set(None),
            reason: Set(reason.to_string()),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

pub async fn report_comment(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<ReportForm>,
) -> Result<Redirect> {
    let Some(u) = current_user(&state.db, &session).await? else {
        return Ok(Redirect::to("/login"));
    };
    let reason = form.reason.trim();
    let Some(comment) = crate::entities::comments::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    if !reason.is_empty() {
        reports::ActiveModel {
            reporter_id: Set(u.id),
            post_id: Set(None),
            comment_id: Set(Some(id)),
            reason: Set(reason.to_string()),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to(&format!("/post/{}#comments", comment.post_id)))
}

// ----- 비회원 글 비밀번호 삭제 (D-021) -----

#[derive(Deserialize)]
pub struct MoveForm {
    pub board_id: i64,
}

pub async fn move_post(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<MoveForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(post) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(board) = boards::Entity::find_by_id(post.board_id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    if !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    }
    let Some(target) = boards::Entity::find_by_id(form.board_id).one(&state.db).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    };
    if target.id != board.id {
        // 스레드(원글+답변글) 전체 이동, 카테고리는 초기화 (게시판마다 다르므로)
        let root = post.reply_root.unwrap_or(post.id);
        sqlx::query(
            "UPDATE posts SET board_id = $1, category = '' WHERE id = $2 OR reply_root = $2",
        )
        .bind(target.id)
        .bind(root)
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/post/{}", id)))
}

// ----- 임시저장 초안함 (D-023) -----

pub async fn copy_post(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<MoveForm>,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(post) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    let Some(board) = boards::Entity::find_by_id(post.board_id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    if !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    }
    let Some(target) = boards::Entity::find_by_id(form.board_id).one(&state.db).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    };

    let copied = posts::ActiveModel {
        board_id: Set(target.id),
        user_id: Set(post.user_id),
        guest_name: Set(post.guest_name.clone()),
        guest_password: Set(post.guest_password.clone()),
        title: Set(post.title.clone()),
        content: Set(post.content.clone()),
        category: Set(String::new()),
        is_secret: Set(post.is_secret),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;

    // 첨부파일: 물리 파일을 새 이름으로 복사 (원본/사본이 독립적으로 삭제 가능)
    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(post.id))
        .all(&state.db)
        .await?;
    // 사본은 대상 게시판 폴더로 (D-065): uploads/<target.slug>/attach/.
    let attach_dir = format!("{}/attach", target.slug);
    for f in &files {
        // stored_name이 ".../uuid.ext" 형태이므로 확장자는 마지막 '.' 뒤만 취한다
        let ext = f.stored_name.rsplit('.').next().unwrap_or("");
        let new_name = if ext.is_empty() || ext.contains('/') || ext == f.stored_name {
            format!("{attach_dir}/{}", Uuid::new_v4())
        } else {
            format!("{attach_dir}/{}.{}", Uuid::new_v4(), ext)
        };
        if state.files.copy(&f.stored_name, &new_name).await.is_ok() {
            attachments::ActiveModel {
                post_id: Set(copied.id),
                filename: Set(f.filename.clone()),
                stored_name: Set(new_name),
                size: Set(f.size),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(Redirect::to(&format!("/post/{}", copied.id)))
}
