//! Ondol 파생 포트폴리오 — 쇼핑몰(미니멀 커머스) 스타터 (D-111).
//! 상점 컨텍스트(shop_products, D-032/033)를 재사용한다. 코어 무수정.
//! 트랙 A: `themes/shop`(니어블랙 미니멀, /shop) / 트랙 B: `fronts/shop`(상품 그리드).

use ondol_core::sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use ondol_core::{anyhow, SiteHooks};

const DEMO_CLIENT_ID: &str = "shop-headless";
const DEMO_CLIENT_SECRET: &str = "shop-headless-demo-secret";

struct ShopSite;

impl SiteHooks for ShopSite {
    fn name(&self) -> &'static str {
        "Shop"
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_shop(db).await?;
        seed_headless_client(db).await
    }
}

async fn seed_shop(db: &DatabaseConnection) -> anyhow::Result<()> {
    // 상품 시드 — 상품이 하나도 없을 때만(멱등).
    let has = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM shop_products LIMIT 1".to_string(),
        ))
        .await?
        .is_some();
    if !has {
        // (이름, 가격, 재고, 요약, 본문)
        let items = [
            ("미니멀 데스크 램프", 38000_i64, 24_i64, "따뜻한 색온도의 각도 조절 램프.", "책상 위 어디든 어울리는 미니멀 램프입니다."),
            ("리넨 에코백", 24000, 60, "가볍고 튼튼한 데일리 에코백.", "질 좋은 리넨으로 만든 데일리백."),
            ("세라믹 머그", 18000, 40, "손에 붙는 곡선의 머그컵.", "은은한 유약의 수제 세라믹 머그."),
            ("우드 트레이", 52000, 12, "원목 결이 살아있는 트레이.", "아침을 특별하게 만드는 원목 트레이."),
            ("코튼 담요", 46000, 18, "사계절 포근한 코튼 담요.", "부드러운 촉감의 사계절 담요."),
            ("황동 북엔드", 32000, 20, "묵직한 황동 북엔드 한 쌍.", "책장을 정돈하는 묵직한 황동 북엔드."),
        ];
        for (name, price, stock, summary, content) in items {
            db.execute(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "INSERT INTO shop_products(name, price, stock, summary, content, is_active)
                 VALUES($1,$2,$3,$4,$5,TRUE)",
                [
                    name.into(),
                    price.into(),
                    stock.into(),
                    summary.into(),
                    content.into(),
                ],
            ))
            .await?;
        }
    }

    // 첫 시드에서만 트랙 A 테마를 shop 으로 활성.
    let seeded = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM site_settings WHERE key='seeded_shop_site'".to_string(),
        ))
        .await?
        .is_some();
    if !seeded {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO site_settings(key, value) VALUES('theme','shop')
             ON CONFLICT (key) DO UPDATE SET value='shop'",
            [],
        ))
        .await?;
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO site_settings(key, value) VALUES('seeded_shop_site','1')
             ON CONFLICT (key) DO NOTHING"
                .to_string(),
        ))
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
            "Shop Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "shop:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(ShopSite).await
}
