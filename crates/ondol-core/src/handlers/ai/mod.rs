//! AI 핸들러 (D-064/D-071, 갓 파일 분해) — 서브모듈: assist(글쓰기 보조 위젯) /
//! compose(묶음 작성기) / models(모델 프리셋·배정 관리). 공용(오류 응답·일일 한도)은
//! 이 mod에 두고, 기존 `ai::*` 경로는 재노출로 유지한다.

mod assist;
mod compose;
mod models;

pub use assist::*;
pub use compose::*;
pub use models::*;


use std::collections::HashMap;
use std::sync::Mutex;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Json};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower_sessions::Session;

use super::{page_context, render};
use crate::auth::current_user;
use crate::error::Result;
use crate::domain::access::Capability;
use crate::handlers::guard::{caps, RequireCap};
use crate::AppState;


/// 토큰 상한 안전 범위 — 모델/비용 폭주 방지(커스텀 입력도 이 안으로 clamp).
const MIN_MAX_TOKENS: u32 = 200;

const MAX_MAX_TOKENS: u32 = 8192;

/// 사용자별 일일 호출 카운터 (인메모리, 단일 서버 전제 — RateLimiter/LoginThrottle와 동류).
///
/// **폐기 예정 (D-149)**: 워커는 재기동으로 카운터가 리셋되고 다중 인스턴스는 각자 세므로
/// 유료 API 비용 방어로는 부족했다. 정본은 `ai_usage_daily` DB 카운터
/// ([`crate::ai::consume_quota`] / [`crate::ai::metered`])다.
/// 파생 사이트가 `AppState.ai_quota` 를 참조할 수 있어 한 버전 유지한다 (D-081).
#[deprecated(since = "0.1.2", note = "crate::ai::consume_quota / crate::ai::metered 사용 (D-149)")]
pub struct AiQuota {
    /// (오늘 날짜 "YYYY-MM-DD", 사용자별 카운트) — 날짜가 바뀌면 통째로 리셋.
    inner: Mutex<(String, HashMap<i64, u32>)>,
}

#[allow(deprecated)]
impl AiQuota {
    pub fn new() -> Self {
        Self { inner: Mutex::new((String::new(), HashMap::new())) }
    }

    /// 한도 초과면 false. 통과 시 1 증가. 날짜 변경 시 리셋.
    pub fn check_and_count(&self, user_id: i64, limit: u32) -> bool {
        self.check_and_count_on(&Self::today(), user_id, limit)
    }

    /// 증가 없이 오늘 사용량 조회 — 사용량 표시용.
    pub fn peek(&self, user_id: i64) -> u32 {
        self.peek_on(&Self::today(), user_id)
    }

    fn today() -> String {
        chrono::Utc::now().format("%Y-%m-%d").to_string()
    }

    // 날짜를 인자로 받는 실제 로직 — 날짜 리셋을 결정적으로 단위 테스트하기 위한 분리.
    fn check_and_count_on(&self, today: &str, user_id: i64, limit: u32) -> bool {
        let mut g = self.inner.lock().unwrap();
        if g.0 != today {
            g.0 = today.to_string();
            g.1.clear();
        }
        let c = g.1.entry(user_id).or_insert(0);
        if *c >= limit {
            return false;
        }
        *c += 1;
        true
    }

    fn peek_on(&self, today: &str, user_id: i64) -> u32 {
        let g = self.inner.lock().unwrap();
        if g.0 == today { *g.1.get(&user_id).unwrap_or(&0) } else { 0 }
    }
}

#[allow(deprecated)]
impl Default for AiQuota {
    fn default() -> Self {
        Self::new()
    }
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// AI 글쓰기 보조(D-064) + AI 모델 관리(D-071) 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        // AI 글쓰기 보조 — 로그인 회원, CSRF·세션 계층 안
        .route("/ai/assist", post(assist))
        .route("/admin/compose", get(compose_page))
        .route("/admin/compose/draft", post(compose_draft))
        .route("/admin/compose/search", get(compose_search))
        .route("/admin/compose/source", get(compose_source))
        // AI 모델 관리 — 프리셋 CRUD + 용도 배정
        .route("/admin/ai", get(ai_models_page))
        .route("/admin/ai/preset", post(ai_preset_create))
        .route("/admin/ai/preset/{id}", post(ai_preset_update))
        .route("/admin/ai/preset/{id}/delete", post(ai_preset_delete))
        .route("/admin/ai/assign", post(ai_assign))
        .route("/admin/ai/classify-method", post(ai_classify_method))
        .route("/admin/ai/risk-scoring", post(ai_risk_scoring))
        .route("/admin/ai/autotag", post(ai_autotag))
}

#[cfg(test)]
#[allow(deprecated)] // 폐기 예정 타입의 기존 동작 회귀 테스트 (D-149)
mod tests {
    use super::AiQuota;

    #[test]
    fn quota_blocks_at_limit_boundary() {
        let q = AiQuota::new();
        assert!(q.check_and_count_on("2026-07-07", 1, 2), "1회차 통과");
        assert!(q.check_and_count_on("2026-07-07", 1, 2), "2회차(한도) 통과");
        assert!(!q.check_and_count_on("2026-07-07", 1, 2), "3회차는 거부");
        assert_eq!(q.peek_on("2026-07-07", 1), 2, "거부된 호출은 카운트 미증가");
    }

    #[test]
    fn quota_resets_on_new_day() {
        let q = AiQuota::new();
        assert!(q.check_and_count_on("2026-07-07", 1, 1));
        assert!(!q.check_and_count_on("2026-07-07", 1, 1), "당일 한도 소진");
        assert!(q.check_and_count_on("2026-07-08", 1, 1), "날짜가 바뀌면 리셋");
        assert_eq!(q.peek_on("2026-07-08", 1), 1);
    }

    #[test]
    fn quota_isolates_users_and_peek_is_readonly() {
        let q = AiQuota::new();
        assert!(q.check_and_count_on("2026-07-07", 1, 1));
        assert!(q.check_and_count_on("2026-07-07", 2, 1), "다른 사용자는 별도 카운트");
        assert_eq!(q.peek_on("2026-07-07", 3), 0, "미사용자는 0");
        q.peek_on("2026-07-07", 1);
        assert_eq!(q.peek_on("2026-07-07", 1), 1, "peek은 증가 없음");
        assert_eq!(q.peek_on("2026-07-08", 1), 0, "다른 날짜 조회는 0(리셋 관점)");
    }
}
