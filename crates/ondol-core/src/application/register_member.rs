//! 유스케이스: 회원 가입 (D-036).
//! 컨트롤러는 약관 동의/캡차/이메일 인증 여부를 거르고, 여기서 형식 검증 + 중복 확인 +
//! 회원 생성(+가입 포인트)을 [`MemberRepository`] 포트 뒤에서 오케스트레이션한다.

use std::future::Future;

use crate::domain::member::{NewMember, RegError};

pub trait MemberRepository {
    /// 아이디 또는 닉네임이 이미 있는가
    fn exists(
        &self,
        username: &str,
        nickname: &str,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 회원 생성(비밀번호 해시 포함) + 가입 포인트 적립. 새 회원 id 반환.
    /// 이 이메일로 이미 가입된 계정이 있는가 (D-147). 빈 이메일은 항상 false(선택 항목).
    fn email_taken(&self, email: &str) -> impl Future<Output = anyhow::Result<bool>> + Send;

    fn create(
        &self,
        new: &NewMember,
        email: &str,
        email_verified: bool,
    ) -> impl Future<Output = anyhow::Result<i64>> + Send;
}

pub struct RegisterRequest {
    pub username: String,
    pub password: String,
    pub password2: String,
    pub nickname: String,
    pub email: String,
    pub email_verified: bool,
}

pub struct RegisterMemberService<R> {
    repo: R,
}

impl<R: MemberRepository> RegisterMemberService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 인프라 오류는 `Err`(→500), 검증/중복 실패는 `Ok(Err(RegError))`.
    pub async fn register(&self, req: RegisterRequest) -> anyhow::Result<Result<i64, RegError>> {
        let new = match NewMember::validate(&req.username, &req.password, &req.password2, &req.nickname)
        {
            Ok(m) => m,
            Err(e) => return Ok(Err(e)),
        };
        if self.repo.exists(new.username.as_str(), new.nickname.as_str()).await? {
            return Ok(Err(RegError::Duplicate));
        }
        // 이메일 중복 차단 (D-147) — 이메일은 선택 항목이라 **빈 값은 검사하지 않는다**.
        // 값이 있으면 계정 식별자로 쓰이므로(비밀번호 재설정·알림) 유일해야 한다.
        let email = req.email.trim();
        if !email.is_empty() && self.repo.email_taken(email).await? {
            return Ok(Err(RegError::DuplicateEmail));
        }
        let id = self.repo.create(&new, email, req.email_verified).await?;
        Ok(Ok(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRepo {
        taken: bool,
        /// 이메일 중복 시뮬레이션 (D-147)
        email_dup: bool,
        created: Mutex<Option<(String, bool)>>, // (username, email_verified)
    }
    impl FakeRepo {
        fn new(taken: bool) -> Self {
            Self { taken, email_dup: false, created: Mutex::new(None) }
        }
        /// 이메일만 중복인 상황 (D-147)
        fn with_email_taken() -> Self {
            Self { taken: false, email_dup: true, created: Mutex::new(None) }
        }
    }
    impl MemberRepository for FakeRepo {
        async fn exists(&self, _u: &str, _n: &str) -> anyhow::Result<bool> {
            Ok(self.taken)
        }
        async fn email_taken(&self, _email: &str) -> anyhow::Result<bool> {
            Ok(self.email_dup)
        }
        async fn create(&self, new: &NewMember, _email: &str, ev: bool) -> anyhow::Result<i64> {
            *self.created.lock().unwrap() = Some((new.username.as_str().to_string(), ev));
            Ok(7)
        }
    }

    fn req(username: &str, pw: &str, pw2: &str, nick: &str) -> RegisterRequest {
        RegisterRequest {
            username: username.into(),
            password: pw.into(),
            password2: pw2.into(),
            nickname: nick.into(),
            email: String::new(),
            email_verified: false,
        }
    }

    #[tokio::test]
    async fn registers_valid_member() {
        let svc = RegisterMemberService::new(FakeRepo::new(false));
        let id = svc.register(req("user_1", "secret1", "secret1", "길동")).await.unwrap().unwrap();
        assert_eq!(id, 7);
        assert_eq!(svc.repo.created.lock().unwrap().as_ref().unwrap().0, "user_1");
    }

    #[tokio::test]
    async fn rejects_duplicate_without_creating() {
        let svc = RegisterMemberService::new(FakeRepo::new(true));
        let result = svc.register(req("user_1", "secret1", "secret1", "길동")).await.unwrap();
        assert_eq!(result, Err(RegError::Duplicate));
        assert!(svc.repo.created.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn rejects_invalid_input_before_touching_repo() {
        let svc = RegisterMemberService::new(FakeRepo::new(false));
        let result = svc.register(req("ab", "secret1", "secret1", "길동")).await.unwrap();
        assert_eq!(result, Err(RegError::InvalidUsername));
        assert!(svc.repo.created.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn duplicate_email_is_rejected() {
        // 이메일은 비밀번호 재설정·알림의 계정 식별자다 — 중복되면 어느 계정 것인지 모호해지고
        // 한 사람이 같은 메일로 계정을 무한히 만드는 통로가 된다 (D-147).
        let svc = RegisterMemberService::new(FakeRepo::with_email_taken());
        let r = svc
            .register(RegisterRequest {
                username: "newbie".into(),
                password: "secret1".into(),
                password2: "secret1".into(),
                nickname: "새내기".into(),
                email: "dup@example.com".into(),
                email_verified: false,
            })
            .await
            .unwrap();
        assert_eq!(r, Err(RegError::DuplicateEmail));
    }

    #[tokio::test]
    async fn empty_email_is_not_checked_for_duplicates() {
        // 이메일은 선택 항목이다 — 빈 값이 "중복"으로 막히면 가입 자체가 불가능해진다.
        let svc = RegisterMemberService::new(FakeRepo::with_email_taken());
        let r = svc
            .register(RegisterRequest {
                username: "newbie2".into(),
                password: "secret1".into(),
                password2: "secret1".into(),
                nickname: "새내기2".into(),
                email: "   ".into(),
                email_verified: false,
            })
            .await
            .unwrap();
        assert!(r.is_ok(), "빈 이메일은 중복 검사 대상이 아니다: {r:?}");
    }
}