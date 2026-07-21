//! Ondol 파생 포트폴리오 — 위키/지식베이스(Notion·Nextra형 docs) 스타터 (D-111).
//! 게시판이 아니라 위키 컨텍스트(wiki_pages, D-038)를 재사용한다. 코어 무수정.
//! 트랙 A: `themes/wiki`(인디고 docs) — 위키 진입점은 /wiki. 트랙 B: `fronts/wiki`(사이드바+문서).

use ondol_core::sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement,
};
use ondol_core::{anyhow, SiteHooks};

const DEMO_CLIENT_ID: &str = "wiki-headless";
const DEMO_CLIENT_SECRET: &str = "wiki-headless-demo-secret";

struct WikiSite;

impl SiteHooks for WikiSite {
    fn name(&self) -> &'static str {
        "Wiki"
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_wiki(db).await?;
        seed_headless_client(db).await
    }
}

async fn seed_wiki(db: &DatabaseConnection) -> anyhow::Result<()> {
    // 위키 문서 시드 — 문서가 하나도 없을 때만(멱등). wiki_pages 는 엔티티가 없어 SQL 로.
    let has = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM wiki_pages LIMIT 1".to_string(),
        ))
        .await?
        .is_some();
    if !has {
        // (제목, 본문)
        let docs = [
            (
                "시작하기",
                "이 문서는 Ondol 파생 포트폴리오의 위키 스타터입니다.\n\n왼쪽 목록에서 문서를 고르거나, 상단 검색으로 문서를 찾으세요.\n\n- [[아키텍처]] — 구조 개요\n- [[배포]] — 배포 절차\n- [[헤드리스]] — 헤드리스 렌더링",
            ),
            (
                "아키텍처",
                "하나의 백엔드가 두 얼굴(서버 렌더 + 헤드리스)을 낸다.\n\n위키 콘텐츠는 wiki_pages 테이블에 저장되고, 트랙 B 프런트는 /api/v1/wiki/pages 로 읽는다.",
            ),
            (
                "배포",
                "각 스타터는 자기 DB/포트로 분리 실행한다.\n\n- 트랙 A: cargo run -p wiki\n- 트랙 B: fronts/wiki 의 next start",
            ),
            (
                "헤드리스",
                "wiki:read 스코프의 토큰으로 문서 목록/본문을 읽어 Notion·Nextra 형태의 docs UI를 그린다.",
            ),
        ];
        for (title, content) in docs {
            db.execute(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "INSERT INTO wiki_pages(title, content) VALUES($1, $2) ON CONFLICT (title) DO NOTHING",
                [title.into(), content.into()],
            ))
            .await?;
        }
    }

    // 첫 시드에서만 트랙 A 테마를 wiki 로 활성.
    let seeded = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM site_settings WHERE key='seeded_wiki_site'".to_string(),
        ))
        .await?
        .is_some();
    if !seeded {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO site_settings(key, value) VALUES('theme','wiki')
             ON CONFLICT (key) DO UPDATE SET value='wiki'",
            [],
        ))
        .await?;
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO site_settings(key, value) VALUES('seeded_wiki_site','1')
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
        // 기존 데모 DB에도 스코프 변경(D-126: search:read 추가)이 반영되도록 멱등 갱신.
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE api_clients SET scopes = $2 WHERE client_id = $1",
            [DEMO_CLIENT_ID.into(), "wiki:read search:read".into()],
        ))
        .await?;
        return Ok(());
    }
    // 위키 문서는 wiki:read 스코프로 읽는다.
    let secret_hash = ondol_core::bcrypt::hash(DEMO_CLIENT_SECRET, ondol_core::bcrypt::DEFAULT_COST)?;
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO api_clients(client_id, secret_hash, name, description, scopes, write_mode, is_active, verified, is_test)
         VALUES($1,$2,$3,$4,$5,'user',TRUE,TRUE,TRUE)",
        [
            DEMO_CLIENT_ID.into(),
            secret_hash.into(),
            "Wiki Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "wiki:read search:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(WikiSite).await
}
