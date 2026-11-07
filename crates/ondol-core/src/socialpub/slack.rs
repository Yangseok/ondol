//! 슬랙 인커밍 웹훅 채널 (D-259).
//!
//! `discord.rs`와 정확히 같은 모양이다 — `credential` = 웹훅 URL 전체(그 자체가 자격증명).
//! 전송·SSRF 재검증·가리기는 웹훅 골격([`super::webhook`])이 하고, 여기서는 호스트를
//! `hooks.slack.com`으로 못박아 이 기능이 임의 URL 발사대가 되는 것을 막는다.

use super::{webhook, ChannelError, Published, SocialChannel};
use crate::domain::social::Failure;

pub struct Slack;

/// 슬랙 인커밍 웹훅만 허용한다 — `https://hooks.slack.com/services/...`.
pub fn is_slack_webhook(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("https://hooks.slack.com/services/")
        && u.trim_end_matches('/').split("/services/").nth(1).is_some_and(|rest| !rest.is_empty())
}

impl SocialChannel for Slack {
    fn kind(&self) -> &'static str {
        crate::domain::social::SLACK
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
            if !is_slack_webhook(url) {
                return Err(ChannelError::new(Failure::Invalid, "not a slack webhook URL"));
            }
            webhook::post_json(http, url, &serde_json::json!({ "text": body }), "slack").await?;
            // 슬랙 웹훅은 본문에 "ok"만 준다 — 남길 식별자가 없다.
            Ok(Published::default())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_slack_webhooks_are_accepted() {
        assert!(is_slack_webhook("https://hooks.slack.com/services/T00/B00/xxxxxxxxxxxxxxxxxxxxxxxx"));
        assert!(!is_slack_webhook("https://evil.example.com/services/T00/B00/x"));
        assert!(!is_slack_webhook("http://hooks.slack.com/services/T00/B00/x"), "평문 HTTP 거부");
        assert!(!is_slack_webhook("https://hooks.slack.com/services/"), "경로 없음");
        assert!(!is_slack_webhook(""));
    }

    #[test]
    fn lookalike_hosts_are_rejected() {
        assert!(!is_slack_webhook("https://hooks.slack.com.evil.io/services/T00/B00/x"));
        assert!(!is_slack_webhook("https://slack.com/services/T00/B00/x"), "hooks. 없는 도메인 거부");
    }

    #[tokio::test]
    async fn foreign_urls_are_refused_before_any_request() {
        let http = reqwest::Client::new();
        let err = Slack.publish(&http, "https://slack.com/services/T00/B00/x", "", "hi", None).await.unwrap_err();
        assert_eq!(err.kind, Failure::Invalid);
    }
}
