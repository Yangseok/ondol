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
        let id = self.repo.create(&new, req.email.trim(), req.email_verified).await?;
        Ok(Ok(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRepo {
        taken: bool,
        created: Mutex<Option<(String, bool)>>, // (username, email_verified)
    }
    impl FakeRepo {
        fn new(taken: bool) -> Self {
            Self { taken, created: Mutex::new(None) }
        }
    }
    impl MemberRepository for FakeRepo {
        async fn exists(&self, _u: &str, _n: &str) -> anyhow::Result<bool> {
            Ok(self.taken)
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
}
