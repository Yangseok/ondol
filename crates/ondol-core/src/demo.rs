//! 파생 포트폴리오 데모 시드 헬퍼 (D-142) — 사이트 크레이트가 공유한다.
//!
//! 헤드리스 프런트(트랙 B, D-111)가 붙을 OAuth 클라이언트를 멱등 시드한다.
//! 예전에는 사이트 9벌에 같은 함수가 복붙돼 있었고(~300줄), 그중 존재 확인 쿼리만
//! **파라미터 바인딩 없이 `format!` 로 SQL 을 조립**하고 있었다(같은 함수의 UPDATE/INSERT 는
//! 정상 바인딩). 상수라 실 익스플로잇은 없었지만, 새 파생 사이트를 만들 때마다 이 안티패턴이
//! 함께 복사되는 구조였다 — 한 곳으로 모아 끊는다.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};

/// 데모 클라이언트 시크릿의 환경변수 이름.
/// 미설정이면 사이트가 넘긴 기본값을 쓴다(포트폴리오 데모 전제) — **운영 배포는 반드시 설정**한다.
pub const DEMO_SECRET_ENV: &str = "HEADLESS_DEMO_SECRET";

/// 헤드리스 데모 OAuth 클라이언트를 멱등 시드한다.
///
/// 이미 있으면 스코프만 갱신한다(기존 데모 DB 에도 스코프 변경이 반영되도록).
/// 시크릿은 bcrypt 해시로 저장하며, `HEADLESS_DEMO_SECRET` 이 있으면 그 값을 우선한다 —
/// 소스에 적힌 비밀번호가 그대로 배포본의 자격증명이 되는 것을 막는 탈출구다.
pub async fn seed_headless_api_client(
    db: &DatabaseConnection,
    client_id: &str,
    default_secret: &str,
    name: &str,
    description: &str,
    scopes: &str,
) -> anyhow::Result<()> {
    let exists = db
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM api_clients WHERE client_id = $1",
            [client_id.into()],
        ))
        .await?
        .is_some();
    if exists {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE api_clients SET scopes = $2 WHERE client_id = $1",
            [client_id.into(), scopes.into()],
        ))
        .await?;
        return Ok(());
    }

    let secret = std::env::var(DEMO_SECRET_ENV).unwrap_or_else(|_| default_secret.to_string());
    if secret == default_secret {
        tracing::warn!(
            client = client_id,
            "데모 클라이언트가 소스의 기본 시크릿을 사용한다 — 운영 배포라면 {} 를 설정하세요",
            DEMO_SECRET_ENV
        );
    }
    // secret 은 bcrypt 해시로 저장(코어 pwhash::verify 와 동일 방식).
    let secret_hash = bcrypt::hash(&secret, bcrypt::DEFAULT_COST)?;
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO api_clients(client_id, secret_hash, name, description, scopes, write_mode, is_active, verified, is_test)
         VALUES($1,$2,$3,$4,$5,'user',TRUE,TRUE,TRUE)",
        [
            client_id.into(),
            secret_hash.into(),
            name.into(),
            description.into(),
            scopes.into(),
        ],
    ))
    .await?;
    Ok(())
}
