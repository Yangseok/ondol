//! 슬랙 인커밍 웹훅 채널 (D-259).
//!
//! `discord.rs`와 정확히 같은 모양이다 — `credential` = 웹훅 URL 전체(그 자체가
//! 자격증명), 호스트를 `hooks.slack.com`으로 못박아 이 기능이 임의 URL 발사대가
//! 되는 것을 막고, 등록 시 1차 검증 + 전송 시 재검증(DNS 리바인딩 대비)한다.

use super::{failure_from, ChannelError, Published, SocialChannel, TIMEOUT};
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
            if !crate::handlers::api::webhook_url_is_safe(url).await {
                return Err(ChannelError::new(Failure::Invalid, "blocked address (SSRF guard)"));
            }

            let resp = http
                .post(url)
                .timeout(TIMEOUT)
                .json(&serde_json::json!({ "text": body }))
                .send()
                .await
                .map_err(|e| ChannelError::transport(format!("slack request failed: {}", redact(&e.to_string(), url))))?;

            if !resp.status().is_success() {
                let mut err = failure_from(resp).await;
                err.detail = redact(&err.detail, url);
                return Err(err);
            }
            // 슬랙 웹훅은 본문에 "ok"만 준다 — 남길 식별자가 없다.
            Ok(Published::default())
        })
    }
}

/// 웹훅 URL을 오류 메시지에서 가린다(discord.rs와 동일한 이유).
fn redact(s: &str, url: &str) -> String {
    let mut out = s.replace(url, "***");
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

    #[test]
    fn webhook_url_never_survives_in_an_error_message() {
        let url = "https://hooks.slack.com/services/T00/B00/supersecrettoken";
        let raw = format!("error sending request for url ({url})");
        let out = redact(&raw, url);
        assert!(!out.contains("supersecrettoken"), "URL 자체가 자격증명이다");
    }
}
