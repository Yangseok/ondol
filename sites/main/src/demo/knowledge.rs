//! 위키·서재·배너 시드 (D-238). 위키와 서재는 feature 로 꺼질 수 있다(테이블이 아예 없다).
//! 배너는 코어 상시 테이블이라 조건이 없다.

use ondol_core::anyhow;
use ondol_core::sea_orm::DatabaseConnection;

#[allow(unused_variables)]
pub async fn seed(db: &DatabaseConnection, authors: &super::Authors) -> anyhow::Result<()> {
    #[cfg(feature = "wiki")]
    wiki(db, authors).await?;
    #[cfg(feature = "studio")]
    books(db, authors).await?;
    banners(db).await
}

/// 위키 문서 + 편집 이력.
///
/// 홈의 `+412` 는 **직전 판과의 글자 수 차**로 계산된다(코어 쿼리). 그래서 이력을 두 판
/// 만든다: `added_chars` 만큼 짧은 초판과, 지금 본문인 최신 판. 최신 판 하나만 넣으면
/// 증감이 전체 길이가 되어 문서마다 "+3000" 같은 값이 나온다.
#[cfg(feature = "wiki")]
async fn wiki(db: &DatabaseConnection, authors: &super::Authors) -> anyhow::Result<()> {
    use super::{content, days_ago, exec, exec_id, hours_ago, is_empty};

    if !is_empty(db, "wiki_pages").await? {
        return Ok(());
    }
    let file: content::WikiFile = toml::from_str(content::WIKI)?;
    for p in &file.page {
        let body = p.body.trim();
        let edited = match (p.hours_ago, p.days_ago) {
            (Some(h), _) => hours_ago(h),
            (_, Some(d)) => days_ago(d, 0),
            _ => days_ago(1, 0),
        };
        let page_id = exec_id(
            db,
            "INSERT INTO wiki_pages(title, content, updated_at) VALUES($1,$2,$3) RETURNING id",
            vec![p.title.clone().into(), body.into(), edited.into()],
        )
        .await?;

        // 초판 — 마지막 개정에서 늘어난 만큼 짧다. 문자 경계에서 자른다(멀티바이트 안전).
        // 늘어난 양이 본문 전체면 **그 개정이 곧 문서 생성**이므로 이력을 하나만 만든다 —
        // 빈 초판을 남기면 "누군가 빈 문서를 만들고 갔다"는 없던 사건이 생긴다.
        let keep = (body.chars().count() as i64 - p.added_chars).max(0) as usize;
        let earlier: String = body.chars().take(keep).collect();
        let editor_id = authors.get(&p.editor).copied();
        let first = (earlier.as_str(), edited - ondol_core::chrono::Duration::days(9), "");
        let latest = (body, edited, p.edit_comment.as_str());
        let history: Vec<_> = if keep == 0 { vec![latest] } else { vec![first, latest] };
        for (content_text, when, comment) in history {
            exec(
                db,
                "INSERT INTO wiki_revisions(page_id, content, editor_id, editor_name, comment, pending, created_at)
                 VALUES($1,$2,$3,$4,$5,FALSE,$6)",
                vec![
                    page_id.into(),
                    content_text.into(),
                    editor_id.into(),
                    p.editor.clone().into(),
                    comment.into(),
                    when.into(),
                ],
            )
            .await?;
        }
    }
    Ok(())
}

/// 책 — 프로젝트 · 목차(장) · 도입부 · 표지.
///
/// `published_upto` 가 NULL 이면 전부 공개 = 완결, 값이 있으면 그 장까지만 공개 = 연재중이다
/// (D-149). 홈의 "12장 · 연재중" 이 이 규약에서 나온다.
#[cfg(feature = "studio")]
async fn books(db: &DatabaseConnection, authors: &super::Authors) -> anyhow::Result<()> {
    use super::{content, days_ago, exec, exec_id, is_empty, photo_rel, to_html};

    if !is_empty(db, "book_projects").await? {
        return Ok(());
    }
    let file: content::BookFile = toml::from_str(content::BOOKS)?;
    for (i, b) in file.book.iter().enumerate() {
        let project_id = exec_id(
            db,
            "INSERT INTO book_projects(title, kind, genre, logline, synopsis, status, published_upto, created_by, created_at)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id",
            vec![
                b.title.clone().into(),
                b.kind.clone().into(),
                b.genre.clone().into(),
                b.logline.clone().into(),
                b.synopsis.trim().into(),
                b.status.clone().into(),
                b.published_upto.into(),
                authors.get(&b.author).copied().into(),
                // 파일의 첫 책이 가장 새 책이 되도록(홈 "서재 신간"은 최신순)
                days_ago(i as i64 * 11, i as i64).into(),
            ],
        )
        .await?;

        if !b.cover.is_empty() {
            exec(
                db,
                "INSERT INTO book_node_media(project_id, node_id, kind, stored_name, orig_name)
                 VALUES($1, NULL, 'image', $2, $3) ON CONFLICT DO NOTHING",
                vec![project_id.into(), photo_rel(&b.cover).into(), b.cover.clone().into()],
            )
            .await?;
        }

        // 목차: 장(chapter) 밑에 본문을 담는 절(section) 하나. 리더는 절만 그린다.
        for (n, title) in b.chapters.iter().enumerate() {
            let order = n as i64;
            let chapter_id = exec_id(
                db,
                "INSERT INTO book_nodes(project_id, parent_id, order_index, depth, kind, title, status)
                 VALUES($1, NULL, $2, 0, 'chapter', $3, 'approved') RETURNING id",
                vec![project_id.into(), order.into(), title.clone().into()],
            )
            .await?;
            // 도입부는 1장에만 싣는다 — 데모에 전권을 쓰지 않는다.
            let text = if n == 0 { to_html(&b.opening) } else { String::new() };
            exec(
                db,
                "INSERT INTO book_nodes(project_id, parent_id, order_index, depth, kind, title, content, char_count, status)
                 VALUES($1,$2,$3,1,'section',$4,$5,$6,'approved')",
                vec![
                    project_id.into(),
                    chapter_id.into(),
                    order.into(),
                    title.clone().into(),
                    text.clone().into(),
                    (text.chars().count() as i64).into(),
                ],
            )
            .await?;
        }
    }
    Ok(())
}

/// 홈 하단 배너 띠. 0건이면 띠 자체를 안 그리는 것이 정상이므로, 여기서만 데모를 채운다.
async fn banners(db: &DatabaseConnection) -> anyhow::Result<()> {
    use ondol_core::entities::banners;
    use ondol_core::sea_orm::{ActiveModelTrait, ActiveValue::Set};

    use super::{content, is_empty, photo_url};

    if !is_empty(db, "banners").await? {
        return Ok(());
    }
    let file: content::BannerFile = toml::from_str(content::BANNERS)?;
    for b in &file.banner {
        banners::ActiveModel {
            title: Set(b.title.clone()),
            image_url: Set(photo_url(&b.image)),
            link_url: Set(b.link.clone()),
            sort_order: Set(b.sort_order),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(db)
        .await?;
    }
    Ok(())
}
