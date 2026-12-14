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

/// 로그인 허용 결과 — 휴면 복원 시 안내 메시지를 함께 돌려준다
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginGrant {
    pub user_id: i64,
    pub reactivated_message: Option<&'static str>,
}

/// 로그인 판정의 결과 (D-175).
///
/// 예전에는 탈퇴 유예 중인 계정도 로그인하면 **조용히 복원**됐다. 사용자가 "삭제"를 눌렀는데
/// 로그인 한 번으로 계정이 되살아나는 것은 사용자 의도로 봐도 맞지 않고(로그인이 곧 복구
/// 동의는 아니다), App Store 5.1.1(v) 심사에서 "삭제가 아니라 비활성화"로 읽힐 여지가 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginOutcome {
    /// 로그인 성립. 휴면이었다면 함께 복원된다.
    Granted(LoginGrant),
    /// 탈퇴 유예 중 — 로그인시키지 않고 **복구 의사를 명시적으로 묻는다**.
    WithdrawalPending { user_id: i64 },
}

/// 자격 검증을 통과한 계정의 상태로 결과를 정한다 — 일반/소셜 로그인이 공유하는 마지막 갈림길.
///
/// **휴면은 자동 복원하고 탈퇴 유예는 묻는다.** 휴면은 *시스템이* 재운 상태라 로그인이 곧
/// "쓰겠다"는 의사표시로 충분하지만, 탈퇴는 *사용자가 명시적으로 요청한 것*이라 되돌리는 것도
/// 명시적이어야 한다.
fn outcome_for(id: i64, st: &MemberAuthState) -> LoginOutcome {
    if st.is_withdrawing {
        return LoginOutcome::WithdrawalPending { user_id: id };
    }
    let reactivated_message = st.is_dormant.then_some(DORMANT_REACTIVATED);
    LoginOutcome::Granted(LoginGrant { user_id: id, reactivated_message })
}

/// 로그인 가능 여부 판정 (순수). 차단 → 이메일인증 → 비밀번호 순으로 거른다.
pub fn evaluate_login(
    user: Option<(i64, MemberAuthState)>,
    password_ok: bool,
) -> Result<LoginOutcome, LoginError> {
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
    Ok(outcome_for(id, &st))
}

/// 소셜 로그인 판정 (순수, D-087). 제공자(카카오/네이버/구글)가 본인 인증을 대신하므로
/// 비밀번호·이메일 인증 검사가 없다 — 차단만 거른다. 휴면/탈퇴 규칙은 일반 로그인과 동일.
pub fn evaluate_social_login(
    user: Option<(i64, MemberAuthState)>,
) -> Result<LoginOutcome, LoginError> {
    let Some((id, st)) = user else {
        return Err(LoginError::BadCredentials);
    };
    if st.is_blocked {
        return Err(LoginError::Blocked);
    }
    Ok(outcome_for(id, &st))
}

// ──────────────────── 계정 관리: 프로필 수정 / 탈퇴 (D-036) ────────────────────

/// 계정 관리 오류(프로필 수정·탈퇴 공통)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountError {
    /// 현재 비밀번호 불일치 — 또는 계정이 갖지 않은 수단으로 재인증을 시도했다 (D-175)
    WrongPassword,
    /// 쓸 수 있는 재인증 수단이 없다 (D-175) — "비밀번호가 틀렸다"고 하면 사용자는
    /// 있지도 않은 비밀번호를 계속 찾는다. 비밀번호 설정이라는 다음 행동을 안내해야 한다.
    NoReauthMethod,
    EmptyNickname,
    DuplicateNickname,
    ShortNewPassword,
    NewPasswordMismatch,
    /// 이메일 형식이 아니다 (D-306) — 확인 메일을 보낼 주소라 최소한의 모양은 갖춰야 한다.
    InvalidEmail,
    /// 다른 회원이 이미 쓰는 이메일 (D-147/D-306) — 대소문자 무시.
    EmailTaken,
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

// ──────────────────── 재인증 (D-175) ────────────────────

/// 계정이 **실제로 가진** 재인증 수단.
///
/// `has_local_password` 가 따로 필요한 이유: 소셜 가입 회원에게도 `password_hash` 는 있다
/// (가입 경로가 무작위 UUID 를 넣는다 — 로컬 로그인을 막으려고). 그래서 해시의 존재만으로는
/// "비밀번호를 가진 계정"인지 알 수 없고, 그 결과 **소셜 회원은 비밀번호를 요구받아 탈퇴가
/// 아예 불가능했다**. `users.password_set_at` 이 이 구분을 만든다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReauthMethods {
    pub has_local_password: bool,
    pub has_linked_social: bool,
}

/// 제시된 재인증 증빙.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReauthProof {
    /// 비밀번호 재입력 — `verified` 는 인프라(bcrypt)가 내린 판정이다.
    Password { verified: bool },
    /// 연결된 소셜 제공자로 방금 재인증했다.
    ///
    /// 이 값은 **소셜 콜백이 그 identity 가 이 회원의 것임을 확인한 뒤에만** 만들어진다.
    /// 소유 확인 없이 만들면 아무 소셜 계정으로 로그인해 남의 계정을 지울 수 있다.
    Social,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReauthError {
    /// 증빙이 계정의 수단과 맞지 않거나 검증에 실패했다
    Failed,
    /// 쓸 수 있는 재인증 수단이 하나도 없다 — 비밀번호 설정을 안내해야 한다
    NoMethod,
}

/// 소셜 재인증 표식 — 콜백이 발급하고, 되돌릴 수 없는 행위가 소비한다 (D-176/D-177).
///
/// **어느 연결로 확인했는지**를 담는다. 제공자 이름만으로는 부족하다:
/// - provider 조차 없으면 "카카오로 확인한 표식"이 나중에 붙인 **구글** 연결로 통과한다.
/// - provider 만 있으면 카카오 계정 A 로 확인한 표식이 A 를 끊고 붙인 **카카오 계정 B** 로 통과한다.
///
/// 그래서 제공자의 **계정 식별자(OAuth subject = `user_identities.provider_uid`)** 까지 담아
/// "발급한 그 연결 자체"에 묶는다. 재인증이 붙잡아야 하는 것은 "누가·무엇으로"가 아니라
/// **"누가·정확히 어느 계정으로"** 다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReauthTicket {
    pub user_id: i64,
    pub provider: String,
    /// 제공자 쪽 계정 식별자(OAuth subject). `user_identities.provider_uid` 와 같은 값.
    pub provider_uid: String,
    /// 발급 시각(unix secs)
    pub issued_at: i64,
}

/// 표식을 소비하는 **그 순간의** 서버 상태 (D-176).
///
/// 표식은 세션에 담기지만 판정 근거는 세션이 아니다 — 다른 브라우저에서 연결을 끊거나 비밀번호를
/// 바꿔도 **이 세션의 표식이 무효가 되어야** 하기 때문이다. 세션만 믿으면 그 사건들이 닿지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReauthContext {
    pub now: i64,
    pub max_age_secs: i64,
    /// 표식을 발급한 **그 연결**(제공자 + 계정 식별자)이 아직 이 회원에게 살아 있는가.
    /// "그 제공자의 아무 연결"이 아니라 **그 계정**이어야 한다.
    pub identity_still_linked: bool,
    /// 비밀번호를 마지막으로 설정·변경한 시각(unix secs). 없으면 로컬 비밀번호가 없다는 뜻.
    pub password_changed_at: Option<i64>,
}

/// 재인증 표식이 지금 이 회원의 것으로 유효한가 (순수, D-176).
///
/// 네 가지를 **모두** 통과해야 한다:
/// 1. 표식의 주인이 지금 행위자와 같다
/// 2. 아직 신선하다
/// 3. 발급한 **그 연결**(제공자 + 계정)이 여전히 살아 있다 — 끊었거나 다른 계정으로 갈아끼웠다면
///    그 확인의 근거가 사라진 것이다
/// 4. 발급 **이후에 비밀번호가 바뀌지 않았다** — 자격이 바뀌면 그 전의 확인은 낡은 증거다
pub fn reauth_ticket_valid(t: &ReauthTicket, actor: i64, cx: &ReauthContext) -> bool {
    if t.user_id != actor {
        return false;
    }
    if cx.now - t.issued_at > cx.max_age_secs || cx.now < t.issued_at {
        return false;
    }
    if !cx.identity_still_linked {
        return false;
    }
    // 발급과 같은 초에 일어난 변경도 이후로 본다(경계는 안전한 쪽으로).
    !matches!(cx.password_changed_at, Some(changed) if changed >= t.issued_at)
}

/// 되돌릴 수 없는 행위(탈퇴) 앞의 재인증 판정 (순수).
///
/// **계정이 갖지 않은 수단으로는 재인증할 수 없다** — 이것이 규칙의 전부다.
pub fn check_reauth(methods: &ReauthMethods, proof: &ReauthProof) -> Result<(), ReauthError> {
    if !methods.has_local_password && !methods.has_linked_social {
        return Err(ReauthError::NoMethod);
    }
    let ok = match proof {
        ReauthProof::Password { verified } => methods.has_local_password && *verified,
        ReauthProof::Social => methods.has_linked_social,
    };
    if ok {
        Ok(())
    } else {
        Err(ReauthError::Failed)
    }
}

// ──────────────────── 이메일 변경 (D-306) ────────────────────

/// 프로필에서 받은 이메일 입력을 어떻게 처리할지.
///
/// 이메일은 외부 앱(OIDC userinfo, D-304)에 **신원**으로 나간다. 그래서 새 주소는 그 주소의
/// 주인이 확인 링크를 눌러야만 실제 `users.email` 이 된다 — 그 전까지 기존 주소·인증 상태는 그대로다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmailChange {
    /// 바뀐 것이 없다
    Keep,
    /// 확인 없이 바로 저장해도 되는 변경 — 비우기, 또는 대소문자만 바꾸기(같은 우편함).
    /// 비운 이메일은 userinfo 에서 빠지므로 남을 사칭할 수 없다.
    SetNow(String),
    /// 새 주소 — 확인 메일을 보내고 대기한다
    Verify(String),
}

/// 그럴듯한 이메일 주소인가 — 확인 메일을 보낼 최소 형식만 본다(RFC 5321 길이 254).
/// 진짜 검증은 확인 링크(우편함 소유)가 한다.
pub fn is_plausible_email(s: &str) -> bool {
    if s.len() > 254 || s.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, ',' | ';' | '<' | '>' | '"')) {
        return false;
    }
    let mut parts = s.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && local.len() <= 64
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}

/// 현재 이메일과 요청된 이메일로 처리 방식을 정한다 (순수, D-306).
pub fn email_change(current: &str, requested: &str) -> Result<EmailChange, AccountError> {
    let current = current.trim();
    let requested = requested.trim();
    if requested == current {
        return Ok(EmailChange::Keep);
    }
    if requested.is_empty() {
        return Ok(EmailChange::SetNow(String::new()));
    }
    if !is_plausible_email(requested) {
        return Err(AccountError::InvalidEmail);
    }
    if requested.eq_ignore_ascii_case(current) {
        return Ok(EmailChange::SetNow(requested.to_string()));
    }
    Ok(EmailChange::Verify(requested.to_string()))
}

/// 알림 메일에 넣을 가린 주소 — `kim@example.com` → `k***@example.com`.
/// 옛 주소로 "이 주소로 바뀌었다"를 알릴 때 새 주소를 통째로 흘리지 않는다.
pub fn mask_email(email: &str) -> String {
    match email.split_once('@') {
        Some((local, domain)) => {
            let first: String = local.chars().take(1).collect();
            format!("{first}***@{domain}")
        }
        None => "***".to_string(),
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
        assert_eq!(
            evaluate_login(Some((1, active())), true).unwrap(),
            LoginOutcome::Granted(LoginGrant { user_id: 1, reactivated_message: None })
        );
    }

    #[test]
    fn login_reactivates_dormant_but_asks_before_undoing_withdrawal() {
        // 휴면은 시스템이 재운 상태라 로그인이 곧 "쓰겠다"는 의사표시로 충분하다 — 자동 복원.
        let dormant = MemberAuthState { is_dormant: true, ..active() };
        let LoginOutcome::Granted(g) = evaluate_login(Some((1, dormant)), true).unwrap() else {
            panic!("휴면은 로그인이 성립해야 한다");
        };
        assert_eq!(g.reactivated_message, Some(DORMANT_REACTIVATED));

        // 탈퇴는 사용자가 명시적으로 요청한 것이라 되돌리는 것도 명시적이어야 한다 (D-175).
        // 로그인 한 번으로 조용히 되살아나면 그건 "삭제"가 아니다.
        let both = MemberAuthState { is_dormant: true, is_withdrawing: true, ..active() };
        assert_eq!(
            evaluate_login(Some((1, both)), true).unwrap(),
            LoginOutcome::WithdrawalPending { user_id: 1 },
            "탈퇴 유예가 휴면보다 우선이고, 자동 복원하지 않는다"
        );
    }

    #[test]
    fn withdrawal_pending_still_requires_valid_credentials() {
        // 복구를 물으려면 먼저 본인이어야 한다 — 비밀번호가 틀리면 계정 상태를 알려주지 않는다.
        let st = MemberAuthState { is_withdrawing: true, ..active() };
        assert_eq!(evaluate_login(Some((1, st)), false), Err(LoginError::BadCredentials));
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
        let LoginOutcome::Granted(g) = evaluate_social_login(Some((7, st.clone()))).unwrap() else {
            panic!("이메일 미인증이어도 소셜은 통과해야 한다");
        };
        assert_eq!(g.user_id, 7);
        assert!(g.reactivated_message.is_none());
        // 차단은 소셜로도 우회 불가
        let blocked = MemberAuthState { is_blocked: true, ..st };
        assert_eq!(evaluate_social_login(Some((7, blocked))), Err(LoginError::Blocked));
        // 연결된 회원이 없으면 자격 오류
        assert_eq!(evaluate_social_login(None), Err(LoginError::BadCredentials));
    }

    #[test]
    fn social_login_follows_the_same_withdrawal_rule() {
        let dormant = MemberAuthState { is_blocked: false, email_verified: true, is_dormant: true, is_withdrawing: false };
        let LoginOutcome::Granted(g) = evaluate_social_login(Some((1, dormant))).unwrap() else {
            panic!("휴면은 로그인이 성립해야 한다");
        };
        assert_eq!(g.reactivated_message, Some(DORMANT_REACTIVATED));

        // 소셜이라고 다른 답을 내면 "웹은 묻고 앱은 안 묻는" 정책 분열이 생긴다.
        let withdrawing = MemberAuthState { is_blocked: false, email_verified: true, is_dormant: true, is_withdrawing: true };
        assert_eq!(
            evaluate_social_login(Some((1, withdrawing))).unwrap(),
            LoginOutcome::WithdrawalPending { user_id: 1 }
        );
    }

    // ── 재인증 (D-175) ──

    fn methods(pw: bool, social: bool) -> ReauthMethods {
        ReauthMethods { has_local_password: pw, has_linked_social: social }
    }

    #[test]
    fn password_reauth_needs_both_a_password_and_a_correct_one() {
        assert!(check_reauth(&methods(true, false), &ReauthProof::Password { verified: true }).is_ok());
        assert_eq!(
            check_reauth(&methods(true, false), &ReauthProof::Password { verified: false }),
            Err(ReauthError::Failed)
        );
    }

    #[test]
    fn social_only_account_cannot_be_asked_for_a_password() {
        // 이 저장소가 실제로 가지고 있던 결함: 소셜 가입 회원에게도 무작위 비밀번호 해시가
        // 있어서, 비밀번호를 요구하는 탈퇴 경로가 그들에게는 **영원히 통과할 수 없는 관문**이었다.
        let social_only = methods(false, true);
        assert_eq!(
            check_reauth(&social_only, &ReauthProof::Password { verified: true }),
            Err(ReauthError::Failed),
            "비밀번호가 없는 계정은 비밀번호로 재인증할 수 없다"
        );
        assert!(
            check_reauth(&social_only, &ReauthProof::Social).is_ok(),
            "대신 소셜 재인증으로는 통과해야 한다 — 아니면 탈퇴할 방법이 없다"
        );
    }

    #[test]
    fn social_proof_requires_an_actual_linked_provider() {
        assert_eq!(
            check_reauth(&methods(true, false), &ReauthProof::Social),
            Err(ReauthError::Failed),
            "연결된 제공자가 없는데 소셜 증빙을 주장하면 거부"
        );
    }

    // ── 재인증 표식의 유효성 (D-176) ──

    fn ticket(issued_at: i64) -> ReauthTicket {
        ReauthTicket {
            user_id: 1,
            provider: "kakao".into(),
            provider_uid: "kakao-subject-A".into(),
            issued_at,
        }
    }
    fn cx() -> ReauthContext {
        ReauthContext {
            now: 1_000,
            max_age_secs: 600,
            identity_still_linked: true,
            password_changed_at: None,
        }
    }

    #[test]
    fn fresh_ticket_of_the_same_user_passes() {
        assert!(reauth_ticket_valid(&ticket(900), 1, &cx()));
    }

    #[test]
    fn ticket_of_another_user_is_rejected() {
        assert!(!reauth_ticket_valid(&ticket(900), 2, &cx()));
    }

    #[test]
    fn stale_ticket_is_rejected() {
        assert!(!reauth_ticket_valid(&ticket(300), 1, &cx()), "600초를 넘겼다");
        // 시계가 뒤로 간 경우(미래 발급)도 받지 않는다 — 유효기간을 무한히 늘리는 통로가 된다.
        assert!(!reauth_ticket_valid(&ticket(2_000), 1, &cx()));
    }

    /// 재인증에 쓴 **그 연결**이 사라졌으면 확인의 근거도 사라진 것이다.
    ///
    /// 여기서 걸러지는 두 가지가 다르다는 점이 중요하다:
    /// - 표식에 provider 가 없으면 "카카오로 확인한 표식"이 나중에 붙인 **구글** 연결로 통과한다.
    /// - provider 만 있으면 카카오 계정 A 로 확인한 표식이 A 를 끊고 붙인 **카카오 계정 B** 로
    ///   통과한다. 그래서 계정 식별자(OAuth subject)까지 표식에 담고, 소비 시점에 **그 행**을 찾는다.
    ///
    /// 이 순수 함수는 "그 연결이 아직 있는가"라는 **한 개의 사실**만 받는다 — 어느 열쇠로 찾을지는
    /// 조회하는 쪽(`take_reauth`)의 몫이고, 그 열쇠가 `(user_id, provider, provider_uid)` 다.
    #[test]
    fn losing_the_exact_identity_invalidates_the_ticket() {
        let cx = ReauthContext { identity_still_linked: false, ..cx() };
        assert!(!reauth_ticket_valid(&ticket(900), 1, &cx));
    }

    /// 표식은 **어느 계정으로 확인했는지**를 실제로 들고 다녀야 한다 — 조회하는 쪽이 그 값으로
    /// 행을 찾기 때문이다. 필드가 비면 열쇠가 헐거워져 "그 제공자의 아무 계정"으로 되돌아간다.
    #[test]
    fn ticket_carries_the_account_identifier_not_just_the_provider() {
        let t = ticket(900);
        assert!(!t.provider.is_empty());
        assert!(!t.provider_uid.is_empty(), "OAuth subject 가 있어야 그 연결을 특정할 수 있다");
    }

    /// 자격이 바뀌면 그 전의 확인은 낡은 증거다 — 다른 브라우저에서 바꿔도 이 표식이 죽어야 한다.
    #[test]
    fn password_change_after_issue_invalidates_the_ticket() {
        let after = ReauthContext { password_changed_at: Some(950), ..cx() };
        assert!(!reauth_ticket_valid(&ticket(900), 1, &after));

        // 같은 초의 변경도 "이후"로 본다 — 경계는 안전한 쪽으로.
        let same = ReauthContext { password_changed_at: Some(900), ..cx() };
        assert!(!reauth_ticket_valid(&ticket(900), 1, &same));

        // 발급 전의 변경은 무해하다(그 비밀번호 상태에서 확인한 것이다).
        let before = ReauthContext { password_changed_at: Some(800), ..cx() };
        assert!(reauth_ticket_valid(&ticket(900), 1, &before));
    }

    #[test]
    fn account_without_any_method_is_told_so() {
        // 어느 쪽으로도 재인증할 수 없다 — "비밀번호가 틀렸다"가 아니라 수단이 없다고 알려야
        // 사용자가 비밀번호 설정이라는 다음 행동을 할 수 있다.
        assert_eq!(
            check_reauth(&methods(false, false), &ReauthProof::Social),
            Err(ReauthError::NoMethod)
        );
        assert_eq!(
            check_reauth(&methods(false, false), &ReauthProof::Password { verified: true }),
            Err(ReauthError::NoMethod)
        );
    }


    // ── 이메일 변경 (D-306) ──

    #[test]
    fn email_change_keeps_when_unchanged() {
        assert_eq!(email_change("a@x.com", " a@x.com "), Ok(EmailChange::Keep));
        assert_eq!(email_change("", ""), Ok(EmailChange::Keep));
    }

    #[test]
    fn email_change_new_address_needs_verification() {
        assert_eq!(email_change("a@x.com", "b@y.com"), Ok(EmailChange::Verify("b@y.com".into())));
        // 처음 넣는 이메일도 확인한다 — 빈 칸에서 남의 주소로 바꾸는 것도 같은 구멍이다.
        assert_eq!(email_change("", "b@y.com"), Ok(EmailChange::Verify("b@y.com".into())));
    }

    #[test]
    fn email_change_clear_and_case_only_apply_now() {
        assert_eq!(email_change("a@x.com", "  "), Ok(EmailChange::SetNow(String::new())));
        assert_eq!(email_change("kim@x.com", "Kim@X.com"), Ok(EmailChange::SetNow("Kim@X.com".into())));
    }

    #[test]
    fn email_change_rejects_malformed() {
        for bad in ["nope", "a@b", "@x.com", "a@@x.com", "a b@x.com", "a@x..com", "a@.x.com", "a@x.com.", "a,b@x.com", "<a@x.com>"] {
            assert_eq!(email_change("a@x.com", bad), Err(AccountError::InvalidEmail), "{bad}");
        }
        let long = format!("{}@x.com", "a".repeat(65));
        assert_eq!(email_change("", &long), Err(AccountError::InvalidEmail));
        let too_long = format!("a@{}.com", "d".repeat(250));
        assert_eq!(email_change("", &too_long), Err(AccountError::InvalidEmail));
    }

    #[test]
    fn mask_email_hides_local_part() {
        assert_eq!(mask_email("kim@example.com"), "k***@example.com");
        assert_eq!(mask_email("한글@x.com"), "한***@x.com");
        assert_eq!(mask_email("broken"), "***");
    }
}
