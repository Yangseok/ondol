//! 디스코드 웹훅 채널 (D-253).
//!
//! `credential` = 웹훅 URL **전체**. 이 URL 자체가 자격증명이라(아는 사람은 누구나 글을 쓸 수
//! 있다) 다른 채널의 토큰과 똑같이 암호화 저장한다.
//!
//! 그리고 URL이 **사용자 입력**이므로 SSRF 방어가 필요하다 — 등록 시 1차 검증하고,
//! 전송 시 재검증한다(DNS 리바인딩 대비). 웹훅 전송(D-057)이 이미 쓰는 것과 같은 함수다.

use super::{failure_from, ChannelError, Published, SocialChannel, TIMEOUT};
use crate::domain::social::Failure;

pub struct Discord;

/// 디스코드 웹훅만 허용한다. 임의 URL로 POST를 보낼 수 있게 두면 이 기능이
/// **서버를 통한 임의 요청 발사대**가 된다 — SSRF 검증만으로는 부족하고, 호스트를 못박는다.
pub fn is_discord_webhook(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    (u.starts_with("https://discord.com/api/webhooks/")
        || u.starts_with("https://discordapp.com/api/webhooks/")
        || u.starts_with("https://ptb.discord.com/api/webhooks/")
        || u.starts_with("https://canary.discord.com/api/webhooks/"))
        // 호스트만 맞고 경로가 비면 의미 없는 URL이다.
        && u.trim_end_matches('/').split("/webhooks/").nth(1).is_some_and(|rest| !rest.is_empty())
}

impl SocialChannel for Discord {
    fn kind(&self) -> &'static str {
        crate::domain::social::DISCORD
    }

    fn publish<'a>(
        &'a self,
        http: &'a reqwest::Client,
        credential: &'a str,
        _target: &'a str,
        body: &'a str,
        _image_url: Option<&'a str>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Published, ChannelError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let url = credential.trim();
            if !is_discord_webhook(url) {
                return Err(ChannelError::new(Failure::Invalid, "not a discord webhook URL"));
            }
            // 전송 시 재검증 — 등록 후 DNS가 바뀌었을 수 있다(리바인딩).
            if !crate::handlers::api::webhook_url_is_safe(url).await {
                return Err(ChannelError::new(Failure::Invalid, "blocked address (SSRF guard)"));
            }

            let resp = http
                .post(url)
                .timeout(TIMEOUT)
                .json(&serde_json::json!({ "content": body }))
                .send()
                .await
                // URL 자체가 자격증명이므로 오류 문자열에 담지 않는다.
                .map_err(|e| ChannelError::transport(format!("discord request failed: {}", redact(&e.to_string(), url))))?;

            if !resp.status().is_success() {
                let mut err = failure_from(resp).await;
                err.detail = redact(&err.detail, url);
                return Err(err);
            }
            // 디스코드 웹훅은 기본적으로 204(본문 없음)를 준다 — 남길 식별자가 없다.
            Ok(Published::default())
        })
    }
}

/// 웹훅 URL을 오류 메시지에서 가린다. reqwest 오류는 URL을 통째로 담고,
/// 그 문자열은 `last_error`로 DB에 저장돼 관리 화면에 표시된다.
fn redact(s: &str, url: &str) -> String {
    let mut out = s.replace(url, "***");
    // 토큰 부분만 흘러나오는 경우도 막는다.
    if let Some(token) = url.trim_end_matches('/').rsplit('/').next() {
        if token.len() >= 8 {
            out = out.replace(token, "***");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_discord_webhooks_are_accepted() {
        assert!(is_discord_webhook("https://discord.com/api/webhooks/123/abcdef"));
        assert!(is_discord_webhook("https://canary.discord.com/api/webhooks/1/x"));
        // 임의 URL로 POST를 쏠 수 있으면 이 기능이 요청 발사대가 된다.
        assert!(!is_discord_webhook("https://evil.example.com/api/webhooks/1/x"));
        assert!(!is_discord_webhook("http://discord.com/api/webhooks/1/x"), "평문 HTTP 거부");
        assert!(!is_discord_webhook("https://discord.com/api/webhooks/"), "경로 없음");
        assert!(!is_discord_webhook(""));
    }

    #[test]
    fn lookalike_hosts_are_rejected() {
        assert!(!is_discord_webhook("https://discord.com.evil.io/api/webhooks/1/x"));
        assert!(!is_discord_webhook("https://notdiscord.com/api/webhooks/1/x"));
    }

    #[test]
    fn webhook_url_never_survives_in_an_error_message() {
        let url = "https://discord.com/api/webhooks/123/supersecrettoken";
        let raw = format!("error sending request for url ({url})");
        let out = redact(&raw, url);
        assert!(!out.contains("supersecrettoken"), "URL 자체가 자격증명이다");
    }
}
