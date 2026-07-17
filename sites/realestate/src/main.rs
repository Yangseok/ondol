//! Ondol 파생 포트폴리오 — 부동산(직방·다방형) 스타터 (D-111).
//!
//! MVP 범위: **게시판 인프라 재사용**(각 글 = 매물). 거래유형=category(전세/월세/매매),
//! 가격·면적·층=summary/본문 규약. 진짜 매물 도메인 테이블·**지도(SDK) 연동**은 후속 심화 과제.
//! 트랙 A: `themes/realestate`(매물 카드 그리드) / 트랙 B: `fronts/realestate`. 코어 무수정.

use ondol_core::entities::{board_groups, boards, posts, site_settings, users};
use ondol_core::sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, Set, Statement,
};
use ondol_core::{anyhow, SiteHooks};

const DEMO_CLIENT_ID: &str = "realestate-headless";
const DEMO_CLIENT_SECRET: &str = "realestate-headless-demo-secret";

struct RealestateSite;

impl SiteHooks for RealestateSite {
    fn name(&self) -> &'static str {
        "Realestate"
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_listings(db).await?;
        seed_headless_client(db).await
    }
}

async fn seed_listings(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group_id = match board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq("매물"))
        .one(db)
        .await?
    {
        Some(g) => g.id,
        None => {
            board_groups::ActiveModel {
                name: Set("매물".to_string()),
                sort_order: Set(3),
                ..Default::default()
            }
            .insert(db)
            .await?
            .id
        }
    };

    if boards::Entity::find()
        .filter(boards::Column::Slug.eq("listings"))
        .one(db)
        .await?
        .is_none()
    {
        boards::ActiveModel {
            slug: Set("listings".to_string()),
            name: Set("매물".to_string()),
            description: Set("전세·월세·매매 매물. 지역과 조건으로 찾아보세요.".to_string()),
            group_id: Set(Some(group_id)),
            categories: Set("전세|월세|매매".to_string()),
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
        .filter(boards::Column::Slug.eq("listings"))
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

            // (제목, 거래유형, 가격, "면적 · 층 · 지역")
            let demo = [
                ("역세권 신축 오피스텔", "전세", "3억 2,000", "33㎡ · 12층 · 강남구 역삼동"),
                ("볕 잘 드는 투룸 빌라", "월세", "1,000 / 70", "45㎡ · 3층 · 마포구 연남동"),
                ("한강뷰 아파트", "매매", "9억 8,000", "84㎡ · 15층 · 성동구 성수동"),
                ("리모델링 원룸", "월세", "500 / 55", "23㎡ · 5층 · 관악구 봉천동"),
                ("조용한 주택가 전세", "전세", "4억 5,000", "59㎡ · 2층 · 서대문구 연희동"),
                ("신혼 아파트 매매", "매매", "6억 2,000", "74㎡ · 9층 · 송파구 문정동"),
            ];
            for (title, deal, price, detail) in demo {
                // 본문 첫 줄 = "거래유형 가격" 메타, 둘째 줄 = 면적/층/지역.
                let content = format!("{deal} {price}\n{detail}\n\n채광과 교통이 좋은 매물입니다. 방문 예약 후 확인하세요.");
                posts::ActiveModel {
                    board_id: Set(board.id),
                    user_id: Set(admin_id),
                    guest_name: Set(String::new()),
                    guest_password: Set(String::new()),
                    title: Set(title.to_string()),
                    content: Set(content),
                    category: Set(deal.to_string()),
                    summary: Set(format!("{price} · {detail}")),
                    cover_image: Set(String::new()),
                    ..Default::default()
                }
                .insert(db)
                .await?;
            }
        }
    }

    if site_settings::Entity::find_by_id("seeded_realestate".to_string())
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
                am.value = Set("realestate".to_string());
                am.update(db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set("theme".to_string()),
                    value: Set("realestate".to_string()),
                }
                .insert(db)
                .await?;
            }
        }
        site_settings::ActiveModel {
            key: Set("seeded_realestate".to_string()),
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
            "Realestate Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "board:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(RealestateSite).await
}
