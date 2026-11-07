//! 디스코드 웹훅 채널 (D-253).
//!
//! `credential` = 웹훅 URL **전체**. 이 URL 자체가 자격증명이라(아는 사람은 누구나 글을 쓸 수
//! 있다) 다른 채널의 토큰과 똑같이 암호화 저장한다. 전송·SSRF 재검증·가리기는 슬랙과 같은
//! 웹훅 골격([`super::webhook`])이고, 이 파일이 정하는 것은 **허용 호스트와 페이로드 모양**뿐이다.

use super::{webhook, ChannelError, Published, SocialChannel};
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
            webhook::post_json(http, url, &serde_json::json!({ "content": body }), "discord").await?;
            // 디스코드 웹훅은 기본적으로 204(본문 없음)를 준다 — 남길 식별자가 없다.
            Ok(Published::default())
        })
    }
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

    #[tokio::test]
    async fn foreign_urls_are_refused_before_any_request() {
        let http = reqwest::Client::new();
        let err = Discord.publish(&http, "https://evil.example.com/api/webhooks/1/x", "", "hi", None).await.unwrap_err();
        assert_eq!(err.kind, Failure::Invalid);
    }
}
