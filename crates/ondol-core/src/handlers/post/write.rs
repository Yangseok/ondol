//! 글 작성·수정·삭제 — 멀티파트 파싱, 검증(캡차·금지어·간격), 유스케이스 위임 (D-036).

use super::*;

/// 수정 폼이 어디서 왔나 (D-293) — `?back=admin` 이면 관리자 수정 화면에서 온 것이다.
#[derive(Deserialize, Default)]
pub struct EditBack {
    #[serde(default)]
    pub back: String,
}

/// 수정 뒤 갈 곳 (순수, D-293): (저장 성공, 수정 폼). 관리자 화면에서 왔으면 관리자 안에 머문다.
/// 모르는 `back` 값은 공개 화면으로 — 주소창 값을 경로로 쓰지 않는다.
pub fn edit_paths(back: &str, id: i64) -> (String, String) {
    if back == "admin" {
        (format!("/admin/posts/{id}?saved=1"), format!("/admin/posts/{id}/edit"))
    } else {
        (format!("/post/{id}"), format!("/post/{id}/edit"))
    }
}

#[derive(Deserialize)]
pub struct FormParams {
    pub error: Option<String>,
    /// 답변글 대상 원글 id (D-022)
    pub reply_to: Option<i64>,
}

/// 멀티파트 글 폼 (제목/내용/카테고리/비밀글/비회원 정보 + 첨부파일). 공지는 여기 없다 —
/// `/admin/posts` 만 바꾼다 (D-287).
struct PostInput {
    title: String,
    content: String,
    category: String,
    is_secret: bool,
    guest_name: String,
    guest_password: String,
    captcha: String,
    turnstile: String,
    reply_to: String,
    save_draft: bool,
    // 블로그 스킨 (D-037)
    summary: String,
    cover_image: String,
    tags: String,
    /// 폼에 태그·표지 칸이 **있었는가** (D-293). 그 칸은 블로그형 스킨에서만 그려지므로, 칸이 없던
    /// 수정 요청은 기존 값을 지우지 말고 그대로 둬야 한다 — 예전에는 빈 값으로 덮어써 태그가 사라졌다.
    sent_tags: bool,
    sent_cover: bool,
    files: Vec<(String, Bytes)>,
}

/// 폼에 없던 칸은 기존 값을 유지한다 (순수, D-293).
pub fn keep_unsent(sent: bool, sent_value: &str, existing: &str) -> String {
    if sent { sent_value.to_string() } else { existing.to_string() }
}

async fn parse_post_multipart(mut multipart: Multipart) -> Result<PostInput> {
    let mut input = PostInput {
        title: String::new(),
        content: String::new(),
        category: String::new(),
        is_secret: false,
        guest_name: String::new(),
        guest_password: String::new(),
        captcha: String::new(),
        turnstile: String::new(),
        reply_to: String::new(),
        save_draft: false,
        summary: String::new(),
        cover_image: String::new(),
        sent_tags: false,
        sent_cover: false,
        tags: String::new(),
        files: Vec::new(),
    };
    while let Some(field) = multipart.next_field().await.map_err(anyhow::Error::from)? {
        match field.name().unwrap_or("") {
            "title" => input.title = field.text().await.map_err(anyhow::Error::from)?,
            "content" => input.content = field.text().await.map_err(anyhow::Error::from)?,
            "category" => input.category = field.text().await.map_err(anyhow::Error::from)?,
            "is_secret" => input.is_secret = true,
            "guest_name" => input.guest_name = field.text().await.map_err(anyhow::Error::from)?,
            "guest_password" => input.guest_password = field.text().await.map_err(anyhow::Error::from)?,
            "captcha" => input.captcha = field.text().await.map_err(anyhow::Error::from)?,
            "cf-turnstile-response" => {
                input.turnstile = field.text().await.map_err(anyhow::Error::from)?
            }
            "reply_to" => input.reply_to = field.text().await.map_err(anyhow::Error::from)?,
            "save_draft" => input.save_draft = true,
            "summary" => input.summary = field.text().await.map_err(anyhow::Error::from)?,
            "cover_image" => {
                input.sent_cover = true;
                input.cover_image = field.text().await.map_err(anyhow::Error::from)?
            }
            "tags" => {
                input.sent_tags = true;
                input.tags = field.text().await.map_err(anyhow::Error::from)?
            }
            "files" => {
                let filename = field.file_name().unwrap_or("").to_string();
                if !filename.is_empty() {
                    let data = field.bytes().await.map_err(anyhow::Error::from)?;
                    if !data.is_empty() {
                        input.files.push((filename, data));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(input)
}

async fn save_attachments(
    state: &AppState,
    post_id: i64,
    board_slug: &str,
    files: &[(String, Bytes)],
) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    // 게시판별 하위 폴더 (D-065): uploads/<slug>/attach/. slug는 [a-z0-9-_]·불변이라 안전.
    // stored_name에 상대경로로 저장되므로 과거 루트/attach/에 저장된 파일도 그대로 호환된다.
    let dir = format!("{board_slug}/attach");
    for (filename, data) in files {
        // 실행 가능 확장자 거부 (D-142) — `/uploads` 는 확장자로 Content-Type 이 정해지므로
        // `.html`/`.svg` 등은 **우리 출처에서 실행되는 문서**가 된다(Stored XSS).
        // 조용히 건너뛰지 않고 남긴다 — 사용자는 첨부가 빠진 이유를 알 수 있어야 한다.
        if crate::media::is_dangerous_upload_ext(filename) {
            tracing::warn!(post = post_id, file = %filename, "실행 가능 확장자 첨부 거부");
            continue;
        }
        // 서버측 이미지 정규화 백스톱 (D-099): 큰 래스터 이미지는 긴 변 2048px로 축소 + JPEG 재인코딩.
        // 클라이언트(Canvas)가 대개 먼저 줄이지만 JS 미동작·원본 첨부를 위한 안전망. CPU 바운드라 blocking 풀.
        let normalized: Option<Vec<u8>> = if crate::media::is_raster(filename) {
            let raw = data.clone();
            tokio::task::spawn_blocking(move || crate::media::shrink_to_jpeg(&raw))
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        // 재인코딩됐으면 JPEG이므로 확장자·표시명을 .jpg로 맞춘다.
        let (store_bytes, ext, display_name): (&[u8], String, String) = match &normalized {
            Some(jpeg) => {
                let stem = filename.rsplit_once('.').map(|(s, _)| s).unwrap_or(filename);
                (jpeg.as_slice(), "jpg".to_string(), format!("{stem}.jpg"))
            }
            None => {
                let ext: String = filename
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .take(8)
                    .collect::<String>()
                    .to_lowercase();
                (data.as_ref(), ext, filename.clone())
            }
        };
        let stored = if ext.is_empty() {
            format!("{dir}/{}", Uuid::new_v4())
        } else {
            format!("{dir}/{}.{}", Uuid::new_v4(), ext)
        };
        state.files.save(&stored, store_bytes).await?;
        attachments::ActiveModel {
            post_id: Set(post_id),
            filename: Set(display_name),
            stored_name: Set(stored),
            size: Set(store_bytes.len() as i64),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(())
}

/// `?error=`/`?cerror=` 키 → 사용자 안내 문구 (i18n 카탈로그 `post.err.*`, D-093)
pub(super) fn form_error_message(lang: &str, key: &str, max_upload_mb: usize) -> Option<String> {
    let catalog_key = match key {
        "upload" | "captcha" | "guest" | "interval" | "banned" | "throttled" => {
            format!("post.err.{key}")
        }
        _ => return None,
    };
    Some(crate::i18n::translate(lang, &catalog_key).replace("{mb}", &max_upload_mb.to_string()))
}

pub async fn write_form(
    State(state): State<AppState>,
    session: Session,
    Path(slug): Path<String>,
    Query(params): Query<FormParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(board) = find_board(&state, &slug, &user).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    // 비회원은 write_level이 1인 게시판만 (D-021), 회원은 레벨 검사 (D-019)
    if user.is_none() && board.write_level > 1 {
        return Ok(Redirect::to("/login").into_response());
    }
    if user.is_some() && level_of(&user) < board.write_level {
        return Ok(Redirect::to(&format!("/board/{}", slug)).into_response());
    }

    let mut ctx = page_context(&state, &session, &user).await?;
    let lang = super::super::ui_lang(&state, &session).await;
    let mut board = board;
    super::super::localize::localize_board(&state.pool, &mut board, &lang).await?;
    ctx.insert("board", &board);
    ctx.insert("categories", &super::super::localize::categories(&state.pool, &board, &lang).await?);
    ctx.insert("mode", "write");
    if user.is_none() {
        ctx.insert("captcha", &captcha_challenge(&state, &session).await?);
    }
    // 답변글 (D-022): 같은 게시판의 원글에만
    if let Some(rid) = params.reply_to {
        if let Some(parent) = posts::Entity::find_by_id(rid)
            .one(&state.db)
            .await?
            .filter(|p| p.board_id == board.id)
        {
            ctx.insert("reply_to", &parent.id);
            ctx.insert("reply_title", &format!("Re: {}", parent.title));
        }
    }
    let ui = super::super::ui_lang(&state, &session).await;
    if let Some(msg) = params.error.as_deref().and_then(|k| form_error_message(&ui, k, state.config.max_upload_mb)) {
        ctx.insert("error", &msg);
    }
    Ok(render(&state, "post_form.html", &ctx)?.into_response())
}

pub async fn write(
    State(state): State<AppState>,
    session: Session,
    Path(slug): Path<String>,
    multipart: Multipart,
) -> Result<Redirect> {
    let user = current_user(&state.db, &session).await?;
    let Some(board) = find_board(&state, &slug, &user).await? else {
        return Ok(Redirect::to("/"));
    };
    if user.is_none() && board.write_level > 1 {
        return Ok(Redirect::to("/login"));
    }
    if user.is_some() && level_of(&user) < board.write_level {
        return Ok(Redirect::to(&format!("/board/{}", slug)));
    }
    let back = |key: &str| Redirect::to(&format!("/board/{}/write?error={}", slug, key));

    // 파싱 실패(업로드 총 용량 초과 등)는 500 대신 작성 폼으로 되돌린다
    let Ok(input) = parse_post_multipart(multipart).await else {
        return Ok(back("upload"));
    };
    // 백스톱(D-098): Content-Length 없는 요청 등 전역 가드를 우회한 초과분을 그레이스풀 처리.
    if input.files.iter().map(|(_, d)| d.len()).sum::<usize>() > state.config.max_body_bytes() {
        return Ok(back("upload"));
    }

    // 비회원: 캡차 + 이름/비밀번호 필수 (D-021)
    if user.is_none() {
        if !captcha_verify(&state, &session, &input.captcha, &input.turnstile).await? {
            return Ok(back("captcha"));
        }
        if input.guest_name.trim().is_empty() || input.guest_password.len() < 4 {
            return Ok(back("guest"));
        }
    }
    // 도배 방지 (관리자 제외, D-021)
    let is_admin_user = user.as_ref().map(|u| u.is_admin).unwrap_or(false);
    if !is_admin_user && !check_write_interval(&state, &session).await? {
        return Ok(back("interval"));
    }

    let title = input.title.trim().to_string();
    let content = sanitize_html(input.content.trim());
    if title.is_empty() || content.is_empty() {
        return Ok(Redirect::to(&format!("/board/{}/write", slug)));
    }
    // 금지어 (D-021)
    let banned = setting_value(&state, "banned_words", "").await?;
    if find_banned_word(&banned, &[&title, &content]).is_some() {
        return Ok(back("banned"));
    }

    // 작성자(도메인) 구성 — 비회원 비밀번호는 인프라 직전에 해시
    let (author, writer_display) = match &user {
        Some(u) => (PostAuthor::Member { id: u.id }, u.nickname.clone()),
        None => (
            PostAuthor::Guest {
                name: input.guest_name.trim().to_string(),
                password_hash: crate::pwhash::hash(&input.guest_password).await?,
            },
            format!("{}{}", input.guest_name.trim(), crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "common.guest_suffix")),
        ),
    };

    // ── 유스케이스 위임 (DDD, D-036): 카테고리/공지/답변스레드/임시저장 규칙은 도메인,
    //    저장·포인트·답변알림은 리포지토리. 첨부 저장과 세션 마킹은 컨트롤러가 한다. ──
    // AI 스팸 판정(D-136 Phase 2)에 쓸 텍스트 — request로 move되기 전에 복제.
    let (classify_title, classify_body) = (title.clone(), content.clone());
    // AI 자동 태깅(D-136 F) — 카테고리 미선택 시 예측값으로 채움(게시판 카테고리에 있을 때만, autotag='on').
    let allowed_cats = board_categories(&board);
    let category = if input.category.trim().is_empty() {
        crate::moderation::suggest_tag(&state, &title, &content, &allowed_cats)
            .await
            .unwrap_or_default()
    } else {
        input.category.clone()
    };
    let service = WritePostService::new(SeaOrmPostRepository::new(state.db.clone()));
    let request = PostRequest {
        board_id: board.id,
        author,
        writer_display,
        title,
        sanitized_content: content,
        category,
        allowed_categories: allowed_cats,
        is_secret: input.is_secret,
        reply_to_raw: input.reply_to.clone(),
        requested_draft: input.save_draft,
        point_write: board.point_write,
        summary: input.summary.clone(),
        cover_image: input.cover_image.clone(),
        tags_raw: input.tags.clone(),
    };
    let outcome = match service.create(request).await? {
        Ok(o) => o,
        Err(_) => return Ok(Redirect::to(&format!("/board/{}/write", slug))),
    };

    save_attachments(&state, outcome.post_id, &board.slug, &input.files).await?;
    // 임시저장 (D-023): 포인트/알림/도배기록 없이 초안함으로
    if outcome.is_draft {
        return Ok(Redirect::to("/drafts"));
    }
    mark_write(&session).await?;
    // 이벤트 발행 (D-066 P3, D-258) — 웹훅(헤드리스 프론트 재검증) + SNS 자동화 규칙 평가. best-effort.
    crate::events::emit_event(
        &state,
        "post.created",
        serde_json::json!({ "id": outcome.post_id, "board": board.slug, "title": input.title }),
    )
    .await;
    // 자동 등업 평가 (D-058) — 회원 글 작성으로 포인트/글수가 올랐으니 점검. best-effort.
    if let Some(u) = &user {
        if let Err(e) = state.promotions().evaluate(u.id).await {
            tracing::warn!("[promotion] 평가 실패(user {}): {}", u.id, e.message);
        }
    }
    // AI 스팸 판정 (D-136 Phase 2) — 'classify' 프리셋 배정 시에만 동작. 기록만(차단·삭제 없음).
    // 저장 흐름을 막지 않도록 detach spawn. 미배정 시 내부에서 즉시 skip(기본 OFF).
    {
        let st = state.clone();
        let author_id = user.as_ref().map(|u| u.id);
        let guest_name = if user.is_none() {
            input.guest_name.trim().to_string()
        } else {
            String::new()
        };
        let (board_id, pid) = (board.id, outcome.post_id);
        tokio::spawn(async move {
            crate::moderation::classify_and_record(
                &st, "post", pid, Some(board_id), author_id, &guest_name,
                &classify_title, &classify_body,
            )
            .await;
        });
    }
    Ok(Redirect::to(&format!("/post/{}", outcome.post_id)))
}

pub async fn edit_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(params): Query<FormParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some((post, board)) = owned_post(&state, &session, id).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)).into_response());
    };
    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(id))
        .order_by_asc(attachments::Column::Id)
        .all(&state.db)
        .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    let lang = super::super::ui_lang(&state, &session).await;
    let mut board = board;
    super::super::localize::localize_board(&state.pool, &mut board, &lang).await?;
    ctx.insert("board", &board);
    ctx.insert("categories", &super::super::localize::categories(&state.pool, &board, &lang).await?);
    ctx.insert("post", &post);
    ctx.insert("attachments", &files);
    ctx.insert("mode", "edit");
    // 블로그 태그 프리필 (D-037)
    let tags: Vec<String> = sqlx::query_scalar("SELECT tag FROM post_tags WHERE post_id = $1 ORDER BY tag")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    ctx.insert("tags_str", &tags.join(", "));
    if params.error.as_deref() == Some("upload") {
        let ui = super::super::ui_lang(&state, &session).await;
        let msg = crate::i18n::translate(&ui, "post.err.upload").replace("{mb}", &state.config.max_upload_mb.to_string());
        ctx.insert("error", &msg);
    }
    Ok(render(&state, "post_form.html", &ctx)?.into_response())
}

pub async fn edit(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(back): Query<EditBack>,
    multipart: Multipart,
) -> Result<Redirect> {
    let (done_path, form_path) = edit_paths(&back.back, id);
    let Some((post, board)) = owned_post(&state, &session, id).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    };
    let Ok(input) = parse_post_multipart(multipart).await else {
        return Ok(Redirect::to(&format!("{form_path}?error=upload")));
    };
    if input.files.iter().map(|(_, d)| d.len()).sum::<usize>() > state.config.max_body_bytes() {
        return Ok(Redirect::to(&format!("{form_path}?error=upload")));
    }
    let content = sanitize_html(input.content.trim());
    // 폼에 없던 태그·표지는 기존 값 그대로 (D-293)
    let existing_tags: Vec<String> =
        sqlx::query_scalar("SELECT tag FROM post_tags WHERE post_id = $1 ORDER BY tag")
            .bind(post.id)
            .fetch_all(&state.pool)
            .await?;
    let tags_raw = keep_unsent(input.sent_tags, &input.tags, &existing_tags.join(", "));
    let cover_image = keep_unsent(input.sent_cover, &input.cover_image, &post.cover_image);

    // 재검증·초안발행·포인트는 유스케이스에 위임 (DDD, D-036)
    let service = EditPostService::new(SeaOrmPostRepository::new(state.db.clone()));
    let result = service
        .edit(EditPostRequest {
            post_id: post.id,
            author_id: post.user_id,
            point_write: board.point_write,
            title: input.title.clone(),
            sanitized_content: content,
            category: input.category.clone(),
            allowed_categories: board_categories(&board),
            is_secret: input.is_secret,
            was_draft: post.is_draft,
            requested_save_draft: input.save_draft,
            summary: input.summary.clone(),
            cover_image,
            tags_raw,
        })
        .await?;
    let outcome = match result {
        Ok(o) => o,
        Err(_) => return Ok(Redirect::to(&form_path)),
    };

    save_attachments(&state, post.id, &board.slug, &input.files).await?;
    // 관리자 화면에서 임시저장으로 남긴 글은 내 임시저장함이 아니라 그 글 상세로 돌아간다.
    if outcome.keep_draft && back.back != "admin" {
        return Ok(Redirect::to("/drafts"));
    }
    Ok(Redirect::to(&done_path))
}

pub async fn delete(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let Some((post, board)) = owned_post(&state, &session, id).await? else {
        return Ok(Redirect::to(&format!("/post/{}", id)));
    };
    // 업로드 파일은 디스크에서도 지운다 (DB 행은 삭제 시 CASCADE)
    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(post.id))
        .all(&state.db)
        .await?;
    for f in &files {
        let _ = state.files.delete(&f.stored_name).await;
    }
    // ML 라벨 보존 (D-136/D-155) — 삭제 직전 스냅샷. 이 경로는 본인 글뿐 아니라
    // **전체 관리자·게시판 부관리자가 남의 글을 지울 때**도 쓰인다(`owned_post` 가 허용).
    // 관리자가 지운 글은 스팸 분류의 최고 품질 라벨인데, 여기만 빠져 매일 증발하고 있었다
    // (같은 상황의 댓글 경로는 처음부터 기록하고 있었다 — 대조군).
    let actor = crate::auth::current_user(&state.db, &session).await?;
    let is_author = post.user_id.is_some() && post.user_id == actor.as_ref().map(|u| u.id);
    crate::moderation::record(
        &state.db,
        "post",
        post.id,
        crate::moderation::delete_action(is_author),
        actor.as_ref().map(|u| u.id),
        Some(post.board_id),
        post.user_id,
        "",
        &post.title,
        &post.content,
        "",
    )
    .await;
    // 삭제 + 포인트 회수는 유스케이스에 위임 (DDD, D-036)
    DeletePostService::new(SeaOrmPostRepository::new(state.db.clone()))
        .delete(post.id, post.user_id)
        .await?;
    Ok(Redirect::to(&format!("/board/{}", board.slug)))
}

#[derive(Deserialize)]
pub struct GuestDeleteForm {
    pub password: String,
}

pub async fn guest_delete(
    State(state): State<AppState>,
    session: Session,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<GuestDeleteForm>,
) -> Result<Redirect> {
    let Some(post) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/"));
    };
    // 무차별 대입 완화 (D-152) — 비회원 비밀번호는 최소 4자라 로그인보다 훨씬 약하다.
    // 키는 (IP, 글) — 한 IP가 여러 글을 동시에 두드려도 각각 5회에서 막힌다.
    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let throttle_key = format!("guest-del|{ip}|{id}");
    if state.login_throttle.is_locked(&throttle_key).await {
        return Ok(Redirect::to(&format!("/post/{id}?cerror=throttled")));
    }
    // 회원 글이거나 비밀번호 불일치면 거부
    if post.user_id.is_some()
        || post.guest_password.is_empty()
        || !crate::pwhash::verify(&form.password, &post.guest_password).await
    {
        // 비회원 글이 아닌 경우(비밀번호 자체가 없는 글)는 추측 대상이 아니므로 세지 않는다.
        if post.user_id.is_none() && !post.guest_password.is_empty() {
            state.login_throttle.note_failure(&throttle_key).await;
        }
        return Ok(Redirect::to(&format!("/post/{}", id)));
    }
    state.login_throttle.reset(&throttle_key).await;
    // 돌아갈 게시판 주소를 얻기 위한 조회 — 관리자 전용 게시판(D-246)이면 None이 되어 홈으로 간다.
    let viewer = current_user(&state.db, &session).await?;
    let board = load_board(&state, post.board_id, &viewer).await?;
    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(post.id))
        .all(&state.db)
        .await?;
    for f in &files {
        let _ = state.files.delete(&f.stored_name).await;
    }
    // ML 라벨 보존(D-136): 게스트 본인 삭제 = author_delete(스팸 라벨 아님, 맥락만 보존).
    crate::moderation::record(
        &state.db,
        "post",
        post.id,
        crate::moderation::delete_action(true),
        None,
        Some(post.board_id),
        post.user_id,
        &post.guest_name,
        &post.title,
        &post.content,
        "",
    )
    .await;
    posts::Entity::delete_by_id(post.id).exec(&state.db).await?;
    let _ = session.id(); // 세션 유지
    Ok(Redirect::to(&match board {
        Some(b) => format!("/board/{}", b.slug),
        None => "/".to_string(),
    }))
}

#[cfg(test)]
mod edit_path_tests {
    use super::{edit_paths, keep_unsent};

    #[test]
    fn fields_missing_from_the_form_keep_their_value() {
        assert_eq!(keep_unsent(false, "", "rust, axum"), "rust, axum");
        // 칸이 있었는데 비웠다면 정말로 지운 것이다.
        assert_eq!(keep_unsent(true, "", "rust, axum"), "");
        assert_eq!(keep_unsent(true, "go", "rust"), "go");
    }

    #[test]
    fn admin_edits_return_to_the_admin_detail() {
        assert_eq!(edit_paths("admin", 5), ("/admin/posts/5?saved=1".into(), "/admin/posts/5/edit".into()));
    }

    #[test]
    fn anything_else_stays_on_the_public_side() {
        for back in ["", "https://evil.com", "/admin"] {
            assert_eq!(edit_paths(back, 5), ("/post/5".into(), "/post/5/edit".into()), "{back}");
        }
    }
}

