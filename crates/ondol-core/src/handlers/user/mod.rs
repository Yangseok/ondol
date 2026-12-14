//! 회원 인증·계정 (D-162 분해).
//!
//! 877줄 한 파일이었다. 전부 "회원"이지만 **보안 규칙이 서로 다르다** — 가입은 캡차와
//! 중복 검사, 로그인은 무차별 대입 스로틀, 재설정은 토큰 유효기간, 탈퇴는 유예 기간.
//! 한 파일에선 그 차이가 안 보이고, 새 경로를 추가할 때 어느 규칙을 따라야 하는지 모호했다.
//!
//! 여러 화면이 공유하는 폼 타입과 `safe_back_path` 는 여기 남는다.
//! 재수출로 라우터와 기존 경로(`handlers::user::complete_login` 등)는 그대로 동작한다.

pub(crate) mod email_change;
pub(crate) mod password;
pub(crate) mod profile;
pub(crate) mod session;
pub(crate) mod signup;
pub(crate) mod verify;

pub use email_change::{email_change_cancel, email_change_confirm, email_change_resend};
pub use password::*;
pub use profile::*;
pub use session::*;
pub use signup::*;
pub use verify::*;

use serde::Deserialize;

#[derive(Deserialize)]
pub struct RegisterForm {
    pub username: String,
    pub password: String,
    pub password2: String,
    pub nickname: String,
    pub email: String,
    /// 자동등록 방지 답 (D-021)
    #[serde(default)]
    pub captcha: String,
    /// Turnstile 위젯 토큰 (D-091) — 위젯이 이 이름으로 심는다
    #[serde(rename = "cf-turnstile-response", default)]
    pub turnstile: String,
    /// 약관/개인정보 동의 (D-022)
    #[serde(default)]
    pub agree_terms: Option<String>,
    #[serde(default)]
    pub agree_privacy: Option<String>,
}

#[derive(Deserialize)]
pub struct LoginForm {
    pub username: String,
    pub password: String,
    /// "로그인 유지" 체크박스 (D-017)
    #[serde(default)]
    pub remember: Option<String>,
    /// 로그인 뒤 돌아갈 곳 (D-295) — 사이트 안 경로만 쓴다(`login_destination`)
    #[serde(default)]
    pub next: String,
}

/// `GET /login?next=…`
#[derive(Deserialize, Default)]
pub struct LoginQuery {
    #[serde(default)]
    pub next: String,
}

#[derive(Deserialize)]
pub struct ProfileForm {
    pub nickname: String,
    pub email: String,
    pub current_password: String,
    pub new_password: String,
    pub new_password2: String,
}

#[derive(Deserialize)]
pub struct DeleteForm {
    /// 비밀번호 재인증용. 소셜 재인증으로 왔으면 비어 있다.
    #[serde(default)]
    pub password: String,
    /// `"social"` 이면 방금 마친 소셜 재인증을 증빙으로 쓴다 (D-175).
    #[serde(default)]
    pub method: String,
}

/// Referer에서 **같은 사이트 경로만** 추출한다 (D-093) — 절대 URL이면 경로+쿼리만 취하고,
/// `//host` 같은 프로토콜 상대 URL은 거부해 오픈 리다이렉트를 차단한다. 실패 시 홈("/").
fn safe_back_path(referer: Option<&str>) -> String {
    let Some(r) = referer else { return "/".into() };
    let path = if let Some(pos) = r.find("://") {
        // scheme://host[/path...] → 호스트 뒤 경로부터
        match r[pos + 3..].find('/') {
            Some(p) => &r[pos + 3 + p..],
            None => "/",
        }
    } else {
        r
    };
    if path.starts_with('/') && !path.starts_with("//") {
        path.to_string()
    } else {
        "/".into()
    }
}

/// 회원 라우트 — `core_router()`가 merge한다 (라우트 분산: 라우트를 핸들러와 같은 파일에).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/register", get(register_form).post(register))
        .route("/captcha/image", get(captcha_image))
        .route("/lang/{code}", get(switch_lang))
        .route("/login", get(login_form).post(login))
        .route("/logout", get(logout))
        // 탈퇴 철회는 명시적으로 (D-175) — 로그인만으로 되살아나지 않는다
        .route("/account/restore", get(restore_form).post(restore))
        .route("/account/restore/cancel", post(restore_decline))
        .route("/profile", get(profile_form).post(profile_update))
        .route("/profile/delete", post(profile_delete))
        .route("/profile/avatar", post(avatar_upload))
        // 이메일 변경 확인 대기 (D-306) — 새 주소는 확인 링크를 눌러야 바뀐다
        .route("/profile/email/resend", post(email_change_resend))
        .route("/profile/email/cancel", post(email_change_cancel))
        .route("/profile/email/confirm", get(email_change_confirm))
        // 공개 회원 프로필 (D-133) — 작성자별 공개 글 목록
        .route("/user/{id}", get(public_profile))
        .route("/find-password", get(find_password_form).post(find_password))
        .route("/reset-password", get(reset_password_form).post(reset_password))
        .route("/verify-email", get(verify_email))
}

#[cfg(test)]
mod tests {
    use super::safe_back_path;

    #[test]
    fn back_path_takes_same_site_path_only() {
        // 절대 URL Referer는 경로+쿼리만 취한다 (호스트가 무엇이든 우리 서버 경로로만 이동)
        assert_eq!(safe_back_path(Some("http://localhost:3000/board/free?page=2")), "/board/free?page=2");
        assert_eq!(safe_back_path(Some("https://example.com")), "/", "경로 없는 절대 URL은 홈");
        // 상대 경로는 그대로
        assert_eq!(safe_back_path(Some("/wiki/문서")), "/wiki/문서");
        // 오픈 리다이렉트 차단: 프로토콜 상대(//host)·비경로 값·없음은 전부 홈
        assert_eq!(safe_back_path(Some("//evil.com/phish")), "/");
        assert_eq!(safe_back_path(Some("javascript:alert(1)")), "/");
        assert_eq!(safe_back_path(None), "/");
    }
}
