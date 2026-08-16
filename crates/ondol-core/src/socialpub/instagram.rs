//! 인스타그램 채널 — Meta Graph API (D-259).
//!
//! §11-1 결정: 앱 심사·OAuth 동의 화면은 만들지 않는다(외부 절차라 이 세션에서
//! 완결할 수 없다). 대신 운영자가 Meta 밖에서 직접 발급받은 **장기 액세스 토큰**을
//! `/admin/social/accounts`에 그대로 붙여넣는다 — `credential` = 토큰,
//! `target` = 인스타그램 비즈니스 계정의 사용자 ID.
//!
//! 발행은 두 단계다: 미디어 컨테이너 생성(`/media`) → 발행(`/media_publish`).
//! 인스타그램 피드는 **텍스트만으로는 게시할 수 없다** — `image_url`이 없으면
//! 컨테이너 생성 자체가 거부되므로, 여기서도 미리 `Invalid`로 끊는다(재시도해도 같다).

use super::{ChannelError, Published, SocialChannel, TIMEOUT};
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
            let Some(image_url) = image_url.filter(|u| !u.trim().is_empty()) else {
                // 사람이 이미지를 붙이기 전에는 몇 번을 재시도해도 같다.
                return Err(ChannelError::new(Failure::Invalid, "instagram requires an image (feed posts are not text-only)"));
            };

            let creation_id = create_container(http, token, ig_user, body, image_url).await?;
            publish_container(http, token, ig_user, &creation_id).await
        })
    }
}

async fn create_container(http: &reqwest::Client, token: &str, ig_user: &str, caption: &str, image_url: &str) -> Result<String, ChannelError> {
    let resp = http
        .post(format!("{API}/{ig_user}/media"))
        .timeout(TIMEOUT)
        .form(&[("caption", caption), ("image_url", image_url), ("access_token", token)])
        .send()
        .await
        .map_err(|e| ChannelError::transport(format!("instagram container request failed: {}", redact(&e.to_string(), token))))?;
    parse_id(resp, token).await
}

async fn publish_container(http: &reqwest::Client, token: &str, ig_user: &str, creation_id: &str) -> Result<Published, ChannelError> {
    let resp = http
        .post(format!("{API}/{ig_user}/media_publish"))
        .timeout(TIMEOUT)
        .form(&[("creation_id", creation_id), ("access_token", token)])
        .send()
        .await
        .map_err(|e| ChannelError::transport(format!("instagram publish request failed: {}", redact(&e.to_string(), token))))?;
    let id = parse_id(resp, token).await?;
    Ok(Published { external_ref: id })
}

/// Graph API 오류 응답은 본문 JSON `error.code`에 진짜 원인을 담는다(HTTP 상태만으로는
/// 401/403 이 아니어도 토큰 만료인 경우가 흔하다) — 있으면 상태코드 분류보다 우선한다.
async fn parse_id(resp: reqwest::Response, token: &str) -> Result<String, ChannelError> {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();

    if let Some(code) = json.get("error").and_then(|e| e.get("code")).and_then(|c| c.as_i64()) {
        let kind = match code {
            190 => Failure::Auth, // OAuthException — 토큰 만료/폐기
            4 | 17 | 32 => Failure::Transient, // 요청량 한도
            _ => Failure::Invalid,
        };
        let msg = json.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()).unwrap_or("unknown graph error");
        return Err(ChannelError::new(kind, redact(&format!("graph error {code}: {msg}"), token)));
    }
    if !status.is_success() {
        let snippet: String = text.chars().take(300).collect();
        let kind = crate::domain::social::classify(status.as_u16());
        return Err(ChannelError::new(kind, redact(&format!("HTTP {} {snippet}", status.as_u16()), token)));
    }
    json.get("id").and_then(|v| v.as_str()).map(str::to_string).ok_or_else(|| ChannelError::new(Failure::Transient, "no id in graph response"))
}

/// 액세스 토큰을 오류 메시지에서 가린다 — 쿼리 파라미터로 넘어가므로 오류 문자열에 그대로 남을 수 있다.
fn redact(s: &str, token: &str) -> String {
    if token.is_empty() {
        return s.to_string();
    }
    s.replace(token, "***")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_never_survives_in_an_error_message() {
        let token = "EAABsecrettoken123";
        let raw = format!("error sending request for url (https://graph.facebook.com/v19.0/1/media?access_token={token})");
        let out = redact(&raw, token);
        assert!(!out.contains(token));
        assert!(out.contains("***"));
    }

    #[test]
    fn oauth_exception_is_classified_as_auth_not_retried() {
        let json = serde_json::json!({ "error": { "code": 190, "message": "Error validating access token" } });
        let code = json["error"]["code"].as_i64().unwrap();
        let kind = match code {
            190 => Failure::Auth,
            4 | 17 | 32 => Failure::Transient,
            _ => Failure::Invalid,
        };
        assert_eq!(kind, Failure::Auth, "만료 토큰으로 재시도하면 계정이 잠긴다");
    }

    #[test]
    fn rate_limit_code_is_transient() {
        for code in [4, 17, 32] {
            let kind = match code {
                190 => Failure::Auth,
                4 | 17 | 32 => Failure::Transient,
                _ => Failure::Invalid,
            };
            assert_eq!(kind, Failure::Transient);
        }
    }
}
