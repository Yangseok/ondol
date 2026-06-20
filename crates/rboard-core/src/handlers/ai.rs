//! AI 글쓰기 보조 엔드포인트 (D-064 Step 0).
//!
//! `POST /ai/assist` — 로그인 회원이 task/context/instruction을 보내면 주입된
//! [`crate::ai::AiWriter`]로 텍스트를 생성해 JSON으로 돌려준다. compose 화면(Step 1)이
//! 이 엔드포인트를 호출한다. 키 미설정이면 503, 비로그인 401, 일일 한도 초과 429.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use serde::Deserialize;
use serde_json::json;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::error::Result;
use crate::AppState;

#[derive(Deserialize)]
pub struct AssistForm {
    /// summarize | synthesize | draft | expand | proofread | title
    pub task: String,
    /// 대상 텍스트(원문/요약 묶음 등)
    #[serde(default)]
    pub context: String,
    /// 추가 지시(제목/관점/말투 등)
    #[serde(default)]
    pub instruction: String,
}

/// 사용자별 일일 호출 한도 (인메모리, 단일 서버 전제 — RateLimiter/LoginThrottle와 동류).
/// `AI_DAILY_LIMIT`(기본 50) 초과 시 거부. 자정(날짜 변경) 시 리셋.
fn quota_ok(user_id: i64) -> bool {
    static Q: OnceLock<Mutex<(String, HashMap<i64, u32>)>> = OnceLock::new();
    let limit: u32 = std::env::var("AI_DAILY_LIMIT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(50);
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let m = Q.get_or_init(|| Mutex::new((today.clone(), HashMap::new())));
    let mut g = m.lock().unwrap();
    if g.0 != today {
        g.0 = today.clone();
        g.1.clear();
    }
    let c = g.1.entry(user_id).or_insert(0);
    if *c >= limit {
        return false;
    }
    *c += 1;
    true
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// 작업 유형 → (시스템 지시, 사용자 프롬프트). 한국어 글쓰기 보조.
fn build_prompt(f: &AssistForm) -> (String, String) {
    let ctx = f.context.trim();
    let ins = f.instruction.trim();
    let extra = if ins.is_empty() { String::new() } else { format!(" 추가 지시: {ins}.") };
    let sys = "당신은 한국어 글쓰기를 돕는 보조자입니다. 사실에 근거해 자연스럽고 간결하게 쓰고, \
               결과 텍스트만 출력하세요(머리말/사족 금지)."
        .to_string();
    let user = match f.task.as_str() {
        "summarize" => format!("다음 글을 핵심만 간결히 요약해줘.{extra}\n\n---\n{ctx}"),
        "synthesize" => format!(
            "다음은 여러 글의 요약 모음이야. 이를 묶어 하나의 일관된 글로 작성해줘.{extra}\n\n---\n{ctx}"
        ),
        "expand" => format!("다음 내용을 더 풍부하고 자세하게 확장해줘.{extra}\n\n---\n{ctx}"),
        "proofread" => format!("다음 글의 맞춤법과 문장을 다듬어줘(내용·의미는 보존).\n\n---\n{ctx}"),
        "title" => format!("다음 글에 어울리는 제목 후보 5개를 한 줄에 하나씩 제안해줘.\n\n---\n{ctx}"),
        // draft(기본): 주제/지시로 초안 작성
        _ => {
            let topic = if ctx.is_empty() { ins } else { ctx };
            format!("다음 주제로 글 초안을 작성해줘.{extra}\n\n주제: {topic}")
        }
    };
    (sys, user)
}

/// POST /ai/assist
pub async fn assist(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<AssistForm>,
) -> Result<Response> {
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(err(StatusCode::UNAUTHORIZED, "로그인이 필요합니다."));
    };
    if !state.ai.is_enabled() {
        return Ok(err(
            StatusCode::SERVICE_UNAVAILABLE,
            "AI 보조가 설정되지 않았습니다. 관리자에게 문의하세요.",
        ));
    }
    if form.context.trim().is_empty() && form.instruction.trim().is_empty() {
        return Ok(err(StatusCode::BAD_REQUEST, "내용 또는 지시를 입력하세요."));
    }
    if !quota_ok(user.id) {
        return Ok(err(StatusCode::TOO_MANY_REQUESTS, "오늘 AI 사용 한도를 초과했습니다."));
    }
    let (system, prompt) = build_prompt(&form);
    match state.ai.generate(&system, &prompt, 1200).await {
        Ok(text) => Ok(Json(json!({ "text": text })).into_response()),
        Err(e) => {
            eprintln!("[ai] 생성 실패(user {}): {e}", user.id);
            Ok(err(StatusCode::BAD_GATEWAY, "AI 생성에 실패했습니다. 잠시 후 다시 시도하세요."))
        }
    }
}
