//! 사이트 시험이 함께 쓰는 서버와 자료. 코어의 테스트 하네스를 그대로 쓴다.
//!
//! 표는 [`studio_site::create_tables`] 로만 만든다 — `init_db` 전체를 부르면 함께 쓰는 시험 DB 에 데모 책과 테마가 남는다.
#![allow(dead_code)] // 시험 파일마다 쓰는 것이 다르다.

#[path = "../../../../crates/ondol-core/tests/common/mod.rs"]
pub mod common;

use common::{TestApp, User};
use ondol_core::chrono::{DateTime, NaiveDate, TimeZone, Utc};
use ondol_core::chrono_tz::{self, Tz};
use ondol_core::sqlx::{self, PgPool};
use ondol_core::{tokio, SiteHooks};
use studio_site::StudioSite;

pub const KST: Tz = chrono_tz::Asia::Seoul;
pub const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// 사이트의 라우트·화면·문구·표를 얹은 서버.
pub async fn desk() -> Option<TestApp> {
    desk_with(|_| {}).await
}

/// 설정을 바꿔 띄운 작업대.
pub async fn desk_with(change: impl FnOnce(&mut ondol_core::config::Config)) -> Option<TestApp> {
    static TABLES: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    let app = TestApp::spawn_configured(StudioSite.routes(), change).await?;
    TABLES.get_or_init(|| async { studio_site::create_tables(&app.state.db).await.unwrap() }).await;
    ondol_core::i18n::load_site_overlay(&format!("{ROOT}/i18n"));
    let mut config = app.state.config.clone();
    config.site_template_dir = Some(format!("{ROOT}/templates"));
    app.state.tera.store(std::sync::Arc::new(ondol_core::build_tera(&config, None).unwrap()));
    Some(app)
}

pub async fn writer(app: &TestApp) -> User {
    let u = app.register().await;
    app.grant_caps(&u.username, &["studio"]).await;
    u
}

pub async fn book(app: &TestApp, owner: &User, status: &str, upto: Option<i64>) -> i64 {
    sqlx::query_scalar("INSERT INTO book_projects (title, kind, status, published_upto, created_by) VALUES ('작업대QA', 'fiction', $1, $2, $3) RETURNING id")
        .bind(status)
        .bind(upto)
        .bind(app.user_id(&owner.username).await)
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

pub async fn section(pool: &PgPool, pid: i64, order: i64, content: &str, status: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title, content, char_count, status)
         VALUES ($1, $2, 1, 'section', '회차 ' || $2, $3, char_length($3), $4) RETURNING id",
    )
    .bind(pid)
    .bind(order)
    .bind(content)
    .bind(status)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub async fn revision(pool: &PgPool, node: i64, at: DateTime<Utc>, source: &str, reason: &str, content: &str) {
    sqlx::query("INSERT INTO book_node_revisions (node_id, content, source, reason, created_at) VALUES ($1, $2, $3, $4, $5)")
        .bind(node)
        .bind(content)
        .bind(source)
        .bind(reason)
        .bind(at)
        .execute(pool)
        .await
        .unwrap();
}

/// 서울의 벽시계 시각.
pub fn kst(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> DateTime<Utc> {
    KST.with_ymd_and_hms(y, m, d, h, min, s).unwrap().with_timezone(&Utc)
}
pub fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// 분 단위 훅을 부르는 시험은 하나씩 — 훅은 모든 책을 함께 본다.
static HOOK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 훅을 부를 차례를 얻는다. 시험 DB 는 실행 사이에 남으므로, 도중에 끊긴 시험이 남긴 고장과 밀린 예약을 먼저 치운다.
pub async fn hook_turn(pool: &PgPool) -> tokio::sync::MutexGuard<'static, ()> {
    let turn = HOOK.lock().await;
    let faults: Vec<String> = sqlx::query_scalar(r"SELECT proname::text FROM pg_proc WHERE proname LIKE 'studio\_fault\_%'").fetch_all(pool).await.unwrap();
    for name in faults {
        sqlx::query(&format!("DROP FUNCTION {name} CASCADE")).execute(pool).await.unwrap();
    }
    sqlx::query("DELETE FROM studio_releases WHERE status = 'pending' AND publish_at <= now()").execute(pool).await.unwrap();
    turn
}
