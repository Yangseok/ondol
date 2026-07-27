//! 에러 페이지와 예외 표면 (D-159 분해).
//!
//! 자기완결(DB·세션 무의존)이라 500/503 에서도 렌더된다. `/api/*` 는 JSON 봉투로,
//! 그 외 웹 경로는 HTML 페이지로 — 같은 오류라도 보는 쪽에 맞춰 형태를 바꾼다 (D-060).

use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use tera::Context;

use crate::AppState;

/// 상태코드 → 사람이 읽기 좋은 제목 (i18n 카탈로그 err.*, D-093).
/// 에러 페이지는 자기완결(세션 무의존) 노선이라 **사이트 기본 언어**로 번역한다.
fn status_title(lang: &str, code: StatusCode) -> String {
    let key = match code {
        StatusCode::NOT_FOUND => "err.404",
        StatusCode::FORBIDDEN => "err.403",
        StatusCode::UNAUTHORIZED => "err.401",
        StatusCode::BAD_REQUEST => "err.400",
        StatusCode::TOO_MANY_REQUESTS => "err.429",
        StatusCode::SERVICE_UNAVAILABLE => "err.503",
        _ if code.is_server_error() => "err.5xx",
        _ => "err.generic",
    };
    crate::i18n::translate(lang, key)
}

/// 자기완결 에러 페이지 HTML — DB/세션에 의존하지 않으므로 500/503에서도 안전하게 렌더된다.
pub(super) fn error_page_html(state: &AppState, code: StatusCode, message: &str) -> Response {
    let title = status_title(&state.config.default_lang, code);
    let msg = if message.trim().is_empty() { title.as_str() } else { message.trim() };
    let mut ctx = Context::new();
    ctx.insert("code", &code.as_u16());
    ctx.insert("lang", &state.config.default_lang); // 자기완결 — 사이트 기본 언어로 t() 렌더 (D-093)
    ctx.insert("tz", &state.config.site_timezone);
    ctx.insert("title", &title);
    ctx.insert("message", msg);
    match state.tera.load().render("error.html", &ctx) {
        Ok(html) => (code, Html(html)).into_response(),
        // 템플릿 렌더마저 실패하면 최소 HTML로 폴백
        Err(_) => (
            code,
            Html(format!("<!doctype html><meta charset=utf-8><h1>{} {}</h1>", code.as_u16(), title)),
        )
            .into_response(),
    }
}

/// 매칭되는 라우트가 없을 때(404). `/api/*`는 JSON, 그 외는 HTML 에러 페이지.
pub async fn not_found(
    axum::extract::State(state): axum::extract::State<AppState>,
    uri: axum::http::Uri,
) -> Response {
    if uri.path().starts_with("/api/") {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({
                "error": { "code": "not_found", "message": "Endpoint not found." }
            })),
        )
            .into_response();
    }
    error_page_html(
        &state,
        StatusCode::NOT_FOUND,
        &crate::i18n::translate(&state.config.default_lang, "err.404_detail"),
    )
}

/// 에러 응답(4xx/5xx)을 친절한 HTML 페이지로 변환하는 미들웨어(웹 한정).
/// `/api`·`/static`·`/uploads`, 이미 HTML인 응답, HTML을 원치 않는 클라이언트는 그대로 통과시킨다.
pub async fn error_page(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    use axum::http::header;
    let path = request.uri().path().to_string();
    let skip_path = path.starts_with("/api/")
        || path.starts_with("/static")
        || path.starts_with("/uploads");
    let wants_html = request
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|a| a.contains("text/html") || a.contains("*/*"))
        .unwrap_or(true);

    let res = next.run(request).await;
    let code = res.status();
    if skip_path || !wants_html || !(code.is_client_error() || code.is_server_error()) {
        return res;
    }
    // 핸들러가 이미 HTML(에러 화면 포함)을 렌더했다면 건드리지 않는다
    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|c| c.contains("text/html"))
        .unwrap_or(false);
    if is_html {
        return res;
    }
    // 평문 안전 메시지(AppError가 실은 message)를 꺼내 에러 페이지에 표시
    let (parts, body) = res.into_parts();
    let bytes = axum::body::to_bytes(body, 64 * 1024).await.unwrap_or_default();
    let msg = String::from_utf8_lossy(&bytes).to_string();
    error_page_html(&state, parts.status, &msg)
}
