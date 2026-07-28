//! 유스케이스: 로그인 (D-036).
//! 세션 교체/자동로그인/장바구니 병합은 컨트롤러가, 인증 판정(차단·이메일·비밀번호·휴면/탈퇴 복원)은
//! 도메인이, 조회·비밀번호검증·로그인기록은 [`MemberAuthRepository`] 포트가 담당한다.

use std::future::Future;

use crate::domain::member::{
    evaluate_login, evaluate_social_login, LoginError, LoginOutcome, MemberAuthState,
};

/// 인증에 필요한 회원 레코드(영속 계층이 돌려줌)
pub struct MemberAuthRecord {
    pub id: i64,
    pub password_hash: String,
    pub state: MemberAuthState,
}

pub trait MemberAuthRepository {
    fn find_auth(
        &self,
        username: &str,
    ) -> impl Future<Output = anyhow::Result<Option<MemberAuthRecord>>> + Send;

    /// 비밀번호 검증(bcrypt) — 인프라 책임. 해시 오류는 false로 처리한다.
    /// CPU 무거운 bcrypt는 블로킹 풀에서 수행하므로 async다(이벤트 루프 굶김 방지).
    fn verify_password(&self, password: &str, hash: &str) -> impl Future<Output = bool> + Send;

    /// 소셜 로그인용 — 연결된 회원의 인증 상태 조회 (D-087).
    fn find_state(&self, user_id: i64) -> impl Future<Output = anyhow::Result<Option<MemberAuthState>>> + Send;

    /// 마지막 로그인 기록 + 휴면 복원(+ 복원 시 안내 알림).
    ///
    /// **탈퇴 유예는 여기서 되돌리지 않는다** (D-175) — 탈퇴 유예 중인 계정은 애초에
    /// 이 호출에 도달하지 않는다([`LoginOutcome::WithdrawalPending`]).
    fn record_login(
        &self,
        user_id: i64,
        ip: &str,
        reactivated_message: Option<&str>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

pub struct LoginService<R> {
    repo: R,
}

impl<R: MemberAuthRepository> LoginService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn authenticate(
        &self,
        username: &str,
        password: &str,
        ip: &str,
    ) -> anyhow::Result<Result<LoginOutcome, LoginError>> {
        let rec = self.repo.find_auth(username).await?;
        let password_ok = match rec.as_ref() {
            Some(r) => self.repo.verify_password(password, &r.password_hash).await,
            None => false,
        };
        let user = rec.map(|r| (r.id, r.state));
        self.finish(evaluate_login(user, password_ok), ip).await
    }
    /// 소셜 로그인 (D-087) — 이미 연결된 회원을 제공자 인증만으로 로그인.
    /// 차단·휴면/탈퇴 복원 정책은 일반 로그인과 같은 도메인 규칙을 지난다.
    pub async fn authenticate_social(
        &self,
        user_id: i64,
        ip: &str,
    ) -> anyhow::Result<Result<LoginOutcome, LoginError>> {
        let state = self.repo.find_state(user_id).await?;
        self.finish(evaluate_social_login(state.map(|st| (user_id, st))), ip).await
    }

    /// 판정 결과를 마무리한다 — 일반/소셜이 **같은 뒤처리**를 지나게 하는 자리.
    ///
    /// 탈퇴 유예(`WithdrawalPending`)는 `record_login` 을 **부르지 않는다**: 그 안에서 마지막
    /// 로그인을 기록하는 김에 계정을 되살리면, 묻지 않고 복원하던 예전 동작이 그대로 남는다.
    async fn finish(
        &self,
        judged: Result<LoginOutcome, LoginError>,
        ip: &str,
    ) -> anyhow::Result<Result<LoginOutcome, LoginError>> {
        match judged {
            Ok(LoginOutcome::Granted(grant)) => {
                self.repo.record_login(grant.user_id, ip, grant.reactivated_message).await?;
                Ok(Ok(LoginOutcome::Granted(grant)))
            }
            Ok(pending) => Ok(Ok(pending)),
            Err(e) => Ok(Err(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRepo {
        record: Option<MemberAuthRecord>,
        password_ok: bool,
        recorded: Mutex<Option<(i64, Option<String>)>>,
    }
    impl FakeRepo {
        fn new(record: Option<MemberAuthRecord>, password_ok: bool) -> Self {
            Self { record, password_ok, recorded: Mutex::new(None) }
        }
    }
    impl MemberAuthRepository for FakeRepo {
        async fn find_state(&self, _id: i64) -> anyhow::Result<Option<MemberAuthState>> {
            Ok(self.record.as_ref().map(|r| r.state.clone()))
        }
        async fn find_auth(&self, _u: &str) -> anyhow::Result<Option<MemberAuthRecord>> {
            Ok(self.record.as_ref().map(|r| MemberAuthRecord {
                id: r.id,
                password_hash: r.password_hash.clone(),
                state: r.state.clone(),
            }))
        }
        async fn verify_password(&self, _password: &str, _hash: &str) -> bool {
            self.password_ok
        }
        async fn record_login(&self, uid: i64, _ip: &str, msg: Option<&str>) -> anyhow::Result<()> {
            *self.recorded.lock().unwrap() = Some((uid, msg.map(|s| s.to_string())));
            Ok(())
        }
    }

    fn record(state: MemberAuthState) -> MemberAuthRecord {
        MemberAuthRecord { id: 3, password_hash: "h".into(), state }
    }
    fn active() -> MemberAuthState {
        MemberAuthState { is_blocked: false, email_verified: true, is_dormant: false, is_withdrawing: false }
    }

    #[tokio::test]
    async fn successful_login_records_login() {
        let svc = LoginService::new(FakeRepo::new(Some(record(active())), true));
        let LoginOutcome::Granted(grant) = svc.authenticate("u", "pw", "1.2.3.4").await.unwrap().unwrap()
        else {
            panic!("정상 계정은 로그인이 성립해야 한다");
        };
        assert_eq!(grant.user_id, 3);
        assert_eq!(svc.repo.recorded.lock().unwrap().as_ref().unwrap().0, 3);
    }

    #[tokio::test]
    async fn dormant_login_reactivates_with_message() {
        let st = MemberAuthState { is_dormant: true, ..active() };
        let svc = LoginService::new(FakeRepo::new(Some(record(st)), true));
        svc.authenticate("u", "pw", "ip").await.unwrap().unwrap();
        assert!(svc.repo.recorded.lock().unwrap().as_ref().unwrap().1.is_some());
    }

    /// 탈퇴 유예 중 로그인은 **아무것도 기록하지 않는다** (D-175).
    ///
    /// `record_login` 은 마지막 로그인을 남기는 김에 계정을 되살린다 — 그래서 여기에 도달하는
    /// 것 자체가 "묻지 않고 복원"이다. 이 테스트는 그 경로가 다시 열리는 것을 막는다.
    #[tokio::test]
    async fn withdrawal_pending_does_not_touch_the_account() {
        let st = MemberAuthState { is_withdrawing: true, ..active() };
        let svc = LoginService::new(FakeRepo::new(Some(record(st)), true));
        let outcome = svc.authenticate("u", "pw", "ip").await.unwrap().unwrap();
        assert_eq!(outcome, LoginOutcome::WithdrawalPending { user_id: 3 });
        assert!(
            svc.repo.recorded.lock().unwrap().is_none(),
            "복구 의사를 묻기 전에는 계정을 건드리지 않는다"
        );
    }

    /// 소셜도 같은 답을 내야 한다 — 아니면 "웹은 묻고 소셜은 안 묻는" 분열이 생긴다.
    #[tokio::test]
    async fn social_withdrawal_pending_behaves_the_same() {
        let st = MemberAuthState { is_withdrawing: true, ..active() };
        let svc = LoginService::new(FakeRepo::new(Some(record(st)), true));
        let outcome = svc.authenticate_social(3, "ip").await.unwrap().unwrap();
        assert_eq!(outcome, LoginOutcome::WithdrawalPending { user_id: 3 });
        assert!(svc.repo.recorded.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn wrong_password_does_not_record() {
        let svc = LoginService::new(FakeRepo::new(Some(record(active())), false));
        let result = svc.authenticate("u", "bad", "ip").await.unwrap();
        assert_eq!(result, Err(LoginError::BadCredentials));
        assert!(svc.repo.recorded.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn blocked_is_rejected() {
        let st = MemberAuthState { is_blocked: true, ..active() };
        let svc = LoginService::new(FakeRepo::new(Some(record(st)), true));
        let result = svc.authenticate("u", "pw", "ip").await.unwrap();
        assert_eq!(result, Err(LoginError::Blocked));
    }
}
