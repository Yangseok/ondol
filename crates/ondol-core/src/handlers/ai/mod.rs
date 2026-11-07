//! AI 핸들러 (D-064/D-071, 갓 파일 분해) — 서브모듈: assist(글쓰기 보조 위젯) /
//! compose(묶음 작성기) / models(모델 프리셋·배정 관리). 공용(오류 응답·라우트)은
//! 이 mod에 두고, 기존 `ai::*` 경로는 재노출로 유지한다.
//!
//! 일일 예산은 여기 없다 — `ai_usage_daily` DB 카운터([`crate::ai::consume_quota`] /
//! [`crate::ai::metered`], D-149)가 정본이다. 인메모리 `AiQuota` 는 v0.2.0 에서 폐기 표시 후
//! 유예가 끝나 제거했다(D-081/D-286, CHANGELOG).

mod assist;
mod compose;
mod models;

pub use assist::*;
pub use compose::*;
pub use models::*;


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
