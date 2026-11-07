//! 인스타그램 채널 — Meta Graph API (D-259).
//!
//! §11-1 결정: 앱 심사·OAuth 동의 화면은 만들지 않는다(외부 절차라 이 세션에서
//! 완결할 수 없다). 대신 운영자가 Meta 밖에서 직접 발급받은 **장기 액세스 토큰**을
//! `/admin/social/accounts`에 그대로 붙여넣는다 — `credential` = 토큰,
//! `target` = 인스타그램 비즈니스 계정의 사용자 ID.
//!
//! 발행은 두 단계다: 미디어 컨테이너 생성(`/media`) → 발행(`/media_publish`). 전송·오류
//! 분류는 스레드와 같은 Graph 골격([`super::graph`])을 쓴다. 인스타그램 피드는 **텍스트만으로는
//! 게시할 수 없다** — `image_url`이 없으면 컨테이너 생성 자체가 거부되므로, 여기서 미리
//! `Invalid`로 끊는다(재시도해도 같다).

use super::{graph, ChannelError, Published, SocialChannel};
use crate::domain::social::Failure;

pub struct Instagram;

const API: &str = "https://graph.facebook.com/v19.0";

impl SocialChannel for Instagram {
    fn kind(&self) -> &'static str {
        crate::domain::social::INSTAGRAM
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
            let ig_user = target.trim();
            if token.is_empty() || ig_user.is_empty() {
                return Err(ChannelError::new(Failure::Invalid, "missing access token or IG user id"));
            }
            let Some(image_url) = image_url.map(str::trim).filter(|u| !u.is_empty()) else {
                // 사람이 이미지를 붙이기 전에는 몇 번을 재시도해도 같다.
                return Err(ChannelError::new(Failure::Invalid, "instagram requires an image (feed posts are not text-only)"));
            };

            let creation_id = graph::post_form(
                http,
                format!("{API}/{ig_user}/media"),
                &[("caption", body), ("image_url", image_url), ("access_token", token)],
                token,
                "instagram container",
            )
            .await?;
            let id = graph::post_form(
                http,
                format!("{API}/{ig_user}/media_publish"),
                &[("creation_id", creation_id.as_str()), ("access_token", token)],
                token,
                "instagram publish",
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
    async fn text_only_posts_are_refused_before_any_request_and_not_retried() {
        // 네트워크에 닿기 전에 끝나야 한다 — 클라이언트는 만들지만 아무 요청도 보내지 않는다.
        let http = reqwest::Client::new();
        for image in [None, Some(""), Some("   ")] {
            let err = Instagram.publish(&http, "token", "123", "hello", image).await.unwrap_err();
            assert_eq!(err.kind, Failure::Invalid, "이미지 없는 발행은 재시도해도 같다");
            assert!(err.detail.contains("requires an image"));
        }
    }

    #[tokio::test]
    async fn missing_credentials_are_invalid() {
        let http = reqwest::Client::new();
        let err = Instagram.publish(&http, "", "123", "hello", Some("https://x.test/a.jpg")).await.unwrap_err();
        assert_eq!(err.kind, Failure::Invalid);
        let err = Instagram.publish(&http, "token", " ", "hello", Some("https://x.test/a.jpg")).await.unwrap_err();
        assert_eq!(err.kind, Failure::Invalid);
    }
}
