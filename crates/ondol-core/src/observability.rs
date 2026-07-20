//! Prometheus 메트릭 (D-123) — 요청 지표를 `/metrics`로 노출(옵트인 `METRICS_ENABLED=1`).
//!
//! 프로세스 전역 recorder를 기동 시 1회 설치하고, `request_timing` 미들웨어가 요청마다 기록한다.
//! 라벨 `path`는 카디널리티 폭발을 막기 위해 **정규화**한다(숫자/긴 16진 세그먼트 → `:id`).
//! (매치된 라우트 템플릿을 쓰려면 라우터 안쪽 레이어가 필요한데, 계측은 최외곽 계열이라 정규화로 대신함.)
//! 관측성은 best-effort — recorder 미설치/오류는 조용히 무시하고 앱 동작에 영향 주지 않는다.

use metrics_exporter_prometheus::PrometheusHandle;
use std::sync::OnceLock;

static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();

/// recorder 전역 설치 (기동 시 1회). 중복/실패는 무시.
pub fn init() {
    if HANDLE.get().is_some() {
        return;
    }
    match metrics_exporter_prometheus::PrometheusBuilder::new().install_recorder() {
        Ok(handle) => {
            let _ = HANDLE.set(handle);
        }
        Err(e) => tracing::warn!("메트릭 recorder 설치 실패: {e} — /metrics 비활성"),
    }
}

/// 요청 1건 기록 (`request_timing`에서 호출). recorder 미설치면 매크로가 no-op.
pub fn record_request(method: &str, path: &str, status: u16, secs: f64) {
    let path = normalize_path(path);
    metrics::counter!(
        "http_requests_total",
        "method" => method.to_string(),
        "path" => path.clone(),
        "status" => status.to_string(),
    )
    .increment(1);
    metrics::histogram!(
        "http_request_duration_seconds",
        "method" => method.to_string(),
        "path" => path,
    )
    .record(secs);
}

/// 현재 메트릭을 Prometheus 텍스트 포맷으로 렌더. recorder 미설치면 None.
pub fn render() -> Option<String> {
    HANDLE.get().map(|h| h.render())
}

/// 경로 세그먼트 중 숫자(예: 123) 또는 긴 16진/UUID 꼴을 `:id`로 치환해 라벨 카디널리티를 제한한다.
/// 예: `/post/123` → `/post/:id`, `/books/1/nodes/2` → `/books/:id/nodes/:id`.
pub fn normalize_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        out.push('/');
        let numeric = seg.chars().all(|c| c.is_ascii_digit());
        let hashlike = seg.len() >= 16 && seg.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        if numeric || hashlike {
            out.push_str(":id");
        } else {
            out.push_str(seg);
        }
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::normalize_path;

    #[test]
    fn normalizes_numeric_and_hash_segments() {
        assert_eq!(normalize_path("/post/123"), "/post/:id");
        assert_eq!(normalize_path("/books/1/nodes/2"), "/books/:id/nodes/:id");
        assert_eq!(normalize_path("/board/gd"), "/board/gd"); // 짧은 slug는 유지
        assert_eq!(normalize_path("/"), "/");
        assert_eq!(
            normalize_path("/x/0123456789abcdef0123"),
            "/x/:id" // 긴 16진
        );
    }
}
