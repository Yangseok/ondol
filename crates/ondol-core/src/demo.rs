//! 파생 포트폴리오 데모 시드 툴킷 (D-142 → D-286) — 사이트 크레이트가 공유한다.
//!
//! 파생 사이트 10벌의 `init_db()` 가 각자 복붙해 들고 있던 골격을 한 곳으로 모았다:
//! 그룹/게시판 멱등 생성 · 데모 글·댓글 1회 적재 · 데모 회원 · 설정(테마) 1회 활성 ·
//! 회원 프로필 JSON(D-132). 한 사이트에서 고친 것이 나머지 아홉에 전파되지 않는 구조였고
//! (D-142 가 `seed_headless_api_client` 에서 겪은 것과 같다), 실제로 "첫 시드에 테마 활성"은
//! SeaORM 분기와 생 SQL 두 가지 답으로 갈려 있었고 프로필 JSON 은 두 사본이 DB 오류를 삼키고
//! 있었다. 여기 모인 함수는 코어 통합 테스트(`tests/demo_seed.rs`)가 덮는다 — 사이트
//! 크레이트에는 단위 테스트가 없다(D-135).
//!
//! 전부 **멱등**이다 — 재기동·부분 실패 후 재기동에 중복이 쌓이지 않는다(D-005 정신).
//! 사이트는 **데이터(이름·글·사진)** 만 들고, 어떻게 넣는지는 여기가 안다.
//!
//! 헤드리스 프런트(트랙 B, D-111)가 붙을 OAuth 클라이언트 시드([`seed_headless_api_client`])가
//! 이 모듈의 시작이었다 — 예전에는 사이트 9벌에 같은 함수가 복붙돼 있었고(~300줄), 그중
//! 존재 확인 쿼리만 **파라미터 바인딩 없이 `format!` 로 SQL 을 조립**하고 있었다. 상수라
//! 실 익스플로잇은 없었지만, 새 파생 사이트를 만들 때마다 이 안티패턴이 함께 복사되는 구조였다.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::Json;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, Set, Statement,
};

use crate::entities::{board_groups, boards, posts, site_settings, users};
use crate::AppState;

/// 데모 클라이언트 시크릿의 환경변수 이름.
/// 미설정이면 사이트가 넘긴 기본값을 쓴다(포트폴리오 데모 전제) — **운영 배포는 반드시 설정**한다.
pub const DEMO_SECRET_ENV: &str = "HEADLESS_DEMO_SECRET";

/// 헤드리스 데모 OAuth 클라이언트를 멱등 시드한다.
///
/// 이미 있으면 스코프만 갱신한다(기존 데모 DB 에도 스코프 변경이 반영되도록).
/// 시크릿은 bcrypt 해시로 저장하며, `HEADLESS_DEMO_SECRET` 이 있으면 그 값을 우선한다 —
/// 소스에 적힌 비밀번호가 그대로 배포본의 자격증명이 되는 것을 막는 탈출구다.
pub async fn seed_headless_api_client(
    db: &DatabaseConnection,
    client_id: &str,
    default_secret: &str,
    name: &str,
    description: &str,
    scopes: &str,
) -> anyhow::Result<()> {
    let exists = db
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM api_clients WHERE client_id = $1",
            [client_id.into()],
        ))
        .await?
        .is_some();
    if exists {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE api_clients SET scopes = $2 WHERE client_id = $1",
            [client_id.into(), scopes.into()],
        ))
        .await?;
        return Ok(());
    }

    let secret = std::env::var(DEMO_SECRET_ENV).unwrap_or_else(|_| default_secret.to_string());
    if secret == default_secret {
        tracing::warn!(
            client = client_id,
            "데모 클라이언트가 소스의 기본 시크릿을 사용한다 — 운영 배포라면 {} 를 설정하세요",
            DEMO_SECRET_ENV
        );
    }
    // secret 은 bcrypt 해시로 저장(코어 pwhash::verify 와 동일 방식).
    let secret_hash = bcrypt::hash(&secret, bcrypt::DEFAULT_COST)?;
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO api_clients(client_id, secret_hash, name, description, scopes, write_mode, is_active, verified, is_test)
         VALUES($1,$2,$3,$4,$5,'user',TRUE,TRUE,TRUE)",
        [
            client_id.into(),
            secret_hash.into(),
            name.into(),
            description.into(),
            scopes.into(),
        ],
    ))
    .await?;
    Ok(())
}

// ───────────────────── 그룹 · 게시판 ─────────────────────

/// 게시판 그룹을 **이름으로** 멱등 생성하고 id 를 돌려준다(있으면 그대로).
pub async fn ensure_group(db: &DatabaseConnection, name: &str, sort_order: i64) -> anyhow::Result<i64> {
    if let Some(g) = board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq(name))
        .one(db)
        .await?
    {
        return Ok(g.id);
    }
    let g = board_groups::ActiveModel {
        name: Set(name.to_string()),
        sort_order: Set(sort_order),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(g.id)
}

/// 데모 게시판 명세 — 사이트가 정하는 것만. 나머지(열람 레벨·포인트·스킨)는 코어 시드
/// (`db::seed`)와 같은 기본값이라 사이트마다 다르게 적을 이유가 없다.
#[derive(Debug, Clone, Copy)]
pub struct BoardSpec<'a> {
    /// 코어 시드(notice/free/qna)와 겹치지 않는 slug — 멱등 키다.
    pub slug: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    /// `|` 구분 카테고리. 빈 문자열이면 미사용.
    pub categories: &'a str,
    /// 글쓰기 레벨 — 개방형(커뮤니티·포럼)은 1, 편집형(블로그·매거진·채용·매물)은 2.
    pub write_level: i64,
}

/// 게시판을 **slug 로** 멱등 생성하고 id 를 돌려준다(있으면 그대로 — 관리자가 고친 설정을 덮지 않는다).
pub async fn ensure_board(db: &DatabaseConnection, group_id: i64, spec: &BoardSpec<'_>) -> anyhow::Result<i64> {
    if let Some(b) = boards::Entity::find()
        .filter(boards::Column::Slug.eq(spec.slug))
        .one(db)
        .await?
    {
        return Ok(b.id);
    }
    let b = boards::ActiveModel {
        slug: Set(spec.slug.to_string()),
        name: Set(spec.name.to_string()),
        description: Set(spec.description.to_string()),
        group_id: Set(Some(group_id)),
        categories: Set(spec.categories.to_string()),
        skin: Set("list".to_string()),
        list_level: Set(1),
        read_level: Set(1),
        write_level: Set(spec.write_level),
        comment_level: Set(1),
        download_level: Set(1),
        point_write: Set(10),
        point_comment: Set(5),
        point_download: Set(0),
        manager_id: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(b.id)
}

/// 게시판에 글이 하나도 없는가 — "데모 글은 첫 시드에서만"의 가드.
///
/// 가드를 삽입 함수 안에 넣지 않은 이유: 작성자 회원 시드처럼 **첫 시드에서만** 해야 할 일이
/// 글 삽입 **앞**에 있다. 호출자가 `if board_is_empty { … }` 로 감싼다.
pub async fn board_is_empty(db: &DatabaseConnection, board_id: i64) -> anyhow::Result<bool> {
    Ok(posts::Entity::find()
        .filter(posts::Column::BoardId.eq(board_id))
        .count(db)
        .await?
        == 0)
}

// ───────────────────── 회원 ─────────────────────

/// 코어 시드가 만든 `admin` 의 id. 없으면 `None` — 데모 글은 작성자 없이(비회원 글로) 들어간다.
pub async fn admin_id(db: &DatabaseConnection) -> anyhow::Result<Option<i64>> {
    Ok(users::Entity::find()
        .filter(users::Column::Username.eq("admin"))
        .one(db)
        .await?
        .map(|u| u.id))
}

/// 데모 회원을 멱등 생성하고 id 를 돌려준다 (D-132) — 작성자 다양화용.
///
/// 로그인하지 않는 계정이라 비밀번호 해시는 자리표시자(`'x'`)다 — bcrypt 검증이 항상 실패하므로
/// 로그인 경로로는 들어올 수 없다. 이미 있으면 닉네임만 맞춘다.
pub async fn seed_member(db: &DatabaseConnection, username: &str, nickname: &str) -> anyhow::Result<i64> {
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO users(username, password_hash, nickname, email, is_admin)
         VALUES($1, 'x', $2, '', FALSE)
         ON CONFLICT (username) DO UPDATE SET nickname = EXCLUDED.nickname",
        [username.into(), nickname.into()],
    ))
    .await?;
    let row = db
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT id FROM users WHERE username = $1",
            [username.into()],
        ))
        .await?;
    row.and_then(|r| r.try_get::<i64>("", "id").ok())
        .ok_or_else(|| anyhow::anyhow!("demo member {username} was not inserted"))
}

// ───────────────────── 데모 글 · 댓글 · 사진 ─────────────────────

/// 데모 글 한 건 — 사이트가 쓰는 필드만 노출하고 나머지는 빈 값/0.
#[derive(Debug, Clone)]
pub struct PostSeed {
    pub title: String,
    pub content: String,
    pub category: String,
    /// 블로그/매거진 스킨의 발췌(D-037). 채용·매물은 메타 문자열 규약을 여기 둔다.
    pub summary: String,
    pub likes: i64,
    pub hit: i64,
    /// `None` 이면 비회원 글(작성자 없음).
    pub author: Option<i64>,
}

impl PostSeed {
    pub fn new(title: impl Into<String>, content: impl Into<String>, category: impl Into<String>) -> Self {
        PostSeed {
            title: title.into(),
            content: content.into(),
            category: category.into(),
            summary: String::new(),
            likes: 0,
            hit: 0,
            author: None,
        }
    }
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }
    pub fn likes(mut self, likes: i64) -> Self {
        self.likes = likes;
        self
    }
    pub fn hit(mut self, hit: i64) -> Self {
        self.hit = hit;
        self
    }
    pub fn author(mut self, author: Option<i64>) -> Self {
        self.author = author;
        self
    }
}

/// 데모 글을 넣고 id 목록을 **입력 순서대로** 돌려준다(첫 글에 댓글을 달 때 쓴다).
/// 가드는 호출자가 [`board_is_empty`] 로 건다.
pub async fn insert_posts(db: &DatabaseConnection, board_id: i64, seeds: &[PostSeed]) -> anyhow::Result<Vec<i64>> {
    let mut ids = Vec::with_capacity(seeds.len());
    for s in seeds {
        let m = posts::ActiveModel {
            board_id: Set(board_id),
            user_id: Set(s.author),
            guest_name: Set(String::new()),
            guest_password: Set(String::new()),
            title: Set(s.title.clone()),
            content: Set(s.content.clone()),
            category: Set(s.category.clone()),
            summary: Set(s.summary.clone()),
            cover_image: Set(String::new()),
            likes: Set(s.likes),
            hit: Set(s.hit),
            ..Default::default()
        }
        .insert(db)
        .await?;
        ids.push(m.id);
    }
    Ok(ids)
}

/// 데모 댓글 (D-120) — 헤드리스 상세의 댓글 섹션 시연용. 글과 같은 가드 안에서 부른다.
pub async fn insert_comments(db: &DatabaseConnection, post_id: i64, user_id: i64, bodies: &[&str]) -> anyhow::Result<()> {
    for body in bodies {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO comments(post_id, user_id, content) VALUES($1,$2,$3)",
            [post_id.into(), user_id.into(), (*body).into()],
        ))
        .await?;
    }
    Ok(())
}

/// 시드 글에 표지 사진 부여 (D-116) — `(제목, 사진 URL)`. 제목 기준 멱등이라 사진 도입 전에
/// 시드된 기존 DB 에도 적용되고, 이미 사진이 있는 글은 건드리지 않는다.
pub async fn backfill_covers(db: &DatabaseConnection, covers: &[(&str, &str)]) -> anyhow::Result<()> {
    for (title, img) in covers {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE posts SET cover_image=$2 WHERE title=$1 AND cover_image=''",
            [(*title).into(), (*img).into()],
        ))
        .await?;
    }
    Ok(())
}

// ───────────────────── 설정 1회 활성 ─────────────────────

/// 설정값을 **첫 시드에서만** 쓴다 — `flag_key` 가 없을 때만 `key=value` 를 upsert 하고 플래그를 남긴다.
/// 관리자가 이후 바꾼 값을 재기동이 되돌리지 않는다(D-045 패턴). 적용했으면 `true`.
///
/// 플래그 키는 호출자가 정한다 — 이미 시드된 DB 들이 `seeded_blog`·`seeded_wiki_site` 처럼
/// 제각각의 키를 들고 있어, 여기서 키를 유도하면 그 DB 들의 테마가 한 번 더 덮인다.
pub async fn set_setting_once(db: &DatabaseConnection, flag_key: &str, key: &str, value: &str) -> anyhow::Result<bool> {
    if site_settings::Entity::find_by_id(flag_key.to_string()).one(db).await?.is_some() {
        return Ok(false);
    }
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO site_settings(key, value) VALUES($1, $2)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
        [key.into(), value.into()],
    ))
    .await?;
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO site_settings(key, value) VALUES($1, '1') ON CONFLICT (key) DO NOTHING",
        [flag_key.into()],
    ))
    .await?;
    Ok(true)
}

/// 첫 시드에서만 트랙 A 테마를 활성한다(`site_settings.theme`). 코어 시드가 먼저 넣은
/// `default` 를 덮고, 관리자가 이후 `/admin/appearance` 에서 바꾼 값은 건드리지 않는다.
pub async fn activate_theme_once(db: &DatabaseConnection, theme: &str, flag_key: &str) -> anyhow::Result<bool> {
    set_setting_once(db, flag_key, "theme", theme).await
}

// ───────────────────── 회원 프로필 JSON (D-132) ─────────────────────

/// `GET /profile.json?nick=<닉네임>` — 그 회원이 이 사이트에 쓴 **공개** 글 목록.
///
/// 트랙 B(헤드리스) 프로필 화면이 소비한다 — 읽기 전용이라 닉네임이 유일한 작성자 식별자다.
/// 코어 라우트가 아니다: 사이트가 `routes()` 에서 마운트한다 —
/// `Router::new().route("/profile.json", get(ondol_core::demo::member_profile_json))`.
///
/// - 공개 글의 기준은 피드·검색과 같다: 공개 게시판(`list_level <= 1 AND audience = 'site'`,
///   D-246)의 비밀글·초안이 아닌 글. 사이트 사본에는 `audience` 조건이 없어 관리자 전용
///   게시판(D-246)에 쓴 글의 제목이 프로필로 새고 있었다.
/// - DB 오류는 `?` 로 올린다(500). 사이트 사본은 `unwrap_or(None)` 로 삼켜 `found: false` 를
///   돌려줬다 — 장애와 "없는 회원"을 프런트가 구분할 수 없었다(D-100 이 공개 API 에서 지운 결함).
pub async fn member_profile_json(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> crate::error::Result<Json<serde_json::Value>> {
    #[derive(serde::Serialize)]
    struct Post {
        id: i64,
        title: String,
        board_slug: String,
        category: String,
        created_at: chrono::DateTime<chrono::Utc>,
        likes: i64,
    }
    let nick = q.get("nick").map(String::as_str).unwrap_or("");
    if nick.is_empty() {
        return Ok(Json(serde_json::json!({ "found": false })));
    }
    let member: Option<(i64, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT id, created_at FROM users WHERE nickname = $1 AND NOT is_admin ORDER BY id LIMIT 1",
    )
    .bind(nick)
    .fetch_optional(&state.pool)
    .await?;
    let Some((uid, joined)) = member else {
        return Ok(Json(serde_json::json!({ "found": false, "nickname": nick })));
    };
    let rows: Vec<(i64, String, String, String, chrono::DateTime<chrono::Utc>, i64)> = sqlx::query_as(
        "SELECT p.id, p.title, b.slug, p.category, p.created_at, p.likes
         FROM posts p JOIN boards b ON b.id = p.board_id
         WHERE p.user_id = $1 AND b.list_level <= 1 AND b.audience = 'site'
           AND NOT p.is_secret AND NOT p.is_draft
         ORDER BY p.id DESC LIMIT 100",
    )
    .bind(uid)
    .fetch_all(&state.pool)
    .await?;
    let posts: Vec<Post> = rows
        .into_iter()
        .map(|(id, title, board_slug, category, created_at, likes)| Post {
            id,
            title,
            board_slug,
            category,
            created_at,
            likes,
        })
        .collect();
    Ok(Json(serde_json::json!({
        "found": true,
        "nickname": nick,
        "joined_at": joined,
        "post_count": posts.len(),
        "posts": posts,
    })))
}
