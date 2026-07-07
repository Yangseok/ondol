//! 캡차 — 가입/비회원 작성의 자동등록 방지 (D-021 산술 → D-091 프로바이더 선택제).
//!
//! 프로바이더 3종을 `site_settings.captcha_provider`(관리자 ▸ 환경설정)로 선택한다:
//! - `arithmetic`(기본): 산술 문제. 의존성 0, 파생 사이트 무설정 동작 — 가벼운 스크립트 필터.
//! - `image`: 자가 SVG 왜곡 렌더(`GET /captcha/image`). 의존성 0 — 단순 OCR 봇 필터.
//! - `turnstile`: Cloudflare Turnstile — 실질 방어선. 키는 .env(D-026),
//!   `TURNSTILE_SITE_KEY`/`TURNSTILE_SECRET_KEY`가 둘 다 있어야 선택지에 노출된다.
//!
//! 폼 렌더는 [`challenge`] → `partials/captcha.html`, 검증은 [`verify`] 단일 경로.
//! Turnstile 검증은 공유 클라이언트(`state.http`, D-090)로 siteverify를 호출하며 **fail-closed**.

use super::*;
use crate::AppState;

/// 세션에 저장하는 산술 캡차 정답 키.
pub const CAPTCHA_KEY: &str = "captcha_answer";
/// 세션에 저장하는 이미지 캡차 코드 키.
pub const CAPTCHA_CODE_KEY: &str = "captcha_code";

/// 프로바이더 id 정규화 — 모르는 값·키 없는 turnstile은 arithmetic으로 (fail-safe).
pub fn normalize_provider(raw: &str, turnstile_available: bool) -> &'static str {
    match raw.trim() {
        "image" => "image",
        "turnstile" if turnstile_available => "turnstile",
        _ => "arithmetic",
    }
}

/// 현재 활성 프로바이더 (site_settings `captcha_provider`, 조회 실패 시 arithmetic).
pub async fn captcha_provider(state: &AppState) -> String {
    let raw: Option<(String,)> =
        sqlx::query_as("SELECT value FROM site_settings WHERE key = 'captcha_provider'")
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    normalize_provider(
        raw.as_ref().map(|(v,)| v.as_str()).unwrap_or(""),
        state.config.turnstile_enabled(),
    )
    .to_string()
}

/// `partials/captcha.html`이 그리는 데이터 — kind에 따라 문제 텍스트/이미지/위젯을 분기 렌더.
#[derive(serde::Serialize)]
pub struct CaptchaView {
    pub kind: String,
    /// arithmetic 전용: "a + b" 문제 문자열
    pub question: Option<String>,
    /// turnstile 전용: 위젯 사이트 키(공개값)
    pub site_key: Option<String>,
}

/// 폼 렌더용 챌린지 생성 — 정답/코드를 세션에 저장하고 렌더 데이터를 돌려준다.
pub async fn captcha_challenge(state: &AppState, session: &Session) -> crate::error::Result<CaptchaView> {
    Ok(match captcha_provider(state).await.as_str() {
        "image" => {
            session.insert(CAPTCHA_CODE_KEY, image_code()).await?;
            CaptchaView { kind: "image".into(), question: None, site_key: None }
        }
        "turnstile" => CaptchaView {
            kind: "turnstile".into(),
            question: None,
            site_key: Some(state.config.turnstile_site_key.clone()),
        },
        _ => CaptchaView {
            kind: "arithmetic".into(),
            question: Some(new_arithmetic(session).await?),
            site_key: None,
        },
    })
}

/// 1회용 검증 단일 경로 — `input`은 폼의 `captcha` 필드, `turnstile_token`은
/// Turnstile 위젯이 심는 `cf-turnstile-response` 필드 값이다.
pub async fn captcha_verify(
    state: &AppState,
    session: &Session,
    input: &str,
    turnstile_token: &str,
) -> crate::error::Result<bool> {
    Ok(match captcha_provider(state).await.as_str() {
        "image" => {
            let expected: Option<String> = session.get(CAPTCHA_CODE_KEY).await?;
            let _: Option<String> = session.remove(CAPTCHA_CODE_KEY).await?;
            expected.is_some_and(|e| e.eq_ignore_ascii_case(input.trim()))
        }
        "turnstile" => verify_turnstile(state, turnstile_token).await,
        _ => verify_arithmetic(session, input).await?,
    })
}

// ----- arithmetic (D-021 원형) -----

fn rand_1to9() -> i64 {
    (uuid::Uuid::new_v4().as_bytes()[0] % 9 + 1) as i64
}

async fn new_arithmetic(session: &Session) -> crate::error::Result<String> {
    let a = rand_1to9();
    let b = rand_1to9();
    session.insert(CAPTCHA_KEY, a + b).await?;
    Ok(format!("{} + {}", a, b))
}

async fn verify_arithmetic(session: &Session, input: &str) -> crate::error::Result<bool> {
    let expected: Option<i64> = session.get(CAPTCHA_KEY).await?;
    let _: Option<i64> = session.remove(CAPTCHA_KEY).await?;
    Ok(expected.is_some() && input.trim().parse::<i64>().ok() == expected)
}

// ----- image (D-091) -----

/// 이미지 캡차 문자 집합 — 혼동 문자(0/O, 1/I/L) 제외.
const CODE_CHARS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

/// 5자리 무작위 코드 (uuid 기반 — 별도 rand 의존성 없음, D-026).
pub fn image_code() -> String {
    uuid::Uuid::new_v4()
        .as_bytes()
        .iter()
        .take(5)
        .map(|b| CODE_CHARS[(*b as usize) % CODE_CHARS.len()] as char)
        .collect()
}

/// 코드를 왜곡 SVG로 렌더(순수 함수) — 글자별 회전/상하 지터 + 노이즈 선.
/// 비전 LLM에는 뚫리는 수준이므로 포지션은 "가벼운 OCR 봇 필터"다(실질 방어는 turnstile).
pub fn render_svg(code: &str) -> String {
    let seed = *uuid::Uuid::new_v4().as_bytes();
    let palette = ["#4a4238", "#6b3f2a", "#2f4a5f", "#54452f", "#3f3358"];
    let mut s = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="170" height="56" viewBox="0 0 170 56"><rect width="170" height="56" rx="6" fill="#f2efe9"/>"##,
    );
    for i in 0..3 {
        let y1 = 8 + (seed[i] % 40) as i32;
        let y2 = 8 + (seed[i + 3] % 40) as i32;
        s.push_str(&format!(
            r##"<line x1="0" y1="{y1}" x2="170" y2="{y2}" stroke="#b9b0a2" stroke-width="1.4"/>"##
        ));
    }
    for (i, ch) in code.chars().take(5).enumerate() {
        let x = 18 + i as i32 * 28;
        let y = 36 + (seed[6 + i] % 9) as i32 - 4;
        let deg = (seed[11 + i.min(4)] % 29) as i32 - 14;
        let color = palette[(seed[6 + i] as usize) % palette.len()];
        let (cx, cy) = (x + 9, 28);
        s.push_str(&format!(
            r##"<text x="{x}" y="{y}" font-family="Georgia, serif" font-size="30" font-weight="bold" fill="{color}" transform="rotate({deg} {cx} {cy})">{ch}</text>"##
        ));
    }
    s.push_str("</svg>");
    s
}

// ----- turnstile (D-091) -----

const TURNSTILE_VERIFY_URL: &str = "https://challenges.cloudflare.com/turnstile/v0/siteverify";

/// Cloudflare siteverify 검증 — 네트워크/응답 오류는 **fail-closed**(차단 우선).
async fn verify_turnstile(state: &AppState, token: &str) -> bool {
    if token.trim().is_empty() {
        return false;
    }
    let res = state
        .http
        .post(TURNSTILE_VERIFY_URL)
        .timeout(std::time::Duration::from_secs(10))
        .form(&[
            ("secret", state.config.turnstile_secret_key.as_str()),
            ("response", token),
        ])
        .send()
        .await;
    match res {
        // reqwest는 json 피처 없이 쓴다(D-064) — 본문을 텍스트로 받아 serde_json으로 파싱
        Ok(r) => r
            .text()
            .await
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("success").and_then(|s| s.as_bool()))
            .unwrap_or(false),
        Err(e) => {
            tracing::warn!("[captcha] Turnstile 검증 실패(네트워크): {e}");
            false
        }
    }
}

// ----- 구 공개 API (D-081 폐기 정책: 한 버전 유예) -----

/// D-091 이전의 산술 전용 API. 파생 사이트 호환용으로 한 버전 유지.
#[deprecated(note = "D-091: security::captcha_challenge(state, session)를 사용하세요 (프로바이더 선택제)")]
pub async fn new_captcha(session: &Session) -> crate::error::Result<String> {
    new_arithmetic(session).await
}

/// D-091 이전의 산술 전용 API. 파생 사이트 호환용으로 한 버전 유지.
#[deprecated(note = "D-091: security::captcha_verify(state, session, input, token)를 사용하세요")]
pub async fn verify_captcha(session: &Session, input: &str) -> crate::error::Result<bool> {
    verify_arithmetic(session, input).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_normalization_is_fail_safe() {
        assert_eq!(normalize_provider("arithmetic", false), "arithmetic");
        assert_eq!(normalize_provider("image", false), "image");
        assert_eq!(normalize_provider("turnstile", true), "turnstile");
        assert_eq!(normalize_provider("turnstile", false), "arithmetic", "키 없으면 산술로 폴백");
        assert_eq!(normalize_provider("없는값", true), "arithmetic");
        assert_eq!(normalize_provider("", true), "arithmetic");
    }

    #[test]
    fn image_code_uses_safe_charset() {
        for _ in 0..50 {
            let c = image_code();
            assert_eq!(c.len(), 5);
            assert!(c.bytes().all(|b| CODE_CHARS.contains(&b)), "혼동 문자 제외 집합만: {c}");
        }
    }

    #[test]
    fn svg_renders_every_code_char() {
        let code = "AB3CD";
        let svg = render_svg(code);
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        for ch in code.chars() {
            assert!(svg.contains(&format!(">{ch}</text>")), "{ch} 글자가 렌더돼야 함");
        }
        assert_eq!(svg.matches("<line").count(), 3, "노이즈 선 3개");
    }
}
