use sea_orm::entity::prelude::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize)]
#[sea_orm(table_name = "users")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub username: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub nickname: String,
    pub email: String,
    pub is_admin: bool,
    /// 회원 레벨 1~10 (D-019). 가입 기본 2, 관리자는 코드에서 항상 10으로 취급
    pub level: i64,
    pub point: i64,
    /// 프로필 이미지 저장 파일명 (uploads/ 내, 빈 문자열이면 없음)
    pub avatar: String,
    /// 차단된 회원은 로그인/세션 인증이 거부된다 (D-021)
    pub is_blocked: bool,
    /// 이메일 인증 완료 여부 (D-022, 인증 기능 꺼져 있으면 항상 true)
    pub email_verified: bool,
    /// 휴면/탈퇴 유예 (D-023)
    pub last_login_at: Option<DateTimeWithTimeZone>,
    /// 마지막 로그인 IP (D-028, 그누보드 lo_ip) — 신뢰 프록시 설정 시 XFF 복원 IP
    pub last_login_ip: String,
    pub is_dormant: bool,
    pub deleted_at: Option<DateTimeWithTimeZone>,
    /// 가입 시점 IP (D-136 B) — 어뷰저 ip_reuse 신호용. 빈값=미기록(구 계정/직접삽입).
    pub signup_ip: String,
    /// 로컬 비밀번호를 설정한 시각 (D-175). **NULL = 로컬 비밀번호 없음**(소셜 전용).
    /// 소셜 가입에도 무작위 해시가 들어가므로 `password_hash` 의 존재로는 구분할 수 없다.
    pub password_set_at: Option<DateTimeWithTimeZone>,
    /// 가입 채널 (D-172) — web | app | admin | import | api. **소급이 안 되는 데이터**라
    /// 가입 시점에 남긴다. 값은 DB CHECK 로 닫혀 있다(오타 하나가 통계를 망친다).
    pub signup_channel: String,
    /// 가입 제공자 (D-172) — local | apple | kakao | naver | google | <파생 사이트가 더한 것>.
    /// 파생이 `SiteHooks::oauth_providers()` 로 확장하므로 **열린 값**이다(D-164).
    pub signup_provider: String,
    /// 어느 클라이언트(앱)에서 가입했는지 (D-172). 웹은 NULL.
    pub signup_client_id: Option<i64>,
    /// 가입 시 User-Agent (D-172) — 채널만으로 구분되지 않는 문의·부정가입 조사를 돕는다.
    pub signup_user_agent: String,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
