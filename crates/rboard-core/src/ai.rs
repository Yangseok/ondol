//! AI 글쓰기 보조 — 이식 가능한 서비스 추상화(PSA, D-034). 메일([`crate::mail`])과 동형.
//!
//! 핸들러는 구현체가 아니라 [`AiWriter`] 트레이트에만 의존하고, 기동 시 환경에 맞는
//! 구현체가 `AppState.ai`로 주입된다. **OpenAI Chat Completions 형식**을 기본으로 써서
//! 로컬 LLM(Ollama/vLLM 등)·OpenAI·호환 게이트웨이를 한 경로로 커버하고, Claude는
//! Anthropic 네이티브 어댑터로 붙는다. 키가 없으면 기능을 끄는 [`DisabledWriter`].
//!
//! 설정(.env): `AI_API_KEY`(없으면 비활성), `AI_PROVIDER`(openai|anthropic, 기본 openai),
//! `AI_BASE_URL`(미설정 시 프로바이더 기본), `AI_MODEL`. 로컬 예시는 .env.example 참고.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

/// 생성 작업의 박싱된 future — 트레이트 객체(`Arc<dyn AiWriter>`)로 쓰기 위해
/// (async-trait 의존성 없이 dyn 호환 확보, 메일과 동일 방식 — D-026)
pub type AiFuture<'a> = Pin<Box<dyn Future<Output = anyhow::Result<String>> + Send + 'a>>;

/// AI 텍스트 생성 추상화 (PSA). 구현체는 기동 시 주입된다.
pub trait AiWriter: Send + Sync {
    /// 사용 가능 여부 — UI 노출/비활성 판단에 사용(`Mailer::is_enabled`과 동일 역할).
    fn is_enabled(&self) -> bool;

    /// 시스템 지시 + 사용자 프롬프트로 텍스트 1건 생성.
    fn generate<'a>(&'a self, system: &'a str, user: &'a str, max_tokens: u32) -> AiFuture<'a>;

    /// JSON 스키마를 강제(구조화 출력)해 생성. 추론형 모델이 임의 스키마로 답하는 것을 막는다.
    /// 기본 구현은 일반 `generate`로 폴백(스키마 미지원 프로바이더 호환). OpenAI 호환 구현은
    /// `response_format: json_schema`를 싣고, 백엔드가 거부하면 일반 호출로 폴백한다(로컬 호환 보존).
    fn generate_json<'a>(
        &'a self,
        system: &'a str,
        user: &'a str,
        max_tokens: u32,
        _schema: serde_json::Value,
    ) -> AiFuture<'a> {
        self.generate(system, user, max_tokens)
    }
}

fn http_client() -> reqwest::Client {
    // 로컬 LLM(특히 reasoning 모델)은 긴 출력(목차·섹션 생성)에 분 단위가 걸린다.
    // 60초로는 타임아웃(`error sending request`)이 나므로 기본 300초, `AI_TIMEOUT_SECS`로 조절.
    let secs = std::env::var("AI_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(300);
    reqwest::Client::builder()
        .timeout(Duration::from_secs(secs))
        .build()
        .unwrap_or_default()
}

/// 텍스트 임베딩(OpenAI 호환 `/embeddings`). 임베딩 RAG(pgvector)용. 실패/미설정 시 None
/// → 호출 측은 키워드 RAG로 폴백한다. base_url은 보통 `.../v1`로 끝난다.
pub async fn embed(base_url: &str, model: &str, api_key: &str, text: &str) -> Option<Vec<f32>> {
    let (base, model) = (base_url.trim(), model.trim());
    if base.is_empty() || model.is_empty() {
        return None;
    }
    let key = api_key.trim().to_string(); // D-071: 복호화된 평문 키(빈값=로컬)
    let url = format!("{}/embeddings", base.trim_end_matches('/'));
    let body = json!({ "model": model, "input": text });
    let resp = http_client()
        .post(&url)
        .header("authorization", format!("Bearer {}", key.trim()))
        .header("content-type", "application/json")
        .body(serde_json::to_string(&body).ok()?)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let v: Value = serde_json::from_str(&resp.text().await.ok()?).ok()?;
    let arr = v.get("data")?.get(0)?.get("embedding")?.as_array()?;
    let out: Vec<f32> = arr.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect();
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn env_nonempty(key: &str, default: &str) -> String {
    match std::env::var(key) {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => default.to_string(),
    }
}

/// 기동 시 환경에 맞는 AiWriter 선택 (Convention over Configuration):
/// 키가 있으면 프로바이더별 구현, 없으면 비활성.
pub fn from_env() -> Arc<dyn AiWriter> {
    let key = std::env::var("AI_API_KEY").unwrap_or_default();
    if key.trim().is_empty() {
        return Arc::new(DisabledWriter);
    }
    let key = key.trim().to_string();
    let model = std::env::var("AI_MODEL").unwrap_or_default().trim().to_string();
    match env_nonempty("AI_PROVIDER", "openai").to_lowercase().as_str() {
        "anthropic" => {
            let base = env_nonempty("AI_BASE_URL", "https://api.anthropic.com");
            let model = if model.is_empty() { "claude-sonnet-4-6".to_string() } else { model };
            Arc::new(AnthropicWriter::new(base, key, model))
        }
        // openai 호환(로컬 LLM·OpenAI·호환 게이트웨이)
        _ => {
            let base = env_nonempty("AI_BASE_URL", "https://api.openai.com/v1");
            let model = if model.is_empty() { "gpt-4o-mini".to_string() } else { model };
            Arc::new(OpenAiCompatWriter::new(base, key, model))
        }
    }
}

/// 저작 스튜디오(D-070) 프로젝트별 모델 설정으로 writer 생성. 전역 `from_env`(D-064)와 독립.
/// 키는 `api_key_env`에 담긴 **환경변수 이름**에서 읽는다(평문 DB 저장 회피). 로컬 모델은 키 불필요.
pub fn writer_from(
    provider: &str,
    model: &str,
    base_url: &str,
    api_key_env: &str,
    context_window: i64,
) -> Arc<dyn AiWriter> {
    let key = if api_key_env.trim().is_empty() {
        String::new()
    } else {
        std::env::var(api_key_env.trim()).unwrap_or_default().trim().to_string()
    };
    match provider.trim().to_lowercase().as_str() {
        "anthropic" => {
            let base = if base_url.trim().is_empty() {
                "https://api.anthropic.com".to_string()
            } else {
                base_url.trim().to_string()
            };
            let model =
                if model.trim().is_empty() { "claude-sonnet-4-6".into() } else { model.trim().into() };
            Arc::new(AnthropicWriter::new(base, key, model))
        }
        // openai 호환(로컬 Ollama/vLLM·OpenAI·게이트웨이) — 로컬 기본 Ollama 엔드포인트
        _ => {
            let base = if base_url.trim().is_empty() {
                "http://localhost:11434/v1".to_string()
            } else {
                base_url.trim().to_string()
            };
            let model = if model.trim().is_empty() { "qwen2.5".into() } else { model.trim().into() };
            // Ollama면 context_window를 num_ctx로 전달 → 추론형 모델이 컨텍스트 부족으로
            // 빈 응답 내는 것을 방지(§D-070). 진짜 OpenAI 등에는 적용 안 됨(base_url로 판별).
            Arc::new(OpenAiCompatWriter::new(base, key, model).with_context_window(context_window))
        }
    }
}

/// 런타임 해석된 AI 모델 프리셋(API 키는 이미 복호화된 평문). 용도 배정 → 프리셋 로드 결과. D-071.
#[derive(Clone, Debug)]
pub struct Preset {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub api_key: String, // 복호화된 평문(빈값=로컬, 키 불필요)
    pub context_window: i64,
    pub limit_output: bool,
    pub output_tokens: i64,
}

impl Preset {
    /// 이 프리셋이 작업에 넘길 출력 토큰 상한(limit_output일 때만 의미; 0/음수면 4096 보정).
    pub fn max_tokens(&self) -> u32 {
        if self.output_tokens > 0 { self.output_tokens as u32 } else { 4096 }
    }
}

/// 프리셋 스펙으로 writer 생성. provider별 분기 + limit_output/num_ctx 반영.
pub fn writer_from_preset(p: &Preset) -> Arc<dyn AiWriter> {
    let key = p.api_key.trim().to_string();
    match p.provider.trim().to_lowercase().as_str() {
        "anthropic" => {
            let base = if p.base_url.trim().is_empty() {
                "https://api.anthropic.com".to_string()
            } else {
                p.base_url.trim().to_string()
            };
            let model =
                if p.model.trim().is_empty() { "claude-sonnet-4-6".into() } else { p.model.trim().into() };
            // Anthropic은 max_tokens 필수 → 항상 전송(AnthropicWriter가 처리).
            Arc::new(AnthropicWriter::new(base, key, model))
        }
        _ => {
            let base = if p.base_url.trim().is_empty() {
                "http://localhost:11434/v1".to_string()
            } else {
                p.base_url.trim().to_string()
            };
            let model = if p.model.trim().is_empty() { "qwen2.5".into() } else { p.model.trim().into() };
            Arc::new(
                OpenAiCompatWriter::new(base, key, model)
                    .with_context_window(p.context_window)
                    .with_limit_output(p.limit_output),
            )
        }
    }
}

/// 용도(purpose: studio|admin_assist|embedder)에 배정된 프리셋을 로드·복호화. 배정 없으면 None.
pub async fn resolve_preset(
    pool: &sqlx::PgPool,
    app_secret: &str,
    purpose: &str,
) -> anyhow::Result<Option<Preset>> {
    let row: Option<(String, String, String, String, i64, bool, i64)> = sqlx::query_as(
        "SELECT p.provider, p.model, p.base_url, p.api_key_enc, p.context_window, p.limit_output, p.output_tokens
         FROM ai_assignments a JOIN ai_presets p ON p.id = a.preset_id WHERE a.purpose = $1",
    )
    .bind(purpose)
    .fetch_optional(pool)
    .await?;
    let Some((provider, model, base_url, key_enc, context_window, limit_output, output_tokens)) = row
    else {
        // 배정이 없으면 전환기 폴백으로 .env(AI_*)를 사용(6단계에서 제거 예정).
        return Ok(preset_from_env());
    };
    // 키 복호화 실패(APP_SECRET 변경 등)는 빈 키로 폴백(로컬은 무관, 유료는 호출 시 실패로 드러남).
    let api_key = crate::crypto::decrypt(app_secret, &key_enc).unwrap_or_default();
    Ok(Some(Preset { provider, model, base_url, api_key, context_window, limit_output, output_tokens }))
}

/// 전환기 폴백: `.env`의 AI_* 설정을 Preset으로(배정 전까지 기존 동작 유지). 아무 것도 없으면 None.
/// D-071 6단계에서 제거 예정.
fn preset_from_env() -> Option<Preset> {
    let provider = env_nonempty("AI_PROVIDER", "").to_lowercase();
    let model = std::env::var("AI_MODEL").unwrap_or_default().trim().to_string();
    let base_url = std::env::var("AI_BASE_URL").unwrap_or_default().trim().to_string();
    let api_key = std::env::var("AI_API_KEY").unwrap_or_default().trim().to_string();
    if provider.is_empty() && model.is_empty() && base_url.is_empty() && api_key.is_empty() {
        return None;
    }
    let provider = if provider == "anthropic" { "anthropic" } else { "openai_compat" }.to_string();
    Some(Preset {
        provider,
        model,
        base_url,
        api_key,
        context_window: 32000,
        limit_output: true, // 기존 .env 동작(항상 max_tokens 전송) 보존
        output_tokens: 4000,
    })
}

/// 용도에 배정된 writer를 바로 생성(배정 없으면 None). 컨텍스트/토큰이 필요하면 `resolve_preset` 사용.
pub async fn resolve_writer(
    pool: &sqlx::PgPool,
    app_secret: &str,
    purpose: &str,
) -> anyhow::Result<Option<Arc<dyn AiWriter>>> {
    Ok(resolve_preset(pool, app_secret, purpose).await?.map(|p| writer_from_preset(&p)))
}

/// 추론형 모델이 본문에 끼워 넣는 `<think>…</think>` 블록을 제거(여러 개·미닫힘 허용).
fn strip_think_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        match rest[start..].find("</think>") {
            Some(end) => rest = &rest[start + end + "</think>".len()..],
            None => {
                rest = ""; // 닫는 태그가 없으면(토큰 고갈) 이후는 통째로 버린다.
                break;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// OpenAI 호환 응답에서 본문을 뽑되, 추론형 모델 때문에 본문이 비는 경우를 친절한 에러로.
/// (qwen3·gemma-reasoning 등은 사고를 `reasoning`/`reasoning_content` 필드나 `<think>`에 쏟고
///  토큰이 부족하면 `content`가 빈 채 `finish=length`로 끝난다 → 조용한 빈 결과 방지.)
fn extract_openai_content(v: &Value) -> anyhow::Result<String> {
    let msg = &v["choices"][0]["message"];
    let content = strip_think_tags(msg["content"].as_str().unwrap_or(""));
    if !content.is_empty() {
        return Ok(content);
    }
    let finish = v["choices"][0]["finish_reason"].as_str().unwrap_or("");
    let has_reasoning = msg["reasoning"].as_str().is_some_and(|s| !s.trim().is_empty())
        || msg["reasoning_content"].as_str().is_some_and(|s| !s.trim().is_empty());
    if has_reasoning || finish == "length" {
        anyhow::bail!(
            "추론형 모델이 사고에만 토큰을 소진해 본문이 비었습니다(finish={finish}). \
             모델·컨텍스트 설정에서 출력 토큰을 늘리거나(예: 8000 이상) 비추론(instruct) 모델을 쓰세요."
        );
    }
    if msg["content"].is_null() && v["choices"][0].is_null() {
        anyhow::bail!("AI 응답 형식 오류");
    }
    anyhow::bail!("AI 응답이 비어 있습니다(모델이 빈 본문을 반환).")
}

/// OpenAI Chat Completions 호환 — 로컬 LLM 포함.
pub struct OpenAiCompatWriter {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
    /// >0이면 Ollama `options.num_ctx`로 전송(추론형 모델이 컨텍스트 부족으로 빈 응답 내는 것 방지).
    /// Ollama 엔드포인트에만 채워진다(진짜 OpenAI는 `options`를 거부하므로).
    num_ctx: u32,
    /// true면 `max_tokens`를 전송(유료 과금 보호), false면 생략(로컬 자유 생성 — num_ctx가 자연 한계). D-071.
    limit_output: bool,
}

impl OpenAiCompatWriter {
    pub fn new(base_url: String, api_key: String, model: String) -> Self {
        // 기본 limit_output=true: 기존 동작(항상 max_tokens 전송) 보존. 프리셋 경로가 명시적으로 끈다.
        Self { client: http_client(), base_url, api_key, model, num_ctx: 0, limit_output: true }
    }
    /// Ollama 백엔드면 context_window를 num_ctx로 설정. 상한 없음 — 유저 설정(하드웨어)을 그대로 존중(D-071).
    pub fn with_context_window(mut self, context_window: i64) -> Self {
        let b = self.base_url.to_lowercase();
        let is_ollama = b.contains("11434") || b.contains("ollama");
        if is_ollama && context_window > 0 {
            self.num_ctx = context_window as u32;
        }
        self
    }
    /// 출력 토큰 제한 사용 여부. false면 `max_tokens`를 아예 보내지 않는다(로컬 무제한).
    pub fn with_limit_output(mut self, limit: bool) -> Self {
        self.limit_output = limit;
        self
    }
}

impl AiWriter for OpenAiCompatWriter {
    fn is_enabled(&self) -> bool {
        true
    }
    fn generate<'a>(&'a self, system: &'a str, user: &'a str, max_tokens: u32) -> AiFuture<'a> {
        Box::pin(async move {
            let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
            let mut body = json!({
                "model": self.model,
                "messages": [
                    {"role": "system", "content": system},
                    {"role": "user", "content": user}
                ],
                "temperature": 0.7
            });
            if self.limit_output {
                body["max_tokens"] = json!(max_tokens); // 끄면 생략 → 로컬은 num_ctx까지 자유 생성
            }
            if self.num_ctx > 0 {
                body["options"] = json!({ "num_ctx": self.num_ctx });
            }
            let resp = self
                .client
                .post(&url)
                .header("authorization", format!("Bearer {}", self.api_key))
                .header("content-type", "application/json")
                .body(serde_json::to_string(&body)?)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                anyhow::bail!("AI 요청 실패({status})");
            }
            let v: Value = serde_json::from_str(&text)?;
            extract_openai_content(&v)
        })
    }
    fn generate_json<'a>(
        &'a self,
        system: &'a str,
        user: &'a str,
        max_tokens: u32,
        schema: serde_json::Value,
    ) -> AiFuture<'a> {
        Box::pin(async move {
            let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
            let mut body = json!({
                "model": self.model,
                "messages": [
                    {"role": "system", "content": system},
                    {"role": "user", "content": user}
                ],
                "temperature": 0.7,
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {"name": "schema", "schema": schema}
                }
            });
            if self.limit_output {
                body["max_tokens"] = json!(max_tokens);
            }
            if self.num_ctx > 0 {
                body["options"] = json!({ "num_ctx": self.num_ctx });
            }
            let resp = self
                .client
                .post(&url)
                .header("authorization", format!("Bearer {}", self.api_key))
                .header("content-type", "application/json")
                .body(serde_json::to_string(&body)?)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                // 구조화 출력을 거부하는 백엔드(구버전 등)일 수 있음 → 일반 호출로 폴백(로컬 호환 보존).
                return self.generate(system, user, max_tokens).await;
            }
            let v: Value = serde_json::from_str(&text)?;
            // 구조화 출력도 추론형 모델이면 본문이 빌 수 있어 동일 처리(친절 에러 + <think> 제거).
            match extract_openai_content(&v) {
                Ok(s) => Ok(s),
                // 빈 본문일 때만 일반 호출로 한 번 더 시도(스키마 강제가 사고를 유발하는 경우 회피).
                Err(_) => self.generate(system, user, max_tokens).await,
            }
        })
    }
}

/// Anthropic Messages 네이티브 (Claude).
pub struct AnthropicWriter {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
}

impl AnthropicWriter {
    pub fn new(base_url: String, api_key: String, model: String) -> Self {
        Self { client: http_client(), base_url, api_key, model }
    }
}

impl AiWriter for AnthropicWriter {
    fn is_enabled(&self) -> bool {
        true
    }
    fn generate<'a>(&'a self, system: &'a str, user: &'a str, max_tokens: u32) -> AiFuture<'a> {
        Box::pin(async move {
            let url = format!("{}/v1/messages", self.base_url.trim_end_matches('/'));
            let body = json!({
                "model": self.model,
                "max_tokens": max_tokens,
                "system": system,
                "messages": [{"role": "user", "content": user}]
            });
            let resp = self
                .client
                .post(&url)
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .header("content-type", "application/json")
                .body(serde_json::to_string(&body)?)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                anyhow::bail!("AI 요청 실패({status})");
            }
            let v: Value = serde_json::from_str(&text)?;
            let out = v["content"][0]["text"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("AI 응답 형식 오류"))?;
            Ok(out.trim().to_string())
        })
    }
    /// Claude는 `response_format`이 없으므로 **tool-use**로 스키마를 강제한다: 스키마를 input_schema로
    /// 가진 도구 하나를 정의하고 `tool_choice`로 강제 호출 → tool_use의 input(JSON)을 문자열로 반환.
    fn generate_json<'a>(
        &'a self,
        system: &'a str,
        user: &'a str,
        max_tokens: u32,
        schema: serde_json::Value,
    ) -> AiFuture<'a> {
        Box::pin(async move {
            let url = format!("{}/v1/messages", self.base_url.trim_end_matches('/'));
            let body = json!({
                "model": self.model,
                "max_tokens": max_tokens,
                "system": system,
                "messages": [{"role": "user", "content": user}],
                "tools": [{"name": "emit_result", "description": "결과를 지정한 스키마로 출력", "input_schema": schema}],
                "tool_choice": {"type": "tool", "name": "emit_result"}
            });
            let resp = self
                .client
                .post(&url)
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .header("content-type", "application/json")
                .body(serde_json::to_string(&body)?)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                // tool-use 미지원 등 → 일반 호출로 폴백(관대한 파서가 받아냄).
                return self.generate(system, user, max_tokens).await;
            }
            let v: Value = serde_json::from_str(&text)?;
            if let Some(arr) = v["content"].as_array() {
                for b in arr {
                    if b["type"] == "tool_use" {
                        return Ok(b["input"].to_string()); // 강제된 스키마의 JSON
                    }
                }
            }
            // tool_use가 없으면 텍스트 폴백.
            self.generate(system, user, max_tokens).await
        })
    }
}

/// 키 미설정 폴백 — 기능 비활성. UI는 `is_enabled()==false`로 버튼을 숨긴다.
pub struct DisabledWriter;

impl AiWriter for DisabledWriter {
    fn is_enabled(&self) -> bool {
        false
    }
    fn generate<'a>(&'a self, _system: &'a str, _user: &'a str, _max_tokens: u32) -> AiFuture<'a> {
        Box::pin(async move { anyhow::bail!("AI 보조가 설정되지 않았습니다 (AI_API_KEY 미설정).") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_reports_off() {
        assert!(!DisabledWriter.is_enabled());
    }

    #[test]
    fn configured_writers_report_enabled() {
        assert!(OpenAiCompatWriter::new("http://x/v1".into(), "k".into(), "m".into()).is_enabled());
        assert!(AnthropicWriter::new("http://x".into(), "k".into(), "m".into()).is_enabled());
    }

    #[tokio::test]
    async fn disabled_generate_errors() {
        let r = DisabledWriter.generate("s", "u", 100).await;
        assert!(r.is_err());
    }

    #[test]
    fn num_ctx_only_for_ollama_endpoints() {
        // Ollama(11434)면 context_window를 num_ctx로(상한 없음 — 하드웨어 존중), 진짜 OpenAI엔 미적용.
        let ollama = OpenAiCompatWriter::new("http://192.168.0.3:11434/v1".into(), "".into(), "m".into())
            .with_context_window(16000);
        assert_eq!(ollama.num_ctx, 16000);
        let big = OpenAiCompatWriter::new("http://x:11434/v1".into(), "".into(), "m".into())
            .with_context_window(200000);
        assert_eq!(big.num_ctx, 200000, "상한 없이 그대로(D-071)");
        let openai = OpenAiCompatWriter::new("https://api.openai.com/v1".into(), "k".into(), "m".into())
            .with_context_window(16000);
        assert_eq!(openai.num_ctx, 0, "진짜 OpenAI엔 options 미전송");
    }

    #[test]
    fn limit_output_default_on_and_toggle() {
        let w = OpenAiCompatWriter::new("http://x:11434/v1".into(), "".into(), "m".into());
        assert!(w.limit_output, "기본은 켜짐(기존 동작 보존)");
        let off = w.with_limit_output(false);
        assert!(!off.limit_output);
    }

    #[test]
    fn strip_think_removes_reasoning_blocks() {
        assert_eq!(strip_think_tags("<think>속으로 고민</think>실제 답"), "실제 답");
        assert_eq!(strip_think_tags("앞<think>x</think>뒤"), "앞뒤");
        // 닫는 태그 없으면(토큰 고갈) 이후는 버린다.
        assert_eq!(strip_think_tags("정답<think>미완성 사고"), "정답");
        assert_eq!(strip_think_tags("그냥 본문"), "그냥 본문");
    }

    #[test]
    fn extract_content_handles_reasoning_starvation() {
        // 정상: content 추출.
        let ok = json!({"choices":[{"finish_reason":"stop","message":{"content":"답변"}}]});
        assert_eq!(extract_openai_content(&ok).unwrap(), "답변");

        // 추론형 모델이 reasoning만 채우고 content가 빈 경우 → 친절한 에러(빈 문자열 아님).
        let starved = json!({"choices":[{"finish_reason":"length",
            "message":{"content":"","reasoning":"길게 생각만 함..."}}]});
        let err = extract_openai_content(&starved).unwrap_err().to_string();
        assert!(err.contains("추론형") && err.contains("출력 토큰"), "안내 메시지: {err}");

        // <think>만 있고 본문이 없으면 빈 결과로 보고 에러.
        let only_think = json!({"choices":[{"finish_reason":"stop",
            "message":{"content":"<think>사고</think>"}}]});
        assert!(extract_openai_content(&only_think).is_err());
    }
}
