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

pub async fn view(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(params): Query<ViewParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;

    // 조회수 중복 방지 (D-018): 세션에 본 글 목록을 기록해 새로고침으로 늘지 않게 한다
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

    let Some(post) = fetch_detail(&state, id).await? else {
        return Ok(Redirect::to("/").into_response());
    };

    let board = boards::Entity::find_by_id(post.board_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("게시판이 없습니다"))?;

    // 읽기 권한 (D-019): 부족하면 목록으로 돌려보내며 안내
    if level_of(&user) < board.read_level && !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/board/{}?error=read", board.slug)).into_response());
    }
    // 비밀글 (D-020): 작성자(회원)/게시판 관리 권한자만 열람
    let is_author = post.user_id.is_some() && user.as_ref().map(|u| u.id) == post.user_id;
    if post.is_secret && !is_author && !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/board/{}?error=secret", board.slug)).into_response());
    }
    // 임시저장 글 (D-023): 작성자/관리 권한자만
    if post.is_draft && !is_author && !is_board_admin(&user, &board) {
        return Ok(Redirect::to(&format!("/board/{}", board.slug)).into_response());
    }

    let comments = sqlx::query_as::<_, CommentRow>(
        r#"SELECT c.id, c.user_id, c.parent_id, c.depth, c.content, c.likes, c.is_secret, c.created_at,
                  COALESCE(u.nickname, c.guest_name || ' (손님)') AS nickname,
                  COALESCE(u.avatar, '') AS avatar
           FROM comments c LEFT JOIN users u ON u.id = c.user_id
           WHERE c.post_id = $1 ORDER BY c.id"#,
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut comments = order_comment_tree(comments);

    // 비밀댓글 마스킹 (D-022): 관리 권한자/글 작성자/댓글 작성자만 내용 열람
    let viewer_id = user.as_ref().map(|u| u.id);
    let admin_view = is_board_admin(&user, &board);
    let post_author_view = post.user_id.is_some() && viewer_id == post.user_id;
    for c in comments.iter_mut() {
        let comment_author_view = c.user_id.is_some() && viewer_id == c.user_id;
        if c.is_secret && !admin_view && !post_author_view && !comment_author_view {
            c.content = "🔒 비밀댓글입니다.".to_string();
        }
    }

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

    let can_edit = match &user {
        Some(u) => post.user_id == Some(u.id) || is_board_admin(&user, &board),
        None => false,
    };
    // 댓글 권한 (D-019): 회원이면서 comment_level 이상
    let can_comment = user.is_some()
        && (level_of(&user) >= board.comment_level || is_board_admin(&user, &board));
    // 다운로드 권한: 템플릿에서 안내용으로 사용
    let can_download = level_of(&user) >= board.download_level || is_board_admin(&user, &board);

    // 내 추천/스크랩 상태 (D-020)
    let (my_vote, scrapped) = match &user {
        Some(u) => (
            post_votes::Entity::find()
                .filter(post_votes::Column::PostId.eq(id))
                .filter(post_votes::Column::UserId.eq(u.id))
                .one(&state.db)
                .await?
                .map(|v| v.value),
            scraps::Entity::find()
                .filter(scraps::Column::PostId.eq(id))
                .filter(scraps::Column::UserId.eq(u.id))
                .one(&state.db)
                .await?
                .is_some(),
        ),
        None => (None, false),
    };

    // 글 이동 (D-022): 관리 권한자에게 게시판 목록 제공
    let move_boards = if is_board_admin(&user, &board) {
        boards::Entity::find()
            .order_by_asc(boards::Column::Id)
            .all(&state.db)
            .await?
    } else {
        Vec::new()
    };

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("my_vote", &my_vote);
    ctx.insert("scrapped", &scrapped);
    ctx.insert("move_boards", &move_boards);
    // 비회원 댓글용 캡차 (D-021)
    if user.is_none() && board.comment_level <= 1 {
        ctx.insert("captcha_q", &new_captcha(&session).await?);
    }
    if let Some(msg) = params.cerror.as_deref().and_then(|k| form_error_message(k, state.config.max_upload_mb)) {
        ctx.insert("comment_error", &msg);
    }
    ctx.insert("post", &post);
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

    // 블로그 스킨 (D-037): 태그 · 이전/다음 글 · 관련 글 · OG 메타
    let tags: Vec<String> = sqlx::query_scalar("SELECT tag FROM post_tags WHERE post_id = $1 ORDER BY tag")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    ctx.insert("tags", &tags);
    ctx.insert("site_url", &state.config.site_url);
    if board.skin == "blog" {
        #[derive(Serialize, sqlx::FromRow)]
        struct NavPost {
            id: i64,
            title: String,
        }
        // 같은 게시판의 발행글 기준 이전(더 오래된)/다음(더 최신) 글
        let prev: Option<NavPost> = sqlx::query_as(
            "SELECT id, title FROM posts WHERE board_id = $1 AND id < $2 AND NOT is_draft AND NOT is_notice ORDER BY id DESC LIMIT 1",
        )
        .bind(board.id)
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
        let next: Option<NavPost> = sqlx::query_as(
            "SELECT id, title FROM posts WHERE board_id = $1 AND id > $2 AND NOT is_draft AND NOT is_notice ORDER BY id ASC LIMIT 1",
        )
        .bind(board.id)
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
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
        .bind(board.id)
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
        ctx.insert("related", &related);
    }

    // SEO (D-041): OG/Twitter 공용 메타 + Article/BreadcrumbList JSON-LD
    let canonical = format!("{}/post/{}", state.config.site_url, post.id);
    let og_image = crate::seo::abs_url(&state.config.site_url, &post.cover_image);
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
              "item": format!("{}/board/{}", state.config.site_url, board.slug) },
            { "@type": "ListItem", "position": 2, "name": post.title, "item": canonical },
        ],
    });
    let graph = serde_json::json!({ "@context": "https://schema.org", "@graph": [article, breadcrumb] });
    ctx.insert("jsonld", &crate::seo::ld_json(&graph));

    Ok(render(&state, "post_view.html", &ctx)?.into_response())
}
