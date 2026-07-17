//! Ondol 파생 포트폴리오 — AI 집필·출판(리더/서재) 스타터 (D-111/D-112).
//! 책 리더 컨텍스트(D-108) 재사용: book_projects·book_nodes + /books 리더.
//! 트랙 A: 기존 /books 리더를 `themes/studio`로 리스타일(몰입형).
//! 트랙 B: 코어 신규 공개 읽기 API(/api/v1/books/*, D-112)로 서가·본문 렌더.

use ondol_core::sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use ondol_core::{anyhow, SiteHooks};

const DEMO_CLIENT_ID: &str = "studio-headless";
const DEMO_CLIENT_SECRET: &str = "studio-headless-demo-secret";

struct StudioSite;

impl SiteHooks for StudioSite {
    fn name(&self) -> &'static str {
        "Studio"
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_book(db).await?;
        seed_headless_client(db).await
    }
}

/// 시드용 노드 명세 — insert_node 인자 묶음(clippy too_many_arguments 회피 겸 가독성).
struct NodeSeed<'a> {
    parent: Option<i64>,
    order: i64,
    depth: i64,
    kind: &'a str,
    title: &'a str,
    content: &'a str,
}

/// 노드를 삽입하고 새 id를 돌려준다(RETURNING).
async fn insert_node(db: &DatabaseConnection, project_id: i64, n: NodeSeed<'_>) -> anyhow::Result<i64> {
    let NodeSeed { parent, order, depth, kind, title, content } = n;
    let char_count = content.chars().count() as i64;
    let row = db
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO book_nodes(project_id, parent_id, order_index, depth, kind, title, content, char_count)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id",
            [
                project_id.into(),
                parent.into(),
                order.into(),
                depth.into(),
                kind.into(),
                title.into(),
                content.into(),
                char_count.into(),
            ],
        ))
        .await?;
    Ok(row.and_then(|r| r.try_get::<i64>("", "id").ok()).unwrap_or_default())
}

async fn seed_book(db: &DatabaseConnection) -> anyhow::Result<()> {
    let has = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM book_projects LIMIT 1".to_string(),
        ))
        .await?
        .is_some();
    if !has {
        let admin_id: Option<i64> = db
            .query_one(Statement::from_string(
                DatabaseBackend::Postgres,
                "SELECT id FROM users WHERE username='admin' LIMIT 1".to_string(),
            ))
            .await?
            .and_then(|r| r.try_get::<i64>("", "id").ok());

        let pid: i64 = db
            .query_one(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "INSERT INTO book_projects(title, kind, genre, logline, synopsis, status, created_by)
                 VALUES('여름의 문장들','nonfiction','에세이','여름을 지나며 적은 짧은 글들.',
                        '계절의 감각을 문장으로 붙잡아 둔 에세이 모음.','published',$1) RETURNING id",
                [admin_id.into()],
            ))
            .await?
            .and_then(|r| r.try_get::<i64>("", "id").ok())
            .unwrap_or_default();

        // 1장
        let c1 = insert_node(db, pid, NodeSeed {
            parent: None, order: 1, depth: 0, kind: "chapter", title: "1장 — 유월", content: "",
        })
        .await?;
        insert_node(db, pid, NodeSeed {
            parent: Some(c1), order: 2, depth: 1, kind: "section", title: "비가 그친 뒤의 도시",
            content: "그는 오래도록 창밖을 바라보았다. 젖은 골목마다 불빛이 번져 서로의 경계를 지웠고, 도시는 한 장의 수채화처럼 풀어졌다.\n\n비가 그친 뒤의 공기에는 낮의 열기가 씻겨 내려간 자리가 있었다. 그 빈자리를 걷는 일이 좋았다.",
        })
        .await?;
        insert_node(db, pid, NodeSeed {
            parent: Some(c1), order: 3, depth: 1, kind: "section", title: "느리게 걷기",
            content: "서두를 이유가 없는 저녁이 있다. 그런 저녁에는 걸음마다 도시가 조금씩 자기 이야기를 들려준다.\n\n여백은 낭비가 아니라 배려라는 문장을, 나는 그 여름에 배웠다.",
        })
        .await?;

        // 2장
        let c2 = insert_node(db, pid, NodeSeed {
            parent: None, order: 4, depth: 0, kind: "chapter", title: "2장 — 칠월", content: "",
        })
        .await?;
        insert_node(db, pid, NodeSeed {
            parent: Some(c2), order: 5, depth: 1, kind: "section", title: "창을 열어두는 습관",
            content: "칠월이 되면 나는 창을 활짝 열어둔다. 바람이 방을 통과하며 종이들을 흩뜨리고, 그 소란이 이상하게도 마음을 가라앉힌다.\n\n무엇을 오래 붙잡아 두지 않는 계절. 그래서 여름의 문장은 짧다.",
        })
        .await?;
    }

    let seeded = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM site_settings WHERE key='seeded_studio_site'".to_string(),
        ))
        .await?
        .is_some();
    if !seeded {
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO site_settings(key, value) VALUES('theme','studio')
             ON CONFLICT (key) DO UPDATE SET value='studio'"
                .to_string(),
        ))
        .await?;
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO site_settings(key, value) VALUES('seeded_studio_site','1')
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
            "Studio Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "book:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(StudioSite).await
}
