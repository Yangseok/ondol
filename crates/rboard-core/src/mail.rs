//! 회원 메일 발송 (D-013): SMTP 설정은 환경변수로 주입한다.
//! SMTP_HOST, SMTP_PORT(기본 587), SMTP_USER, SMTP_PASS, SMTP_FROM(기본 SMTP_USER)

use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

#[derive(Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub from: String,
}

pub fn config_from_env() -> Option<SmtpConfig> {
    let host = std::env::var("SMTP_HOST").ok()?;
    let user = std::env::var("SMTP_USER").ok()?;
    let pass = std::env::var("SMTP_PASS").ok()?;
    let port = std::env::var("SMTP_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(587);
    let from = std::env::var("SMTP_FROM").unwrap_or_else(|_| user.clone());
    Some(SmtpConfig { host, port, user, pass, from })
}

/// 대량 발송 큐 워커 advisory lock 키 (D-027) — 다중 인스턴스 중 1개만 처리
const LOCK_MAIL_QUEUE: i64 = 727_003;
/// 1회 처리 배치 크기 / 최대 재시도 횟수
const BATCH_SIZE: i64 = 20;
const MAX_ATTEMPTS: i64 = 3;

/// 대량 메일 큐 처리 (D-027): 60초 주기로 호출된다.
/// pending 상태를 오래된 순으로 배치 발송하고, 실패는 MAX_ATTEMPTS까지 재시도 후 failed 처리.
pub async fn process_queue(state: &crate::AppState) -> anyhow::Result<()> {
    let Some(cfg) = config_from_env() else {
        return Ok(()); // SMTP 미설정이면 큐는 쌓인 채 대기 (설정 후 자동 처리)
    };
    let mut conn = state.pool.acquire().await?;
    let (got,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_MAIL_QUEUE)
        .fetch_one(&mut *conn)
        .await?;
    if !got {
        return Ok(());
    }
    let result = process_batch(state, &cfg).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_MAIL_QUEUE)
        .execute(&mut *conn)
        .await;
    result
}

async fn process_batch(state: &crate::AppState, cfg: &SmtpConfig) -> anyhow::Result<()> {
    let batch: Vec<(i64, String, String, String, i64)> = sqlx::query_as(
        r#"SELECT id, to_email, subject, body, attempts
           FROM mail_queue WHERE status = 'pending' ORDER BY id LIMIT $1"#,
    )
    .bind(BATCH_SIZE)
    .fetch_all(&state.pool)
    .await?;

    for (id, to, subject, body, attempts) in batch {
        match send(cfg, &to, &subject, &body).await {
            Ok(_) => {
                sqlx::query("UPDATE mail_queue SET status = 'sent', sent_at = now() WHERE id = $1")
                    .bind(id)
                    .execute(&state.pool)
                    .await?;
            }
            Err(e) => {
                let status = if attempts + 1 >= MAX_ATTEMPTS { "failed" } else { "pending" };
                sqlx::query(
                    "UPDATE mail_queue SET attempts = attempts + 1, last_error = $2, status = $3 WHERE id = $1",
                )
                .bind(id)
                .bind(e.to_string())
                .bind(status)
                .execute(&state.pool)
                .await?;
            }
        }
    }
    Ok(())
}

pub async fn send(cfg: &SmtpConfig, to: &str, subject: &str, body: &str) -> anyhow::Result<()> {
    let message = Message::builder()
        .from(cfg.from.parse()?)
        .to(to.parse()?)
        .subject(subject)
        .header(ContentType::TEXT_PLAIN)
        .body(body.to_string())?;

    let transport = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&cfg.host)?
        .port(cfg.port)
        .credentials(Credentials::new(cfg.user.clone(), cfg.pass.clone()))
        .build();

    transport.send(message).await?;
    Ok(())
}
