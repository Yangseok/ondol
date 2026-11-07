//! 운영자 입력 이름을 표시 언어로 (D-244) — 조회 쪽 배선.
//!
//! 규칙 자체는 [`crate::domain::localize`] 에 있고(순수), 여기에는 **그 규칙을 SQL 과
//! 엔티티에 붙이는 방법**만 둔다.
//!
//! # 왜 조인인가
//!
//! 게시판 이름은 홈·검색·스크랩·임시저장·글 상세·프로필 등 **10곳 넘는 쿼리**가 각자
//! 조회한다. 조회 후에 번역을 덧씌우려면 그 10곳이 모두 `board_id` 를 함께 뽑아 두고
//! 왕복을 한 번씩 더 해야 한다. 조인은 한 줄이고 왕복이 늘지 않는다.
//!
//! 조각을 문자열로 붙이지만 **바인딩은 유지한다** — 언어는 `$n` 파라미터로 넘긴다.
//! `format!` 로 값을 SQL 에 박는 것은 이 저장소가 이미 한 번 끊어 낸 안티패턴이다(D-142).

use sea_orm::EntityTrait;
use sqlx::PgPool;

use crate::entities::boards;
use crate::error::Result;

/// 표시용 게시판 이름 — 번역이 비었으면 원본.
pub const BOARD_NAME: &str = "COALESCE(NULLIF(bt.name, ''), b.name)";
/// 표시용 게시판 설명.
pub const BOARD_DESC: &str = "COALESCE(NULLIF(bt.description, ''), b.description)";
/// 표시용 그룹 이름 (`board_groups g` 를 조인한 쿼리에서).
pub const GROUP_NAME: &str = "COALESCE(NULLIF(gt.name, ''), g.name)";

/// `JOIN boards b` 가 있는 쿼리에 끼우는 번역 조인. `$n` 에 표시 언어를 바인딩한다.
pub fn board_join(lang_param: usize) -> String {
    format!(" LEFT JOIN board_translations bt ON bt.board_id = b.id AND bt.lang = ${lang_param}")
}

/// `LEFT JOIN board_groups g` 가 있는 쿼리에 끼우는 번역 조인.
pub fn group_join(lang_param: usize) -> String {
    format!(" LEFT JOIN board_group_translations gt ON gt.group_id = g.id AND gt.lang = ${lang_param}")
}

/// 한 게시판의 번역 한 줄 (없으면 `None`).
#[derive(sqlx::FromRow, Default)]
pub struct BoardText {
    pub name: String,
    pub description: String,
    pub categories: String,
}

pub async fn board_text(pool: &PgPool, board_id: i64, lang: &str) -> Result<Option<BoardText>> {
    Ok(sqlx::query_as::<_, BoardText>(
        "SELECT name, description, categories FROM board_translations WHERE board_id = $1 AND lang = $2",
    )
    .bind(board_id)
    .bind(lang)
    .fetch_optional(pool)
    .await?)
}

/// SeaORM 으로 읽은 게시판 모델의 표시 문구를 표시 언어로 바꾼다.
///
/// **`categories` 는 건드리지 않는다.** 그 문자열은 `posts.category` 에 저장된 값이자
/// 목록 필터가 되돌려 보내는 값이라, 번역하면 필터가 아무것도 못 찾는다.
/// 화면에 보일 이름표는 [`category_pairs`] 가 따로 만든다.
pub async fn localize_board(pool: &PgPool, board: &mut boards::Model, lang: &str) -> Result<()> {
    let Some(t) = board_text(pool, board.id, lang).await? else { return Ok(()) };
    board.name = crate::domain::localize::pick(Some(&t.name), &board.name).to_string();
    board.description =
        crate::domain::localize::pick(Some(&t.description), &board.description).to_string();
    Ok(())
}

/// 화면에 나가는 카테고리 한 칸.
///
/// `value` 는 **저장·필터에 쓰는 원본**, `label` 은 보여 줄 이름이다. 템플릿이 둘을 헷갈리면
/// 필터가 조용히 아무것도 못 찾으므로 이름을 분명히 갈라 둔다.
#[derive(serde::Serialize)]
pub struct Category {
    pub value: String,
    pub label: String,
}

/// 게시판의 카테고리를 표시 언어로. 필터 링크·글쓰기 폼은 `value` 를 쓴다.
pub async fn categories(
    pool: &PgPool,
    board: &boards::Model,
    lang: &str,
) -> Result<Vec<Category>> {
    let t = board_text(pool, board.id, lang).await?;
    Ok(crate::domain::localize::category_pairs(
        &board.categories,
        t.as_ref().map(|t| t.categories.as_str()),
    )
    .into_iter()
    .map(|(value, label)| Category { value, label })
    .collect())
}

/// 메뉴 제목을 표시 언어로 (`menu_id` → 제목). 트리를 만들기 전에 한 번 읽는다.
pub async fn menu_titles(
    pool: &PgPool,
    lang: &str,
) -> Result<std::collections::HashMap<i64, String>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT menu_id, title FROM menu_translations WHERE lang = $1 AND title <> ''",
    )
    .bind(lang)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

/// 관리 화면용 — 한 항목의 모든 언어 번역을 (언어, 값들)로 읽는다.
pub async fn all_menu_titles(
    pool: &PgPool,
    menu_id: i64,
) -> Result<std::collections::HashMap<String, String>> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT lang, title FROM menu_translations WHERE menu_id = $1")
            .bind(menu_id)
            .fetch_all(pool)
            .await?;
    Ok(rows.into_iter().collect())
}

pub async fn all_board_texts(
    pool: &PgPool,
    board_id: i64,
) -> Result<std::collections::HashMap<String, BoardText>> {
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT lang, name, description, categories FROM board_translations WHERE board_id = $1",
    )
    .bind(board_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(l, name, description, categories)| (l, BoardText { name, description, categories }))
        .collect())
}

pub async fn all_group_names(
    pool: &PgPool,
    group_id: i64,
) -> Result<std::collections::HashMap<String, String>> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT lang, name FROM board_group_translations WHERE group_id = $1")
            .bind(group_id)
            .fetch_all(pool)
            .await?;
    Ok(rows.into_iter().collect())
}

// ───────────────────────── 게시글 (D-290) ─────────────────────────
//
// 글은 게시판 이름과 달리 **조회 뒤에 덧씌운다.** 글 제목을 읽는 쿼리는 목록·홈 위젯·검색·
// 관련 글처럼 저마다 바인딩 번호가 다르고, 조인을 끼우면 그 번호를 하나하나 다시 매겨야 한다.
// 덧씌우기는 화면당 왕복 한 번이고, **기본 언어로 볼 때는 쿼리 자체를 건너뛴다** —
// 대부분의 방문이 기본 언어라 그쪽 비용은 0 이다.

/// 글 번역 한 줄.
#[derive(sqlx::FromRow, serde::Serialize, Clone, Default)]
pub struct PostText {
    pub lang: String,
    pub title: String,
    pub summary: String,
    pub content: String,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// 이 언어로 볼 때 번역을 찾아야 하나 — 기본 언어면 원본이 곧 그 언어다.
pub fn wants_post_translation(state: &crate::AppState, lang: &str) -> bool {
    lang != state.config.default_lang
}

/// 목록 행들에 제목(과 요약)을 덧씌운다. `id` 로 글 id 를 꺼내고 `apply` 로 써 넣는다.
///
/// ```ignore
/// overlay_posts(&state, &lang, &mut rows, |r| r.id, |r, t| {
///     r.title = pick(&t.title, &r.title);
/// }).await?;
/// ```
pub async fn overlay_posts<T>(
    state: &crate::AppState,
    lang: &str,
    rows: &mut [T],
    id: impl Fn(&T) -> i64,
    apply: impl Fn(&mut T, &PostText),
) -> Result<()> {
    if rows.is_empty() || !wants_post_translation(state, lang) {
        return Ok(());
    }
    let ids: Vec<i64> = rows.iter().map(&id).collect();
    let found: Vec<(i64, String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT post_id, title, summary, updated_at FROM post_translations
          WHERE lang = $1 AND post_id = ANY($2)",
    )
    .bind(lang)
    .bind(&ids)
    .fetch_all(&state.pool)
    .await?;
    if found.is_empty() {
        return Ok(());
    }
    let map: std::collections::HashMap<i64, PostText> = found
        .into_iter()
        .map(|(pid, title, summary, updated_at)| {
            (pid, PostText { lang: lang.to_string(), title, summary, content: String::new(), updated_at })
        })
        .collect();
    for r in rows.iter_mut() {
        if let Some(t) = map.get(&id(r)) {
            apply(r, t);
        }
    }
    Ok(())
}

/// 번역이 비었으면 원본 — 덧씌우기 콜백이 쓰는 한 줄짜리.
pub fn pick_owned(translated: &str, original: &str) -> String {
    crate::domain::localize::pick(Some(translated), original).to_string()
}

/// 한 글의 한 언어 번역 (없으면 `None`).
pub async fn post_text(pool: &PgPool, post_id: i64, lang: &str) -> Result<Option<PostText>> {
    Ok(sqlx::query_as::<_, PostText>(
        "SELECT lang, title, summary, content, updated_at FROM post_translations
          WHERE post_id = $1 AND lang = $2",
    )
    .bind(post_id)
    .bind(lang)
    .fetch_optional(pool)
    .await?)
}

/// 번역 화면용 — 한 글의 모든 언어 번역.
pub async fn all_post_texts(
    pool: &PgPool,
    post_id: i64,
) -> Result<std::collections::HashMap<String, PostText>> {
    let rows: Vec<PostText> = sqlx::query_as(
        "SELECT lang, title, summary, content, updated_at FROM post_translations WHERE post_id = $1",
    )
    .bind(post_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|t| (t.lang.clone(), t)).collect())
}

/// 번역 저장 — 셋 다 비면 행을 지운다(빈 행은 원문 폴백을 막는다). 본문은 호출부가 정화해 넘긴다.
pub async fn save_post_text(
    pool: &PgPool,
    post_id: i64,
    lang: &str,
    title: &str,
    summary: &str,
    content: &str,
) -> Result<()> {
    if crate::domain::localize::post_translation_is_empty(title, summary, content) {
        sqlx::query("DELETE FROM post_translations WHERE post_id = $1 AND lang = $2")
            .bind(post_id)
            .bind(lang)
            .execute(pool)
            .await?;
        return Ok(());
    }
    let content = if crate::domain::localize::html_is_blank(content) { "" } else { content };
    sqlx::query(
        "INSERT INTO post_translations(post_id, lang, title, summary, content, updated_at)
         VALUES($1,$2,$3,$4,$5, now())
         ON CONFLICT (post_id, lang) DO UPDATE
            SET title = EXCLUDED.title, summary = EXCLUDED.summary,
                content = EXCLUDED.content, updated_at = now()",
    )
    .bind(post_id)
    .bind(lang)
    .bind(title.trim())
    .bind(summary.trim())
    .bind(content)
    .execute(pool)
    .await?;
    Ok(())
}

/// 태그 한 칸 — `value` 는 주소·필터에 쓰는 원본, `label` 은 보여 줄 이름 (D-290).
#[derive(serde::Serialize, Clone)]
pub struct TagItem {
    pub value: String,
    pub label: String,
}

/// 주어진 태그들의 표시 이름(이 언어 번역이 있는 것만). 기본 언어면 빈 사전 — 쿼리하지 않는다.
pub async fn tag_labels(
    state: &crate::AppState,
    lang: &str,
    tags: &[String],
) -> Result<std::collections::HashMap<String, String>> {
    if tags.is_empty() || !wants_post_translation(state, lang) {
        return Ok(Default::default());
    }
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT tag, label FROM tag_translations WHERE lang = $1 AND tag = ANY($2) AND label <> ''",
    )
    .bind(lang)
    .bind(tags)
    .fetch_all(&state.pool)
    .await?;
    Ok(rows.into_iter().collect())
}

/// 태그 목록을 (값, 이름) 쌍으로.
pub async fn tag_items(state: &crate::AppState, lang: &str, tags: &[String]) -> Result<Vec<TagItem>> {
    let labels = tag_labels(state, lang, tags).await?;
    Ok(tags
        .iter()
        .map(|t| TagItem { value: t.clone(), label: labels.get(t).cloned().unwrap_or_else(|| t.clone()) })
        .collect())
}

/// 관리 화면용 — 쓰이는 태그 전부와 언어별 번역.
#[derive(serde::Serialize)]
pub struct TagRow {
    pub tag: String,
    pub count: i64,
    pub labels: std::collections::HashMap<String, String>,
}

pub async fn all_tags_with_labels(pool: &PgPool, q: &str) -> Result<Vec<TagRow>> {
    let tags: Vec<(String, i64)> = sqlx::query_as(
        "SELECT tag, COUNT(*) FROM post_tags WHERE ($1 = '' OR tag ILIKE '%' || $1 || '%')
          GROUP BY tag ORDER BY COUNT(*) DESC, tag",
    )
    .bind(q)
    .fetch_all(pool)
    .await?;
    let tr: Vec<(String, String, String)> =
        sqlx::query_as("SELECT tag, lang, label FROM tag_translations").fetch_all(pool).await?;
    let mut by_tag: std::collections::HashMap<String, std::collections::HashMap<String, String>> =
        Default::default();
    for (tag, lang, label) in tr {
        by_tag.entry(tag).or_default().insert(lang, label);
    }
    Ok(tags
        .into_iter()
        .map(|(tag, count)| {
            let labels = by_tag.remove(&tag).unwrap_or_default();
            TagRow { tag, count, labels }
        })
        .collect())
}

/// 태그 이름 저장 — 비우면 지운다.
pub async fn save_tag_label(pool: &PgPool, tag: &str, lang: &str, label: &str) -> Result<()> {
    if label.trim().is_empty() {
        sqlx::query("DELETE FROM tag_translations WHERE tag = $1 AND lang = $2")
            .bind(tag)
            .bind(lang)
            .execute(pool)
            .await?;
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO tag_translations(tag, lang, label) VALUES($1,$2,$3)
         ON CONFLICT (tag, lang) DO UPDATE SET label = EXCLUDED.label",
    )
    .bind(tag)
    .bind(lang)
    .bind(label.trim())
    .execute(pool)
    .await?;
    Ok(())
}

/// 검색 절에 끼우는 번역 검색 — 영어 화면에서 영어로 찾아도 걸리게 한다. `$n` 은 검색어 패턴.
pub fn post_search_or(like_param: usize) -> String {
    format!(
        " OR EXISTS (SELECT 1 FROM post_translations ptr WHERE ptr.post_id = p.id
                     AND (ptr.title ILIKE ${like_param} OR ptr.content ILIKE ${like_param}))"
    )
}

// ───────────────────────── 저장 ─────────────────────────

/// 번역 한 줄을 넣거나 갱신한다. **전부 비면 행을 지운다** — 빈 행을 남겨 두면
/// "번역했는데 빈 값"과 "번역 안 함"이 구분되지 않는다.
pub async fn save_menu_title(pool: &PgPool, menu_id: i64, lang: &str, title: &str) -> Result<()> {
    if title.trim().is_empty() {
        sqlx::query("DELETE FROM menu_translations WHERE menu_id = $1 AND lang = $2")
            .bind(menu_id)
            .bind(lang)
            .execute(pool)
            .await?;
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO menu_translations(menu_id, lang, title) VALUES($1,$2,$3)
         ON CONFLICT (menu_id, lang) DO UPDATE SET title = EXCLUDED.title",
    )
    .bind(menu_id)
    .bind(lang)
    .bind(title.trim())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn save_board_text(
    pool: &PgPool,
    board_id: i64,
    lang: &str,
    t: &BoardText,
) -> Result<()> {
    if t.name.trim().is_empty() && t.description.trim().is_empty() && t.categories.trim().is_empty()
    {
        sqlx::query("DELETE FROM board_translations WHERE board_id = $1 AND lang = $2")
            .bind(board_id)
            .bind(lang)
            .execute(pool)
            .await?;
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO board_translations(board_id, lang, name, description, categories)
         VALUES($1,$2,$3,$4,$5)
         ON CONFLICT (board_id, lang) DO UPDATE
            SET name = EXCLUDED.name, description = EXCLUDED.description,
                categories = EXCLUDED.categories",
    )
    .bind(board_id)
    .bind(lang)
    .bind(t.name.trim())
    .bind(t.description.trim())
    .bind(t.categories.trim())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn save_group_name(pool: &PgPool, group_id: i64, lang: &str, name: &str) -> Result<()> {
    if name.trim().is_empty() {
        sqlx::query("DELETE FROM board_group_translations WHERE group_id = $1 AND lang = $2")
            .bind(group_id)
            .bind(lang)
            .execute(pool)
            .await?;
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO board_group_translations(group_id, lang, name) VALUES($1,$2,$3)
         ON CONFLICT (group_id, lang) DO UPDATE SET name = EXCLUDED.name",
    )
    .bind(group_id)
    .bind(lang)
    .bind(name.trim())
    .execute(pool)
    .await?;
    Ok(())
}

/// 시드 경로의 오류 변환.
///
/// `AppError` 는 `Display` 를 일부러 구현하지 않는다 — 응답 경로가 `IntoResponse` 만 쓰고,
/// 내부 상세가 사용자에게 새지 않게 하려는 설계다(error.rs). 기동 로그에는 남겨야 하므로
/// 여기서만 `Debug` 표현으로 옮긴다.
fn seed_err(e: crate::error::AppError) -> anyhow::Error {
    anyhow::anyhow!("{e:?}")
}

/// 시드가 카탈로그 키로 3언어를 한 번에 채울 때 쓴다 (D-244).
///
/// 시드 항목은 우리가 문구를 갖고 있으므로 운영자가 손으로 3벌을 쓸 이유가 없다.
/// 운영자가 나중에 고치면 그 값이 이긴다 — 여기서 넣는 것은 **초기값**이다.
pub async fn seed_menu_langs(pool: &PgPool, menu_id: i64, key: &str) -> anyhow::Result<()> {
    for lang in crate::i18n::available() {
        save_menu_title(pool, menu_id, &lang, &crate::i18n::translate(&lang, key))
            .await
            .map_err(seed_err)?;
    }
    Ok(())
}

pub async fn seed_board_langs(
    pool: &PgPool,
    board_id: i64,
    name_key: &str,
    desc_key: &str,
    cats_key: &str,
) -> anyhow::Result<()> {
    for lang in crate::i18n::available() {
        let t = BoardText {
            name: crate::i18n::translate(&lang, name_key),
            description: crate::i18n::translate(&lang, desc_key),
            categories: if cats_key.is_empty() {
                String::new()
            } else {
                crate::i18n::translate(&lang, cats_key)
            },
        };
        save_board_text(pool, board_id, &lang, &t).await.map_err(seed_err)?;
    }
    Ok(())
}

pub async fn seed_group_langs(pool: &PgPool, group_id: i64, key: &str) -> anyhow::Result<()> {
    for lang in crate::i18n::available() {
        save_group_name(pool, group_id, &lang, &crate::i18n::translate(&lang, key))
            .await
            .map_err(seed_err)?;
    }
    Ok(())
}

/// 게시판 id 를 slug 로 찾는다 — 시드가 방금 만든 것을 다시 집을 때.
pub async fn board_id_by_slug(
    db: &sea_orm::DatabaseConnection,
    slug: &str,
) -> anyhow::Result<Option<i64>> {
    use sea_orm::{ColumnTrait, QueryFilter};
    Ok(boards::Entity::find()
        .filter(boards::Column::Slug.eq(slug))
        .one(db)
        .await?
        .map(|b| b.id))
}
