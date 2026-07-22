//! Ondol 파생 포트폴리오 — 포럼(Discourse형 모던 스레드/Q&A) 스타터 (D-111).
//!
//! community(디시형 갤러리)와 같은 뼈대·같은 패턴이지만 UX·디자인이 다르다:
//! - 트랙 A(서버 렌더): `themes/forum` 테마 + `.env` `ACTIVE_THEME` 시드
//! - 트랙 B(헤드리스): `fronts/forum`(Next.js)가 `/api/*`를 소비(고정 데모 OAuth 클라이언트)
//!
//! 코어 무수정 — SiteHooks 로만 확장(D-031). 포럼형 게시판·스레드를 멱등 시드한다.

use std::collections::HashMap;

use ondol_core::axum::extract::{Query, State};
use ondol_core::axum::response::IntoResponse;
use ondol_core::axum::routing::get;
use ondol_core::axum::{Json, Router};
use ondol_core::entities::{board_groups, boards, posts, site_settings, users};
use ondol_core::sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, Set, Statement,
};
use ondol_core::{anyhow, AppState, SiteHooks};

/// 트랙 B(헤드리스)용 고정 데모 OAuth 클라이언트 (D-111, 결정 C).
/// DB를 지워도 init_db 가 매 기동 시 재생성 → 프런트 .env 자격이 계속 유효.
const DEMO_CLIENT_ID: &str = "forum-headless";
const DEMO_CLIENT_SECRET: &str = "forum-headless-demo-secret";

struct ForumSite;

impl SiteHooks for ForumSite {
    fn name(&self) -> &'static str {
        "Forum"
    }

    /// 포럼 라우트 (D-132) — 회원 프로필(작성자별 글 목록). geo.json 패턴.
    fn routes(&self) -> Router<AppState> {
        Router::new().route("/profile.json", get(profile_json))
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_forum(db).await?;
        seed_headless_client(db).await
    }
}

/// 회원 프로필 (D-132) — 닉네임으로 그 회원이 이 사이트에 쓴 글을 모은다(트랙 B 프로필이 소비).
async fn profile_json(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    #[derive(ondol_core::serde::Serialize)]
    #[serde(crate = "ondol_core::serde")]
    struct Post {
        id: i64,
        title: String,
        board_slug: String,
        category: String,
        created_at: ondol_core::chrono::DateTime<ondol_core::chrono::Utc>,
        likes: i64,
    }
    let nick = q.get("nick").cloned().unwrap_or_default();
    if nick.is_empty() {
        return Json(ondol_core::serde_json::json!({ "found": false }));
    }
    let member: Option<(i64, ondol_core::chrono::DateTime<ondol_core::chrono::Utc>)> =
        ondol_core::sqlx::query_as(
            "SELECT id, created_at FROM users WHERE nickname = $1 AND NOT is_admin ORDER BY id LIMIT 1",
        )
        .bind(&nick)
        .fetch_optional(&state.pool)
        .await
        .unwrap_or(None);
    let Some((uid, joined)) = member else {
        return Json(ondol_core::serde_json::json!({ "found": false, "nickname": nick }));
    };
    let posts: Vec<(i64, String, String, String, ondol_core::chrono::DateTime<ondol_core::chrono::Utc>, i64)> =
        ondol_core::sqlx::query_as(
            "SELECT p.id, p.title, b.slug, p.category, p.created_at, p.likes
             FROM posts p JOIN boards b ON b.id = p.board_id
             WHERE p.user_id = $1 AND b.list_level <= 1 AND NOT p.is_secret AND NOT p.is_draft
             ORDER BY p.id DESC LIMIT 100",
        )
        .bind(uid)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    Json(ondol_core::serde_json::json!({
        "found": true,
        "nickname": nick,
        "joined_at": joined,
        "post_count": posts.len(),
        "posts": posts.into_iter().map(|(id, title, board_slug, category, created_at, likes)| Post {
            id, title, board_slug, category, created_at, likes,
        }).collect::<Vec<_>>(),
    }))
}

/// 데모 회원을 멱등 생성하고 id를 돌려준다 (D-132) — 작성자 다양화용.
async fn seed_member(db: &DatabaseConnection, username: &str, nickname: &str) -> anyhow::Result<i64> {
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO users(username, password_hash, nickname, email, is_admin)
         VALUES($1, 'x', $2, '', FALSE)
         ON CONFLICT (username) DO UPDATE SET nickname = EXCLUDED.nickname",
        [username.into(), nickname.into()],
    ))
    .await?;
    let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(&db.get_postgres_connection_pool().clone())
        .await?;
    Ok(id)
}

/// 포럼 그룹 + 게시판 + 데모 스레드를 멱등 시드한다(존재검사 가드).
async fn seed_forum(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group_id = match board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq("포럼"))
        .one(db)
        .await?
    {
        Some(g) => g.id,
        None => {
            board_groups::ActiveModel {
                name: Set("포럼".to_string()),
                sort_order: Set(3),
                ..Default::default()
            }
            .insert(db)
            .await?
            .id
        }
    };

    // 포럼 게시판 (slug 로 멱등). 코어 시드(notice/free/qna)와 겹치지 않는 slug.
    // (slug, 이름, 설명, 카테고리)
    let forum_boards = [
        (
            "ask",
            "질문·답변",
            "막히는 문제를 올리고 서로 답하는 Q&A 포럼입니다. 해결되면 답변을 채택하세요.",
            "질문|답변|해결됨",
        ),
        (
            "dev",
            "개발 토론",
            "아키텍처·도구·경험을 나누는 토론 포럼입니다.",
            "토론|공유|공지",
        ),
    ];
    for (slug, name, desc, cats) in forum_boards {
        if boards::Entity::find()
            .filter(boards::Column::Slug.eq(slug))
            .one(db)
            .await?
            .is_none()
        {
            boards::ActiveModel {
                slug: Set(slug.to_string()),
                name: Set(name.to_string()),
                description: Set(desc.to_string()),
                group_id: Set(Some(group_id)),
                categories: Set(cats.to_string()),
                skin: Set("list".to_string()),
                list_level: Set(1),
                read_level: Set(1),
                write_level: Set(1),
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
        }
    }

    // 데모 스레드 — 질문·답변 게시판에 글이 없을 때만.
    if let Some(board) = boards::Entity::find()
        .filter(boards::Column::Slug.eq("ask"))
        .one(db)
        .await?
    {
        let has_posts = posts::Entity::find()
            .filter(posts::Column::BoardId.eq(board.id))
            .count(db)
            .await?
            > 0;
        if !has_posts {
            let admin_id = users::Entity::find()
                .filter(users::Column::Username.eq("admin"))
                .one(db)
                .await?
                .map(|u| u.id);
            // 데모 회원(작성자 다양화, D-132)
            let jiwoo = seed_member(db, "demo_jiwoo", "백엔드 지우").await?;
            let hana = seed_member(db, "demo_hana", "데브옵스 하나").await?;

            // (제목, 본문, 카테고리, 추천, 조회, 작성자 id) — 카테고리 '해결됨' 은 채택된 질문.
            let demo = [
                (
                    "SeaORM과 sqlx를 언제 각각 써야 하나요?",
                    "단순 CRUD는 SeaORM, 조인/집계는 sqlx라는데 경계가 애매합니다. 실무 기준이 궁금해요.",
                    "해결됨",
                    24,
                    892,
                    Some(jiwoo),
                ),
                (
                    "Axum에서 미들웨어 순서 때문에 세션이 안 잡힙니다",
                    "SessionManagerLayer를 라우터 뒤에 붙였더니 세션이 비어요. 순서 문제일까요?",
                    "질문",
                    8,
                    341,
                    Some(jiwoo),
                ),
                (
                    "배포 파이프라인(GitHub Actions→GHCR) 후기 공유합니다",
                    "무중단 재시작까지 붙였더니 배포가 편해졌네요. 설정 요약 공유합니다.",
                    "답변",
                    15,
                    455,
                    Some(hana),
                ),
                (
                    "PostgreSQL 전문검색, pg_trgm이면 충분할까요?",
                    "한국어 검색 품질이 걱정입니다. GIN 인덱스로 어디까지 커버되나요?",
                    "질문",
                    6,
                    203,
                    admin_id,
                ),
            ];
            let mut first_post_id: Option<i64> = None;
            for (title, content, category, likes, hit, author) in demo {
                let m = posts::ActiveModel {
                    board_id: Set(board.id),
                    user_id: Set(author),
                    guest_name: Set(String::new()),
                    guest_password: Set(String::new()),
                    title: Set(title.to_string()),
                    content: Set(content.to_string()),
                    category: Set(category.to_string()),
                    likes: Set(likes),
                    hit: Set(hit),
                    summary: Set(String::new()),
                    cover_image: Set(String::new()),
                    ..Default::default()
                }
                .insert(db)
                .await?;
                if first_post_id.is_none() {
                    first_post_id = Some(m.id);
                }
            }

            // 데모 답변(댓글) (D-120) — 헤드리스 상세(fronts/forum)의 답변 섹션 시연용.
            // 첫 질문(해결됨)에 채택 맥락의 답변을 admin 작성으로 멱등 삽입.
            if let (Some(uid), Some(pid)) = (admin_id, first_post_id) {
                for body in [
                    "단순 CRUD는 SeaORM, 조인/집계/검색은 sqlx로 가르면 실무에서 잘 맞습니다. 경계가 애매하면 sqlx가 안전해요.",
                    "정리 감사합니다. 이 기준으로 팀 컨벤션 잡았습니다 🙏",
                ] {
                    db.execute(Statement::from_sql_and_values(
                        DatabaseBackend::Postgres,
                        "INSERT INTO comments(post_id, user_id, content) VALUES($1,$2,$3)",
                        [pid.into(), uid.into(), body.into()],
                    ))
                    .await?;
                }
            }
        }
    }

    // 첫 시드에서만 트랙 A 테마를 forum 으로 활성(관리자가 이후 변경 가능).
    if site_settings::Entity::find_by_id("seeded_forum".to_string())
        .one(db)
        .await?
        .is_none()
    {
        match site_settings::Entity::find_by_id("theme".to_string())
            .one(db)
            .await?
        {
            Some(existing) => {
                let mut am: site_settings::ActiveModel = existing.into();
                am.value = Set("forum".to_string());
                am.update(db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set("theme".to_string()),
                    value: Set("forum".to_string()),
                }
                .insert(db)
                .await?;
            }
        }
        site_settings::ActiveModel {
            key: Set("seeded_forum".to_string()),
            value: Set("1".to_string()),
        }
        .insert(db)
        .await?;
    }

    Ok(())
}

/// 헤드리스 프런트용 고정 OAuth 클라이언트를 멱등 시드(없을 때만 생성).
async fn seed_headless_client(db: &DatabaseConnection) -> anyhow::Result<()> {
    let exists = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            format!("SELECT 1 FROM api_clients WHERE client_id = '{DEMO_CLIENT_ID}'"),
        ))
        .await?
        .is_some();
    if exists {
        // 기존 데모 DB에도 스코프 변경(D-126: search:read 추가)이 반영되도록 멱등 갱신.
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE api_clients SET scopes = $2 WHERE client_id = $1",
            [DEMO_CLIENT_ID.into(), "board:read search:read".into()],
        ))
        .await?;
        return Ok(());
    }
    let secret_hash = ondol_core::bcrypt::hash(DEMO_CLIENT_SECRET, ondol_core::bcrypt::DEFAULT_COST)?;
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO api_clients(client_id, secret_hash, name, description, scopes, write_mode, is_active, verified, is_test)
         VALUES($1,$2,$3,$4,$5,'user',TRUE,TRUE,TRUE)",
        [
            DEMO_CLIENT_ID.into(),
            secret_hash.into(),
            "Forum Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "board:read search:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(ForumSite).await
}
