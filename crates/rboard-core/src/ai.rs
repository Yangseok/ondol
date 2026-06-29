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
pub async fn embed(base_url: &str, model: &str, api_key_env: &str, text: &str) -> Option<Vec<f32>> {
    let (base, model) = (base_url.trim(), model.trim());
    if base.is_empty() || model.is_empty() {
        return None;
    }
    let key = std::env::var(api_key_env.trim()).unwrap_or_default();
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
pub fn writer_from(provider: &str, model: &str, base_url: &str, api_key_env: &str) -> Arc<dyn AiWriter> {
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
            Arc::new(OpenAiCompatWriter::new(base, key, model))
        }
    }
}

/// OpenAI Chat Completions 호환 — 로컬 LLM 포함.
pub struct OpenAiCompatWriter {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
}

impl OpenAiCompatWriter {
    pub fn new(base_url: String, api_key: String, model: String) -> Self {
        Self { client: http_client(), base_url, api_key, model }
    }
}

impl AiWriter for OpenAiCompatWriter {
    fn is_enabled(&self) -> bool {
        true
    }
    fn generate<'a>(&'a self, system: &'a str, user: &'a str, max_tokens: u32) -> AiFuture<'a> {
        Box::pin(async move {
            let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
            let body = json!({
                "model": self.model,
                "messages": [
                    {"role": "system", "content": system},
                    {"role": "user", "content": user}
                ],
                "max_tokens": max_tokens,
                "temperature": 0.7
            });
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
            let out = v["choices"][0]["message"]["content"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("AI 응답 형식 오류"))?;
            Ok(out.trim().to_string())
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
            let body = json!({
                "model": self.model,
                "messages": [
                    {"role": "system", "content": system},
                    {"role": "user", "content": user}
                ],
                "max_tokens": max_tokens,
                "temperature": 0.7,
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {"name": "schema", "schema": schema}
                }
            });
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
            let out = v["choices"][0]["message"]["content"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("AI 응답 형식 오류"))?;
            Ok(out.trim().to_string())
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
}
