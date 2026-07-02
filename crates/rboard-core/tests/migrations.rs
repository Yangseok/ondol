//! 스키마 마이그레이션 러너 테스트 (D-073).
//! TestApp::spawn()이 db::init → migrate 를 이미 수행하므로, 기준선이 적용·기록됐는지와
//! 재실행이 멱등(중복 적용/중복 기록 없음)인지 검증한다.

mod common;
#[allow(unused_imports)]
use common::{new_client, uniq, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn baseline_applied_and_runner_is_idempotent() {
    let Some(app) = TestApp::spawn().await else { return };

    // 기준선(0000_baseline)이 정확히 1번 기록됨.
    let (n0,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM schema_migrations WHERE version = '0000_baseline'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n0, 1, "기준선이 schema_migrations에 1회 기록되어야 함");

    // 기준선이 실제 스키마를 만들었는지(대표 테이블 존재).
    let (has_users,): (bool,) = rboard_core::sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_schema='public' AND table_name='users')",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(has_users, "기준선이 users 테이블을 생성해야 함");

    // 러너 재실행 → 멱등(중복 적용/중복 기록 없음).
    let url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://rboard:rboard@localhost:5432/rboard_test".to_string());
    let db = rboard_core::sea_orm::Database::connect(&url).await.unwrap();
    rboard_core::db::migrate(&db).await.expect("재실행도 성공해야 함");

    let (n1,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM schema_migrations WHERE version = '0000_baseline'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(n1, 1, "재실행해도 기준선 기록은 여전히 1회(중복 없음)");
}
