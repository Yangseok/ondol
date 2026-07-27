//! 애플리케이션 오류와 예외 변환 (D-034).
//!
//! Spring의 일관된 예외 계층(DataAccessException 등)과 예외 변환처럼,
//! 내부 오류(anyhow)는 기본적으로 500으로 변환하되 **의도된 클라이언트 오류**는
//! 명시적 상태코드 + 사용자 안전 메시지를 실어 변환한다.
//! - 핸들러는 그대로 `?`로 내부 오류를 전파하면 500으로 변환된다(기존과 동일).
//! - 권한/입력/존재 오류는 `AppError::forbidden(..)` 등 생성자로 의미를 명시한다.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// `Debug`는 **테스트가 `unwrap()`으로 실패 원인을 볼 수 있게** 붙인다 (D-159).
/// 응답 경로는 [`IntoResponse`]만 쓰므로 이 표현이 사용자에게 나가는 일은 없다.
#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    /// 사용자에게 보여줄 안전한 메시지 (내부 오류 상세는 노출하지 않는다)
    pub message: String,
    /// 로깅용 내부 오류 (서버 오류일 때만 채워진다)
    pub source: Option<anyhow::Error>,
}

impl AppError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self { status, message: message.into(), source: None }
    }

    /// 400 — 잘못된 입력/요청
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    /// 401 — 인증 필요(로그인 안 됨)
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, message)
    }

    /// 403 — 권한 없음
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }

    /// 404 — 대상 없음
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        // 서버 오류는 내부 상세를 로그로만 남기고, 사용자에겐 안전 메시지만 전달한다
        // (내부 구현/스택을 HTTP 응답으로 흘리지 않는다 — 보안)
        if self.status.is_server_error() {
            match &self.source {
                Some(err) => tracing::error!("[error] {} {:#}", self.status, err),
                None => tracing::error!("[error] {} {}", self.status, self.message),
            }
        }
        (self.status, self.message).into_response()
    }
}

/// 내부 오류(anyhow로 변환 가능한 모든 오류)는 기본 500으로 변환한다.
/// 핸들러의 `?`가 이 경로를 탄다 — 기존 호출부는 수정 없이 그대로 동작한다.
impl<E> From<E> for AppError
where
    E: Into<anyhow::Error>,
{
    fn from(err: E) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            // 메시지를 비운다 (D-138). 여기는 요청 컨텍스트가 없어 표시 언어를 알 수 없고,
            // 예전에는 한국어 문장이 박혀 있어 **모든 미처리 `?` 전파 오류**가 언어와 무관하게
            // 한국어로 나갔다. 빈 메시지는 `handlers::error_page_html`이
            // 지역화된 상태 제목(`status_title`)으로 대체하므로, 오히려 번역이 붙는다.
            message: String::new(),
            source: Some(err.into()),
        }
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_errors_carry_their_status() {
        assert_eq!(AppError::bad_request("x").status, StatusCode::BAD_REQUEST);
        assert_eq!(AppError::unauthorized("x").status, StatusCode::UNAUTHORIZED);
        assert_eq!(AppError::forbidden("x").status, StatusCode::FORBIDDEN);
        assert_eq!(AppError::not_found("x").status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn client_errors_have_no_internal_source() {
        let e = AppError::forbidden("권한이 없습니다");
        assert!(e.source.is_none());
        assert_eq!(e.message, "권한이 없습니다");
    }

    #[test]
    fn internal_errors_become_500_hiding_details() {
        let e: AppError = anyhow::anyhow!("db 커넥션 폭발").into();
        assert_eq!(e.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(e.source.is_some());
        // 내부 오류 상세는 사용자 메시지로 새지 않는다 (보안)
        assert!(!e.message.contains("폭발"));
    }
}
