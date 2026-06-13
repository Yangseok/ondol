//! 회원 도메인 모델 (D-036) — 가입 검증 규칙을 한곳에 모은다(순수, DB/HTTP 무의존).
//! 약관 동의·캡차·이메일 인증 여부 같은 횡단 정책은 컨트롤러가 거른다.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegError {
    /// 아이디 형식(3자 이상 영문/숫자/밑줄) 위반
    InvalidUsername,
    /// 비밀번호 6자 미만
    ShortPassword,
    /// 비밀번호 확인 불일치
    PasswordMismatch,
    /// 닉네임 비어있음
    EmptyNickname,
    /// 아이디 또는 닉네임 중복(영속 계층에서 판정)
    Duplicate,
}

/// 아이디 — 3자 이상, 영문/숫자/밑줄만
#[derive(Debug, Clone)]
pub struct Username(String);
impl Username {
    pub fn new(raw: &str) -> Result<Self, RegError> {
        let u = raw.trim();
        if u.len() < 3 || !u.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            Err(RegError::InvalidUsername)
        } else {
            Ok(Username(u.to_string()))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 닉네임 — 트림 후 비어있지 않음
#[derive(Debug, Clone)]
pub struct Nickname(String);
impl Nickname {
    pub fn new(raw: &str) -> Result<Self, RegError> {
        let n = raw.trim();
        if n.is_empty() {
            Err(RegError::EmptyNickname)
        } else {
            Ok(Nickname(n.to_string()))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 검증된 가입 정보 — 비밀번호는 원문(해시는 인프라 책임)
#[derive(Debug, Clone)]
pub struct NewMember {
    pub username: Username,
    pub nickname: Nickname,
    password: String,
}

impl NewMember {
    /// 아이디/비밀번호/닉네임 형식과 비밀번호 확인 일치를 검증한다.
    pub fn validate(
        username: &str,
        password: &str,
        password2: &str,
        nickname: &str,
    ) -> Result<NewMember, RegError> {
        let username = Username::new(username)?;
        if password.len() < 6 {
            return Err(RegError::ShortPassword);
        }
        if password != password2 {
            return Err(RegError::PasswordMismatch);
        }
        let nickname = Nickname::new(nickname)?;
        Ok(NewMember { username, nickname, password: password.to_string() })
    }

    /// 해시 전 비밀번호 원문(인프라가 해시한다)
    pub fn password(&self) -> &str {
        &self.password
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_rules() {
        assert_eq!(Username::new("ab").unwrap_err(), RegError::InvalidUsername);
        assert_eq!(Username::new("bad-name").unwrap_err(), RegError::InvalidUsername);
        assert_eq!(Username::new("good_1").unwrap().as_str(), "good_1");
    }

    #[test]
    fn validate_rejects_short_password() {
        assert_eq!(
            NewMember::validate("user1", "12345", "12345", "닉").unwrap_err(),
            RegError::ShortPassword
        );
    }

    #[test]
    fn validate_rejects_password_mismatch() {
        assert_eq!(
            NewMember::validate("user1", "secret1", "secret2", "닉").unwrap_err(),
            RegError::PasswordMismatch
        );
    }

    #[test]
    fn validate_rejects_empty_nickname() {
        assert_eq!(
            NewMember::validate("user1", "secret1", "secret1", "  ").unwrap_err(),
            RegError::EmptyNickname
        );
    }

    #[test]
    fn validate_accepts_good_input() {
        let m = NewMember::validate("user_1", "secret1", "secret1", " 길동 ").unwrap();
        assert_eq!(m.username.as_str(), "user_1");
        assert_eq!(m.nickname.as_str(), "길동");
        assert_eq!(m.password(), "secret1");
    }
}
