//! Ondol 파생 포트폴리오 — 매거진(다저자 편집형 그리드) 스타터 (D-111).
//! blog 와 게시판 인프라는 공유하되 마스트헤드 + 커버 스토리 + 카드 그리드로 디자인이 다르다.
//! 트랙 A: `themes/magazine` / 트랙 B: `fronts/magazine`. 코어 무수정.

use ondol_core::entities::{board_groups, boards, posts, site_settings, users};
use ondol_core::sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, Set, Statement,
};
use ondol_core::{anyhow, SiteHooks};

const DEMO_CLIENT_ID: &str = "magazine-headless";
const DEMO_CLIENT_SECRET: &str = "magazine-headless-demo-secret";

struct MagazineSite;

impl SiteHooks for MagazineSite {
    fn name(&self) -> &'static str {
        "Magazine"
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_magazine(db).await?;
        backfill_covers(db).await?;
        seed_headless_client(db).await
    }
}

/// 시드 기사에 표지 사진 부여 (D-116) — 제목 기준 멱등(사진 도입 전 시드된 기존 DB에도 적용).
async fn backfill_covers(db: &DatabaseConnection) -> anyhow::Result<()> {
    for (title, img) in [
        ("러스트로 CMS를 짓는다는 것", "/themes/magazine/assets/photos/1.webp"),
        ("디자인 토큰, 조직의 언어가 되다", "/themes/magazine/assets/photos/2.webp"),
        ("인터뷰: 뼈대를 만드는 사람들", "/themes/magazine/assets/photos/3.webp"),
    ] {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE posts SET cover_image=$2 WHERE title=$1 AND cover_image=''",
            [title.into(), img.into()],
        ))
        .await?;
    }
    Ok(())
}

async fn seed_magazine(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group_id = match board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq("매거진"))
        .one(db)
        .await?
    {
        Some(g) => g.id,
        None => {
            board_groups::ActiveModel {
                name: Set("매거진".to_string()),
                sort_order: Set(3),
                ..Default::default()
            }
            .insert(db)
            .await?
            .id
        }
    };

    if boards::Entity::find()
        .filter(boards::Column::Slug.eq("feature"))
        .one(db)
        .await?
        .is_none()
    {
        boards::ActiveModel {
            slug: Set("feature".to_string()),
            name: Set("피처".to_string()),
            description: Set("테크·컬처·인터뷰를 다루는 편집 매거진.".to_string()),
            group_id: Set(Some(group_id)),
            categories: Set("테크|컬처|인터뷰".to_string()),
            skin: Set("list".to_string()),
            list_level: Set(1),
            read_level: Set(1),
            write_level: Set(2),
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

    if let Some(board) = boards::Entity::find()
        .filter(boards::Column::Slug.eq("feature"))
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

            // (제목, 요약, 본문, 카테고리, 조회) — 첫 글이 커버 스토리로 크게 노출된다.
            let demo = [
                (
                    "러스트로 CMS를 짓는다는 것",
                    "하나의 뼈대에서 열 가지 서비스를 파생시키는 실험. 타입 시스템이 만든 대담한 리팩터링의 기록.",
                    "빠르게 만드는 것과 오래 가는 것 사이에서, 우리는 후자를 택했다. 그리고 그 선택이 어떻게 매일의 개발을 바꾸는지 지켜보았다.",
                    "테크",
                    2140,
                ),
                (
                    "디자인 토큰, 조직의 언어가 되다",
                    "색 하나를 바꾸면 스무 개의 화면이 함께 숨 쉰다.",
                    "토큰은 단순한 변수가 아니라 팀이 공유하는 어휘다.",
                    "컬처",
                    1320,
                ),
                (
                    "인터뷰: 뼈대를 만드는 사람들",
                    "재사용 가능한 기반을 설계하는 일의 즐거움과 부담에 대하여.",
                    "\"모두를 위한 기본값을 정하는 건 늘 어렵죠.\"",
                    "인터뷰",
                    980,
                ),
                (
                    "헤드리스와 서버 렌더, 그 사이의 균형",
                    "두 렌더링을 한 백엔드로 함께 내는 아키텍처의 실제.",
                    "정답은 없다. 다만 트레이드오프를 아는 팀이 더 나은 선택을 한다.",
                    "테크",
                    760,
                ),
                (
                    "느리게 읽는 웹을 위하여",
                    "타이포그래피가 콘텐츠에 돌려주는 존엄에 대하여.",
                    "여백은 낭비가 아니라 배려다.",
                    "컬처",
                    540,
                ),
            ];
            for (title, summary, content, category, hit) in demo {
                posts::ActiveModel {
                    board_id: Set(board.id),
                    user_id: Set(admin_id),
                    guest_name: Set(String::new()),
                    guest_password: Set(String::new()),
                    title: Set(title.to_string()),
                    content: Set(content.to_string()),
                    category: Set(category.to_string()),
                    summary: Set(summary.to_string()),
                    cover_image: Set(String::new()),
                    hit: Set(hit),
                    ..Default::default()
                }
                .insert(db)
                .await?;
            }
        }
    }

    if site_settings::Entity::find_by_id("seeded_magazine".to_string())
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
                am.value = Set("magazine".to_string());
                am.update(db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set("theme".to_string()),
                    value: Set("magazine".to_string()),
                }
                .insert(db)
                .await?;
            }
        }
        site_settings::ActiveModel {
            key: Set("seeded_magazine".to_string()),
            value: Set("1".to_string()),
        }
        .insert(db)
        .await?;
    }

    Ok(())
}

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
            "Magazine Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "board:read search:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(MagazineSite).await
}
