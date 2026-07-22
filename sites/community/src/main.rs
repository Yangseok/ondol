//! Ondol 파생 포트폴리오 — 커뮤니티(디시인사이드형 갤러리) 스타터 (D-111).
//!
//! 한 백엔드가 두 얼굴을 낸다:
//! - 트랙 A(서버 렌더): `themes/community` Tera 테마 + `.env` `ACTIVE_THEME=community`
//! - 트랙 B(헤드리스): 같은 백엔드의 `/api/*`를 `fronts/community`(Next.js)가 소비
//!
//! 코어(`crates/ondol-core`)는 수정하지 않는다 — SiteHooks로만 확장(D-031).
//! 여기서는 갤러리형 게시판·데모 글을 **멱등**하게 시드한다(코어 db::init 직후 실행).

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

/// 트랙 B(헤드리스, fronts/community)가 코어 `/api/v1/*`(Bearer 필수)를 읽기 위한
/// **고정 데모 OAuth 클라이언트** (D-111, 사용자 결정 C). 값이 고정이라 DB를 지워도
/// init_db 가 매 기동 시 존재 검사 후 재생성 → 프런트의 .env 자격이 계속 유효하다.
/// 데모/포트폴리오 전용 자격이며, 실제 서비스로 승격 시 교체한다.
const DEMO_CLIENT_ID: &str = "community-headless";
const DEMO_CLIENT_SECRET: &str = "community-headless-demo-secret";

struct CommunitySite;

impl SiteHooks for CommunitySite {
    fn name(&self) -> &'static str {
        "Community"
    }

    /// 커뮤니티 라우트 (D-132) — 회원 프로필(작성자별 글 목록). geo.json 패턴.
    fn routes(&self) -> Router<AppState> {
        Router::new().route("/profile.json", get(profile_json))
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_gallery(db).await?;
        seed_headless_client(db).await
    }
}

/// 회원 프로필 (D-132) — 닉네임으로 그 회원이 이 사이트에 쓴 글을 모은다(트랙 B 프로필이 소비).
/// 트랙 B는 읽기 전용이라 닉네임 키로 충분(작성자명이 프런트에 노출되는 유일한 식별자).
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
    // 회원 존재 + 가입일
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

/// 데모 회원을 멱등 생성하고 id를 돌려준다 (D-132) — 작성자 다양화용(비관리자, level 기본).
async fn seed_member(db: &DatabaseConnection, username: &str, nickname: &str) -> anyhow::Result<i64> {
    // 비밀번호는 데모용 고정 해시 불필요(로그인 안 함) — placeholder 해시.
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

/// 헤드리스 프런트용 고정 OAuth 클라이언트를 멱등 시드한다(없을 때만 생성).
/// client_credentials 로 `board:read` 스코프 토큰을 받아 `/api/v1/*` 를 읽는다.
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
    // secret 은 bcrypt 해시로 저장(코어 pwhash::verify 와 동일 방식).
    let secret_hash = ondol_core::bcrypt::hash(DEMO_CLIENT_SECRET, ondol_core::bcrypt::DEFAULT_COST)?;
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO api_clients(client_id, secret_hash, name, description, scopes, write_mode, is_active, verified, is_test)
         VALUES($1,$2,$3,$4,$5,'user',TRUE,TRUE,TRUE)",
        [
            DEMO_CLIENT_ID.into(),
            secret_hash.into(),
            "Community Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "board:read search:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

/// 갤러리 그룹 + 게시판 + 데모 글을 한 번만 시드한다.
/// 각 단계가 개별 가드(존재 검사)를 가져 부분 실패 후 재기동에도 중복이 쌓이지 않는다(D-005 정신).
async fn seed_gallery(db: &DatabaseConnection) -> anyhow::Result<()> {
    // 갤러리 그룹 (이름으로 멱등)
    let group_id = match board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq("갤러리"))
        .one(db)
        .await?
    {
        Some(g) => g.id,
        None => {
            board_groups::ActiveModel {
                name: Set("갤러리".to_string()),
                sort_order: Set(3),
                ..Default::default()
            }
            .insert(db)
            .await?
            .id
        }
    };

    // 갤러리 게시판들 (slug로 멱등). 커뮤니티라 쓰기/읽기 레벨을 낮게(개방).
    // (slug, 이름, 설명, 카테고리)
    let gallery_boards = [
        (
            "gd",
            "디자인 갤러리",
            "작업물·레퍼런스·질문을 나누는 디자인 갤러리입니다.",
            "자랑|정보|질문",
        ),
        (
            "talk",
            "자유 갤러리",
            "일상·잡담 자유롭게. 갤러리 이용 규칙을 지켜주세요.",
            "잡담|일상|이슈",
        ),
    ];
    for (slug, name, desc, cats) in gallery_boards {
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

    // 데모 글 — 디자인 갤러리에 글이 하나도 없을 때만. (제목, 본문, 카테고리)
    if let Some(board) = boards::Entity::find()
        .filter(boards::Column::Slug.eq("gd"))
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
            // 데모 회원(작성자 다양화, D-132) — 프로필 페이지가 여러 작성자를 보이도록.
            let soyeon = seed_member(db, "demo_soyeon", "디자이너 소연").await?;
            let minjun = seed_member(db, "demo_minjun", "개발자 민준").await?;

            // (제목, 본문, 카테고리, 추천, 조회, 작성자 id) — 추천 10↑은 갤러리에서 개념글(🔥)로 강조.
            let demo = [
                (
                    "오늘 작업물 투척한다",
                    "이번에 만든 랜딩 페이지 시안입니다. 피드백 환영 🙏",
                    "자랑",
                    58,
                    1204,
                    Some(soyeon),
                ),
                (
                    "이 폰트 조합 어떰..?",
                    "제목은 산세리프, 본문은 세리프로 갔는데 너무 튀나요?",
                    "질문",
                    34,
                    892,
                    Some(soyeon),
                ),
                (
                    "헤드리스 vs 서버렌더 뭐가 맞음",
                    "SEO 중요하면 서버렌더, 앱처럼 굴릴 거면 헤드리스라는데 갤러리 여러분 생각은?",
                    "정보",
                    6,
                    341,
                    Some(minjun),
                ),
                (
                    "방금 만든 배너 짤 투척.jpg",
                    "요청받은 이벤트 배너. 색 대비 이 정도면 접근성 통과하려나?",
                    "자랑",
                    12,
                    455,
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

            // 데모 댓글 (D-120) — 헤드리스 상세(fronts/community)의 댓글 섹션 시연용.
            // 첫 시드에서만(posts 시드와 동일 가드) admin 작성으로 멱등 삽입.
            if let (Some(uid), Some(pid)) = (admin_id, first_post_id) {
                for body in [
                    "시안 깔끔하네요! 여백을 조금만 더 주면 완벽할 듯요.",
                    "헤드리스라 반응이 빠르네요 👍 댓글도 잘 붙습니다.",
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

    // 첫 시드에서만: 트랙 A 테마를 커뮤니티로 활성화(site_settings.key='theme').
    // 관리자가 이후 /admin/appearance 에서 바꿀 수 있으므로 이미 값이 있으면 건드리지 않는다.
    if site_settings::Entity::find_by_id("seeded_community".to_string())
        .one(db)
        .await?
        .is_none()
    {
        match site_settings::Entity::find_by_id("theme".to_string())
            .one(db)
            .await?
        {
            // 코어 시드가 먼저 넣은 'default' 를 커뮤니티 첫 시드에서 community 로 덮어쓴다.
            Some(existing) => {
                let mut am: site_settings::ActiveModel = existing.into();
                am.value = Set("community".to_string());
                am.update(db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set("theme".to_string()),
                    value: Set("community".to_string()),
                }
                .insert(db)
                .await?;
            }
        }
        // 시드 완료 플래그 (관리자가 이후 삭제해도 되살리지 않음 — D-045 패턴)
        site_settings::ActiveModel {
            key: Set("seeded_community".to_string()),
            value: Set("1".to_string()),
        }
        .insert(db)
        .await?;
    }

    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(CommunitySite).await
}
