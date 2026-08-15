//! 홈 섹션 데이터 로더 (D-235) — 편집형 홈이 쓰는 읽기 전용 쿼리 모델.
//!
//! **왜 코어에 있나**: 로더가 테마 안에 있으면 Rust 코드가 테마 패키지(D-066)에 들어가는
//! 모순이 된다. 그래서 코어가 컨텍스트에 항상 실어 주고, **쓸지 말지는 템플릿이 고른다** —
//! 코어 기본 홈(templates/index.html)은 게시판 목록형이라 이 중 아무것도 안 쓴다.
//!
//! **왜 application 층이 없나**: 전부 읽기 전용 조회다. 불변식도 상태 전이도 없어
//! 유스케이스를 만들 것이 없다(D-036 과설계 금지, DDD-MIGRATION "읽기 전용은 쿼리 모델로").
//!
//! **권한**: 게시판 글을 읽는 것은 전부 `b.list_level <= $level` + `NOT is_draft` +
//! `NOT is_secret` 이다(D-019). 홈은 비로그인이 보는 첫 화면이라 여기서 새면 곧바로 유출이다.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;

use crate::error::Result;

/// ① 오늘의 픽 — 사진이 있는 최신 글 1건.
#[derive(Serialize, sqlx::FromRow)]
pub struct CoverPick {
    pub id: i64,
    pub title: String,
    pub excerpt: String,
    pub image: String,
    pub board_name: String,
    pub author: String,
    pub created_at: DateTime<Utc>,
    /// 읽는 데 걸리는 분 — 본문 길이 기준의 어림값(분당 500자).
    pub read_min: i64,
}

/// ①② 인기글 — **한 번 읽어 둘이 나눠 쓴다.** 히어로가 앞 3건, 커뮤니티 블록이 전체.
/// 같은 순위표를 두 번 조회하면 집계 사이에 추천이 들어와 두 곳의 순위가 갈릴 수 있다.
#[derive(Serialize, sqlx::FromRow)]
pub struct HotPost {
    pub id: i64,
    pub title: String,
    pub category: String,
    pub board_name: String,
    pub board_slug: String,
    pub author: String,
    pub likes: i64,
    pub comments: i64,
    pub created_at: DateTime<Utc>,
}

/// ② 게시판 칩 줄.
#[derive(Serialize, sqlx::FromRow)]
pub struct BoardChip {
    pub slug: String,
    pub name: String,
}

/// ② 갤러리 썸네일 — 첨부 이미지가 있는 갤러리 스킨 게시판의 최신 글.
#[derive(Serialize, sqlx::FromRow)]
pub struct GalleryShot {
    pub id: i64,
    pub title: String,
    pub image: String,
}

/// ③ 읽을거리 — 사진이 있는 글(커버 제외).
#[derive(Serialize, sqlx::FromRow)]
pub struct ReadItem {
    pub id: i64,
    pub title: String,
    pub kicker: String,
    pub author: String,
    pub image: String,
    pub created_at: DateTime<Utc>,
}

/// 오늘의 활동량 — 0이면 템플릿이 문장을 통째로 생략한다.
#[derive(Serialize, sqlx::FromRow, Default)]
pub struct TodayStat {
    pub posts: i64,
    pub comments: i64,
}

/// ④ 새로 들어온 상품 (feature `shop`).
#[derive(Serialize, sqlx::FromRow)]
pub struct ProductCard {
    pub id: i64,
    pub name: String,
    pub price: i64,
    pub image: String,
}

/// ④ 이번 주 무대 (feature `reserve`).
///
/// `reservation_slots` 에는 이미지 컬럼이 없다 — 사진은 **테마가 회차 모양으로 고른다**
/// (themes/reserve 가 쓰는 것과 같은 규약). 그래서 여기서는 지정석/정원 구분만 넘긴다.
#[derive(Serialize, sqlx::FromRow)]
pub struct StageCard {
    pub id: i64,
    pub title: String,
    pub venue: String,
    pub starts_at: Option<DateTime<Utc>>,
    /// 지정석형은 등급 최저가, 정원형은 회차 단가.
    pub price_from: i64,
    /// 지정석형(capacity IS NULL)인가 — 템플릿이 사진과 문구를 이걸로 고른다.
    pub seated: bool,
    /// 정원형 잔여 수량. 지정석형은 None.
    pub remaining: Option<i64>,
}

/// ⑤ 방금 정리된 문서 (feature `wiki`).
#[derive(Serialize, sqlx::FromRow)]
pub struct WikiEdit {
    pub title: String,
    pub editor: String,
    pub comment: String,
    pub created_at: DateTime<Utc>,
    /// 이번 판에서 늘어난 글자 수(줄었으면 음수).
    pub delta: i64,
}

/// ⑤ 서재 신간 (feature `studio`).
#[derive(Serialize, sqlx::FromRow)]
pub struct BookCard {
    pub id: i64,
    pub title: String,
    pub cover: String,
    /// 공개된 장 수.
    pub chapters: i64,
    /// 연재중인가 — `published_upto` 가 정해져 있으면 아직 뒤가 남았다는 뜻이다.
    pub serial: bool,
}

/// 목록 권한이 없는 게시판을 걸러 내는 공통 조건 (D-019).
const VISIBLE: &str =
    "b.list_level <= $1 AND b.audience = 'site' AND NOT p.is_draft AND NOT p.is_secret";

/// ① 오늘의 픽. 사진 있는 글이 하나도 없으면 `None` — 템플릿이 히어로를 전폭으로 바꾼다.
pub async fn cover_pick(
    pool: &PgPool,
    level: i64,
    guest: &str,
    lang: &str,
) -> Result<Option<CoverPick>> {
    Ok(sqlx::query_as::<_, CoverPick>(&format!(
        "SELECT p.id, p.title,
                LEFT(COALESCE(NULLIF(p.summary, ''), p.content), 200) AS excerpt,
                p.cover_image AS image, {bname} AS board_name,
                COALESCE(u.nickname, p.guest_name || ' (손님)') AS author,
                p.created_at,
                GREATEST(1, LENGTH(p.content) / 500)::BIGINT AS read_min
           FROM posts p
           JOIN boards b ON b.id = p.board_id
           LEFT JOIN users u ON u.id = p.user_id{bjoin}
          WHERE {VISIBLE} AND p.cover_image <> ''
          ORDER BY p.created_at DESC, p.id DESC LIMIT 1",
        bname = super::super::localize::BOARD_NAME,
        bjoin = super::super::localize::board_join(2)
    )
    .replace(" (손님)", guest))
    .bind(level)
    .bind(lang)
    .fetch_optional(pool)
    .await?)
}

/// ①② 인기글 — 최근 14일, `likes - dislikes` 내림차순.
///
/// `post_votes` 를 다시 집계하지 않는다. `posts.likes/dislikes` 가 투표 시점에 갱신되는
/// 정본이고(추천 핸들러), 홈은 가장 뜨거운 경로라 표 하나로 끝내는 편이 맞다.
///
/// **사진 있는 글은 뺀다.** 그건 ③ 읽을거리가 가져가는 것이라, 여기 두면 같은 글이 홈에
/// 두 번 나온다. 게시판 이름으로 가르지 않는 이유는 코어가 `magazine` 같은 slug 를 알면
/// 그 이름을 안 쓰는 파생에서 조용히 틀리기 때문이다 — 가르는 축은 **콘텐츠의 모양**이다.
pub async fn hot_posts(
    pool: &PgPool,
    level: i64,
    guest: &str,
    lang: &str,
    limit: i64,
) -> Result<Vec<HotPost>> {
    Ok(sqlx::query_as::<_, HotPost>(&format!(
        "SELECT p.id, p.title, p.category, {bname} AS board_name, b.slug AS board_slug,
                COALESCE(u.nickname, p.guest_name || ' (손님)') AS author,
                p.likes,
                (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comments,
                p.created_at
           FROM posts p
           JOIN boards b ON b.id = p.board_id
           LEFT JOIN users u ON u.id = p.user_id{bjoin}
          WHERE {VISIBLE} AND p.cover_image = '' AND p.created_at > now() - interval '14 days'
          ORDER BY (p.likes - p.dislikes) DESC, p.id DESC LIMIT $2",
        bname = super::super::localize::BOARD_NAME,
        bjoin = super::super::localize::board_join(3)
    )
    .replace(" (손님)", guest))
    .bind(level)
    .bind(limit)
    .bind(lang)
    .fetch_all(pool)
    .await?)
}

/// ② 칩 줄에 쓸 게시판 목록(목록 권한이 있는 것만).
pub async fn board_chips(pool: &PgPool, level: i64, lang: &str) -> Result<Vec<BoardChip>> {
    Ok(sqlx::query_as::<_, BoardChip>(&format!(
        "SELECT b.slug, {bname} AS name FROM boards b{bjoin}
          WHERE b.list_level <= $1 AND b.audience = 'site' ORDER BY b.id LIMIT 8",
        bname = super::super::localize::BOARD_NAME,
        bjoin = super::super::localize::board_join(2)
    ))
    .bind(level)
    .bind(lang)
    .fetch_all(pool)
    .await?)
}

/// ② 갤러리 썸네일. 게시판 **이름이 아니라 스킨**으로 고른다 — `gallery` 라는 slug 를 코어가
/// 알고 있으면 그 이름을 안 쓰는 파생에서 조용히 빈 섹션이 된다.
pub async fn gallery_shots(pool: &PgPool, level: i64, limit: i64) -> Result<Vec<GalleryShot>> {
    Ok(sqlx::query_as::<_, GalleryShot>(&format!(
        "SELECT p.id, p.title, a.stored_name AS image
           FROM posts p
           JOIN boards b ON b.id = p.board_id
           JOIN LATERAL (
                SELECT at.stored_name FROM attachments at
                 WHERE at.post_id = p.id
                   AND at.stored_name ~* '\\.(webp|jpe?g|png|gif|avif)$'
                 ORDER BY at.id LIMIT 1
           ) a ON TRUE
          WHERE {VISIBLE} AND b.skin = 'gallery'
          ORDER BY p.created_at DESC, p.id DESC LIMIT $2"
    ))
    .bind(level)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// ③ 읽을거리 — 사진이 있는 글에서 커버(①)를 뺀 최신 목록.
pub async fn read_items(
    pool: &PgPool,
    level: i64,
    guest: &str,
    lang: &str,
    exclude: Option<i64>,
    limit: i64,
) -> Result<Vec<ReadItem>> {
    Ok(sqlx::query_as::<_, ReadItem>(&format!(
        "SELECT p.id, p.title,
                COALESCE(NULLIF(p.category, ''), {bname}) AS kicker,
                COALESCE(u.nickname, p.guest_name || ' (손님)') AS author,
                p.cover_image AS image, p.created_at
           FROM posts p
           JOIN boards b ON b.id = p.board_id
           LEFT JOIN users u ON u.id = p.user_id{bjoin}
          WHERE {VISIBLE} AND p.cover_image <> '' AND p.id <> $2
          ORDER BY p.created_at DESC, p.id DESC LIMIT $3",
        bname = super::super::localize::BOARD_NAME,
        bjoin = super::super::localize::board_join(4)
    )
    .replace(" (손님)", guest))
    .bind(level)
    .bind(exclude.unwrap_or(0))
    .bind(limit)
    .bind(lang)
    .fetch_all(pool)
    .await?)
}

/// 오늘 올라온 글·댓글 수 (커뮤니티 섹션 부제).
pub async fn today_stat(pool: &PgPool, level: i64) -> Result<TodayStat> {
    Ok(sqlx::query_as::<_, TodayStat>(
        "SELECT
           (SELECT COUNT(*) FROM posts p JOIN boards b ON b.id = p.board_id
             WHERE b.list_level <= $1 AND b.audience = 'site' AND NOT p.is_draft
               AND p.created_at >= date_trunc('day', now())) AS posts,
           (SELECT COUNT(*) FROM comments c
              JOIN posts p ON p.id = c.post_id JOIN boards b ON b.id = p.board_id
             WHERE b.list_level <= $1 AND b.audience = 'site' AND NOT p.is_draft
               AND c.created_at >= date_trunc('day', now())) AS comments",
    )
    .bind(level)
    .fetch_one(pool)
    .await?)
}

/// ④ 새로 들어온 상품 (feature `shop`).
#[cfg(feature = "shop")]
pub async fn new_products(pool: &PgPool, limit: i64) -> Result<Vec<ProductCard>> {
    Ok(sqlx::query_as::<_, ProductCard>(
        "SELECT id, name, price, image FROM shop_products
          WHERE is_active ORDER BY created_at DESC, id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// ④ 이번 주 무대 (feature `reserve`) — 판매중이고 아직 시작하지 않은 회차 중 가까운 순.
///
/// **공연당 한 번만** 보여 준다(`DISTINCT ON (title)`). 회차가 곧 행이라 그냥 시각 순으로
/// 뽑으면 인기 공연의 토요일·일요일 회차가 두 칸을 다 먹고, 홈에는 공연이 하나만 있는 것처럼 보인다.
#[cfg(feature = "reserve")]
pub async fn upcoming_stages(pool: &PgPool, limit: i64) -> Result<Vec<StageCard>> {
    Ok(sqlx::query_as::<_, StageCard>(
        "SELECT * FROM (
         SELECT DISTINCT ON (s.title)
                s.id, s.title, s.venue, s.starts_at,
                COALESCE((SELECT MIN(g.price) FROM reservation_grades g WHERE g.slot_id = s.id),
                         s.price) AS price_from,
                (s.capacity IS NULL) AS seated,
                CASE WHEN s.capacity IS NULL THEN NULL
                     ELSE s.capacity - COALESCE((SELECT SUM(bk.qty)::BIGINT FROM bookings bk
                                                  WHERE bk.slot_id = s.id AND bk.status = 'confirmed'), 0)
                END AS remaining
           FROM reservation_slots s
          WHERE s.is_active AND s.starts_at > now()
          ORDER BY s.title, s.starts_at
         ) first_of_each
         ORDER BY starts_at LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// ⑤ 방금 정리된 문서 (feature `wiki`) — 문서별 최신 승인 리비전 1건씩.
///
/// 증감(`delta`)은 직전 판과의 글자 수 차다. 창 함수로 한 번에 구한다 —
/// 문서마다 이전 판을 다시 조회하면 5문서에 6쿼리가 된다.
#[cfg(feature = "wiki")]
pub async fn recent_wiki_edits(pool: &PgPool, limit: i64) -> Result<Vec<WikiEdit>> {
    Ok(sqlx::query_as::<_, WikiEdit>(
        "WITH rev AS (
           SELECT r.id, r.page_id, r.editor_id, r.editor_name, r.comment, r.created_at,
                  LENGTH(r.content) AS len,
                  LAG(LENGTH(r.content)) OVER (PARTITION BY r.page_id ORDER BY r.id) AS prev_len,
                  ROW_NUMBER() OVER (PARTITION BY r.page_id ORDER BY r.id DESC) AS rn
             FROM wiki_revisions r WHERE NOT r.pending
         )
         SELECT w.title,
                COALESCE(u.nickname, NULLIF(rev.editor_name, ''), '') AS editor,
                rev.comment, rev.created_at,
                (rev.len - COALESCE(rev.prev_len, 0))::BIGINT AS delta
           FROM rev
           JOIN wiki_pages w ON w.id = rev.page_id
           LEFT JOIN users u ON u.id = rev.editor_id
          WHERE rev.rn = 1
          ORDER BY rev.created_at DESC, rev.id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// ⑤ 서재 신간 (feature `studio`).
///
/// `published_upto` 가 NULL 이면 **전부 공개** = 완결, 값이 있으면 그 장까지만 공개 = 연재중이다
/// (D-149). 표지는 책 레벨 미디어(`book_node_media.node_id IS NULL`).
#[cfg(feature = "studio")]
pub async fn new_books(pool: &PgPool, limit: i64) -> Result<Vec<BookCard>> {
    Ok(sqlx::query_as::<_, BookCard>(
        "SELECT b.id, b.title,
                COALESCE((SELECT m.stored_name FROM book_node_media m
                           WHERE m.project_id = b.id AND m.node_id IS NULL AND m.kind = 'image'
                           LIMIT 1), '') AS cover,
                COALESCE(b.published_upto,
                         (SELECT COUNT(*) FROM book_nodes n
                           WHERE n.project_id = b.id AND n.kind = 'chapter')) AS chapters,
                (b.published_upto IS NOT NULL) AS serial
           FROM book_projects b
          WHERE b.status = 'published'
          ORDER BY b.created_at DESC, b.id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?)
}
