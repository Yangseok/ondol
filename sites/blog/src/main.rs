//! Ondol 파생 포트폴리오 — 블로그(에디토리얼/단일 저자) 스타터 (D-111).
//! 트랙 A(서버 렌더): `themes/blog`(에디토리얼, 요약 발췌) / 트랙 B: `fronts/blog`(Next.js).
//! 코어 무수정 — SiteHooks 로만 확장. 블로그 게시판·글(요약 포함)을 멱등 시드한다.

use ondol_core::entities::{board_groups, boards, posts, site_settings, users};
use ondol_core::sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, Set, Statement,
};
use ondol_core::{anyhow, SiteHooks};

const DEMO_CLIENT_ID: &str = "blog-headless";
const DEMO_CLIENT_SECRET: &str = "blog-headless-demo-secret";

struct BlogSite;

impl SiteHooks for BlogSite {
    fn name(&self) -> &'static str {
        "Blog"
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_blog(db).await?;
        backfill_covers(db).await?;
        seed_headless_client(db).await
    }
}

/// 시드 글에 표지 사진 부여 (D-116) — 제목 기준 멱등(사진 도입 전 시드된 기존 DB에도 적용).
async fn backfill_covers(db: &DatabaseConnection) -> anyhow::Result<()> {
    for (title, img) in [
        ("서버 렌더와 헤드리스, 무엇을 언제 고를까", "/themes/blog/assets/photos/1.webp"),
        ("Rust로 CMS를 만들며 배운 것", "/themes/blog/assets/photos/2.webp"),
        ("디자인 토큰 하나로 두 프런트의 톤을 맞추기", "/themes/blog/assets/photos/3.webp"),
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

async fn seed_blog(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group_id = match board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq("블로그"))
        .one(db)
        .await?
    {
        Some(g) => g.id,
        None => {
            board_groups::ActiveModel {
                name: Set("블로그".to_string()),
                sort_order: Set(3),
                ..Default::default()
            }
            .insert(db)
            .await?
            .id
        }
    };

    if boards::Entity::find()
        .filter(boards::Column::Slug.eq("log"))
        .one(db)
        .await?
        .is_none()
    {
        boards::ActiveModel {
            slug: Set("log".to_string()),
            name: Set("로그".to_string()),
            description: Set("서버 렌더와 헤드리스, 러스트 CMS를 만들며 남기는 기록.".to_string()),
            group_id: Set(Some(group_id)),
            categories: Set("개발|디자인|회고".to_string()),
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
        .filter(boards::Column::Slug.eq("log"))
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

            // (제목, 요약, 본문, 카테고리, 조회)
            let demo = [
                (
                    "서버 렌더와 헤드리스, 무엇을 언제 고를까",
                    "SEO·초기 로딩이 중요하면 서버 렌더, 앱형 인터랙션이면 헤드리스. 둘을 한 백엔드로 함께 내는 법을 정리했다.",
                    "결론부터. 검색 유입과 첫 로딩이 중요한 페이지는 서버에서 HTML을 그려 보내는 편이 낫다.\n\n반대로 상호작용이 앱에 가깝다면 헤드리스로 프런트를 분리하는 편이 개발 경험이 좋다.\n\n흥미로운 건 이 둘을 하나의 백엔드로 동시에 낼 수 있다는 점이다. render_mode 는 토글이고, /api 는 항상 열려 있으니까.",
                    "개발",
                    1240,
                ),
                (
                    "Rust로 CMS를 만들며 배운 것",
                    "타입이 잡아주는 안정감과, 컴파일러와 싸우는 초기 비용. 그리고 그 비용이 왜 이내 이자를 돌려주는지.",
                    "처음엔 빌림 검사기와 매일 싸웠다. 하지만 리팩터링을 할 때마다 컴파일러가 놓친 곳을 정확히 짚어주는 경험이 쌓이면서 생각이 바뀌었다.\n\n느린 것은 손이지 프로그램이 아니었다.",
                    "회고",
                    980,
                ),
                (
                    "디자인 토큰 하나로 두 프런트의 톤을 맞추기",
                    "서버 렌더 테마와 헤드리스 프런트가 같은 색을 쓰게 하는 가장 단순한 방법 — 토큰을 API로 흘려보내기.",
                    "테마의 c-primary 를 /api/site 로 내보내고, 프런트에서 그 값을 :root 변수로 주입한다.\n\n관리자가 색 하나만 바꿔도 두 렌더링이 함께 따라온다. 단순하지만 강력하다.",
                    "디자인",
                    760,
                ),
            ];
            let mut first_post_id: Option<i64> = None;
            for (title, summary, content, category, hit) in demo {
                let m = posts::ActiveModel {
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
                if first_post_id.is_none() {
                    first_post_id = Some(m.id);
                }
            }

            // 데모 댓글 (D-120) — 헤드리스 상세(fronts/blog)의 댓글 섹션 시연용. admin 작성, 멱등.
            if let (Some(uid), Some(pid)) = (admin_id, first_post_id) {
                for body in [
                    "잘 읽었습니다. 서버 렌더/헤드리스 선택 기준이 명확해졌어요.",
                    "다음 편으로 캐싱 전략도 다뤄주시면 좋겠습니다 🙏",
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

    if site_settings::Entity::find_by_id("seeded_blog".to_string())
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
                am.value = Set("blog".to_string());
                am.update(db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set("theme".to_string()),
                    value: Set("blog".to_string()),
                }
                .insert(db)
                .await?;
            }
        }
        site_settings::ActiveModel {
            key: Set("seeded_blog".to_string()),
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
            "Blog Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "board:read search:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(BlogSite).await
}
