//! Ondol 파생 포트폴리오 — AI 집필·출판(리더/서재) 스타터 (D-111/D-112).
//! 책 리더 컨텍스트(D-108) 재사용: book_projects·book_nodes + /books 리더.
//! 트랙 A: 기존 /books 리더를 `themes/studio`로 리스타일(몰입형).
//! 트랙 B: 코어 신규 공개 읽기 API(/api/v1/books/*, D-112)로 서가·본문 렌더.

mod desk;
pub mod daily;

use ondol_core::axum::Router;
use ondol_core::demo;
use ondol_core::sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use ondol_core::{anyhow, chrono, AppState, SiteHooks};

const DEMO_CLIENT_ID: &str = "studio-headless";
const DEMO_CLIENT_SECRET: &str = "studio-headless-demo-secret";

pub struct StudioSite;

impl SiteHooks for StudioSite {
    fn name(&self) -> &'static str {
        "Studio"
    }

    fn routes(&self) -> Router<AppState> {
        desk::routes()
    }

    /// 방금 확정한 글을 하루 기록에 더한다 (D-330).
    async fn minutely(&self, state: &AppState) -> anyhow::Result<()> {
        daily::recount_recent(&state.pool, state.config.timezone(), chrono::Utc::now()).await
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        create_tables(db).await?;
        seed_book(db).await?;
        // 헤드리스 프런트용 고정 OAuth 클라이언트 (D-142) — 시크릿은 `HEADLESS_DEMO_SECRET` 로 재정의.
        demo::seed_headless_api_client(
            db,
            DEMO_CLIENT_ID,
            DEMO_CLIENT_SECRET,
            "Studio Headless Front",
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)",
            "book:read",
        )
        .await
    }
}

/// 작업대의 표 (D-330) — 코어의 표에 매달리기만 하고 코어의 표는 바꾸지 않는다.
/// 되돌리려면 `DROP TABLE studio_section_stage, studio_goals, studio_daily_log`.
pub async fn create_tables(db: &DatabaseConnection) -> anyhow::Result<()> {
    db.execute_unprepared(
        "CREATE TABLE IF NOT EXISTS studio_section_stage (
             node_id BIGINT PRIMARY KEY REFERENCES book_nodes(id) ON DELETE CASCADE,
             stage TEXT NOT NULL CHECK (stage IN ('idea','draft','revise','done')),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now());
         CREATE TABLE IF NOT EXISTS studio_goals (
             user_id BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
             daily_chars BIGINT NOT NULL CHECK (daily_chars > 0));
         CREATE TABLE IF NOT EXISTS studio_daily_log (
             project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
             day DATE NOT NULL,
             human_chars BIGINT NOT NULL DEFAULT 0,
             ai_applied_chars BIGINT NOT NULL DEFAULT 0,
             PRIMARY KEY (project_id, day));",
    )
    .await?;
    Ok(())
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
///
/// 본문이 있는 절은 `status='drafted'` — 시드는 "완성된 출간작"이라는 뜻이다. 컬럼 기본값
/// `pending`으로 두면 공개 독자에게 한 절도 열리지 않는다(D-149: 발행 ≠ 원고 전부 공개,
/// 완성 구간의 접두사만 노출). 본문 없는 장/권은 리더 접근 판정 대상이 아니라 기본값 그대로.
async fn insert_node(db: &DatabaseConnection, project_id: i64, n: NodeSeed<'_>) -> anyhow::Result<i64> {
    let NodeSeed { parent, order, depth, kind, title, content } = n;
    let char_count = content.chars().count() as i64;
    let status = if content.is_empty() { "pending" } else { "drafted" };
    let row = db
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO book_nodes(project_id, parent_id, order_index, depth, kind, title, content, char_count, status)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id",
            [
                project_id.into(),
                parent.into(),
                order.into(),
                depth.into(),
                kind.into(),
                title.into(),
                content.into(),
                char_count.into(),
                status.into(),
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

    // 첫 시드에서만 트랙 A 테마 활성 (코어 demo 툴킷, D-286).
    demo::activate_theme_once(db, "studio", "seeded_studio_site").await?;

    Ok(())
}
