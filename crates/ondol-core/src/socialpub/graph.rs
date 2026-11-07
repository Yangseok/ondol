//! Meta Graph 계열 API 공용 (D-286) — 인스타그램(`graph.facebook.com`)과 스레드(`graph.threads.net`)는
//! 호스트만 다르고 **같은 모양**이다: 폼 POST 로 컨테이너를 만들고(`id`), 다시 폼 POST 로 발행한다.
//! 오류의 진짜 원인은 HTTP 상태가 아니라 본문 JSON `error.code` 에 있다(401/403 이 아니어도
//! 토큰 만료인 경우가 흔하다) — 있으면 상태코드 분류보다 우선한다.
//!
//! 예전에는 `instagram.rs`·`threads.rs` 가 이 전부를 각자 들고 있었고, 두 파일의 테스트는 오류
//! 분류의 `match` 를 **테스트 안에 다시 베껴** 단언하고 있었다 — 실제 코드가 바뀌어도 초록인
//! 테스트다(D-147 의 silent-green). 분류를 함수로 꺼내 그 함수를 시험한다.

use super::{redact, ChannelError, TIMEOUT};
use crate::domain::social::Failure;

/// Graph 오류 코드 → 재시도 분류. 190 = OAuthException(토큰 만료·폐기, 재시도하면 계정이 잠긴다),
/// 4·17·32 = 요청량 한도(시간이 지나면 풀린다), 그 외 = 요청 자체의 문제.
pub(crate) fn classify_code(code: i64) -> Failure {
    match code {
        190 => Failure::Auth,
        4 | 17 | 32 => Failure::Transient,
        _ => Failure::Invalid,
    }
}

/// 폼 POST 한 번 — 전송 실패는 Transient, 응답은 [`parse_id`] 로 판정해 `id` 를 돌려준다.
/// `what` 은 오류 문구의 주어("instagram container" 등). 토큰은 어느 문구에도 남지 않는다.
pub(crate) async fn post_form(
    http: &reqwest::Client,
    url: String,
    form: &[(&str, &str)],
    token: &str,
    what: &str,
) -> Result<String, ChannelError> {
    let resp = http
        .post(url)
        .timeout(TIMEOUT)
        .form(form)
        .send()
        .await
        .map_err(|e| ChannelError::transport(format!("{what} request failed: {}", redact(&e.to_string(), token))))?;
    parse_id(resp, token).await
}

async fn parse_id(resp: reqwest::Response, token: &str) -> Result<String, ChannelError> {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();

    if let Some(code) = json.get("error").and_then(|e| e.get("code")).and_then(|c| c.as_i64()) {
        let msg = json
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("unknown graph error");
        return Err(ChannelError::new(classify_code(code), redact(&format!("graph error {code}: {msg}"), token)));
    }
    if !status.is_success() {
        let snippet: String = text.chars().take(300).collect();
        let kind = crate::domain::social::classify(status.as_u16());
        return Err(ChannelError::new(kind, redact(&format!("HTTP {} {snippet}", status.as_u16()), token)));
    }
    json.get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| ChannelError::new(Failure::Transient, "no id in graph response"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_exception_is_auth_and_never_retried() {
        assert_eq!(classify_code(190), Failure::Auth, "만료 토큰으로 재시도하면 계정이 잠긴다");
    }

    #[test]
    fn rate_limits_are_transient() {
        for code in [4, 17, 32] {
            assert_eq!(classify_code(code), Failure::Transient);
        }
    }

    #[test]
    fn unknown_codes_are_invalid_not_retried_forever() {
        for code in [100, 200, 0, -1] {
            assert_eq!(classify_code(code), Failure::Invalid);
        }
    }
}
