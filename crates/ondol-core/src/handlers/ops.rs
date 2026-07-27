//! 운영 엔드포인트 (D-159 분해) — 헬스체크(D-025)와 Prometheus 지표(D-123).
//!
//! 사용자 화면이 아니라 **인프라가 보는 창**이다. 둘 다 세션·템플릿에 의존하지 않아
//! 장애 중에도 답한다(헬스는 DB 왕복까지 확인해 투입 가능 여부를 판단).

use crate::AppState;

/// LB 헬스체크용 (D-025): DB까지 확인해 인스턴스 투입 가능 여부를 판단한다
pub async fn health(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    match sqlx::query("SELECT 1").execute(&state.pool).await {
        Ok(_) => (axum::http::StatusCode::OK, "ok").into_response(),
        Err(_) => (axum::http::StatusCode::SERVICE_UNAVAILABLE, "db unavailable").into_response(),
    }
}

/// `GET /metrics` (D-123) — Prometheus 텍스트 지표. `METRICS_ENABLED=1`일 때만 노출(기본 404).
/// 내부 지표라 켤 때는 프록시에서 모니터링 호스트만 접근하도록 제한 권장.
pub async fn metrics(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if !state.config.metrics_enabled {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    }
    match crate::observability::render() {
        Some(body) => (
            axum::http::StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")],
            body,
        )
            .into_response(),
        None => axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}
