//! 게시판 목록 — 목록/태그/임시저장/스크랩 페이지 (스킨·검색·페이지네이션).

use super::*;

// 목록은 작성자 닉네임 조인 + 댓글 수/썸네일 집계 + 검색 + 카테고리 + 페이지네이션이 섞인
// 복잡한 쿼리라 sqlx 원시 SQL을 사용한다 (D-003).
#[derive(Serialize, sqlx::FromRow)]
struct PostRow {
    id: i64,
    title: String,
    hit: i64,
    category: String,
    is_notice: bool,
    is_secret: bool,
    likes: i64,
    reply_depth: i64,
    created_at: DateTime<Utc>,
    user_id: Option<i64>,
    nickname: String,
    comment_count: i64,
    thumb: Option<String>,
    // 블로그 스킨 (D-037)
    summary: String,
    cover_image: String,
}

/// 목록 행의 제목·요약을 표시 언어로 바꾼다 (D-290).
async fn localize_rows(state: &AppState, lang: &str, rows: &mut [PostRow]) -> Result<()> {
    use super::super::localize::{overlay_posts, pick_owned};
    overlay_posts(state, lang, rows, |r| r.id, |r, t| {
        r.title = pick_owned(&t.title, &r.title);
        r.summary = pick_owned(&t.summary, &r.summary);
    })
    .await
}

#[derive(Deserialize)]
pub struct ListParams {
    pub page: Option<i64>,
    pub q: Option<String>,
    pub cat: Option<String>,
    pub error: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    session: Session,
    Path(slug): Path<String>,
    Query(params): Query<ListParams>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(board) = find_board(&state, &slug, &user).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    // 목록 권한 (D-019)
    if level_of(&user) < board.list_level {
        return Ok(Redirect::to("/").into_response());
    }

    let q = params.q.unwrap_or_default();
    let cat = params.cat.unwrap_or_default();
    let like = format!("%{}%", q);
    let page = params.page.unwrap_or(1).max(1);

    // 검색 시 비밀글은 검색 대상에서 제외 (제목/본문 유출 방지, 관리 권한자는 예외)
    let privileged = is_board_admin(&user, &board);
    let searching = !q.is_empty();

    // 검색 절은 **검색할 때만** SQL 에 넣는다 (D-138).
    //
    // 예전에는 검색어가 없어도 `%{q}%` = `'%%'` 를 그대로 넣어
    // `(title ILIKE '%%' OR content ILIKE '%%')` 가 WHERE 에 남았다. 결과에는 영향이 없지만
    // 조건이 참인지 보려면 **모든 글의 본문을 TOAST 에서 꺼내야** 하고, COUNT 와 목록에서 두 번 반복됐다.
    // 조건절을 문자열로 조립하고 파라미터도 그때만 바인딩해 플래너가 아예 보지 못하게 한다.
    // 번역문도 함께 찾는다 (D-290) — 영어 화면에서 영어로 검색해도 걸리게.
    let search_clause = if searching {
        format!("AND (p.title ILIKE $5 OR p.content ILIKE $5{})", super::super::localize::post_search_or(5))
    } else {
        String::new()
    };
    let total_sql = format!(
        r#"SELECT COUNT(*) FROM posts p
           WHERE p.board_id = $1
             AND ($2 = '' OR p.category = $2)
             AND NOT p.is_notice AND NOT p.is_draft
             AND (NOT $3 OR $4 OR NOT p.is_secret)
             {search_clause}"#
    );
    let mut total_q = sqlx::query_scalar::<_, i64>(&total_sql)
        .bind(board.id)
        .bind(&cat)
        .bind(searching)
        .bind(privileged);
    if searching {
        total_q = total_q.bind(&like);
    }
    let total: i64 = total_q.fetch_one(&state.pool).await?;
    let total_pages = ((total + PER_PAGE - 1) / PER_PAGE).max(1);
    let page = page.min(total_pages);

    // 게스트 접미 "(손님)"도 표시 언어로 (D-093 후속).
    let gs = crate::i18n::translate(&super::super::ui_lang(&state, &session).await, "common.guest_suffix");
    // 공지 고정글: 페이지와 무관하게 목록 상단에 항상 표시
    let notices = sqlx::query_as::<_, PostRow>(&format!(
        "{LIST_SELECT} WHERE p.board_id = $1 AND p.is_notice AND NOT p.is_draft ORDER BY p.id DESC"
    ).replace(" (손님)", &gs))
    .bind(board.id)
    .fetch_all(&state.pool)
    .await?;

    // 목록도 같은 규칙 — 검색어가 있을 때만 ILIKE 절과 파라미터를 붙인다 (D-138).
    let list_search = if searching {
        format!("AND (p.title ILIKE $7 OR p.content ILIKE $7{})", super::super::localize::post_search_or(7))
    } else {
        String::new()
    };
    let list_sql = format!(
        r#"{LIST_SELECT}
           WHERE p.board_id = $1
             AND ($2 = '' OR p.category = $2)
             AND NOT p.is_notice AND NOT p.is_draft
             AND (NOT $3 OR $4 OR NOT p.is_secret)
             {list_search}
           ORDER BY COALESCE(p.reply_root, p.id) DESC, p.id ASC LIMIT $5 OFFSET $6"#
    )
    .replace(" (손님)", &gs);
    let mut list_q = sqlx::query_as::<_, PostRow>(&list_sql)
        .bind(board.id)
        .bind(&cat)
        .bind(searching)
        .bind(privileged)
        .bind(PER_PAGE)
        .bind((page - 1) * PER_PAGE);
    if searching {
        list_q = list_q.bind(&like);
    }
    let mut posts = list_q.fetch_all(&state.pool).await?;

    let can_write = user.is_some() && level_of(&user) >= board.write_level;

    let lang = super::super::ui_lang(&state, &session).await;
    // 글 제목·요약을 표시 언어로 (D-290)
    let mut notices = notices;
    for rows in [&mut notices, &mut posts] {
        localize_rows(&state, &lang, rows).await?;
    }
    let mut board = board;
    super::super::localize::localize_board(&state.pool, &mut board, &lang).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("board", &board);
    ctx.insert("categories", &super::super::localize::categories(&state.pool, &board, &lang).await?);
    ctx.insert("posts", &posts);
    ctx.insert("total", &total);
    ctx.insert("page", &page);
    ctx.insert("total_pages", &total_pages);
    ctx.insert("q", &q);
    ctx.insert("cat", &cat);
    ctx.insert("can_write", &can_write);
    ctx.insert("notices", &notices);
    // 스킨이 tag_cloud 기능을 선언하면 사이드바 인기 태그 클라우드 주입 (D-097 — 스킨 이름 하드코딩 제거)
    if super::super::skin_has(&state, &board.skin, "tag_cloud") {
        #[derive(Serialize, sqlx::FromRow)]
        struct TagCount {
            tag: String,
            count: i64,
            /// 표시 이름 (D-290) — 링크는 `tag`(원본)를 쓴다.
            #[sqlx(skip)]
            label: String,
        }
        let cloud: Vec<TagCount> = sqlx::query_as(
            r#"SELECT pt.tag, COUNT(*) AS count FROM post_tags pt
               JOIN posts p ON p.id = pt.post_id
               WHERE p.board_id = $1 AND NOT p.is_draft
               GROUP BY pt.tag ORDER BY count DESC, pt.tag LIMIT 30"#,
        )
        .bind(board.id)
        .fetch_all(&state.pool)
        .await?;
        let mut cloud = cloud;
        let names: Vec<String> = cloud.iter().map(|c| c.tag.clone()).collect();
        let labels = super::super::localize::tag_labels(&state, &lang, &names).await?;
        for c in cloud.iter_mut() {
            c.label = labels.get(&c.tag).cloned().unwrap_or_else(|| c.tag.clone());
        }
        ctx.insert("tag_cloud", &cloud);
    }
    match params.error.as_deref() {
        Some("read") => {
            let ui = super::super::ui_lang(&state, &session).await;
            let msg = crate::i18n::translate(&ui, "post.err.read_level").replace("{level}", &board.read_level.to_string());
            ctx.insert("error_msg", &msg);
        }
        Some("secret") => {
            let ui = super::super::ui_lang(&state, &session).await;
            ctx.insert("error_msg", &crate::i18n::translate(&ui, "post.err.secret"));
        }
        _ => {}
    }
    // SEO (D-042): 목록은 검색/페이지/카테고리 필터와 무관하게 정리된 URL로 canonical → 중복 색인 방지
    ctx.insert("og_title", &board.name);
    if !board.description.is_empty() {
        ctx.insert("og_desc", &board.description);
    }
    ctx.insert("og_url", &format!("{}/board/{}", state.config.site_url, board.slug));
    // 스킨 패키지(D-066): skins/<skin>/board.html 설치 시 사용, 없으면 코어 board.html
    let tmpl = crate::handlers::skin_template(&state, &board.skin, "board.html");
    Ok(render(&state, &tmpl, &ctx)?.into_response())
}

/// GET /board/{slug}/tag/{tag} — 블로그 태그별 글 목록 (board.html 블로그 카드 재사용)
pub async fn tag_list(
    State(state): State<AppState>,
    session: Session,
    Path((slug, tag)): Path<(String, String)>,
) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(board) = find_board(&state, &slug, &user).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    if level_of(&user) < board.list_level {
        return Ok(Redirect::to("/").into_response());
    }
    let privileged = is_board_admin(&user, &board);
    let gs = crate::i18n::translate(&super::super::ui_lang(&state, &session).await, "common.guest_suffix");
    let posts = sqlx::query_as::<_, PostRow>(&format!(
        r#"{LIST_SELECT}
           JOIN post_tags pt ON pt.post_id = p.id
           WHERE p.board_id = $1 AND pt.tag = $2
             AND NOT p.is_notice AND NOT p.is_draft
             AND (NOT $3 OR NOT p.is_secret)
           ORDER BY p.id DESC LIMIT 100"#
    ).replace(" (손님)", &gs))
    .bind(board.id)
    .bind(&tag)
    .bind(!privileged)
    .fetch_all(&state.pool)
    .await?;
    let mut posts = posts;
    localize_rows(&state, &super::super::ui_lang(&state, &session).await, &mut posts).await?;

    let can_write = user.is_some() && level_of(&user) >= board.write_level;
    let mut board = board;
    super::super::localize::localize_board(&state.pool, &mut board, &super::super::ui_lang(&state, &session).await).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("board", &board);
    ctx.insert("categories", &Vec::<super::super::localize::Category>::new());
    ctx.insert("posts", &posts);
    ctx.insert("notices", &Vec::<PostRow>::new());
    ctx.insert("total", &(posts.len() as i64));
    ctx.insert("page", &1i64);
    ctx.insert("total_pages", &1i64);
    ctx.insert("q", &"");
    ctx.insert("cat", &"");
    ctx.insert("can_write", &can_write);
    ctx.insert("active_tag", &tag);
    let ui = super::super::ui_lang(&state, &session).await;
    let label = super::super::localize::tag_items(&state, &ui, std::slice::from_ref(&tag)).await?;
    ctx.insert("active_tag_label", &label.first().map(|t| t.label.clone()).unwrap_or_else(|| tag.clone()));
    // SEO (D-042): 태그 목록 canonical
    ctx.insert("og_title", &format!("{} · {}", tag, board.name));
    ctx.insert("og_url", &format!("{}/board/{}/tag/{}", state.config.site_url, board.slug, tag));
    let tmpl = crate::handlers::skin_template(&state, &board.skin, "board.html");
    Ok(render(&state, &tmpl, &ctx)?.into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct ScrapRow {
    scrap_id: i64,
    post_id: i64,
    title: String,
    board_name: String,
    nickname: String,
    created_at: DateTime<Utc>,
}

pub async fn scraps_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = &user else {
        return Ok(Redirect::to("/login").into_response());
    };
    let lang = super::super::ui_lang(&state, &session).await;
    let gs = crate::i18n::translate(&lang, "common.guest_suffix");
    let rows = sqlx::query_as::<_, ScrapRow>(
        &format!(
        r#"SELECT s.id AS scrap_id, p.id AS post_id, p.title, {bname} AS board_name,
                  COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname, s.created_at
           FROM scraps s
           JOIN posts p ON p.id = s.post_id
           JOIN boards b ON b.id = p.board_id
           LEFT JOIN users u ON u.id = p.user_id{bjoin}
           WHERE s.user_id = $1 ORDER BY s.id DESC LIMIT 100"#,
        bname = super::super::localize::BOARD_NAME,
        bjoin = super::super::localize::board_join(2)
        )
            .replace(" (손님)", &gs),
    )
    .bind(u.id)
    .bind(&lang)
    .fetch_all(&state.pool)
    .await?;
    let mut rows = rows;
    super::super::localize::overlay_posts(&state, &lang, &mut rows, |r| r.post_id, |r, t| {
        r.title = super::super::localize::pick_owned(&t.title, &r.title);
    })
    .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("scraps", &rows);
    Ok(render(&state, "scraps.html", &ctx)?.into_response())
}

// ----- 신고 (D-020) -----

#[derive(Serialize, sqlx::FromRow)]
struct DraftRow {
    id: i64,
    title: String,
    board_name: String,
    updated_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

pub async fn drafts_page(State(state): State<AppState>, session: Session) -> Result<Response> {
    let user = current_user(&state.db, &session).await?;
    let Some(u) = &user else {
        return Ok(Redirect::to("/login").into_response());
    };
    let lang = super::super::ui_lang(&state, &session).await;
    let rows = sqlx::query_as::<_, DraftRow>(
        &format!(
        r#"SELECT p.id, p.title, {bname} AS board_name, p.updated_at, p.created_at
           FROM posts p JOIN boards b ON b.id = p.board_id{bjoin}
           WHERE p.user_id = $1 AND p.is_draft ORDER BY p.id DESC"#,
        bname = super::super::localize::BOARD_NAME,
        bjoin = super::super::localize::board_join(2)
    ))
    .bind(u.id)
    .bind(&lang)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("drafts", &rows);
    Ok(render(&state, "drafts.html", &ctx)?.into_response())
}

// ----- 글 복사 (D-023): 관리 권한자, 첨부파일 포함 단일 글 복사 -----
