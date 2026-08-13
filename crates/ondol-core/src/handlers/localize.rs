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
