//! SNS 마케팅 발행 — 채널 어댑터 + 전송 워커 (D-253).
//!
//! 설계는 `docs/SOCIAL-PUBLISHING.md`. 순수 판정(렌더·실패분류·백오프·점검)은
//! [`crate::domain::social`]이 하고, 여기서는 **바깥 세계와 이야기하는 부분**만 맡는다.
//!
//! 어댑터 경계는 `payments::PaymentGateway`·`ai::AiWriter`와 같은 자리의 추상이다 —
//! 채널을 늘리는 일이 "구현체 하나 추가"로 끝나야 파생 사이트가 코어를 건드리지 않는다(D-026).

pub mod discord;
pub(crate) mod graph;
pub mod instagram;
pub mod rules;
pub mod slack;
pub mod telegram;
pub mod threads;
pub(crate) mod webhook;
pub mod worker;

use crate::domain::social::Failure;

/// 발행 성공 — 외부 포스트 식별자(있으면).
#[derive(Debug, Clone, Default)]
pub struct Published {
    pub external_ref: String,
}

/// 발행 실패 — **분류가 재시도 여부를 결정한다**(§7-1).
#[derive(Debug, Clone)]
pub struct ChannelError {
    pub kind: Failure,
    pub detail: String,
}

impl ChannelError {
    pub fn new(kind: Failure, detail: impl Into<String>) -> Self {
        ChannelError { kind, detail: detail.into() }
    }

    /// 전송 자체가 성립하지 않은 경우(네트워크·타임아웃). 서버가 응답을 준 게 아니므로
    /// 상태코드로 분류할 수 없고, 시간이 지나면 풀릴 수 있으니 재시도 대상이다.
    pub fn transport(detail: impl Into<String>) -> Self {
        ChannelError::new(Failure::Transient, detail)
    }
}

/// 채널 하나를 다루는 어댑터.
///
/// `async_trait` 없이 쓰기 위해 반환을 박스 퓨처로 둔다 — `mail::Mailer`가 쓰는 방식과 같다
/// (의존성을 늘리지 않고 트레이트 객체로 담을 수 있다).
pub trait SocialChannel: Send + Sync {
    /// DB `social_accounts.kind` 값.
    fn kind(&self) -> &'static str;

    /// 한 건 발행. `body`는 이미 채널 한계에 맞춰 렌더된 최종 문구다
    /// (자르기는 큐 적재 시점에 끝났다 — §7-2). `image_url`은 게시물에 이미지가 있고
    /// 사이트 절대 URL로 바꿀 수 있을 때만 `Some`(D-259) — 텍스트만으로 충분한 채널은
    /// 무시해도 되지만, 인스타그램처럼 이미지가 필수인 채널은 없으면 발행 자체가 안 된다.
    fn publish<'a>(
        &'a self,
        http: &'a reqwest::Client,
        credential: &'a str,
        target: &'a str,
        body: &'a str,
        image_url: Option<&'a str>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Published, ChannelError>> + Send + 'a>,
    >;
}

/// 채널 키 → 어댑터. 모르는 키는 `None`.
pub fn adapter(kind: &str) -> Option<Box<dyn SocialChannel>> {
    match kind.trim() {
        crate::domain::social::TELEGRAM => Some(Box::new(telegram::Telegram)),
        crate::domain::social::DISCORD => Some(Box::new(discord::Discord)),
        crate::domain::social::SLACK => Some(Box::new(slack::Slack)),
        crate::domain::social::INSTAGRAM => Some(Box::new(instagram::Instagram)),
        crate::domain::social::THREADS => Some(Box::new(threads::Threads)),
        _ => None,
    }
}

/// 응답을 실패로 바꾼다. 본문 일부를 남기는 이유: "왜 실패했는지"를 운영자가 화면에서
/// 바로 봐야 하고, 채널 API는 원인을 본문 JSON에만 담아 주는 경우가 많다.
pub(crate) async fn failure_from(resp: reqwest::Response) -> ChannelError {
    let status = resp.status().as_u16();
    let kind = crate::domain::social::classify(status);
    let body = resp.text().await.unwrap_or_default();
    let snippet: String = body.chars().take(300).collect();
    ChannelError::new(kind, format!("HTTP {status} {snippet}"))
}

/// 아웃바운드 요청 타임아웃. 공유 클라이언트는 요청별로 타임아웃을 지정한다(D-138).
pub(crate) const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// 자격증명을 오류 문자열에서 가린다 (D-286, 어댑터 5벌이 각자 들고 있던 것을 한 규칙으로).
///
/// 오류 문자열은 `last_error` 로 DB 에 저장돼 관리 화면에 그대로 표시된다 — 토큰이 섞여
/// 들어가면 **자격증명을 암호화한 의미가 사라진다**. reqwest 오류는 URL 을 통째로 담으므로
/// (텔레그램은 경로에, Graph 는 쿼리에 토큰이 있다) 전송 실패 문구부터 거쳐야 한다.
///
/// 웹훅 URL(디스코드·슬랙)은 마지막 경로 조각이 곧 토큰이다 — URL 전체가 아니라 그 조각만
/// 새는 경우도 막는다. 예전에는 웹훅 두 어댑터만 이 규칙을 갖고 있었다.
pub(crate) fn redact(s: &str, secret: &str) -> String {
    if secret.is_empty() {
        return s.to_string();
    }
    let mut out = s.replace(secret, "***");
    if let Some(tail) = secret.trim_end_matches('/').rsplit('/').next() {
        if tail.len() >= 8 && tail != secret {
            out = out.replace(tail, "***");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_known_kind_has_an_adapter() {
        // 도메인이 아는 채널과 어댑터가 어긋나면 "등록은 되는데 영원히 안 나가는" 계정이 생긴다.
        for k in crate::domain::social::KINDS {
            assert!(adapter(k).is_some(), "{k} 어댑터 없음");
            assert_eq!(adapter(k).unwrap().kind(), k);
        }
        assert!(adapter("mastodon").is_none());
        // Tier D 채널(D-260)은 의도적으로 어댑터가 없다 — 워커가 여기서 걸러 manual_pending으로
        // 돌리고, HTTP를 쏘지 않는다(socialpub::worker::deliver_batch).
        for k in crate::domain::social::MANUAL_KINDS {
            assert!(adapter(k).is_none(), "{k}은 반자동 브리지라 어댑터가 없어야 한다");
        }
    }

    #[test]
    fn transport_errors_are_retryable() {
        assert_eq!(ChannelError::transport("timeout").kind, Failure::Transient);
    }

    #[test]
    fn tokens_never_survive_in_an_error_message() {
        // 텔레그램: 토큰이 URL 경로에 있다.
        let token = "123456:AAH-secret-token";
        let raw = format!("error sending request for url (https://api.telegram.org/bot{token}/sendMessage)");
        let out = redact(&raw, token);
        assert!(!out.contains(token), "토큰이 last_error 로 새면 암호화가 무의미해진다");
        assert!(out.contains("***"));
        // Graph: 토큰이 쿼리에 있다.
        let token = "EAABsecrettoken123";
        let raw = format!("error sending request for url (https://graph.facebook.com/v19.0/1/media?access_token={token})");
        assert!(!redact(&raw, token).contains(token));
    }

    #[test]
    fn webhook_urls_are_hidden_even_when_only_the_token_tail_leaks() {
        let url = "https://discord.com/api/webhooks/123/supersecrettoken";
        let raw = format!("error sending request for url ({url})");
        assert!(!redact(&raw, url).contains("supersecrettoken"), "URL 자체가 자격증명이다");
        // URL 전체가 아니라 토큰 조각만 들어 있어도 가린다.
        assert!(!redact("token supersecrettoken rejected", url).contains("supersecrettoken"));
        let slack = "https://hooks.slack.com/services/T00/B00/supersecrettoken";
        assert!(!redact(&format!("x {slack} y"), slack).contains("supersecrettoken"));
    }

    #[test]
    fn redact_is_a_noop_without_a_secret() {
        assert_eq!(redact("그대로", ""), "그대로");
        // 짧은 꼬리(8자 미만)는 흔한 단어일 수 있어 가리지 않는다 — URL 전체는 여전히 가린다.
        assert_eq!(redact("a https://x.test/hooks/ab b", "https://x.test/hooks/ab"), "a *** b");
    }
}
