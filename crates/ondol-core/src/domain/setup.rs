//! 설치 마법사 도메인 규칙 (D-124) — 최초 기동 초기 설정 입력 검증 (순수, DB/HTTP 무의존).
//! 초기 비밀번호의 **일치 여부 판정**(bcrypt)은 컨트롤러 책임이고, 여기서는
//! 원문 문자열 규칙(사이트명·새 비밀번호 강도·확인 일치·초기값 재사용 금지)만 다룬다.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupError {
    /// 사이트 이름이 비어있음
    EmptySiteName,
    /// 새 비밀번호 6자 미만 (가입 규칙과 동일 기준)
    ShortPassword,
    /// 새 비밀번호 확인 불일치
    PasswordMismatch,
    /// 새 비밀번호가 초기 비밀번호와 동일 — 마법사의 목적(초기값 폐기)에 반함
    SameAsInitial,
}

/// 검증된 초기 설정 — 비밀번호는 원문(해시는 인프라 책임)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidSetup {
    pub site_name: String,
}

/// 마법사 제출값 검증. 통과 시 트림된 사이트명을 돌려준다.
pub fn validate(
    site_name: &str,
    initial_password: &str,
    new_password: &str,
    confirm: &str,
) -> Result<ValidSetup, SetupError> {
    let name = site_name.trim();
    if name.is_empty() {
        return Err(SetupError::EmptySiteName);
    }
    if new_password.chars().count() < 6 {
        return Err(SetupError::ShortPassword);
    }
    if new_password != confirm {
        return Err(SetupError::PasswordMismatch);
    }
    if new_password == initial_password {
        return Err(SetupError::SameAsInitial);
    }
    Ok(ValidSetup { site_name: name.to_string() })
}

impl SetupError {
    /// 사용자 안내용 i18n 카탈로그 키 (D-093) — 기존 auth 키를 재사용한다
    pub fn i18n_key(&self) -> &'static str {
        match self {
            SetupError::EmptySiteName => "setup.err.site_name",
            SetupError::ShortPassword => "auth.err.password_short",
            SetupError::PasswordMismatch => "auth.err.password_mismatch",
            SetupError::SameAsInitial => "setup.err.same_password",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 정상_입력은_트림된_사이트명으로_통과한다() {
        let v = validate("  온돌 커뮤니티  ", "init-pw", "new-secret", "new-secret").unwrap();
        assert_eq!(v.site_name, "온돌 커뮤니티");
    }

    #[test]
    fn 사이트명이_공백뿐이면_거부한다() {
        assert_eq!(
            validate("   ", "init", "new-secret", "new-secret"),
            Err(SetupError::EmptySiteName)
        );
    }

    #[test]
    fn 새_비밀번호_6자_미만은_거부한다() {
        assert_eq!(validate("사이트", "init", "abc12", "abc12"), Err(SetupError::ShortPassword));
    }

    #[test]
    fn 새_비밀번호는_유니코드_문자_수_기준_6자다() {
        // bytes가 아니라 chars 기준 — 한글 6자는 통과해야 한다
        assert!(validate("사이트", "init", "가나다라마바", "가나다라마바").is_ok());
    }

    #[test]
    fn 확인_불일치는_거부한다() {
        assert_eq!(
            validate("사이트", "init", "new-secret", "new-secreT"),
            Err(SetupError::PasswordMismatch)
        );
    }

    #[test]
    fn 초기_비밀번호_재사용은_거부한다() {
        assert_eq!(
            validate("사이트", "same-pw-123", "same-pw-123", "same-pw-123"),
            Err(SetupError::SameAsInitial)
        );
    }

    #[test]
    fn 검사_순서는_사이트명_강도_확인_재사용_순이다() {
        // 여러 위반이 겹칠 때 안내가 안정적이도록 우선순위를 고정한다
        assert_eq!(validate("", "x", "x", "y"), Err(SetupError::EmptySiteName));
        assert_eq!(validate("s", "x", "x", "y"), Err(SetupError::ShortPassword));
        assert_eq!(validate("s", "abcdef", "abcdef", "abcdeg"), Err(SetupError::PasswordMismatch));
    }
}
