use axum::extract::State;
use axum::response::Html;
use chrono::{DateTime, Utc};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use serde::Serialize;
use tower_sessions::Session;

use crate::auth::{current_user, level_of};
use crate::entities::{banners, poll_items, poll_votes, polls, popups};
use crate::error::Result;
use crate::AppState;

use super::{page_context, render};

// 게시판별 글 수, 최근 글의 작성자/게시판 조인은 sqlx로 처리한다.
#[derive(Serialize, sqlx::FromRow)]
struct BoardRow {
    id: i64,
    slug: String,
    name: String,
    description: String,
    group_name: String,
    post_count: i64,
}

#[derive(Serialize)]
struct GroupView {
    name: String,
    boards: Vec<BoardRow>,
}

#[derive(Serialize, sqlx::FromRow)]
struct RecentPost {
    id: i64,
    title: String,
    created_at: DateTime<Utc>,
    nickname: String,
    board_name: String,
    board_slug: String,
}

pub async fn index(State(state): State<AppState>, session: Session) -> Result<Html<String>> {
    let user = current_user(&state.db, &session).await?;
    // SQL에 박힌 표시 라벨(미분류 그룹 "기타", 게스트 접미 "(손님)")도 표시 언어로 (D-093 후속).
    let lang = crate::handlers::ui_lang(&state, &session).await;
    let etc = crate::i18n::translate(&lang, "common.etc");
    let gs = crate::i18n::translate(&lang, "common.guest_suffix");

    // 목록 레벨이 안 되는 게시판은 홈에서 숨긴다 (D-019)
    let boards = sqlx::query_as::<_, BoardRow>(
        &r#"SELECT b.id, b.slug, b.name, b.description,
                  COALESCE(g.name, '기타') AS group_name,
                  (SELECT COUNT(*) FROM posts p WHERE p.board_id = b.id AND NOT p.is_draft) AS post_count
           FROM boards b LEFT JOIN board_groups g ON g.id = b.group_id
           WHERE b.list_level <= $1
           ORDER BY COALESCE(g.sort_order, 999999), b.id"#
            .replace("'기타'", &format!("'{etc}'")),
    )
    .bind(level_of(&user))
    .fetch_all(&state.pool)
    .await?;

    // 게시판 그룹별로 묶는다 (D-009: 그룹은 표시 순서 sort_order 기준)
    let mut groups: Vec<GroupView> = Vec::new();
    for b in boards {
        match groups.last_mut() {
            Some(g) if g.name == b.group_name => g.boards.push(b),
            _ => groups.push(GroupView { name: b.group_name.clone(), boards: vec![b] }),
        }
    }

    // 최근 글도 목록 권한이 없는 게시판의 글은 숨긴다 (D-019)
    let recent = sqlx::query_as::<_, RecentPost>(
        &r#"SELECT p.id, p.title, p.created_at,
                  COALESCE(u.nickname, p.guest_name || ' (손님)') AS nickname,
                  b.name AS board_name, b.slug AS board_slug
           FROM posts p
           LEFT JOIN users u ON u.id = p.user_id
           JOIN boards b ON b.id = p.board_id
           WHERE b.list_level <= $1 AND NOT p.is_draft
           ORDER BY p.id DESC LIMIT 10"#
            .replace(" (손님)", &gs),
    )
    .bind(level_of(&user))
    .fetch_all(&state.pool)
    .await?;

    // 설문조사 위젯 (D-023): 가장 최근 활성 설문 + 내 투표 여부
    let poll = polls::Entity::find()
        .filter(polls::Column::IsActive.eq(true))
        .order_by_desc(polls::Column::Id)
        .one(&state.db)
        .await?;
    let (poll_items_list, poll_voted, poll_total) = match &poll {
        Some(p) => {
            let items = poll_items::Entity::find()
                .filter(poll_items::Column::PollId.eq(p.id))
                .order_by_asc(poll_items::Column::Id)
                .all(&state.db)
                .await?;
            let voted = match &user {
                Some(u) => poll_votes::Entity::find()
                    .filter(poll_votes::Column::PollId.eq(p.id))
                    .filter(poll_votes::Column::UserId.eq(u.id))
                    .one(&state.db)
                    .await?
                    .is_some(),
                None => false,
            };
            let total: i64 = items.iter().map(|i| i.votes).sum();
            (items, voted, total)
        }
        None => (Vec::new(), false, 0),
    };

    // 배너 / 팝업 (D-023)
    let banner_list = banners::Entity::find()
        .filter(banners::Column::IsActive.eq(true))
        .order_by_asc(banners::Column::SortOrder)
        .all(&state.db)
        .await?;
    let popup_list = popups::Entity::find()
        .filter(popups::Column::IsActive.eq(true))
        .order_by_asc(popups::Column::Id)
        .all(&state.db)
        .await?;

    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("board_groups", &groups);
    ctx.insert("recent_posts", &recent);
    ctx.insert("poll", &poll);
    ctx.insert("poll_items", &poll_items_list);
    ctx.insert("poll_voted", &poll_voted);
    ctx.insert("poll_total", &poll_total);
    ctx.insert("banners", &banner_list);
    ctx.insert("popups", &popup_list);

    // SEO (D-042): 홈 — WebSite(+사이트링크 검색창) + Organization 구조화 데이터
    let site_url = &state.config.site_url;
    let site_name = super::setting_value(&state, "site_name", "Ondol").await?;
    let mut organization = serde_json::json!({ "@type": "Organization", "name": site_name, "url": site_url });
    // GEO (D-110 P2): 외부 프로필(sameAs) — E-E-A-T 신호. 설정이 비면 키 자체를 생략.
    let sameas: Vec<String> =
        serde_json::from_str(&super::setting_value(&state, "geo_org_sameas", "[]").await?)
            .unwrap_or_default();
    if !sameas.is_empty() {
        organization["sameAs"] = serde_json::json!(sameas);
    }
    let graph = serde_json::json!({
        "@context": "https://schema.org",
        "@graph": [
            {
                "@type": "WebSite",
                "name": site_name,
                "url": site_url,
                "potentialAction": {
                    "@type": "SearchAction",
                    "target": { "@type": "EntryPoint", "urlTemplate": format!("{site_url}/search?q={{search_term_string}}") },
                    "query-input": "required name=search_term_string",
                },
            },
            organization,
        ],
    });
    ctx.insert("jsonld", &crate::seo::ld_json(&graph));
    render(&state, "index.html", &ctx)
}
