//! 스레드(Threads) 채널 — Meta Threads API (D-259).
//!
//! `instagram.rs`와 같은 결정을 따른다 — 앱 심사 없이 운영자가 직접 발급받은 장기
//! 액세스 토큰(`credential`)과 스레드 사용자 ID(`target`)를 쓴다. 전송·오류 분류는 같은
//! Graph 골격([`super::graph`])이고 API 호스트만 다르다(`graph.threads.net`). 다른 점 하나:
//! **텍스트만으로도 게시할 수 있다**(`media_type=TEXT`) — 이미지가 있으면 `media_type=IMAGE`로 붙인다.

use super::{graph, ChannelError, Published, SocialChannel};
use crate::domain::social::Failure;

pub struct Threads;

const API: &str = "https://graph.threads.net/v1.0";

impl SocialChannel for Threads {
    fn kind(&self) -> &'static str {
        crate::domain::social::THREADS
    }

    fn publish<'a>(
        &'a self,
        http: &'a reqwest::Client,
        credential: &'a str,
        target: &'a str,
        body: &'a str,
        image_url: Option<&'a str>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Published, ChannelError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let token = credential.trim();
            let user = target.trim();
            if token.is_empty() || user.is_empty() {
                return Err(ChannelError::new(Failure::Invalid, "missing access token or threads user id"));
            }

            let image_url = image_url.map(str::trim).filter(|u| !u.is_empty());
            let mut form: Vec<(&str, &str)> = vec![("text", body), ("access_token", token)];
            if let Some(url) = image_url {
                form.push(("media_type", "IMAGE"));
                form.push(("image_url", url));
            } else {
                form.push(("media_type", "TEXT"));
            }

            let creation_id =
                graph::post_form(http, format!("{API}/{user}/threads"), &form, token, "threads container").await?;
            let id = graph::post_form(
                http,
                format!("{API}/{user}/threads_publish"),
                &[("creation_id", creation_id.as_str()), ("access_token", token)],
                token,
                "threads publish",
            )
            .await?;
            Ok(Published { external_ref: id })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_credentials_are_invalid_before_any_request() {
        let http = reqwest::Client::new();
        let err = Threads.publish(&http, "", "123", "hello", None).await.unwrap_err();
        assert_eq!(err.kind, Failure::Invalid);
        let err = Threads.publish(&http, "token", "", "hello", None).await.unwrap_err();
        assert_eq!(err.kind, Failure::Invalid);
    }
}
