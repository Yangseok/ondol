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
    /// 이미 가입에 쓰인 이메일 (D-147) — 비밀번호 재설정·알림이 어느 계정 것인지 모호해지고,
    /// 한 사람이 같은 메일로 계정을 무한히 만드는 어뷰징 통로가 된다.
    DuplicateEmail,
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

// ───────────────────────── 로그인 (D-036) ─────────────────────────

/// 로그인 거부 사유
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginError {
    Blocked,
    EmailUnverified,
    BadCredentials,
}

pub const WITHDRAW_REACTIVATED: &str = "탈퇴 신청이 철회되었습니다. 계정이 다시 활성화되었습니다.";
pub const DORMANT_REACTIVATED: &str = "휴면 상태가 해제되었습니다.";

/// 로그인 판정에 필요한 회원 상태
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberAuthState {
    pub is_blocked: bool,
    pub email_verified: bool,
    pub is_dormant: bool,
    pub is_withdrawing: bool,
}

/// 로그인 허용 결과 — 휴면/탈퇴 복원 시 안내 메시지를 함께 돌려준다
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginGrant {
    pub user_id: i64,
    pub reactivated_message: Option<&'static str>,
}

/// 로그인 가능 여부 판정 (순수). 차단 → 이메일인증 → 비밀번호 순으로 거른다.
/// 휴면/탈퇴 유예 중이던 계정이 로그인하면 복원되며 안내 메시지를 부여한다(탈퇴 우선).
pub fn evaluate_login(
    user: Option<(i64, MemberAuthState)>,
    password_ok: bool,
) -> Result<LoginGrant, LoginError> {
    let Some((id, st)) = user else {
        return Err(LoginError::BadCredentials);
    };
    if st.is_blocked {
        return Err(LoginError::Blocked);
    }
    if !st.email_verified {
        return Err(LoginError::EmailUnverified);
    }
    if !password_ok {
        return Err(LoginError::BadCredentials);
    }
    let reactivated_message = if st.is_withdrawing {
        Some(WITHDRAW_REACTIVATED)
    } else if st.is_dormant {
        Some(DORMANT_REACTIVATED)
    } else {
        None
    };
    Ok(LoginGrant { user_id: id, reactivated_message })
}

/// 소셜 로그인 판정 (순수, D-087). 제공자(카카오/네이버/구글)가 본인 인증을 대신하므로
/// 비밀번호·이메일 인증 검사가 없다 — 차단만 거른다. 휴면/탈퇴 복원 규칙은 일반 로그인과 동일.
pub fn evaluate_social_login(
    user: Option<(i64, MemberAuthState)>,
) -> Result<LoginGrant, LoginError> {
    let Some((id, st)) = user else {
        return Err(LoginError::BadCredentials);
    };
    if st.is_blocked {
        return Err(LoginError::Blocked);
    }
    let reactivated_message = if st.is_withdrawing {
        Some(WITHDRAW_REACTIVATED)
    } else if st.is_dormant {
        Some(DORMANT_REACTIVATED)
    } else {
        None
    };
    Ok(LoginGrant { user_id: id, reactivated_message })
}

// ──────────────────── 계정 관리: 프로필 수정 / 탈퇴 (D-036) ────────────────────

/// 계정 관리 오류(프로필 수정·탈퇴 공통)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountError {
    /// 현재 비밀번호 불일치
    WrongPassword,
    EmptyNickname,
    DuplicateNickname,
    ShortNewPassword,
    NewPasswordMismatch,
}

/// 새 비밀번호 입력 검증 — 비어있으면 변경 안 함(None), 있으면 6자 이상 + 확인 일치
pub fn validate_new_password(
    new_password: &str,
    new_password2: &str,
) -> Result<Option<String>, AccountError> {
    if new_password.is_empty() {
        return Ok(None);
    }
    if new_password.len() < 6 {
        return Err(AccountError::ShortNewPassword);
    }
    if new_password != new_password2 {
        return Err(AccountError::NewPasswordMismatch);
    }
    Ok(Some(new_password.to_string()))
}

/// 탈퇴 처리 방식
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Withdrawal {
    /// 유예 기간 동안 소프트 삭제(로그인하면 철회 가능)
    SoftDelete,
    /// 즉시 영구 삭제
    HardDelete,
}

/// 탈퇴 유예일수에 따른 처리 방식 (grace>0이면 소프트 삭제)
pub fn withdraw_decision(grace_days: i64) -> Withdrawal {
    if grace_days > 0 {
        Withdrawal::SoftDelete
    } else {
        Withdrawal::HardDelete
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active() -> MemberAuthState {
        MemberAuthState { is_blocked: false, email_verified: true, is_dormant: false, is_withdrawing: false }
    }

    #[test]
    fn login_unknown_user_is_bad_credentials() {
        assert_eq!(evaluate_login(None, false).unwrap_err(), LoginError::BadCredentials);
    }

    #[test]
    fn login_blocked_takes_precedence_over_password() {
        let st = MemberAuthState { is_blocked: true, ..active() };
        // 비밀번호가 맞아도 차단이 우선
        assert_eq!(evaluate_login(Some((1, st)), true).unwrap_err(), LoginError::Blocked);
    }

    #[test]
    fn login_unverified_email_blocks() {
        let st = MemberAuthState { email_verified: false, ..active() };
        assert_eq!(evaluate_login(Some((1, st)), true).unwrap_err(), LoginError::EmailUnverified);
    }

    #[test]
    fn login_wrong_password_is_bad_credentials() {
        assert_eq!(evaluate_login(Some((1, active())), false).unwrap_err(), LoginError::BadCredentials);
    }

    #[test]
    fn login_success_without_reactivation() {
        let g = evaluate_login(Some((1, active())), true).unwrap();
        assert_eq!(g, LoginGrant { user_id: 1, reactivated_message: None });
    }

    #[test]
    fn login_reactivates_dormant_and_withdraw_with_priority() {
        let dormant = MemberAuthState { is_dormant: true, ..active() };
        assert_eq!(evaluate_login(Some((1, dormant)), true).unwrap().reactivated_message, Some(DORMANT_REACTIVATED));
        // 탈퇴 유예가 휴면보다 우선
        let both = MemberAuthState { is_dormant: true, is_withdrawing: true, ..active() };
        assert_eq!(evaluate_login(Some((1, both)), true).unwrap().reactivated_message, Some(WITHDRAW_REACTIVATED));
    }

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

    #[test]
    fn new_password_empty_means_no_change() {
        assert_eq!(validate_new_password("", "").unwrap(), None);
    }

    #[test]
    fn new_password_must_be_long_and_matching() {
        assert_eq!(validate_new_password("12345", "12345").unwrap_err(), AccountError::ShortNewPassword);
        assert_eq!(validate_new_password("secret1", "secret2").unwrap_err(), AccountError::NewPasswordMismatch);
        assert_eq!(validate_new_password("secret1", "secret1").unwrap(), Some("secret1".to_string()));
    }

    #[test]
    fn withdraw_grace_decides_soft_vs_hard() {
        assert_eq!(withdraw_decision(7), Withdrawal::SoftDelete);
        assert_eq!(withdraw_decision(0), Withdrawal::HardDelete);
    }
    #[test]
    fn social_login_skips_password_and_email_but_not_block() {
        let st = MemberAuthState { is_blocked: false, email_verified: false, is_dormant: false, is_withdrawing: false };
        // 이메일 미인증이어도 소셜은 통과(제공자가 본인 인증)
        let g = evaluate_social_login(Some((7, st.clone()))).unwrap();
        assert_eq!(g.user_id, 7);
        assert!(g.reactivated_message.is_none());
        // 차단은 소셜로도 우회 불가
        let blocked = MemberAuthState { is_blocked: true, ..st };
        assert_eq!(evaluate_social_login(Some((7, blocked))), Err(LoginError::Blocked));
        // 연결된 회원이 없으면 자격 오류
        assert_eq!(evaluate_social_login(None), Err(LoginError::BadCredentials));
    }

    #[test]
    fn social_login_reactivates_dormant_and_withdrawing() {
        let dormant = MemberAuthState { is_blocked: false, email_verified: true, is_dormant: true, is_withdrawing: false };
        let g = evaluate_social_login(Some((1, dormant))).unwrap();
        assert_eq!(g.reactivated_message, Some(DORMANT_REACTIVATED));
        let withdrawing = MemberAuthState { is_blocked: false, email_verified: true, is_dormant: true, is_withdrawing: true };
        let g2 = evaluate_social_login(Some((1, withdrawing))).unwrap();
        assert_eq!(g2.reactivated_message, Some(WITHDRAW_REACTIVATED), "탈퇴 복원이 휴면보다 우선");
    }

}
