//! 유스케이스: 회원 계정 관리 (D-036) — 프로필 수정 / 탈퇴.
//! 비밀번호 확인·닉네임 중복·소프트/하드 삭제는 [`MemberAccountRepository`] 포트가,
//! 검증 규칙(새 비밀번호·탈퇴 유예 판정)은 도메인이 담당한다.

use std::future::Future;

use crate::domain::member::{
    check_reauth, email_change, validate_new_password, withdraw_decision, AccountError, EmailChange,
    Nickname, ReauthError, ReauthMethods, ReauthProof, Withdrawal,
};

pub trait MemberAccountRepository {
    fn password_hash(
        &self,
        user_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<String>>> + Send;

    fn verify_password(&self, password: &str, hash: &str) -> impl Future<Output = bool> + Send;

    /// 닉네임이 다른 회원에게 이미 쓰이는가
    fn nickname_taken(
        &self,
        nickname: &str,
        exclude_id: i64,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 현재 저장된 이메일 (D-306) — 변경 여부 판정용
    fn current_email(&self, user_id: i64) -> impl Future<Output = anyhow::Result<String>> + Send;

    /// 이메일이 다른 회원에게 이미 쓰이는가 (대소문자 무시, D-147)
    fn email_taken_by_other(
        &self,
        email: &str,
        exclude_id: i64,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 닉네임(+선택적 이메일·새 비밀번호) 갱신. 새 비밀번호는 구현체가 해시한다.
    /// `email` 이 `None` 이면 이메일은 건드리지 않는다 — 새 주소는 확인 뒤에만 바뀐다 (D-306).
    fn update_profile(
        &self,
        user_id: i64,
        nickname: &str,
        email: Option<&str>,
        new_password: Option<&str>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    fn soft_delete(&self, user_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn hard_delete(&self, user_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 이 계정이 **실제로 가진** 재인증 수단 (D-175) — 로컬 비밀번호 보유 여부(`password_set_at`)와
    /// 연결된 소셜 존재 여부. 해시의 존재로는 알 수 없다(소셜 가입에도 무작위 해시가 들어간다).
    fn reauth_methods(
        &self,
        user_id: i64,
    ) -> impl Future<Output = anyhow::Result<ReauthMethods>> + Send;

    /// 탈퇴 유예를 되돌린다 (D-175) — 명시적 복구 요청 전용.
    fn restore_withdrawal(&self, user_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 재인증 표식을 **소비하는 시점**의 서버 상태 (D-176/D-177).
    ///
    /// "그 연결이 아직 있는가"는 **제공자 이름이 아니라 계정 식별자까지** 맞춰 찾아야 한다 —
    /// 느슨하게 찾으면 같은 제공자의 다른 계정으로 갈아끼운 뒤에도 옛 표식이 통과한다.
    /// 핸들러가 아니라 여기 두는 이유: 이건 영속 계층에 묻는 질문이고, 여기 있어야 테스트가 붙는다.
    fn reauth_state(
        &self,
        user_id: i64,
        provider: &str,
        provider_uid: &str,
    ) -> impl Future<Output = anyhow::Result<ReauthState>> + Send;
}

/// [`MemberAccountRepository::reauth_state`] 의 답 — 순수 판정(`reauth_ticket_valid`)의 입력이 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReauthState {
    /// 표식을 발급한 **그 연결**(제공자 + 계정 식별자)이 아직 살아 있는가
    pub identity_still_linked: bool,
    /// 비밀번호를 마지막으로 설정·변경한 시각(unix secs). 없으면 로컬 비밀번호가 없다.
    pub password_changed_at: Option<i64>,
}

pub struct UpdateProfileRequest {
    pub user_id: i64,
    pub current_password: String,
    pub nickname: String,
    pub email: String,
    pub new_password: String,
    pub new_password2: String,
}

/// 프로필 수정 결과 (D-306).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileUpdated {
    /// 확인 메일을 보내야 할 새 이메일. 이 주소는 **아직 저장되지 않았다** — 확인 링크를 누를 때 바뀐다.
    pub verify_email: Option<String>,
}

pub struct UpdateProfileService<R> {
    repo: R,
}

impl<R: MemberAccountRepository> UpdateProfileService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn update(&self, req: UpdateProfileRequest) -> anyhow::Result<Result<ProfileUpdated, AccountError>> {
        let Some(hash) = self.repo.password_hash(req.user_id).await? else {
            return Ok(Err(AccountError::WrongPassword));
        };
        if !self.repo.verify_password(&req.current_password, &hash).await {
            return Ok(Err(AccountError::WrongPassword));
        }
        // 순서(원 동작 보존): 닉네임 공백 → 중복 → 새 비밀번호 규칙
        let nickname = match Nickname::new(&req.nickname) {
            Ok(n) => n,
            Err(_) => return Ok(Err(AccountError::EmptyNickname)),
        };
        if self.repo.nickname_taken(nickname.as_str(), req.user_id).await? {
            return Ok(Err(AccountError::DuplicateNickname));
        }
        // 이메일 (D-306): 새 주소는 저장하지 않고 확인 대기로 돌린다. 중복은 요청 시점에도 거른다
        // (확인 시점에 한 번 더 본다 — 그 사이 다른 회원이 가져갈 수 있다).
        let change = match email_change(&self.repo.current_email(req.user_id).await?, &req.email) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        if let EmailChange::SetNow(e) | EmailChange::Verify(e) = &change {
            if !e.is_empty() && self.repo.email_taken_by_other(e, req.user_id).await? {
                return Ok(Err(AccountError::EmailTaken));
            }
        }
        let new_password = match validate_new_password(&req.new_password, &req.new_password2) {
            Ok(p) => p,
            Err(e) => return Ok(Err(e)),
        };
        let (store_email, verify_email) = match change {
            EmailChange::Keep => (None, None),
            EmailChange::SetNow(e) => (Some(e), None),
            EmailChange::Verify(e) => (None, Some(e)),
        };
        self.repo
            .update_profile(req.user_id, nickname.as_str(), store_email.as_deref(), new_password.as_deref())
            .await?;
        Ok(Ok(ProfileUpdated { verify_email }))
    }
}

pub struct WithdrawService<R> {
    repo: R,
}

impl<R: MemberAccountRepository> WithdrawService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 재인증 후 유예일수에 따라 소프트/하드 삭제 (D-175).
    ///
    /// 예전에는 **비밀번호만** 받았다. 소셜 가입 회원에게는 무작위 비밀번호가 들어가므로
    /// (`handlers/social/` — 로컬 로그인을 막으려고) 그들은 이 관문을 **영원히 통과할 수 없었고,
    /// 결과적으로 탈퇴가 불가능했다.** 이제 계정이 실제로 가진 수단으로 재인증한다.
    pub async fn withdraw(
        &self,
        user_id: i64,
        proof: WithdrawProof,
        grace_days: i64,
    ) -> anyhow::Result<Result<(), AccountError>> {
        let methods = self.repo.reauth_methods(user_id).await?;
        // 비밀번호 검증(bcrypt)은 인프라 몫이고, "그 결과를 받아들일 것인가"가 도메인 몫이다.
        let presented = match &proof {
            WithdrawProof::Password(pw) => {
                let verified = match self.repo.password_hash(user_id).await? {
                    // 비밀번호가 없는 계정은 해시를 대조하지도 않는다 — 무작위 해시와의 대조는
                    // 의미가 없고, 도메인이 어차피 거부한다.
                    Some(hash) if methods.has_local_password => {
                        self.repo.verify_password(pw, &hash).await
                    }
                    _ => false,
                };
                ReauthProof::Password { verified }
            }
            WithdrawProof::Social => ReauthProof::Social,
        };
        if let Err(e) = check_reauth(&methods, &presented) {
            return Ok(Err(match e {
                ReauthError::NoMethod => AccountError::NoReauthMethod,
                ReauthError::Failed => AccountError::WrongPassword,
            }));
        }
        match withdraw_decision(grace_days) {
            Withdrawal::SoftDelete => self.repo.soft_delete(user_id).await?,
            Withdrawal::HardDelete => self.repo.hard_delete(user_id).await?,
        }
        Ok(Ok(()))
    }

    /// 탈퇴 유예 중인 계정을 되살린다 — **명시적 복구 요청에서만** 부른다 (D-175).
    ///
    /// 예전에는 로그인 기록(`record_login`)이 하는 김에 함께 했다. 그 자리에 있으면
    /// "묻지 않고 복원"이 되므로 분리했다.
    pub async fn restore(&self, user_id: i64) -> anyhow::Result<()> {
        self.repo.restore_withdrawal(user_id).await
    }
}

/// 이 포트의 표준 구현을 얻는다 (DI 배선 지점).
///
/// 구체 타입(`infrastructure::…`)은 공개하지 않는다(D-161) — 파생 사이트와 테스트가 필요한 것은
/// **포트를 만족하는 무언가**이지 그 이름이 아니다. 이 팩터리가 있어야 영속 계층의 판정
/// (`reauth_state` 같은)을 실제 DB로 검증할 수 있다.
pub fn account_repository(db: sea_orm::DatabaseConnection) -> impl MemberAccountRepository {
    crate::infrastructure::member_repository::SeaOrmMemberRepository::new(db)
}

/// 탈퇴 요청이 제시한 재인증 수단 (컨트롤러 → 유스케이스).
pub enum WithdrawProof {
    /// 비밀번호 재입력(원문 — 검증은 인프라가 한다)
    Password(String),
    /// 연결된 소셜로 방금 재인증했다. **소셜 콜백이 identity 소유를 확인한 뒤에만** 만든다
    /// (확인 없이 만들면 아무 소셜 계정으로 남의 계정을 지울 수 있다).
    Social,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Calls {
        updated: Option<(String, Option<String>)>, // (nickname, new_password)
        stored_email: Option<Option<String>>,      // update_profile 에 넘어간 email 인자
        soft: bool,
        hard: bool,
        restored: bool,
    }
    struct FakeRepo {
        hash: Option<String>,
        password_ok: bool,
        nickname_taken: bool,
        email: String,
        email_taken: bool,
        methods: ReauthMethods,
        calls: Mutex<Calls>,
    }
    impl FakeRepo {
        fn new(password_ok: bool, nickname_taken: bool) -> Self {
            Self {
                hash: Some("h".into()),
                password_ok,
                nickname_taken,
                email: "e@x.com".into(),
                email_taken: false,
                // 기본은 "비밀번호를 가진 평범한 계정"
                methods: ReauthMethods { has_local_password: true, has_linked_social: false },
                calls: Mutex::new(Calls::default()),
            }
        }
        /// 소셜로만 가입한 계정 — 무작위 비밀번호 해시는 있지만 **비밀번호는 없다**.
        fn social_only() -> Self {
            Self {
                methods: ReauthMethods { has_local_password: false, has_linked_social: true },
                ..Self::new(true, false)
            }
        }
    }
    impl MemberAccountRepository for FakeRepo {
        async fn password_hash(&self, _id: i64) -> anyhow::Result<Option<String>> {
            Ok(self.hash.clone())
        }
        async fn verify_password(&self, _p: &str, _h: &str) -> bool {
            self.password_ok
        }
        async fn nickname_taken(&self, _n: &str, _ex: i64) -> anyhow::Result<bool> {
            Ok(self.nickname_taken)
        }
        async fn current_email(&self, _id: i64) -> anyhow::Result<String> {
            Ok(self.email.clone())
        }
        async fn email_taken_by_other(&self, _e: &str, _ex: i64) -> anyhow::Result<bool> {
            Ok(self.email_taken)
        }
        async fn update_profile(&self, _id: i64, nick: &str, email: Option<&str>, np: Option<&str>) -> anyhow::Result<()> {
            let mut c = self.calls.lock().unwrap();
            c.updated = Some((nick.to_string(), np.map(|s| s.to_string())));
            c.stored_email = Some(email.map(str::to_string));
            Ok(())
        }
        async fn soft_delete(&self, _id: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().soft = true;
            Ok(())
        }
        async fn hard_delete(&self, _id: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().hard = true;
            Ok(())
        }
        async fn reauth_methods(&self, _id: i64) -> anyhow::Result<ReauthMethods> {
            Ok(self.methods)
        }
        async fn restore_withdrawal(&self, _id: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().restored = true;
            Ok(())
        }
        async fn reauth_state(&self, _id: i64, _p: &str, _u: &str) -> anyhow::Result<ReauthState> {
            Ok(ReauthState { identity_still_linked: true, password_changed_at: None })
        }
    }

    fn profile_req(nick: &str, np: &str, np2: &str) -> UpdateProfileRequest {
        UpdateProfileRequest {
            user_id: 1,
            current_password: "cur".into(),
            nickname: nick.into(),
            email: "e@x.com".into(),
            new_password: np.into(),
            new_password2: np2.into(),
        }
    }

    #[tokio::test]
    async fn profile_update_succeeds_without_password_change() {
        let svc = UpdateProfileService::new(FakeRepo::new(true, false));
        svc.update(profile_req("새닉", "", "")).await.unwrap().unwrap();
        let calls = svc.repo.calls.lock().unwrap();
        assert_eq!(calls.updated.as_ref().unwrap().0, "새닉");
        assert_eq!(calls.updated.as_ref().unwrap().1, None);
    }

    // ── 이메일 변경 (D-306) ──

    fn with_email(email: &str) -> UpdateProfileRequest {
        UpdateProfileRequest { email: email.into(), ..profile_req("닉", "", "") }
    }

    #[tokio::test]
    async fn profile_new_email_is_not_stored_but_queued_for_verification() {
        let svc = UpdateProfileService::new(FakeRepo::new(true, false));
        let out = svc.update(with_email("new@y.com")).await.unwrap().unwrap();
        assert_eq!(out.verify_email.as_deref(), Some("new@y.com"));
        assert_eq!(svc.repo.calls.lock().unwrap().stored_email, Some(None), "확인 전에는 이메일을 건드리지 않는다");
    }

    #[tokio::test]
    async fn profile_same_email_changes_nothing() {
        let svc = UpdateProfileService::new(FakeRepo::new(true, false));
        let out = svc.update(with_email("e@x.com")).await.unwrap().unwrap();
        assert_eq!(out, ProfileUpdated::default());
        assert_eq!(svc.repo.calls.lock().unwrap().stored_email, Some(None));
    }

    #[tokio::test]
    async fn profile_clearing_or_recasing_email_applies_now() {
        let svc = UpdateProfileService::new(FakeRepo::new(true, false));
        svc.update(with_email("")).await.unwrap().unwrap();
        assert_eq!(svc.repo.calls.lock().unwrap().stored_email, Some(Some(String::new())));
        svc.update(with_email("E@X.com")).await.unwrap().unwrap();
        assert_eq!(svc.repo.calls.lock().unwrap().stored_email, Some(Some("E@X.com".into())));
    }

    #[tokio::test]
    async fn profile_taken_email_is_rejected_before_anything_is_saved() {
        let svc = UpdateProfileService::new(FakeRepo { email_taken: true, ..FakeRepo::new(true, false) });
        let r = svc.update(with_email("other@y.com")).await.unwrap();
        assert_eq!(r, Err(AccountError::EmailTaken));
        assert!(svc.repo.calls.lock().unwrap().updated.is_none(), "닉네임도 저장하지 않는다");
    }

    #[tokio::test]
    async fn profile_malformed_email_is_rejected() {
        let svc = UpdateProfileService::new(FakeRepo::new(true, false));
        let r = svc.update(with_email("not-an-email")).await.unwrap();
        assert_eq!(r, Err(AccountError::InvalidEmail));
        assert!(svc.repo.calls.lock().unwrap().updated.is_none());
    }

    #[tokio::test]
    async fn profile_update_wrong_password() {
        let svc = UpdateProfileService::new(FakeRepo::new(false, false));
        let r = svc.update(profile_req("새닉", "", "")).await.unwrap();
        assert_eq!(r, Err(AccountError::WrongPassword));
    }

    #[tokio::test]
    async fn profile_update_duplicate_nickname() {
        let svc = UpdateProfileService::new(FakeRepo::new(true, true));
        let r = svc.update(profile_req("중복닉", "", "")).await.unwrap();
        assert_eq!(r, Err(AccountError::DuplicateNickname));
    }

    #[tokio::test]
    async fn withdraw_soft_deletes_with_grace() {
        let svc = WithdrawService::new(FakeRepo::new(true, false));
        svc.withdraw(1, WithdrawProof::Password("pw".into()), 7).await.unwrap().unwrap();
        assert!(svc.repo.calls.lock().unwrap().soft);
    }

    #[tokio::test]
    async fn withdraw_hard_deletes_without_grace() {
        let svc = WithdrawService::new(FakeRepo::new(true, false));
        svc.withdraw(1, WithdrawProof::Password("pw".into()), 0).await.unwrap().unwrap();
        assert!(svc.repo.calls.lock().unwrap().hard);
    }

    #[tokio::test]
    async fn withdraw_wrong_password_does_nothing() {
        let svc = WithdrawService::new(FakeRepo::new(false, false));
        let r = svc.withdraw(1, WithdrawProof::Password("bad".into()), 7).await.unwrap();
        assert_eq!(r, Err(AccountError::WrongPassword));
        let calls = svc.repo.calls.lock().unwrap();
        assert!(!calls.soft && !calls.hard);
    }

    // ── 재인증 일반화 (D-175) ──

    /// **이 저장소가 실제로 가지고 있던 결함**: 소셜 가입 회원에게도 무작위 비밀번호 해시가
    /// 들어가는데 탈퇴가 비밀번호를 요구해서, 그들은 탈퇴할 방법이 아예 없었다.
    /// `password_ok=true` 로 두어도(=어떤 문자열이든 해시를 통과한다고 가정해도) 거부돼야 한다 —
    /// 통과 여부가 아니라 **그 계정에 비밀번호가 없다는 사실**이 판정의 근거이기 때문이다.
    #[tokio::test]
    async fn social_only_member_can_finally_withdraw() {
        let svc = WithdrawService::new(FakeRepo::social_only());

        let denied = svc.withdraw(1, WithdrawProof::Password("anything".into()), 7).await.unwrap();
        assert_eq!(denied, Err(AccountError::WrongPassword), "비밀번호는 이 계정의 수단이 아니다");
        assert!(!svc.repo.calls.lock().unwrap().soft, "거부 시 아무것도 지우지 않는다");

        svc.withdraw(1, WithdrawProof::Social, 7).await.unwrap().unwrap();
        assert!(svc.repo.calls.lock().unwrap().soft, "소셜 재인증으로는 탈퇴할 수 있어야 한다");
    }

    /// 소셜 연결이 없는 계정이 소셜 증빙을 주장하면 거부한다 — 이게 뚫리면 재인증이 무의미해진다.
    #[tokio::test]
    async fn social_proof_is_rejected_without_a_linked_provider() {
        let svc = WithdrawService::new(FakeRepo::new(true, false)); // 비밀번호만 있는 계정
        let r = svc.withdraw(1, WithdrawProof::Social, 7).await.unwrap();
        assert_eq!(r, Err(AccountError::WrongPassword));
        assert!(!svc.repo.calls.lock().unwrap().soft);
    }

    #[tokio::test]
    async fn account_without_any_method_is_told_to_set_a_password() {
        let mut repo = FakeRepo::new(true, false);
        repo.methods = ReauthMethods { has_local_password: false, has_linked_social: false };
        let svc = WithdrawService::new(repo);
        let r = svc.withdraw(1, WithdrawProof::Password("x".into()), 7).await.unwrap();
        assert_eq!(
            r,
            Err(AccountError::NoReauthMethod),
            "\"비밀번호가 틀렸다\"고 하면 있지도 않은 비밀번호를 계속 찾게 된다"
        );
    }

    #[tokio::test]
    async fn restore_is_a_separate_explicit_action() {
        let svc = WithdrawService::new(FakeRepo::new(true, false));
        svc.restore(1).await.unwrap();
        assert!(svc.repo.calls.lock().unwrap().restored);
    }
}
