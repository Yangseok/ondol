//! AI 글쓰기 보조 — 이식 가능한 서비스 추상화(PSA, D-034). 메일([`crate::mail`])과 동형.
//!
//! 핸들러는 구현체가 아니라 [`AiWriter`] 트레이트에만 의존한다. **OpenAI Chat Completions 형식**을
//! 기본으로 써서 로컬 LLM(Ollama/vLLM 등)·OpenAI·호환 게이트웨이를 한 경로로 커버하고, Claude는
//! Anthropic 네이티브 어댑터로 붙는다.
//!
//! 모델 설정(D-071): `.env`가 아니라 **DB의 `ai_presets`/`ai_assignments`**로 관리한다.
//! 용도(purpose: studio|admin_assist|embedder)에 배정된 프리셋을 [`resolve_preset`]로 로드해
//! [`writer_from_preset`]로 writer를 만든다. API 키는 암호화 저장되며 [`crate::crypto`]로 복호화한다.
//! 관리 UI는 관리자 ▸ AI 모델 관리(/admin/ai). 운영 파라미터(AI_DAILY_LIMIT/AI_TIMEOUT_SECS)만 .env.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::config::AiDailyLimit;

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

// AI 요청 타임아웃 기본값(초) — 로컬 LLM(특히 reasoning 모델)은 긴 출력(목차·섹션 생성)에
// 분 단위가 걸려 60초로는 타임아웃이 난다. 운영값은 `Config.ai_timeout_secs`(AI_TIMEOUT_SECS)로
// 주입되며, 이 상수는 빌더 기본값이다 (env 직접 읽기 금지 — IoC, D-090).
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);

/// 텍스트 임베딩(OpenAI 호환 `/embeddings`). 임베딩 RAG(pgvector)용. 실패/미설정 시 None
/// → 호출 측은 키워드 RAG로 폴백한다. base_url은 보통 `.../v1`로 끝난다.
/// `http`는 공유 클라이언트(`AppState.http`), `timeout`은 `Config.ai_timeout()` (D-090).
pub async fn embed(
    http: &reqwest::Client,
    timeout: Duration,
    base_url: &str,
    model: &str,
    api_key: &str,
    text: &str,
) -> Option<Vec<f32>> {
    let (base, model) = (base_url.trim(), model.trim());
    if base.is_empty() || model.is_empty() {
        return None;
    }
    let key = api_key.trim().to_string(); // D-071: 복호화된 평문 키(빈값=로컬)
    let url = format!("{}/embeddings", base.trim_end_matches('/'));
    let body = json!({ "model": model, "input": text });
    let resp = http
        .post(&url)
        .timeout(timeout)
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

    /// 실제로 모델에 보내는 출력 상한. `None` = 보내지 않는다([`writer_from_preset`] 의 분기와 같다).
    pub fn output_cap(&self) -> Option<u32> {
        (self.limit_output || self.provider.trim().eq_ignore_ascii_case("anthropic")).then(|| self.max_tokens())
    }
}

/// 프리셋 스펙으로 writer 생성. provider별 분기 + limit_output/num_ctx 반영.
/// `http`는 공유 클라이언트(`AppState.http`), `timeout`은 `Config.ai_timeout()` (D-090).
pub fn writer_from_preset(
    p: &Preset,
    http: &reqwest::Client,
    timeout: Duration,
) -> Arc<dyn AiWriter> {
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
            Arc::new(AnthropicWriter::new(http.clone(), base, key, model).with_timeout(timeout))
        }
        _ => {
            let base = if p.base_url.trim().is_empty() {
                "http://localhost:11434/v1".to_string()
            } else {
                p.base_url.trim().to_string()
            };
            let model = if p.model.trim().is_empty() { "qwen2.5".into() } else { p.model.trim().into() };
            Arc::new(
                OpenAiCompatWriter::new(http.clone(), base, key, model)
                    .with_timeout(timeout)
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
        // D-071(A): 배정이 없으면 None — 관리자 ▸ AI 모델 관리에서 배정해야 동작(.env 폴백 폐지).
        return Ok(None);
    };
    // 키 복호화 실패(APP_SECRET 변경 등)는 빈 키로 폴백(로컬은 무관, 유료는 호출 시 실패로 드러남).
    let api_key = crate::crypto::decrypt(app_secret, &key_enc).unwrap_or_default();
    Ok(Some(Preset { provider, model, base_url, api_key, context_window, limit_output, output_tokens }))
}

/// 용도에 배정된 프리셋의 단가 (D-327). 배정이 없거나 단가 둘 가운데 하나라도 비어 있으면 `None`.
/// [`Preset`] 에 칸을 늘리지 않는다 — 밖에서 직접 만드는 코드가 깨진다.
pub async fn preset_price(pool: &sqlx::PgPool, purpose: &str) -> anyhow::Result<Option<crate::domain::ai_cost::ModelPrice>> {
    let row: Option<(Option<i64>, Option<i64>, String)> = sqlx::query_as(
        "SELECT p.price_in_micros, p.price_out_micros, p.price_currency
         FROM ai_assignments a JOIN ai_presets p ON p.id = a.preset_id WHERE a.purpose = $1",
    )
    .bind(purpose)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|(input, output, currency)| crate::domain::ai_cost::ModelPrice::from_columns(input, output, &currency)))
}

/// 용도에 배정된 writer를 바로 생성(배정 없으면 None). 컨텍스트/토큰이 필요하면 `resolve_preset` 사용.
pub async fn resolve_writer(
    pool: &sqlx::PgPool,
    app_secret: &str,
    purpose: &str,
    http: &reqwest::Client,
    timeout: Duration,
) -> anyhow::Result<Option<Arc<dyn AiWriter>>> {
    Ok(resolve_preset(pool, app_secret, purpose).await?.map(|p| writer_from_preset(&p, http, timeout)))
}

// ───────────────────── 사용자 일일 예산 (D-149) ─────────────────────

/// 예산 소진 — 호출부가 429/일시정지로 구분 처리할 수 있게 **타입으로** 구분한다
/// (문자열 매칭은 메시지를 고치는 순간 조용히 깨진다).
#[derive(Debug)]
pub struct QuotaExceeded {
    pub limit: u32,
}

impl std::fmt::Display for QuotaExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AI 일일 호출 한도({}회)를 초과했습니다", self.limit)
    }
}

impl std::error::Error for QuotaExceeded {}

/// 이 오류가 예산 소진인가 — 워커·핸들러가 "재시도해도 소용없음"을 판단하는 데 쓴다.
pub fn is_quota_exceeded(e: &anyhow::Error) -> bool {
    e.downcast_ref::<QuotaExceeded>().is_some()
}

/// 오늘 이 사용자의 호출을 1건 차감한다. 한도를 넘으면 `Ok(false)`(차감하지 않음). 한도가 없어도 센다 (D-332).
///
/// 조건부 UPSERT 한 방이라 **동시 호출에도 원자적**이다 — 여러 워커/요청이 같은 사용자를
/// 동시에 세도 한도를 넘겨 통과시키지 않는다. 하루 경계는 UTC(저장 시각 기준, D-006).
pub async fn consume_quota(pool: &sqlx::PgPool, user_id: i64, limit: AiDailyLimit) -> anyhow::Result<bool> {
    if limit.reached(0) {
        return Ok(false); // 한도 0 = 사용 금지
    }
    let row: Option<(i32,)> = sqlx::query_as(
        "INSERT INTO ai_usage_daily(user_id, day, calls)
         VALUES($1, (now() AT TIME ZONE 'UTC')::date, 1)
         ON CONFLICT (user_id, day) DO UPDATE SET calls = ai_usage_daily.calls + 1
           WHERE $2::bigint IS NULL OR ai_usage_daily.calls < $2
         RETURNING calls",
    )
    .bind(user_id)
    .bind(limit.calls().map(i64::from))
    .fetch_optional(pool)
    .await?;
    Ok(row.is_some())
}

/// 차감 없이 오늘 사용량 조회 — 화면 표시용.
pub async fn today_usage(pool: &sqlx::PgPool, user_id: i64) -> anyhow::Result<u32> {
    let row: Option<(i32,)> = sqlx::query_as(
        "SELECT calls FROM ai_usage_daily WHERE user_id=$1 AND day=(now() AT TIME ZONE 'UTC')::date",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| r.0.max(0) as u32).unwrap_or(0))
}

/// 호출마다 사용자 예산을 차감하는 [`AiWriter`] 데코레이터 (D-149).
///
/// 예산 검사를 핸들러가 아니라 writer 에 붙이는 이유: 한 요청이 LLM 을 **몇 번 부르는지는
/// 호출부마다 다르다**(스튜디오 한 절 = 최대 4회, `synthesize_long` = N회). 핸들러 앞단에서
/// 한 번 세면 실제 비용과 카운트가 어긋난다 — 과금 단위인 `generate` 에서 센다.
pub struct MeteredWriter {
    inner: Arc<dyn AiWriter>,
    pool: sqlx::PgPool,
    user_id: i64,
    limit: AiDailyLimit,
}

impl MeteredWriter {
    async fn charge(&self) -> anyhow::Result<()> {
        if consume_quota(&self.pool, self.user_id, self.limit).await? {
            Ok(())
        } else {
            Err(QuotaExceeded { limit: self.limit.calls().unwrap_or_default() }.into())
        }
    }
}

impl AiWriter for MeteredWriter {
    fn is_enabled(&self) -> bool {
        self.inner.is_enabled()
    }

    fn generate<'a>(&'a self, system: &'a str, user: &'a str, max_tokens: u32) -> AiFuture<'a> {
        Box::pin(async move {
            self.charge().await?;
            self.inner.generate(system, user, max_tokens).await
        })
    }

    fn generate_json<'a>(
        &'a self,
        system: &'a str,
        user: &'a str,
        max_tokens: u32,
        schema: Value,
    ) -> AiFuture<'a> {
        Box::pin(async move {
            self.charge().await?;
            self.inner.generate_json(system, user, max_tokens, schema).await
        })
    }
}

/// writer 를 사용자 예산으로 감싼다. `user_id`가 없으면(시스템 작업) 그대로 둔다 (D-149).
pub fn metered(
    writer: Arc<dyn AiWriter>,
    pool: &sqlx::PgPool,
    user_id: Option<i64>,
    limit: AiDailyLimit,
) -> Arc<dyn AiWriter> {
    match user_id {
        Some(uid) => Arc::new(MeteredWriter {
            inner: writer,
            pool: pool.clone(),
            user_id: uid,
            limit,
        }),
        None => writer,
    }
}

/// [`resolve_writer`] + 사용자 예산 (D-149) — 사람이 유발한 호출은 이 경로를 쓴다.
pub async fn resolve_writer_metered(
    pool: &sqlx::PgPool,
    app_secret: &str,
    purpose: &str,
    http: &reqwest::Client,
    timeout: Duration,
    user_id: i64,
    limit: AiDailyLimit,
) -> anyhow::Result<Option<Arc<dyn AiWriter>>> {
    Ok(resolve_writer(pool, app_secret, purpose, http, timeout)
        .await?
        .map(|w| metered(w, pool, Some(user_id), limit)))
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
    /// 0보다 크면 Ollama `options.num_ctx`로 전송(추론형 모델이 컨텍스트 부족으로 빈 응답 내는 것 방지).
    /// Ollama 엔드포인트에만 채워진다(진짜 OpenAI는 `options`를 거부하므로).
    num_ctx: u32,
    /// true면 `max_tokens`를 전송(유료 과금 보호), false면 생략(로컬 자유 생성 — num_ctx가 자연 한계). D-071.
    limit_output: bool,
    /// 요청 타임아웃 — 공유 클라이언트에는 전역 타임아웃이 없어 요청별로 적용한다 (D-090).
    timeout: Duration,
}

impl OpenAiCompatWriter {
    /// `client`는 공유 클라이언트(`AppState.http`) — 호출 지점에서 새로 만들지 않는다 (DI, D-090).
    pub fn new(client: reqwest::Client, base_url: String, api_key: String, model: String) -> Self {
        // 기본 limit_output=true: 기존 동작(항상 max_tokens 전송) 보존. 프리셋 경로가 명시적으로 끈다.
        Self {
            client,
            base_url,
            api_key,
            model,
            num_ctx: 0,
            limit_output: true,
            timeout: DEFAULT_TIMEOUT,
        }
    }
    /// 요청 타임아웃 — 운영값은 `Config.ai_timeout()`이 주입된다.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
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

/// AI 요청/응답 **전문**을 trace 레벨로 남긴다(target=`ondol_core::ai`). D-072.
/// 보려면 `RUST_LOG=ondol_core::ai=trace`. 요청/응답 JSON을 **여러 줄로 pretty 출력**해 사람이 읽기 쉽게.
/// API 키는 HTTP 헤더에만 있어 body 로그엔 노출 안 됨.
fn ai_debug_log(kind: &str, url: &str, body: &Value, status: u16, resp: &str) {
    // trace가 꺼져 있으면 비싼 pretty 직렬화를 아예 하지 않는다(운영 오버헤드 0).
    if !tracing::enabled!(target: "ondol_core::ai", tracing::Level::TRACE) {
        return;
    }
    let req = serde_json::to_string_pretty(body).unwrap_or_else(|_| body.to_string());
    // 응답이 JSON이면 파싱해 pretty, 아니면 원문 그대로.
    let resp_pretty = serde_json::from_str::<Value>(resp)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| resp.to_string());
    tracing::trace!(
        target: "ondol_core::ai",
        "AI {kind} → {url} (status {status})\n\
         ┌─ REQUEST ──────────────────────────────\n{req}\n\
         ├─ RESPONSE ─────────────────────────────\n{resp_pretty}\n\
         └────────────────────────────────────────"
    );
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
                .timeout(self.timeout)
                .header("authorization", format!("Bearer {}", self.api_key))
                .header("content-type", "application/json")
                .body(serde_json::to_string(&body)?)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            ai_debug_log("chat", &url, &body, status.as_u16(), &text);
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
                .timeout(self.timeout)
                .header("authorization", format!("Bearer {}", self.api_key))
                .header("content-type", "application/json")
                .body(serde_json::to_string(&body)?)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            ai_debug_log("chat_json", &url, &body, status.as_u16(), &text);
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
    /// 요청 타임아웃 — 공유 클라이언트에는 전역 타임아웃이 없어 요청별로 적용한다 (D-090).
    timeout: Duration,
}

impl AnthropicWriter {
    /// `client`는 공유 클라이언트(`AppState.http`) — 호출 지점에서 새로 만들지 않는다 (DI, D-090).
    pub fn new(client: reqwest::Client, base_url: String, api_key: String, model: String) -> Self {
        Self { client, base_url, api_key, model, timeout: DEFAULT_TIMEOUT }
    }
    /// 요청 타임아웃 — 운영값은 `Config.ai_timeout()`이 주입된다.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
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
                .timeout(self.timeout)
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
            anthropic_text(&v)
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
                .timeout(self.timeout)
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

/// Anthropic 응답에서 글만 모은다. 생각을 하는 모델은 첫 조각이 `thinking` 이고 글은 그 뒤에 온다 —
/// 첫 조각만 읽으면 어려운 요청에서만 실패한다(D-334).
fn anthropic_text(v: &Value) -> anyhow::Result<String> {
    let out: String = v["content"]
        .as_array()
        .map(|blocks| blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect())
        .unwrap_or_default();
    let out = out.trim();
    if out.is_empty() {
        let why = v["stop_reason"].as_str().unwrap_or("?");
        anyhow::bail!("AI 응답에 글이 없음(stop_reason={why})");
    }
    Ok(out.to_string())
}

/// 모델 미배정 폴백(D-071) — 기능 비활성. UI는 `is_enabled()==false`로 버튼을 숨긴다.
pub struct DisabledWriter;

impl AiWriter for DisabledWriter {
    fn is_enabled(&self) -> bool {
        false
    }
    fn generate<'a>(&'a self, _system: &'a str, _user: &'a str, _max_tokens: u32) -> AiFuture<'a> {
        Box::pin(async move {
            anyhow::bail!("AI 모델이 배정되지 않았습니다. 관리자 ▸ AI 모델 관리(/admin/ai)에서 배정하세요.")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_text_skips_thinking_blocks() {
        let v = json!({"content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": " 가"}, {"type": "text", "text": "나 "}]});
        assert_eq!(anthropic_text(&v).unwrap(), "가나");
        let plain = json!({"content": [{"type": "text", "text": "x"}]});
        assert_eq!(anthropic_text(&plain).unwrap(), "x");
    }

    #[test]
    fn anthropic_text_without_text_names_stop_reason() {
        let v = json!({"content": [{"type": "thinking", "thinking": ""}], "stop_reason": "max_tokens"});
        assert!(anthropic_text(&v).unwrap_err().to_string().contains("max_tokens"));
    }

    #[test]
    fn disabled_reports_off() {
        assert!(!DisabledWriter.is_enabled());
    }

    fn test_client() -> reqwest::Client {
        reqwest::Client::new()
    }

    #[test]
    fn configured_writers_report_enabled() {
        assert!(OpenAiCompatWriter::new(test_client(), "http://x/v1".into(), "k".into(), "m".into())
            .is_enabled());
        assert!(AnthropicWriter::new(test_client(), "http://x".into(), "k".into(), "m".into())
            .is_enabled());
    }

    #[tokio::test]
    async fn disabled_generate_errors() {
        let r = DisabledWriter.generate("s", "u", 100).await;
        assert!(r.is_err());
    }

    #[test]
    fn num_ctx_only_for_ollama_endpoints() {
        // Ollama(11434)면 context_window를 num_ctx로(상한 없음 — 하드웨어 존중), 진짜 OpenAI엔 미적용.
        let ollama =
            OpenAiCompatWriter::new(test_client(), "http://localhost:11434/v1".into(), "".into(), "m".into())
                .with_context_window(16000);
        assert_eq!(ollama.num_ctx, 16000);
        let big = OpenAiCompatWriter::new(test_client(), "http://x:11434/v1".into(), "".into(), "m".into())
            .with_context_window(200000);
        assert_eq!(big.num_ctx, 200000, "상한 없이 그대로(D-071)");
        let openai =
            OpenAiCompatWriter::new(test_client(), "https://api.openai.com/v1".into(), "k".into(), "m".into())
                .with_context_window(16000);
        assert_eq!(openai.num_ctx, 0, "진짜 OpenAI엔 options 미전송");
    }

    #[test]
    fn limit_output_default_on_and_toggle() {
        let w = OpenAiCompatWriter::new(test_client(), "http://x:11434/v1".into(), "".into(), "m".into());
        assert!(w.limit_output, "기본은 켜짐(기존 동작 보존)");
        let off = w.with_limit_output(false);
        assert!(!off.limit_output);
    }

    #[test]
    fn timeout_default_and_injected() {
        // 기본은 300초, `Config.ai_timeout()` 주입으로 교체된다 (D-090).
        let w = OpenAiCompatWriter::new(test_client(), "http://x/v1".into(), "".into(), "m".into());
        assert_eq!(w.timeout, DEFAULT_TIMEOUT);
        let w = w.with_timeout(Duration::from_secs(30));
        assert_eq!(w.timeout, Duration::from_secs(30));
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
