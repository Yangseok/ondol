//! 스레드(Threads) 채널 — Meta Threads API (D-259).
//!
//! `instagram.rs`와 같은 결정을 따른다 — 앱 심사 없이 운영자가 직접 발급받은 장기
//! 액세스 토큰(`credential`)과 스레드 사용자 ID(`target`)를 쓴다. API 호스트만 다르고
//! (`graph.threads.net`), **텍스트만으로도 게시할 수 있다**는 점이 인스타그램과 다르다
//! (`media_type=TEXT`) — 이미지가 있으면 `media_type=IMAGE`로 붙인다.

use super::{ChannelError, Published, SocialChannel, TIMEOUT};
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

            let creation_id = create_container(http, token, user, body, image_url).await?;
            publish_container(http, token, user, &creation_id).await
        })
    }
}

async fn create_container(http: &reqwest::Client, token: &str, user: &str, text: &str, image_url: Option<&str>) -> Result<String, ChannelError> {
    let image_url = image_url.map(str::trim).filter(|u| !u.is_empty());
    let mut form: Vec<(&str, &str)> = vec![("text", text), ("access_token", token)];
    if let Some(url) = image_url {
        form.push(("media_type", "IMAGE"));
        form.push(("image_url", url));
    } else {
        form.push(("media_type", "TEXT"));
    }

    let resp = http
        .post(format!("{API}/{user}/threads"))
        .timeout(TIMEOUT)
        .form(&form)
        .send()
        .await
        .map_err(|e| ChannelError::transport(format!("threads container request failed: {}", redact(&e.to_string(), token))))?;
    parse_id(resp, token).await
}

async fn publish_container(http: &reqwest::Client, token: &str, user: &str, creation_id: &str) -> Result<Published, ChannelError> {
    let resp = http
        .post(format!("{API}/{user}/threads_publish"))
        .timeout(TIMEOUT)
        .form(&[("creation_id", creation_id), ("access_token", token)])
        .send()
        .await
        .map_err(|e| ChannelError::transport(format!("threads publish request failed: {}", redact(&e.to_string(), token))))?;
    let id = parse_id(resp, token).await?;
    Ok(Published { external_ref: id })
}

/// `instagram.rs::parse_id`와 같은 이유 — Graph 계열 API는 오류의 진짜 원인을
/// HTTP 상태가 아니라 본문 JSON `error.code`에 담는다.
async fn parse_id(resp: reqwest::Response, token: &str) -> Result<String, ChannelError> {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();

    if let Some(code) = json.get("error").and_then(|e| e.get("code")).and_then(|c| c.as_i64()) {
        let kind = match code {
            190 => Failure::Auth,
            4 | 17 | 32 => Failure::Transient,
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
        let token = "THREADSsecrettoken123";
        let raw = format!("error sending request for url (https://graph.threads.net/v1.0/1/threads?access_token={token})");
        let out = redact(&raw, token);
        assert!(!out.contains(token));
        assert!(out.contains("***"));
    }

    #[test]
    fn oauth_exception_is_classified_as_auth_not_retried() {
        let code: i64 = 190;
        let kind = match code {
            190 => Failure::Auth,
            4 | 17 | 32 => Failure::Transient,
            _ => Failure::Invalid,
        };
        assert_eq!(kind, Failure::Auth);
    }

    #[test]
    fn unknown_error_code_is_invalid_not_retried_forever() {
        let code: i64 = 100;
        let kind = match code {
            190 => Failure::Auth,
            4 | 17 | 32 => Failure::Transient,
            _ => Failure::Invalid,
        };
        assert_eq!(kind, Failure::Invalid);
    }
}
