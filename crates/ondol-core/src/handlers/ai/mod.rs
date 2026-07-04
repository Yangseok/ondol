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
use std::sync::{Mutex, OnceLock};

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
use crate::handlers::guard;
use crate::AppState;


/// 토큰 상한 안전 범위 — 모델/비용 폭주 방지(커스텀 입력도 이 안으로 clamp).
const MIN_MAX_TOKENS: u32 = 200;

const MAX_MAX_TOKENS: u32 = 8192;

/// 사용자별 일일 호출 카운터 (인메모리, 단일 서버 전제 — RateLimiter/LoginThrottle와 동류).
fn quota_store() -> &'static Mutex<(String, HashMap<i64, u32>)> {
    static Q: OnceLock<Mutex<(String, HashMap<i64, u32>)>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new((String::new(), HashMap::new())))
}

fn daily_limit() -> u32 {
    std::env::var("AI_DAILY_LIMIT").ok().and_then(|s| s.parse().ok()).unwrap_or(50)
}

/// 한도 초과면 false. 통과 시 1 증가. `AI_DAILY_LIMIT`(기본 50). 날짜 변경 시 리셋.
fn quota_ok(user_id: i64) -> bool {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let mut g = quota_store().lock().unwrap();
    if g.0 != today {
        g.0 = today.clone();
        g.1.clear();
    }
    let c = g.1.entry(user_id).or_insert(0);
    if *c >= daily_limit() {
        return false;
    }
    *c += 1;
    true
}

/// 증가 없이 (오늘 사용량, 한도) 조회 — 사용량 표시용.
pub fn quota_peek(user_id: i64) -> (u32, u32) {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let g = quota_store().lock().unwrap();
    let used = if g.0 == today { *g.1.get(&user_id).unwrap_or(&0) } else { 0 };
    (used, daily_limit())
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
}
