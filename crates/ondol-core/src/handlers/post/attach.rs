//! 첨부파일 — 다운로드(포인트 차감, D-019) / 삭제.

use super::*;

pub async fn attachment_download(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(att) = attachments::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let ui = crate::handlers::ui_lang(&state, &session).await;
    // 소프트 삭제된 첨부(D-069): 물리 파일이 없으므로 410으로 안내(500 방지).
    if att.deleted_at.is_some() {
        return Ok((axum::http::StatusCode::GONE, crate::i18n::translate(&ui, "attach.err.deleted")).into_response());
    }
    let user = current_user(&state.db, &session).await?;
    let Some(post) = fetch_detail(&state, att.post_id, &ui).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(board) = load_board(&state, post.board_id, &user).await? else {
        return Ok(Redirect::to("/").into_response());
    };

    let privileged = is_board_admin(&user, &board)
        || (post.user_id.is_some() && user.as_ref().map(|u| u.id) == post.user_id);

    // 다운로드 레벨 (D-019)
    if !privileged && level_of(&user) < board.download_level {
        return Ok((
            axum::http::StatusCode::FORBIDDEN,
            crate::i18n::translate(&ui, "attach.err.level").replace("{level}", &board.download_level.to_string()),
        )
            .into_response());
    }

    // 다운로드 포인트 차감 (D-019): 작성자/관리자는 무료, 같은 세션 재다운로드는 중복 차감 없음
    if !privileged && board.point_download > 0 {
        let Some(u) = &user else {
            return Ok(Redirect::to("/login").into_response());
        };
        let mut downloaded: Vec<i64> = session.get("downloaded_atts").await?.unwrap_or_default();
        if !downloaded.contains(&att.id) {
            // 잔액 확인과 차감을 한 문장으로 (D-152) — 나눠 두면 동시 다운로드 2건이
            // 같은 잔액을 보고 둘 다 통과해 **잔액이 음수가 된 채 파일은 둘 다 나간다**.
            let paid = points::spend(
                &state.db,
                u.id,
                board.point_download,
                &format!("pt.attach_download\u{1f}{}", att.filename),
            )
            .await?;
            if !paid {
                let have = users::Entity::find_by_id(u.id)
                    .one(&state.db)
                    .await?
                    .map(|m| m.point)
                    .unwrap_or(0);
                return Ok((
                    axum::http::StatusCode::FORBIDDEN,
                    crate::i18n::translate(&ui, "attach.err.points")
                        .replace("{need}", &board.point_download.to_string())
                        .replace("{have}", &have.to_string()),
                )
                    .into_response());
            }
            downloaded.push(att.id);
            if downloaded.len() > 500 {
                downloaded.remove(0);
            }
            session.insert("downloaded_atts", &downloaded).await?;
        }
    }

    let data = state.files.read(&att.stored_name).await?;
    let encoded = utf8_percent_encode(&att.filename, NON_ALPHANUMERIC).to_string();
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename*=UTF-8''{}", encoded),
            ),
        ],
        data,
    )
        .into_response())
}

pub async fn attachment_delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(back): Query<super::write::EditBack>,
) -> Result<Redirect> {
    let Some(att) = attachments::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    // 글 소유자 또는 관리자만 삭제 가능
    let Some((post, _)) = owned_post(&state, &session, att.post_id).await? else {
        return Ok(Redirect::to(&format!("/post/{}", att.post_id)));
    };
    let _ = state.files.delete(&att.stored_name).await;
    attachments::Entity::delete_by_id(att.id).exec(&state.db).await?;
    Ok(Redirect::to(&super::write::edit_paths(&back.back, post.id).1))
}

// ----- 추천/비추천 (D-020) -----
