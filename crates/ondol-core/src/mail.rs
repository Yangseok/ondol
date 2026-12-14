//! 메일 발송 — 이식 가능한 서비스 추상화(PSA, D-034 / 기존 D-013).
//!
//! 핸들러는 구현체(SMTP)가 아니라 [`Mailer`] 트레이트에만 의존한다. 실제 전송 수단은
//! 기동 시 `AppState.mailer`로 주입된다 — SMTP가 설정돼 있으면 [`SmtpMailer`],
//! 없으면 발송을 생략하는 [`LogMailer`]. 추후 외부 메일 API(SES/SendGrid 등)를 붙일 때
//! 호출부(handlers/user/·admin/)는 한 줄도 바뀌지 않는다.
//!
//! SMTP 설정은 환경변수로 주입: SMTP_HOST, SMTP_PORT(기본 587), SMTP_USER, SMTP_PASS,
//! SMTP_FROM(기본 SMTP_USER).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

/// 발송 작업의 박싱된 future — 트레이트 객체(`Arc<dyn Mailer>`)로 쓰기 위해
/// (async-trait 의존성을 추가하지 않고 dyn 호환성을 확보한다, D-026 의존성 최소화)
pub type MailFuture<'a> = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'a>>;

/// 메일 발송 추상화 (PSA). 구현체는 기동 시 주입된다.
pub trait Mailer: Send + Sync {
    /// 발송 가능 여부 — UI에서 기능 노출/비활성 판단에 사용한다
    /// (기존 `config_from_env().is_some()` 검사를 대체).
    fn is_enabled(&self) -> bool;

    /// 메일 1통 발송 (텍스트 본문).
    fn send<'a>(&'a self, to: &'a str, subject: &'a str, body: &'a str) -> MailFuture<'a>;
}

#[derive(Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub from: String,
}

impl SmtpConfig {
    /// 환경변수에서 SMTP 설정을 읽는다. 필수 키(HOST/USER/PASS)가 없으면 None.
    pub fn from_env() -> Option<Self> {
        let host = std::env::var("SMTP_HOST").ok()?;
        let user = std::env::var("SMTP_USER").ok()?;
        let pass = std::env::var("SMTP_PASS").ok()?;
        let port = std::env::var("SMTP_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(587);
        let from = std::env::var("SMTP_FROM").unwrap_or_else(|_| user.clone());
        Some(SmtpConfig { host, port, user, pass, from })
    }
}

/// 기동 시 환경에 맞는 Mailer를 고른다 (Convention over Configuration):
/// SMTP가 설정돼 있으면 실제 발송, 아니면 발송 생략(LogMailer).
pub fn from_env() -> Arc<dyn Mailer> {
    match SmtpConfig::from_env() {
        Some(cfg) => Arc::new(SmtpMailer::new(cfg)),
        None => Arc::new(LogMailer),
    }
}

/// 알려진 메일 템플릿 시나리오 (관리자 편집 대상). (키, 표시이름).
pub const MAIL_SCENARIOS: [(&str, &str); 6] = [
    ("verify_email", "가입 인증"),
    ("password_reset", "비밀번호 재설정"),
    ("order_complete", "주문 완료"),
    ("new_device_login", "새 기기 로그인"),
    // 이메일 변경 (D-306): 새 주소로 확인 링크, 확인 뒤 옛 주소로 변경 알림
    ("email_change", "이메일 변경 확인"),
    ("email_changed", "이메일 변경 알림"),
];

/// 템플릿 문자열의 `{{key}}`를 vars로 치환한다(단순 치환 — 사용자 입력 본문이라 Tera 미사용).
pub fn substitute(s: &str, vars: &[(&str, &str)]) -> String {
    let mut out = s.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}

/// 시나리오의 코드 기본 템플릿 — **i18n 카탈로그에서** 언어별로 읽는다 (D-151).
///
/// 문구를 코드에 박아 두면 언어를 늘릴 때마다 코드를 고쳐야 하고, 파리티 테스트의
/// 사각지대가 된다. 사용자에게 나가는 문구이므로 다른 모든 문구와 같은 자리(카탈로그)에 둔다.
/// 알 수 없는 시나리오는 링크만 담은 최소 알림으로 — 발송 자체를 실패시키지는 않는다.
fn default_template(scenario: &str, lang: &str) -> (String, String) {
    if !MAIL_SCENARIOS.iter().any(|(s, _)| *s == scenario) {
        return (
            crate::i18n::translate(lang, "mail.tpl.generic.subject"),
            "{{link}}".to_string(),
        );
    }
    (
        crate::i18n::translate(lang, &format!("mail.tpl.{scenario}.subject")),
        crate::i18n::translate(lang, &format!("mail.tpl.{scenario}.body")),
    )
}

/// 시나리오별 메일 템플릿을 DB(mail_templates)에서 읽어 변수를 치환해 (제목, 본문)을 만든다.
///
/// 폴백 순서 (D-151): **요청 언어 행 → 공통 행(`lang=''`) → 코드 기본값(카탈로그)**.
/// `lang` 은 그 메일을 유발한 사람의 UI 언어다 — 영어로 가입한 사용자가 한국어 인증 메일을
/// 받지 않게 하는 것이 이 인자의 존재 이유이므로, 호출부는 세션 언어를 그대로 넘긴다.
pub async fn render_template(
    pool: &sqlx::PgPool,
    scenario: &str,
    lang: &str,
    vars: &[(&str, &str)],
) -> anyhow::Result<(String, String)> {
    // lang DESC: 언어 지정 행('ko')이 공통 행('')보다 앞선다(빈 문자열이 가장 작다).
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT subject, body FROM mail_templates
         WHERE scenario = $1 AND lang IN ($2, '') ORDER BY lang DESC LIMIT 1",
    )
    .bind(scenario)
    .bind(lang)
    .fetch_optional(pool)
    .await?;
    let (subject, body) = row.unwrap_or_else(|| default_template(scenario, lang));
    Ok((substitute(&subject, vars), substitute(&body, vars)))
}

/// SMTP(STARTTLS) 발송 구현체.
pub struct SmtpMailer {
    cfg: SmtpConfig,
}

impl SmtpMailer {
    pub fn new(cfg: SmtpConfig) -> Self {
        Self { cfg }
    }
}

impl Mailer for SmtpMailer {
    fn is_enabled(&self) -> bool {
        true
    }

    fn send<'a>(&'a self, to: &'a str, subject: &'a str, body: &'a str) -> MailFuture<'a> {
        Box::pin(async move { send_smtp(&self.cfg, to, subject, body).await })
    }
}

/// SMTP 미설정 시 폴백 — 발송을 생략하고 콘솔에만 남긴다.
/// `is_enabled()`이 false라 UI는 기능을 비활성으로 안내하고, 메일 큐는 쌓인 채 대기한다.
pub struct LogMailer;

impl Mailer for LogMailer {
    fn is_enabled(&self) -> bool {
        false
    }

    fn send<'a>(&'a self, to: &'a str, subject: &'a str, _body: &'a str) -> MailFuture<'a> {
        Box::pin(async move {
            tracing::warn!("[mail:비활성] SMTP 미설정 — 발송 생략: to={to} subject={subject}");
            Ok(())
        })
    }
}

async fn send_smtp(cfg: &SmtpConfig, to: &str, subject: &str, body: &str) -> anyhow::Result<()> {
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

/// 1회 처리 배치 크기 / 최대 재시도 횟수
const BATCH_SIZE: i64 = 20;
const MAX_ATTEMPTS: i64 = 3;

/// 크래시로 `sending` 에 갇힌 잡을 되돌리는 기준 (D-180).
///
/// 이 시간보다 오래 잡혀 있으면 처리하던 프로세스가 죽은 것으로 본다. 넉넉히 잡는 이유:
/// 짧으면 **아직 발송 중인 메일을 다른 인스턴스가 다시 집어** 같은 메일이 두 번 나간다.
const CLAIM_STALE_SECS: i64 = 600;

/// 대량 메일 큐 처리 (D-027): 60초 주기로 호출된다.
///
/// **여러 인스턴스가 나눠 처리한다** (D-180). 예전에는 advisory lock 으로 한 대만 돌아서
/// 인스턴스를 늘려도 60초당 20건이 한계였다. 지금은 각자 `FOR UPDATE SKIP LOCKED` 로
/// 자기 몫을 집어 가므로 처리량이 인스턴스 수만큼 늘어난다.
pub async fn process_queue(state: &crate::AppState) -> anyhow::Result<()> {
    // 죽은 프로세스가 남긴 claim 은 **SMTP 설정과 무관하게** 되돌린다 — 안 하면 그 메일은
    // 영영 안 나간다. 회수는 "보낼 수 있는가"와 별개의 일이다.
    reclaim_stale(state).await;
    if !state.mailer.is_enabled() {
        return Ok(()); // SMTP 미설정이면 큐는 쌓인 채 대기 (설정 후 자동 처리)
    }
    process_batch(state).await
}

/// 오래 잡혀 있는 `sending` 을 `pending` 으로 되돌린다 (best-effort).
async fn reclaim_stale(state: &crate::AppState) {
    let stale = format!("{CLAIM_STALE_SECS} seconds");
    match sqlx::query(
        "UPDATE mail_queue SET status = 'pending', claimed_at = NULL
          WHERE status = 'sending' AND claimed_at < now() - $1::interval",
    )
    .bind(&stale)
    .execute(&state.pool)
    .await
    {
        Ok(r) if r.rows_affected() > 0 => tracing::warn!(
            target: "ondol_core::worker",
            "[mail] 중단된 발송 {}건 회수",
            r.rows_affected()
        ),
        Ok(_) => {}
        Err(e) => tracing::warn!(target: "ondol_core::worker", "[mail] 고아 회수 실패: {e}"),
    }
}

async fn process_batch(state: &crate::AppState) -> anyhow::Result<()> {
    // **집으면서 상태를 바꾼다** (D-180): `SKIP LOCKED` 라 다른 인스턴스가 이미 보고 있는 행은
    // 건너뛴다. 상태 전환은 짧은 트랜잭션 안에서 끝나고, 발송(초 단위)은 그 밖에서 한다 —
    // 잠금을 처리 내내 쥐면 커넥션과 락이 오래 묶인다.
    let batch: Vec<(i64, String, String, String, i64)> = sqlx::query_as(
        r#"UPDATE mail_queue SET status = 'sending', claimed_at = now()
            WHERE id IN (
                SELECT id FROM mail_queue WHERE status = 'pending'
                 ORDER BY id LIMIT $1 FOR UPDATE SKIP LOCKED
            )
        RETURNING id, to_email, subject, body, attempts"#,
    )
    .bind(BATCH_SIZE)
    .fetch_all(&state.pool)
    .await?;

    for (id, to, subject, body, attempts) in batch {
        match state.mailer.send(&to, &subject, &body).await {
            Ok(_) => {
                sqlx::query(
                    "UPDATE mail_queue SET status = 'sent', sent_at = now(), claimed_at = NULL
                      WHERE id = $1",
                )
                    .bind(id)
                    .execute(&state.pool)
                    .await?;
            }
            Err(e) => {
                // 재시도면 `pending` 으로 **되돌려 놓아야** 다음 틱이 다시 집는다.
                let status = if attempts + 1 >= MAX_ATTEMPTS { "failed" } else { "pending" };
                sqlx::query(
                    "UPDATE mail_queue SET attempts = attempts + 1, last_error = $2, status = $3,
                            claimed_at = NULL
                      WHERE id = $1",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_mailer_reports_disabled() {
        assert!(!LogMailer.is_enabled());
    }

    #[test]
    fn smtp_mailer_reports_enabled() {
        let cfg = SmtpConfig {
            host: "smtp.example.com".into(),
            port: 587,
            user: "u".into(),
            pass: "p".into(),
            from: "from@example.com".into(),
        };
        assert!(SmtpMailer::new(cfg).is_enabled());
    }

    #[tokio::test]
    async fn log_mailer_send_is_noop_ok() {
        // SMTP 미설정 폴백은 발송을 생략하되 오류를 내지 않는다 (호출부 동작 보존)
        let r = LogMailer.send("a@b.com", "제목", "본문").await;
        assert!(r.is_ok());
    }

    #[test]
    fn default_templates_follow_recipient_language() {
        // 영어로 가입한 사용자가 한국어 인증 메일을 받지 않아야 한다 (D-151).
        for (scenario, _) in MAIL_SCENARIOS {
            let (ko_s, ko_b) = default_template(scenario, "ko");
            let (en_s, en_b) = default_template(scenario, "en");
            let (ja_s, ja_b) = default_template(scenario, "ja");
            for (s, b) in [(&ko_s, &ko_b), (&en_s, &en_b), (&ja_s, &ja_b)] {
                assert!(!s.trim().is_empty() && !b.trim().is_empty(), "{scenario}: 빈 템플릿");
                // 카탈로그 키가 없으면 translate 가 키 원문을 돌려준다 — 그 상태를 통과시키지 않는다.
                assert!(!s.starts_with("mail.tpl."), "{scenario}: 카탈로그 키 누락({s})");
                assert!(!b.starts_with("mail.tpl."), "{scenario}: 카탈로그 키 누락({b})");
            }
            assert_ne!(ko_s, en_s, "{scenario}: 언어별로 달라야 한다");
            assert_ne!(en_s, ja_s, "{scenario}: 언어별로 달라야 한다");
            // 치환 변수는 언어와 무관하게 보존돼야 한다(번역하다 깨뜨리면 값이 사라진다).
            // `new_device_login`은 클릭 링크가 아니라 알림이라 `{{link}}`가 없다 — 대신 `{{device}}`.
            // `email_changed`도 옛 주소로 가는 알림이라 링크 대신 바뀐 주소(`{{new_email}}`, 가림)를 담는다 (D-306).
            let var = match scenario {
                "new_device_login" => "{{device}}",
                "email_changed" => "{{new_email}}",
                _ => "{{link}}",
            };
            for b in [&ko_b, &en_b, &ja_b] {
                assert!(b.contains(var), "{scenario}: {var} 유실");
            }
        }
    }

    #[test]
    fn unknown_scenario_falls_back_to_minimal_notice() {
        // 알 수 없는 시나리오도 발송 자체를 막지는 않는다(링크만 담긴 최소 알림).
        let (subject, body) = default_template("no_such_scenario", "en");
        assert!(!subject.trim().is_empty());
        assert_eq!(body, "{{link}}");
    }
}
