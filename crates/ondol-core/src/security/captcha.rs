//! 산술 캡차 (D-021) — 가입/비회원 작성의 자동등록 방지.

use super::*;

/// 세션에 저장하는 캡차 정답 키.
pub const CAPTCHA_KEY: &str = "captcha_answer";

fn rand_1to9() -> i64 {
    (uuid::Uuid::new_v4().as_bytes()[0] % 9 + 1) as i64
}

/// 새 캡차 문제를 만들어 세션에 정답을 저장하고 문제 문자열을 돌려준다
pub async fn new_captcha(session: &Session) -> crate::error::Result<String> {
    let a = rand_1to9();
    let b = rand_1to9();
    session.insert(CAPTCHA_KEY, a + b).await?;
    Ok(format!("{} + {}", a, b))
}

/// 1회용 검증: 성공/실패와 무관하게 정답을 세션에서 제거한다
pub async fn verify_captcha(session: &Session, input: &str) -> crate::error::Result<bool> {
    let expected: Option<i64> = session.get(CAPTCHA_KEY).await?;
    let _: Option<i64> = session.remove(CAPTCHA_KEY).await?;
    Ok(expected.is_some() && input.trim().parse::<i64>().ok() == expected)
}

// ----- IP 차단 / 관리자 IP 제한 (D-021) -----
