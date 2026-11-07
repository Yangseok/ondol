//! 웹훅형 채널 공용 (D-286) — 디스코드·슬랙은 `credential` 이 **웹훅 URL 전체**이고(그 자체가
//! 자격증명이라 아는 사람은 누구나 글을 쓸 수 있다), URL 이 **사용자 입력**이라 SSRF 방어가 필요하다.
//! 등록 시 1차 검증(호스트 못박기는 각 채널의 `is_*_webhook`)에 더해 **전송 시 재검증**한다 —
//! 등록 후 DNS 가 바뀌었을 수 있다(리바인딩). 웹훅 전송(D-057)이 쓰는 것과 같은 함수다.
//!
//! 두 채널이 각자 들고 있던 전송·오류·가리기를 한 곳으로 — 채널마다 다른 것은 허용 호스트와
//! 페이로드 모양뿐이다.

use super::{failure_from, redact, ChannelError, TIMEOUT};
use crate::domain::social::Failure;

/// JSON POST 한 번. 응답 본문에 남길 식별자가 없는 채널(디스코드 204·슬랙 "ok")을 위한 것이라
/// 성공이면 아무것도 돌려주지 않는다. `what` 은 오류 문구의 주어("discord" 등).
pub(crate) async fn post_json(
    http: &reqwest::Client,
    url: &str,
    payload: &serde_json::Value,
    what: &str,
) -> Result<(), ChannelError> {
    if !crate::handlers::api::webhook_url_is_safe(url).await {
        return Err(ChannelError::new(Failure::Invalid, "blocked address (SSRF guard)"));
    }
    let resp = http
        .post(url)
        .timeout(TIMEOUT)
        .json(payload)
        .send()
        .await
        // URL 자체가 자격증명이므로 오류 문자열에 담지 않는다.
        .map_err(|e| ChannelError::transport(format!("{what} request failed: {}", redact(&e.to_string(), url))))?;
    if !resp.status().is_success() {
        let mut err = failure_from(resp).await;
        err.detail = redact(&err.detail, url);
        return Err(err);
    }
    Ok(())
}
