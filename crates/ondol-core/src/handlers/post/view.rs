//! 글 보기 — 본문 + 댓글 트리 + 추천/이웃글/비밀글 열람 규칙 조립.

use super::*;
use super::write::form_error_message;

#[derive(Serialize, sqlx::FromRow)]
pub struct CommentRow {
    pub id: i64,
    pub user_id: Option<i64>,
    pub parent_id: Option<i64>,
    pub depth: i64,
    pub content: String,
    pub likes: i64,
    pub is_secret: bool,
    pub created_at: DateTime<Utc>,
    pub nickname: String,
    pub avatar: String,
}

#[derive(Deserialize)]
pub struct ViewParams {
    pub reply: Option<i64>,
    /// 댓글 작성 실패 사유 (captcha/guest/interval/banned)
    pub cerror: Option<String>,
}

/// 댓글 트리 정렬: 부모 바로 아래에 자식들이 오도록 DFS 순서로 펼친다 (D-010)
pub fn order_comment_tree(rows: Vec<CommentRow>) -> Vec<CommentRow> {
    let mut children: HashMap<i64, Vec<CommentRow>> = HashMap::new();
    let mut roots: Vec<CommentRow> = Vec::new();
    for row in rows {
        match row.parent_id {
            None => roots.push(row),
            Some(p) => children.entry(p).or_default().push(row),
        }
    }
    fn dfs(node: CommentRow, children: &mut HashMap<i64, Vec<CommentRow>>, out: &mut Vec<CommentRow>) {
        let id = node.id;
        out.push(node);
        if let Some(kids) = children.remove(&id) {
            for kid in kids {
                dfs(kid, children, out);
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        dfs(root, &mut children, &mut out);
    }
    // 부모가 누락된 잔여 댓글(이론상 없음)도 잃지 않고 덧붙인다
    let mut leftovers: Vec<CommentRow> = children.into_values().flatten().collect();
    leftovers.sort_by_key(|c| c.id);
    out.extend(leftovers);
    out
}

/// 조회수 증가 — 세션에 본 글 목록을 기록해 새로고침으로 늘지 않게 한다 (D-018).
async fn bump_hit(state: &AppState, session: &Session, id: i64) -> Result<()> {
    let mut viewed: Vec<i64> = session.get("viewed_posts").await?.unwrap_or_default();
    if !viewed.contains(&id) {
        posts::Entity::update_many()
            .col_expr(posts::Column::Hit, Expr::col(posts::Column::Hit).add(1))
            .filter(posts::Column::Id.eq(id))
            .exec(&state.db)
            .await?;
        viewed.push(id);
        if viewed.len() > 200 {
            viewed.remove(0);
        }
        session.insert("viewed_posts", &viewed).await?;
    }
    Ok(())
}

/// 댓글 로드 → 트리 정렬 → 비밀댓글 마스킹(D-022: 관리 권한자/글 작성자/댓글 작성자만 열람).
async fn load_comments(
    state: &AppState,
    post: &PostDetail,
    viewer_id: Option<i64>,
    admin_view: bool,
    lang: &str,
) -> Result<Vec<CommentRow>> {
    // 게스트 접미 "(손님)"도 표시 언어로 — SQL 리터럴을 신뢰 카탈로그 값으로 치환 (D-093 후속).
    let gs = crate::i18n::translate(lang, "common.guest_suffix");
    let rows = sqlx::query_as::<_, CommentRow>(
        &r#"SELECT c.id, c.user_id, c.parent_id, c.depth, c.content, c.likes, c.is_secret, c.created_at,
                  COALESCE(u.nickname, c.guest_name || ' (손님)') AS nickname,
                  COALESCE(u.avatar, '') AS avatar
           FROM comments c LEFT JOIN users u ON u.id = c.user_id
           WHERE c.post_id = $1 ORDER BY c.id"#
            .replace(" (손님)", &gs),
    )
    .bind(post.id)
    .fetch_all(&state.pool)
    .await?;
    let mut comments = order_comment_tree(rows);
    let post_author_view = post.user_id.is_some() && viewer_id == post.user_id;
    for c in comments.iter_mut() {
        let comment_author_view = c.user_id.is_some() && viewer_id == c.user_id;
        if c.is_secret && !admin_view && !post_author_view && !comment_author_view {
            c.content = crate::i18n::translate(lang, "comment.secret_hidden");
        }
    }
    Ok(comments)
}

/// 내 추천/스크랩 상태 (D-020). 비로그인은 (None, false).
async fn my_interactions(
    state: &AppState,
    user: &Option<crate::auth::CurrentUser>,
    id: i64,
) -> Result<(Option<i64>, bool)> {
    let Some(u) = user else { return Ok((None, false)) };
    let vote = post_votes::Entity::find()
        .filter(post_votes::Column::PostId.eq(id))
        .filter(post_votes::Column::UserId.eq(u.id))
        .one(&state.db)
        .await?
        .map(|v| v.value);
    let scrapped = scraps::Entity::find()
        .filter(scraps::Column::PostId.eq(id))
        .filter(scraps::Column::UserId.eq(u.id))
        .one(&state.db)
        .await?
        .is_some();
    Ok((vote, scrapped))
}

/// 블로그 스킨 전용 컨텍스트 (D-037): 이전/다음 글 + 태그를 공유하는 관련 글.
async fn insert_blog_nav(
    state: &AppState,
    ctx: &mut tera::Context,
    board_id: i64,
    id: i64,
    lang: &str,
) -> Result<()> {
    use super::super::localize::{overlay_posts, pick_owned};
    #[derive(Serialize, sqlx::FromRow)]
    struct NavPost {
        id: i64,
        title: String,
    }
    // 같은 게시판의 발행글 기준 이전(더 오래된)/다음(더 최신) 글
    let prev: Option<NavPost> = sqlx::query_as(
        "SELECT id, title FROM posts WHERE board_id = $1 AND id < $2 AND NOT is_draft AND NOT is_notice ORDER BY id DESC LIMIT 1",
    )
    .bind(board_id)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let next: Option<NavPost> = sqlx::query_as(
        "SELECT id, title FROM posts WHERE board_id = $1 AND id > $2 AND NOT is_draft AND NOT is_notice ORDER BY id ASC LIMIT 1",
    )
    .bind(board_id)
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    // 이웃 글 제목도 표시 언어로 (D-290)
    let mut nav: Vec<NavPost> = prev.into_iter().chain(next).collect();
    overlay_posts(state, lang, &mut nav, |r| r.id, |r, t| r.title = pick_owned(&t.title, &r.title)).await?;
    let prev = nav.iter().position(|n| n.id < id).map(|i| nav.remove(i));
    let next = nav.into_iter().next();
    ctx.insert("prev_post", &prev);
    ctx.insert("next_post", &next);

    // 관련 글: 태그를 공유하는 같은 게시판의 다른 글(없으면 같은 카테고리)
    #[derive(Serialize, sqlx::FromRow)]
    struct RelatedPost {
        id: i64,
        title: String,
        cover_image: String,
        created_at: DateTime<Utc>,
    }
    let related: Vec<RelatedPost> = sqlx::query_as(
        r#"SELECT DISTINCT p.id, p.title, p.cover_image, p.created_at
           FROM posts p JOIN post_tags pt ON pt.post_id = p.id
           WHERE p.board_id = $1 AND p.id <> $2 AND NOT p.is_draft AND NOT p.is_secret
             AND pt.tag IN (SELECT tag FROM post_tags WHERE post_id = $2)
           ORDER BY p.id DESC LIMIT 4"#,
    )
    .bind(board_id)
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut related = related;
    overlay_posts(state, lang, &mut related, |r| r.id, |r, t| r.title = pick_owned(&t.title, &r.title)).await?;
    ctx.insert("related", &related);
    Ok(())
}

/// SEO 컨텍스트 (D-041): OG/Twitter 공용 메타 + Article/BreadcrumbList JSON-LD.
fn insert_seo(ctx: &mut tera::Context, site_url: &str, post: &PostDetail, board: &boards::Model) {
    let canonical = format!("{}/post/{}", site_url, post.id);
    let og_image = crate::seo::abs_url(site_url, &post.cover_image);
    ctx.insert("og_title", &post.title);
    ctx.insert("og_desc", &post.summary);
    ctx.insert("og_type", "article");
    ctx.insert("og_url", &canonical);
    ctx.insert("og_image", &og_image);

    let mut article = serde_json::json!({
        "@type": "Article",
        "headline": post.title,
        "url": canonical,
        "mainEntityOfPage": canonical,
        "datePublished": post.created_at.to_rfc3339(),
        "author": { "@type": "Person", "name": post.nickname },
    });
    if !post.summary.is_empty() {
        article["description"] = post.summary.clone().into();
    }
    if !og_image.is_empty() {
        article["image"] = og_image.clone().into();
    }
    if let Some(u) = post.updated_at {
        article["dateModified"] = u.to_rfc3339().into();
    }
    let breadcrumb = serde_json::json!({
        "@type": "BreadcrumbList",
        "itemListElement": [
            { "@type": "ListItem", "position": 1, "name": board.name,
              "item": format!("{}/board/{}", site_url, board.slug) },
            { "@type": "ListItem", "position": 2, "name": post.title, "item": canonical },
        ],
    });
    let graph = serde_json::json!({ "@context": "https://schema.org", "@graph": [article, breadcrumb] });
    ctx.insert("jsonld", &crate::seo::ld_json(&graph));
}

/// `/post/{id}` 디스패처 — `123.md`(마크다운 뷰, D-110 P2)와 `123`(HTML 뷰)을 가른다.
/// axum 라우터가 세그먼트 내 접미 파라미터(`{id}.md`)를 허용하지 않아 문자열로 받아 분기한다.
pub async fn view_dispatch(
    state: State<AppState>,
    session: Session,
    Path(raw): Path<String>,
    params: Query<ViewParams>,
) -> Result<Response> {
    if let Some(id) = raw.strip_suffix(".md").and_then(|s| s.parse::<i64>().ok()) {
        return view_markdown(state, Path(id)).await;
    }
    let Ok(id) = raw.parse::<i64>() else {
        return Ok((axum::http::StatusCode::NOT_FOUND, "Not Found").into_response());
    };
    view(state, session, Path(id), params).await
}

/// 글 보기 — 접근 규칙(읽기 레벨·비밀글·임시저장)을 거른 뒤 화면 조각을 헬퍼로 조립한다.
pub async fn view(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(params): Query<ViewParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    bump_hit(&state, &session, id).await?;
    let ui = super::super::ui_lang(&state, &session).await;

    let Some(post) = fetch_detail(&state, id, &ui).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let Some(board) = load_board(&state, post.board_id, &user).await? else {
        return Ok(Redirect::to("/").into_response());
    };

    // ── 접근 규칙: 읽기 레벨(D-019) · 비밀글(D-020) · 임시저장(D-023) ──
    let admin_view = is_board_admin(&user, &board);
    let is_author = post.user_id.is_some() && user.as_ref().map(|u| u.id) == post.user_id;
    if level_of(&user) < board.read_level && !admin_view {
        return Ok(Redirect::to(&format!("/board/{}?error=read", board.slug)).into_response());
    }
    if post.is_secret && !is_author && !admin_view {
        return Ok(Redirect::to(&format!("/board/{}?error=secret", board.slug)).into_response());
    }
    if post.is_draft && !is_author && !admin_view {
        return Ok(Redirect::to(&format!("/board/{}", board.slug)).into_response());
    }

    let viewer_id = user.as_ref().map(|u| u.id);
    let comments = load_comments(&state, &post, viewer_id, admin_view, &ui).await?;

    let files = attachments::Entity::find()
        .filter(attachments::Column::PostId.eq(id))
        .order_by_asc(attachments::Column::Id)
        .all(&state.db)
        .await?;

    // ?reply=댓글ID 로 들어오면 해당 댓글에 대한 답글 폼을 보여준다
    let reply_to = params
        .reply
        .and_then(|rid| comments.iter().find(|c| c.id == rid))
        .map(|c| (c.id, c.nickname.clone()));

    let can_edit = user.is_some() && (is_author || admin_view);
    // 댓글 권한 (D-019): 회원이면서 comment_level 이상
    let can_comment = user.is_some() && (level_of(&user) >= board.comment_level || admin_view);
    // 다운로드 권한: 템플릿에서 안내용으로 사용
    let can_download = level_of(&user) >= board.download_level || admin_view;

    let (my_vote, scrapped) = my_interactions(&state, &user, id).await?;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("my_vote", &my_vote);
    ctx.insert("scrapped", &scrapped);
    // 이동·복사는 /admin/posts 로 옮겼다 (D-287). 글보기에는 그 화면으로 가는 입구만 남긴다.
    ctx.insert("can_manage_board", &admin_view);
    // 폐기 유예 (D-081): 옛 post_view.html 오버레이의 `move_boards | length` 가 500 이 되지 않도록
    // 다음 릴리스까지 빈 값을 둔다.
    ctx.insert("move_boards", &Vec::<i64>::new());
    // 비회원 댓글용 캡차 (D-021)
    if user.is_none() && board.comment_level <= 1 {
        ctx.insert("captcha", &captcha_challenge(&state, &session).await?);
    }
    if let Some(msg) = params.cerror.as_deref().and_then(|k| form_error_message(&ui, k, state.config.max_upload_mb)) {
        ctx.insert("comment_error", &msg);
    }
    // 본문을 표시 언어로 (D-290). 번역이 없거나 빈 칸은 원문 — `post_lang` 은 실제로 보이는 언어라
    // `<article lang>` 에 써서 스크린리더가 한국어 원문을 영어로 읽지 않게 한다.
    let mut post = post;
    let mut post_lang = state.config.default_lang.clone();
    if super::super::localize::wants_post_translation(&state, &ui) {
        if let Some(t) = super::super::localize::post_text(&state.pool, id, &ui).await? {
            use super::super::localize::pick_owned;
            post.title = pick_owned(&t.title, &post.title);
            post.summary = pick_owned(&t.summary, &post.summary);
            if !t.content.trim().is_empty() {
                post.content = t.content;
                post_lang = ui.clone();
            }
        }
    }
    ctx.insert("post_lang", &post_lang);
    // 번역 화면 입구 (D-290) — 고칠 수 있는 사람에게만, 지원 언어가 둘 이상일 때만.
    ctx.insert("can_translate", &(can_edit && crate::i18n::available().len() > 1));
    ctx.insert("post", &post);
    // TL;DR 요약 배지는 요약이 본문과 실질적으로 다를 때만 표시한다 (D-133 후속).
    // 짧은 글은 자동 발췌(D-037)가 본문 평문과 동일해져 배지가 본문을 중복 노출하므로 숨긴다.
    // (SEO og_desc·목록 미리보기용 요약 저장은 그대로 — 여기선 상세 배지 노출만 판단.)
    let plain = crate::domain::blog::excerpt(&post.content, usize::MAX);
    let show_summary = !post.summary.trim().is_empty() && post.summary.trim() != plain.trim();
    ctx.insert("show_summary", &show_summary);
    let mut board = board;
    super::super::localize::localize_board(&state.pool, &mut board, &super::super::ui_lang(&state, &session).await).await?;
    ctx.insert("board", &board);
    ctx.insert("comments", &comments);
    ctx.insert("attachments", &files);
    ctx.insert("can_edit", &can_edit);
    ctx.insert("can_comment", &can_comment);
    ctx.insert("can_download", &can_download);
    if let Some((rid, rnick)) = reply_to {
        ctx.insert("reply_id", &rid);
        ctx.insert("reply_nick", &rnick);
    }

    // 블로그 스킨 (D-037): 태그 · 이전/다음 글 · 관련 글
    let tags: Vec<String> = sqlx::query_scalar("SELECT tag FROM post_tags WHERE post_id = $1 ORDER BY tag")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    // 태그 표시 이름 (D-290) — `tags` 는 기존 스킨 호환용 원본 문자열, `tag_items` 는 (값, 이름).
    ctx.insert("tag_items", &super::super::localize::tag_items(&state, &ui, &tags).await?);
    ctx.insert("tags", &tags);
    ctx.insert("site_url", &state.config.site_url);
    // 스킨이 post_nav 기능을 선언하면 이전/다음·관련 글 주입 (D-097 — 스킨 이름 하드코딩 제거)
    if super::super::skin_has(&state, &board.skin, "post_nav") {
        insert_blog_nav(&state, &mut ctx, board.id, id, &ui).await?;
    }

    insert_seo(&mut ctx, &state.config.site_url, &post, &board);
    // 상세도 스킨 오버라이드 허용 (D-097): skins/<skin>/post_view.html 있으면 사용, 없으면 코어
    let tmpl = super::super::skin_template(&state, &board.skin, "post_view.html");
    Ok(render(&state, &tmpl, &ctx)?.into_response())
}

/// GET /post/{id}.md (D-110 P2) — 공개 글의 클린 마크다운 표현. AI 에이전트(사용자 대행 봇)가
/// 내비게이션·스크립트 없이 본문만 정확히 소비하게 한다. **익명 공개 기준으로만** 제공:
/// 읽기 레벨이 게스트(1) 초과이거나 비밀/임시저장 글이면 존재를 숨긴다(404).
/// 라벨은 기계 소비용이라 영어 고정(D-093의 API 규약과 동일).
pub async fn view_markdown(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Response> {
    #[derive(sqlx::FromRow)]
    struct MdRow {
        title: String,
        content: String,
        summary: String,
        author: String,
        created_at: DateTime<Utc>,
        updated_at: Option<DateTime<Utc>>,
        board_name: String,
        board_slug: String,
    }
    let row: Option<MdRow> = sqlx::query_as(
        r#"SELECT p.title, p.content, p.summary, COALESCE(u.nickname, p.guest_name) AS author,
                  p.created_at, p.updated_at, b.name AS board_name, b.slug AS board_slug
           FROM posts p JOIN boards b ON b.id = p.board_id
           LEFT JOIN users u ON u.id = p.user_id
           WHERE p.id = $1 AND NOT p.is_secret AND NOT p.is_draft AND b.read_level <= 1
             AND b.audience = 'site'"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(r) = row else {
        return Ok((axum::http::StatusCode::NOT_FOUND, "Not Found").into_response());
    };
    let site = &state.config.site_url;
    let mut md = format!("# {}\n\n", r.title.trim());
    if !r.summary.trim().is_empty() {
        md.push_str(&format!("> {}\n\n", r.summary.trim()));
    }
    md.push_str(&format!("- Author: {}\n- Published: {}\n", r.author, r.created_at.format("%Y-%m-%d")));
    if let Some(u) = r.updated_at {
        md.push_str(&format!("- Updated: {}\n", u.format("%Y-%m-%d")));
    }
    md.push_str(&format!(
        "- Board: [{}]({site}/board/{})\n- URL: {site}/post/{id}\n\n---\n\n",
        r.board_name, r.board_slug
    ));
    md.push_str(&crate::seo::html_to_plain(&r.content));
    md.push('\n');
    Ok(([(axum::http::header::CONTENT_TYPE, "text/markdown; charset=utf-8")], md).into_response())
}
