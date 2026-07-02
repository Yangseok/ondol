//! 유스케이스: 회원 계정 관리 (D-036) — 프로필 수정 / 탈퇴.
//! 비밀번호 확인·닉네임 중복·소프트/하드 삭제는 [`MemberAccountRepository`] 포트가,
//! 검증 규칙(새 비밀번호·탈퇴 유예 판정)은 도메인이 담당한다.

use std::future::Future;

use crate::domain::member::{
    validate_new_password, withdraw_decision, AccountError, Nickname, Withdrawal,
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

    /// 닉네임/이메일(+선택적 새 비밀번호) 갱신. 새 비밀번호는 구현체가 해시한다.
    fn update_profile(
        &self,
        user_id: i64,
        nickname: &str,
        email: &str,
        new_password: Option<&str>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    fn soft_delete(&self, user_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn hard_delete(&self, user_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;
}

pub struct UpdateProfileRequest {
    pub user_id: i64,
    pub current_password: String,
    pub nickname: String,
    pub email: String,
    pub new_password: String,
    pub new_password2: String,
}

pub struct UpdateProfileService<R> {
    repo: R,
}

impl<R: MemberAccountRepository> UpdateProfileService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn update(&self, req: UpdateProfileRequest) -> anyhow::Result<Result<(), AccountError>> {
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
        let new_password = match validate_new_password(&req.new_password, &req.new_password2) {
            Ok(p) => p,
            Err(e) => return Ok(Err(e)),
        };
        self.repo
            .update_profile(req.user_id, nickname.as_str(), req.email.trim(), new_password.as_deref())
            .await?;
        Ok(Ok(()))
    }
}

pub struct WithdrawService<R> {
    repo: R,
}

impl<R: MemberAccountRepository> WithdrawService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 비밀번호 확인 후 유예일수에 따라 소프트/하드 삭제. 비밀번호 틀리면 `Ok(Err(WrongPassword))`.
    pub async fn withdraw(
        &self,
        user_id: i64,
        password: &str,
        grace_days: i64,
    ) -> anyhow::Result<Result<(), AccountError>> {
        let Some(hash) = self.repo.password_hash(user_id).await? else {
            return Ok(Err(AccountError::WrongPassword));
        };
        if !self.repo.verify_password(password, &hash).await {
            return Ok(Err(AccountError::WrongPassword));
        }
        match withdraw_decision(grace_days) {
            Withdrawal::SoftDelete => self.repo.soft_delete(user_id).await?,
            Withdrawal::HardDelete => self.repo.hard_delete(user_id).await?,
        }
        Ok(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Calls {
        updated: Option<(String, Option<String>)>, // (nickname, new_password)
        soft: bool,
        hard: bool,
    }
    struct FakeRepo {
        hash: Option<String>,
        password_ok: bool,
        nickname_taken: bool,
        calls: Mutex<Calls>,
    }
    impl FakeRepo {
        fn new(password_ok: bool, nickname_taken: bool) -> Self {
            Self {
                hash: Some("h".into()),
                password_ok,
                nickname_taken,
                calls: Mutex::new(Calls::default()),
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
        async fn update_profile(&self, _id: i64, nick: &str, _email: &str, np: Option<&str>) -> anyhow::Result<()> {
            self.calls.lock().unwrap().updated = Some((nick.to_string(), np.map(|s| s.to_string())));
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
        svc.withdraw(1, "pw", 7).await.unwrap().unwrap();
        assert!(svc.repo.calls.lock().unwrap().soft);
    }

    #[tokio::test]
    async fn withdraw_hard_deletes_without_grace() {
        let svc = WithdrawService::new(FakeRepo::new(true, false));
        svc.withdraw(1, "pw", 0).await.unwrap().unwrap();
        assert!(svc.repo.calls.lock().unwrap().hard);
    }

    #[tokio::test]
    async fn withdraw_wrong_password_does_nothing() {
        let svc = WithdrawService::new(FakeRepo::new(false, false));
        let r = svc.withdraw(1, "bad", 7).await.unwrap();
        assert_eq!(r, Err(AccountError::WrongPassword));
        let calls = svc.repo.calls.lock().unwrap();
        assert!(!calls.soft && !calls.hard);
    }
}
