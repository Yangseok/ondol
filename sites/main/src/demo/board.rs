//! 게시판·글·댓글 시드 (D-238).
//!
//! 코어가 만든 게시판(notice/free/qna)에는 글만 채우고, 갤러리·토론·매거진·블로그는
//! 게시판부터 만든다. 메뉴도 같은 선에서 갈린다 — 코어는 자기가 시드한 게시판만 가리킨다.

use ondol_core::anyhow;
use ondol_core::entities::{attachments, board_groups, boards, comments, menus, posts};
use ondol_core::sqlx::PgPool;
use ondol_core::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
};

use super::content::{self, Post};
use super::{days_ago, photo_rel, photo_url, to_html, Authors};

pub async fn seed(db: &DatabaseConnection, pool: &PgPool, authors: &Authors) -> anyhow::Result<()> {
    let boards = ensure_boards(db, pool).await?;
    ensure_menus(db, pool, &boards).await?;

    for (slug, toml) in content::CORE_BOARD_POSTS {
        fill_board(db, authors, slug, toml).await?;
    }
    for (slug, _, _, _, _, toml) in content::BOARDS {
        fill_board(db, authors, slug, toml).await?;
    }
    Ok(())
}

/// slug → board_id (코어 것 포함).
type BoardIds = std::collections::HashMap<String, i64>;

async fn ensure_boards(db: &DatabaseConnection, pool: &PgPool) -> anyhow::Result<BoardIds> {
    let lang = ondol_core::config::Config::from_env().default_lang;
    let t = |k: &str| ondol_core::i18n::translate(&lang, k);

    // 읽을거리 그룹 — 매거진·블로그가 여기 산다. 갤러리·토론은 코어의 커뮤니티 그룹에.
    let read_group = ensure_group(db, pool, "seed.group.read", &t("seed.group.read"), 3).await?;
    let community_group = board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq(t("seed.group.community")))
        .one(db)
        .await?
        .map(|g| g.id);

    let mut ids = BoardIds::new();
    for b in boards::Entity::find().all(db).await? {
        ids.insert(b.slug, b.id);
    }
    for (slug, skin, name_key, desc_key, cats_key, _) in content::BOARDS {
        if ids.contains_key(*slug) {
            continue;
        }
        let group = if *skin == "list" || *skin == "gallery" { community_group } else { Some(read_group) };
        let id = boards::ActiveModel {
            slug: Set(slug.to_string()),
            name: Set(t(name_key)),
            description: Set(t(desc_key)),
            group_id: Set(group),
            categories: Set(t(cats_key)),
            skin: Set(skin.to_string()),
            list_level: Set(1),
            read_level: Set(1),
            write_level: Set(2),
            comment_level: Set(2),
            download_level: Set(2),
            point_write: Set(10),
            point_comment: Set(5),
            point_download: Set(0),
            manager_id: Set(None),
            ..Default::default()
        }
        .insert(db)
        .await?
        .id;
        // 우리가 넣은 게시판이므로 카탈로그로 3언어를 채운다 (D-244)
        ondol_core::handlers::localize::seed_board_langs(pool, id, name_key, desc_key, cats_key)
            .await?;
        ids.insert(slug.to_string(), id);
    }
    Ok(ids)
}

async fn ensure_group(
    db: &DatabaseConnection,
    pool: &PgPool,
    key: &str,
    name: &str,
    order: i64,
) -> anyhow::Result<i64> {
    if let Some(g) = board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq(name))
        .one(db)
        .await?
    {
        return Ok(g.id);
    }
    let id = board_groups::ActiveModel {
        name: Set(name.to_string()),
        sort_order: Set(order),
        ..Default::default()
    }
    .insert(db)
    .await?
    .id;
    ondol_core::handlers::localize::seed_group_langs(pool, id, key).await?;
    Ok(id)
}

/// 코어 메뉴(03-navigation.md §2)에 이 사이트가 만든 게시판을 이어 붙인다.
///
/// - 갤러리·토론 → 코어의 "커뮤니티" 묶음 밑으로
/// - 매거진·블로그 → 새 "읽을거리" 묶음, 그리고 코어가 최상위로 심어 둔 **서재를 그 밑으로 옮긴다**
///   (읽을거리가 생기기 전에는 갈 곳이 없어 최상위였다)
async fn ensure_menus(
    db: &DatabaseConnection,
    pool: &PgPool,
    boards: &BoardIds,
) -> anyhow::Result<()> {
    use ondol_core::entities::site_settings;

    // **제목이 아니라 플래그로 판정한다.** 제목은 설치 언어를 따르므로(D-236), ko 로 시드한 DB 를
    // 나중에 `DEFAULT_LANG=en` 으로 띄우면 "갤러리"를 못 찾아 "Gallery"를 하나 더 만든다.
    // URL 로 판정해도 되지만 묶음 부모는 대표 자식과 URL 이 같아 구분이 안 된다 — 플래그가 맞다.
    const FLAG: &str = "seeded_main_menus";
    if site_settings::Entity::find_by_id(FLAG.to_string()).one(db).await?.is_some() {
        return Ok(());
    }

    let lang = ondol_core::config::Config::from_env().default_lang;
    let t = |k: &str| ondol_core::i18n::translate(&lang, k);
    let all = menus::Entity::find().all(db).await?;

    // 코어가 심은 "커뮤니티" 묶음 — 최상위이면서 대표 자식과 같은 URL 을 가진 항목이다.
    let community = all.iter().find(|m| m.parent_id.is_none() && m.url == "/board/free").map(|m| m.id);
    if let Some(community) = community {
        for (key, slug, order) in
            [("seed.menu.gallery", "gallery", 13), ("seed.menu.forum", "forum", 14)]
        {
            if boards.contains_key(slug) {
                add_menu(db, pool, key, &t(key), &format!("/board/{slug}"), Some(community), order).await?;
            }
        }
    }

    let read_id = add_menu(db, pool, "seed.menu.read", &t("seed.menu.read"), "/board/magazine", None, 20).await?;
    for (key, slug, order) in
        [("seed.menu.magazine", "magazine", 21), ("seed.menu.blog", "blog", 22)]
    {
        if boards.contains_key(slug) {
            add_menu(db, pool, key, &t(key), &format!("/board/{slug}"), Some(read_id), order).await?;
        }
    }
    // 서재를 읽을거리 밑으로 (읽을거리가 생기기 전이라 코어는 최상위로 심었다).
    // 관리자가 이미 옮겼거나 지웠으면 건드리지 않는다.
    if let Some(books) = all.iter().find(|m| m.parent_id.is_none() && m.url == "/books") {
        let mut m: menus::ActiveModel = books.clone().into();
        m.parent_id = Set(Some(read_id));
        m.sort_order = Set(23);
        m.update(db).await?;
    }

    site_settings::ActiveModel { key: Set(FLAG.to_string()), value: Set("1".to_string()) }
        .insert(db)
        .await?;
    Ok(())
}

async fn add_menu(
    db: &DatabaseConnection,
    pool: &PgPool,
    key: &str,
    title: &str,
    url: &str,
    parent: Option<i64>,
    order: i64,
) -> anyhow::Result<i64> {
    let id = menus::ActiveModel {
        title: Set(title.to_string()),
        url: Set(url.to_string()),
        parent_id: Set(parent),
        sort_order: Set(order),
        ..Default::default()
    }
    .insert(db)
    .await?
    .id;
    ondol_core::handlers::localize::seed_menu_langs(pool, id, key).await?;
    Ok(id)
}

/// 게시판 하나를 채운다 — **글이 하나라도 있으면 건너뛴다**(멱등).
async fn fill_board(
    db: &DatabaseConnection,
    authors: &Authors,
    slug: &str,
    toml_src: &str,
) -> anyhow::Result<()> {
    let Some(board) = boards::Entity::find()
        .filter(boards::Column::Slug.eq(slug))
        .one(db)
        .await?
    else {
        return Ok(());
    };
    let occupied = posts::Entity::find()
        .filter(posts::Column::BoardId.eq(board.id))
        .one(db)
        .await?
        .is_some();
    if occupied {
        return Ok(());
    }

    let file: content::PostFile = toml::from_str(toml_src)?;
    for (i, p) in file.post.iter().enumerate() {
        insert_post(db, authors, board.id, p, i as i64).await?;
    }
    Ok(())
}

async fn insert_post(
    db: &DatabaseConnection,
    authors: &Authors,
    board_id: i64,
    p: &Post,
    idx: i64,
) -> anyhow::Result<()> {
    let user_id = p.author.as_deref().and_then(|n| authors.get(n).copied());
    let created = days_ago(p.days_ago, idx);
    let post = posts::ActiveModel {
        board_id: Set(board_id),
        user_id: Set(user_id),
        guest_name: Set(if user_id.is_none() { p.author.clone().unwrap_or_default() } else { String::new() }),
        guest_password: Set(String::new()),
        title: Set(p.title.clone()),
        content: Set(to_html(&p.body)),
        category: Set(p.category.clone()),
        summary: Set(p.summary.clone()),
        cover_image: Set(p.cover.as_deref().map(photo_url).unwrap_or_default()),
        hit: Set(p.views),
        // 추천은 `posts.likes` 에만 싣는다. post_votes 는 (post_id, user_id) 가 유일해서
        // 회원 12명으로 218 표를 만들 수 없다 — 숫자를 맞추려 가짜 회원을 늘리는 쪽이 더 나쁘다.
        likes: Set(p.likes),
        is_notice: Set(p.notice),
        points_earned: Set(0),
        created_at: Set(created),
        ..Default::default()
    }
    .insert(db)
    .await?;

    for tag in &p.tags {
        super::exec(
            db,
            "INSERT INTO post_tags(post_id, tag) VALUES($1,$2) ON CONFLICT DO NOTHING",
            vec![post.id.into(), tag.clone().into()],
        )
        .await?;
    }
    for name in &p.attachments {
        attachments::ActiveModel {
            post_id: Set(post.id),
            filename: Set(name.clone()),
            stored_name: Set(photo_rel(name)),
            size: Set(0),
            created_at: Set(created),
            ..Default::default()
        }
        .insert(db)
        .await?;
    }

    // 댓글 — `parent` 는 같은 글 안 댓글의 1-기반 순번이다. 앞선 것만 가리킬 수 있다.
    let mut ids: Vec<i64> = Vec::new();
    for (j, c) in p.comment.iter().enumerate() {
        let parent = c.parent.and_then(|n| ids.get(n.saturating_sub(1)).copied());
        let author = c.author.as_deref().and_then(|n| authors.get(n).copied());
        let id = comments::ActiveModel {
            post_id: Set(post.id),
            user_id: Set(author),
            guest_name: Set(if author.is_none() { c.author.clone().unwrap_or_default() } else { String::new() }),
            guest_password: Set(String::new()),
            content: Set(to_html(&c.body)),
            parent_id: Set(parent),
            depth: Set(if parent.is_some() { 1 } else { 0 }),
            points_earned: Set(0),
            created_at: Set(days_ago(c.days_ago, idx * 7 + j as i64)),
            ..Default::default()
        }
        .insert(db)
        .await?;
        ids.push(id.id);
    }
    Ok(())
}
