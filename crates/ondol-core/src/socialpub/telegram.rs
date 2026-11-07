//! 텔레그램 봇 채널 (D-253).
//!
//! 진입 비용이 가장 낮은 채널(§6 Tier A): 앱 심사가 없고, 봇 토큰 하나와
//! "봇을 채널 관리자로 추가"만 하면 된다. 그래서 Phase 1의 첫 채널이다.
//!
//! `credential` = 봇 토큰, `target` = chat_id(`@channelname` 또는 `-100...`).

use super::{failure_from, redact, ChannelError, Published, SocialChannel, TIMEOUT};

pub struct Telegram;

/// 봇 토큰이 URL 경로에 들어가므로, 로그·오류 메시지에 URL을 그대로 남기면 토큰이 샌다.
/// 그래서 이 상수는 오류 문자열에 쓰지 않는다.
const API: &str = "https://api.telegram.org";

impl SocialChannel for Telegram {
    fn kind(&self) -> &'static str {
        crate::domain::social::TELEGRAM
    }

    fn publish<'a>(
        &'a self,
        http: &'a reqwest::Client,
        credential: &'a str,
        target: &'a str,
        body: &'a str,
        _image_url: Option<&'a str>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Published, ChannelError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let token = credential.trim();
            let chat = target.trim();
            if token.is_empty() || chat.is_empty() {
                // 재시도해도 같다 — 사람이 계정 설정을 고쳐야 한다.
                return Err(ChannelError::new(
                    crate::domain::social::Failure::Invalid,
                    "missing bot token or chat_id",
                ));
            }

            let url = format!("{API}/bot{token}/sendMessage");
            let payload = serde_json::json!({
                "chat_id": chat,
                "text": body,
                // 링크 미리보기를 끄지 않는다: 홍보 글에서 카드 미리보기는 이득이다.
                "disable_web_page_preview": false,
            });

            let resp = http
                .post(&url)
                .timeout(TIMEOUT)
                .json(&payload)
                .send()
                .await
                // 오류에 URL을 넣지 않는다 — 토큰이 경로에 있다.
                .map_err(|e| ChannelError::transport(format!("telegram request failed: {}", redact(&e.to_string(), token))))?;

            if !resp.status().is_success() {
                let mut err = failure_from(resp).await;
                err.detail = redact(&err.detail, token);
                return Err(err);
            }

            // message_id 를 남겨 두면 나중에 성과 조회·삭제에 쓸 수 있다.
            let external_ref = resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v.get("result")?.get("message_id")?.as_i64())
                .map(|id| id.to_string())
                .unwrap_or_default();
            Ok(Published { external_ref })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_credentials_are_invalid_before_any_request() {
        let http = reqwest::Client::new();
        let err = Telegram.publish(&http, "", "@chan", "hi", None).await.unwrap_err();
        assert_eq!(err.kind, crate::domain::social::Failure::Invalid);
        let err = Telegram.publish(&http, "123:abc", " ", "hi", None).await.unwrap_err();
        assert_eq!(err.kind, crate::domain::social::Failure::Invalid);
    }
}
