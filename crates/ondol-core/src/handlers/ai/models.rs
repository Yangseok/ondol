//! AI 모델 관리 (D-071) — /admin/ai: 프리셋 CRUD(키 암호화) + 용도 배정.

use super::*;
use crate::handlers::guard::{caps, RequireCap};

/// 목록/폼 표시용 프리셋(키 자체는 노출하지 않고 설정 여부만).
#[derive(Serialize, sqlx::FromRow)]
struct AiPresetRow {
    id: i64,
    name: String,
    provider: String,
    model: String,
    base_url: String,
    context_window: i64,
    limit_output: bool,
    output_tokens: i64,
    #[sqlx(rename = "has_key")]
    has_key: bool,
    #[serde(serialize_with = "price_field")]
    price_in_micros: Option<i64>,
    #[serde(serialize_with = "price_field")]
    price_out_micros: Option<i64>,
    price_currency: String,
}

/// 단가를 입력칸에 되돌려 쓸 글자로 — 모르면 빈칸 (D-327).
fn price_field<S: serde::Serializer>(micros: &Option<i64>, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&micros.map(crate::domain::ai_cost::price_text).unwrap_or_default())
}

/// 용도별 현재 배정(purpose → preset_id). 템플릿에서 셀렉트 선택 표시용.
#[derive(Serialize, sqlx::FromRow)]
struct AiAssignRow {
    purpose: String,
    preset_id: Option<i64>,
}

/// GET /admin/ai — AI 모델 관리(프리셋 + 용도 배정).
pub async fn ai_models_page(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Settings>) -> Result<Response> {
    let presets = sqlx::query_as::<_, AiPresetRow>(
        "SELECT id, name, provider, model, base_url, context_window, limit_output, output_tokens,
                (api_key_enc <> '') AS has_key, price_in_micros, price_out_micros, price_currency
         FROM ai_presets ORDER BY name",
    )
    .fetch_all(&state.pool)
    .await?;
    let assigns = sqlx::query_as::<_, AiAssignRow>("SELECT purpose, preset_id FROM ai_assignments")
        .fetch_all(&state.pool)
        .await?;
    // purpose별 배정 preset_id를 꺼내기 쉽게 정리.
    let pick = |p: &str| assigns.iter().find(|a| a.purpose == p).and_then(|a| a.preset_id);
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("presets", &presets);
    ctx.insert("assign_studio", &pick("studio"));
    ctx.insert("assign_studio_planner", &pick("studio_planner"));
    ctx.insert("assign_studio_writer", &pick("studio_writer"));
    ctx.insert("assign_studio_summarizer", &pick("studio_summarizer"));
    ctx.insert("assign_studio_critic", &pick("studio_critic"));
    ctx.insert("assign_admin_assist", &pick("admin_assist"));
    ctx.insert("assign_embedder", &pick("embedder"));
    // SNS 마케팅 초안 (D-253) — 배정이 없으면 작성 화면에 AI 버튼이 뜨지 않는다.
    ctx.insert("assign_social", &pick("social"));
    ctx.insert("assign_classify", &pick("classify"));
    // 콘텐츠 판정 방식 선택 (D-136) — off | hashing | embedding | llm.
    ctx.insert(
        "classify_method",
        &crate::handlers::setting_value(&state, "classify_method", "off").await?,
    );
    // 위험 판정(가입·주문) on/off (D-136 표 계열) — 각 모델 파일 있을 때만 동작.
    ctx.insert(
        "risk_scoring",
        &crate::handlers::setting_value(&state, "risk_scoring", "off").await?,
    );
    // 자동 태깅 on/off (D-136 F) — models/autotag.json 있고 게시판 카테고리와 맞을 때만 동작.
    ctx.insert(
        "autotag",
        &crate::handlers::setting_value(&state, "autotag", "off").await?,
    );
    ctx.insert("has_app_secret", &!state.config.app_secret.trim().is_empty());
    // 플래시는 카탈로그 키로 저장 → 현재 UI 언어로 번역해 표시 (D-093 후속)
    if let Some(m) = session.remove::<String>("ai_msg").await? {
        let ui = crate::handlers::ui_lang(&state, &session).await;
        ctx.insert("message", &crate::i18n::translate(&ui, &m));
    }
    Ok(render(&state, "admin/ai_models.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct AiPresetForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    base_url: String,
    /// 새 키(비우면: 생성 시 키 없음 / 수정 시 기존 키 유지).
    #[serde(default)]
    key: String,
    #[serde(default)]
    context_window: Option<i64>,
    /// 체크박스 — 체크 시에만 폼에 담겨 옴("on").
    #[serde(default)]
    limit_output: Option<String>,
    #[serde(default)]
    output_tokens: Option<i64>,
    /// 토큰 100만 개당 단가 (D-327). 빈칸은 "모름", 칸이 아예 없으면(옛 화면) 그대로 둔다.
    price_in: Option<String>,
    price_out: Option<String>,
    price_currency: Option<String>,
}

fn norm_provider(p: &str) -> &'static str {
    if p.trim() == "anthropic" { "anthropic" } else { "openai_compat" }
}

/// 검증·정규화를 끝낸 프리셋 입력 — 생성과 수정이 같은 규칙을 쓴다(D-286).
struct PresetInput<'a> {
    name: &'a str,
    provider: &'static str,
    model: &'a str,
    base_url: &'a str,
    context_window: i64,
    limit_output: bool,
    output_tokens: i64,
    /// 폼에 단가 칸이 있을 때만.
    prices: Option<Prices>,
}

/// (입력 단가, 출력 단가, 통화). 단가는 100만 토큰당 마이크로 단위이고 `None` 은 "모름".
type Prices = (Option<i64>, Option<i64>, String);

/// 단가 칸 검증. 숫자로 읽을 수 없으면 "모름"으로 넘기지 않고 거절한다.
fn price_input(form: &AiPresetForm) -> std::result::Result<Option<Prices>, &'static str> {
    let (Some(input), Some(output)) = (&form.price_in, &form.price_out) else { return Ok(None) };
    let read = |text: &str| crate::domain::ai_cost::parse_price(text).map_err(|_| "aim.msg.bad_price");
    let currency = form.price_currency.as_deref().unwrap_or("USD").trim().to_ascii_uppercase();
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err("aim.msg.bad_price");
    }
    Ok(Some((read(input)?, read(output)?, currency)))
}

/// 프리셋 폼 검증 — 실패면 플래시로 띄울 카탈로그 키를 돌려준다.
fn preset_input(form: &AiPresetForm) -> std::result::Result<PresetInput<'_>, &'static str> {
    let name = form.name.trim();
    if name.is_empty() {
        return Err("aim.msg.name_required");
    }
    // 엔드포인트 검증 (D-147) — 로컬 LLM 은 허용하되 비-http 스킴·클라우드 메타데이터는 거부
    if let Some(why) = ai_endpoint_rejected(&form.base_url) {
        tracing::warn!(url = %form.base_url.trim(), "AI 프리셋 엔드포인트 거부: {why}");
        return Err("aim.msg.bad_endpoint");
    }
    Ok(PresetInput {
        name,
        provider: norm_provider(&form.provider),
        model: form.model.trim(),
        base_url: form.base_url.trim(),
        context_window: form.context_window.unwrap_or(32000).clamp(1, 1_000_000),
        limit_output: form.limit_output.is_some(),
        output_tokens: form.output_tokens.unwrap_or(4000).clamp(1, 1_000_000),
        prices: price_input(form)?,
    })
}

/// POST /admin/ai/preset — 새 프리셋 생성.
pub async fn ai_preset_create(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<AiPresetForm>,
) -> Result<Redirect> {
    let p = match preset_input(&form) {
        Ok(p) => p,
        Err(key) => {
            session.insert("ai_msg", key).await?;
            return Ok(Redirect::to("/admin/ai"));
        }
    };
    let key_enc = match crate::crypto::encrypt(&state.config.app_secret, form.key.trim()) {
        Ok(v) => v,
        Err(_) => {
            session.insert("ai_msg", "aim.msg.enc_fail_create").await?;
            return Ok(Redirect::to("/admin/ai"));
        }
    };
    let (price_in, price_out, currency) = p.prices.unwrap_or((None, None, "USD".into()));
    let res = sqlx::query(
        "INSERT INTO ai_presets (name, provider, model, base_url, api_key_enc, context_window, limit_output, output_tokens,
                                 price_in_micros, price_out_micros, price_currency)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(p.name)
    .bind(p.provider)
    .bind(p.model)
    .bind(p.base_url)
    .bind(&key_enc)
    .bind(p.context_window)
    .bind(p.limit_output)
    .bind(p.output_tokens)
    .bind(price_in)
    .bind(price_out)
    .bind(currency)
    .execute(&state.pool)
    .await;
    match res {
        Ok(_) => session.insert("ai_msg", "aim.msg.preset_added").await?,
        Err(_) => session.insert("ai_msg", "aim.msg.name_dup").await?,
    }
    Ok(Redirect::to("/admin/ai"))
}

/// POST /admin/ai/preset/{id} — 프리셋 수정(키는 비우면 기존 유지).
pub async fn ai_preset_update(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
    Form(form): Form<AiPresetForm>,
) -> Result<Redirect> {
    let p = match preset_input(&form) {
        Ok(p) => p,
        Err(key) => {
            session.insert("ai_msg", key).await?;
            return Ok(Redirect::to("/admin/ai"));
        }
    };
    // 공통 필드 업데이트. 단가 칸이 없는 화면에서 왔으면($9 = false) 적어 둔 단가를 지우지 않는다.
    let has_prices = p.prices.is_some();
    let (price_in, price_out, currency) = p.prices.unwrap_or_default();
    if sqlx::query(
        "UPDATE ai_presets SET name=$2, provider=$3, model=$4, base_url=$5,
           context_window=$6, limit_output=$7, output_tokens=$8,
           price_in_micros=CASE WHEN $9 THEN $10 ELSE price_in_micros END,
           price_out_micros=CASE WHEN $9 THEN $11 ELSE price_out_micros END,
           price_currency=CASE WHEN $9 THEN $12 ELSE price_currency END WHERE id=$1",
    )
    .bind(id)
    .bind(p.name)
    .bind(p.provider)
    .bind(p.model)
    .bind(p.base_url)
    .bind(p.context_window)
    .bind(p.limit_output)
    .bind(p.output_tokens)
    .bind(has_prices)
    .bind(price_in)
    .bind(price_out)
    .bind(currency)
    .execute(&state.pool)
    .await
    .is_err()
    {
        session.insert("ai_msg", "aim.msg.save_fail").await?;
        return Ok(Redirect::to("/admin/ai"));
    }
    // 키는 새로 입력했을 때만 갱신(비우면 기존 유지).
    if !form.key.trim().is_empty() {
        match crate::crypto::encrypt(&state.config.app_secret, form.key.trim()) {
            Ok(enc) => {
                sqlx::query("UPDATE ai_presets SET api_key_enc=$2 WHERE id=$1")
                    .bind(id)
                    .bind(enc)
                    .execute(&state.pool)
                    .await?;
            }
            Err(_) => {
                session.insert("ai_msg", "aim.msg.enc_fail_update").await?;
                return Ok(Redirect::to("/admin/ai"));
            }
        }
    }
    session.insert("ai_msg", "aim.msg.preset_saved").await?;
    Ok(Redirect::to("/admin/ai"))
}

/// POST /admin/ai/preset/{id}/delete — 프리셋 삭제(배정은 ON DELETE SET NULL로 해제).
pub async fn ai_preset_delete(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM ai_presets WHERE id=$1").bind(id).execute(&state.pool).await?;
    session.insert("ai_msg", "aim.msg.preset_deleted").await?;
    Ok(Redirect::to("/admin/ai"))
}

#[derive(Deserialize)]
pub struct AiAssignForm {
    purpose: String,
    /// 0/빈값이면 배정 해제(NULL).
    #[serde(default)]
    preset_id: Option<i64>,
}

/// POST /admin/ai/assign — 용도(studio|admin_assist|embedder)에 프리셋 배정.
pub async fn ai_assign(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<AiAssignForm>,
) -> Result<Redirect> {
    let purpose = form.purpose.trim();
    // "social"이 빠져 있어서 SNS 마케팅 배정 폼을 제출하면 아무 오류 없이 조용히
    // 무시됐다(D-253) — 화이트리스트에 새 용도를 추가할 때 여기를 함께 고쳐야 한다.
    if !matches!(
        purpose,
        "studio" | "studio_planner" | "studio_writer" | "studio_summarizer" | "studio_critic"
            | "admin_assist" | "social" | "embedder" | "classify"
    ) {
        return Ok(Redirect::to("/admin/ai"));
    }
    let pid = form.preset_id.filter(|n| *n > 0);
    sqlx::query(
        "INSERT INTO ai_assignments (purpose, preset_id) VALUES ($1,$2)
         ON CONFLICT (purpose) DO UPDATE SET preset_id = EXCLUDED.preset_id",
    )
    .bind(purpose)
    .bind(pid)
    .execute(&state.pool)
    .await?;
    session.insert("ai_msg", "aim.msg.assign_saved").await?;
    Ok(Redirect::to("/admin/ai"))
}

#[derive(Deserialize)]
pub struct ClassifyMethodForm {
    #[serde(default)]
    method: String,
}

/// POST /admin/ai/classify-method — 콘텐츠 판정 방식 선택 (D-136).
/// 화이트리스트는 ClassifyMethod::parse가 담당(미지원 값은 off로 정규화).
pub async fn ai_classify_method(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<ClassifyMethodForm>,
) -> Result<Redirect> {
    let method = crate::domain::classify::ClassifyMethod::parse(&form.method);
    crate::handlers::admin::upsert_setting(&state, "classify_method", method.as_str()).await?;
    session.insert("ai_msg", "aim.msg.classify_saved").await?;
    Ok(Redirect::to("/admin/ai"))
}

#[derive(Deserialize)]
pub struct RiskScoringForm {
    #[serde(default)]
    enabled: String,
}

/// on/off 체크박스 설정 저장 공통 (D-286) — 위험 판정과 자동 태깅이 같은 폼·같은 플래시를 쓴다.
async fn toggle_setting(state: &AppState, session: &Session, key: &str, form: &RiskScoringForm) -> Result<Redirect> {
    let value = if form.enabled == "on" { "on" } else { "off" };
    crate::handlers::admin::upsert_setting(state, key, value).await?;
    session.insert("ai_msg", "aim.msg.classify_saved").await?;
    Ok(Redirect::to("/admin/ai"))
}

/// POST /admin/ai/risk-scoring — 표 계열 위험 판정(가입·주문) on/off (D-136).
pub async fn ai_risk_scoring(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<RiskScoringForm>,
) -> Result<Redirect> {
    toggle_setting(&state, &session, "risk_scoring", &form).await
}

/// POST /admin/ai/autotag — 자동 태깅 on/off (D-136 F).
pub async fn ai_autotag(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<RiskScoringForm>,
) -> Result<Redirect> {
    toggle_setting(&state, &session, "autotag", &form).await
}

/// AI 프리셋 엔드포인트로 허용할 수 없는 URL인가 (D-147).
///
/// **웹훅(`webhook_url_is_safe`)과 기준이 다르다.** 웹훅은 사설망을 통째로 막지만,
/// AI 프리셋은 **로컬 LLM(ollama 등)을 명시적으로 지원**하는 기능이라(D-064)
/// 사설·루프백 주소가 정상 사용이다. 그래서 실제 위험만 겨냥한다:
/// - http/https 가 아닌 스킴(`file:`·`gopher:` 등) — 파일 읽기·프로토콜 스머글링
/// - 클라우드 인스턴스 **메타데이터 엔드포인트** — 자격증명 탈취의 전형적 표적
///
/// 이 설정은 관리자(AI 관리 권한)만 만질 수 있어 위험도가 낮지만,
/// 관리자 계정이 탈취됐을 때 클라우드 자격증명까지 넘어가는 것은 막아야 한다.
fn ai_endpoint_rejected(url: &str) -> Option<&'static str> {
    let u = url.trim();
    if u.is_empty() {
        return None; // 빈 값 = 프로바이더 기본 엔드포인트 사용
    }
    let lower = u.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Some("http/https 만 허용됩니다");
    }
    // 호스트 추출 (스킴 뒤 ~ 첫 '/'·':' 앞)
    let rest = lower.split_once("//").map(|x| x.1).unwrap_or("");
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@') // user:pass@host 형태 방어
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    const METADATA_HOSTS: &[&str] = &[
        "169.254.169.254",          // AWS·Azure·OpenStack IMDS
        "metadata.google.internal", // GCP
        "metadata.goog",
        "100.100.200.200", // Alibaba
        "[fd00:ec2::254]",
        "fd00:ec2::254",
    ];
    if METADATA_HOSTS.contains(&host) {
        return Some("클라우드 메타데이터 주소는 사용할 수 없습니다");
    }
    None
}

#[cfg(test)]
mod endpoint_guard_tests {
    use super::ai_endpoint_rejected;

    #[test]
    fn allows_local_llm_and_public_endpoints() {
        // 로컬 LLM 은 이 기능의 정상 사용 시나리오다 (D-064) — 막으면 안 된다
        for u in [
            "",
            "http://127.0.0.1:11434/v1",
            "http://localhost:11434/v1",
            "http://192.168.0.10:8000/v1",
            "https://api.openai.com/v1",
        ] {
            assert!(ai_endpoint_rejected(u).is_none(), "{u} 는 허용돼야 한다");
        }
    }

    #[test]
    fn rejects_non_http_schemes() {
        for u in ["file:///etc/passwd", "gopher://x/", "ftp://x/"] {
            assert!(ai_endpoint_rejected(u).is_some(), "{u} 는 거부돼야 한다");
        }
    }

    #[test]
    fn rejects_cloud_metadata_endpoints() {
        for u in [
            "http://169.254.169.254/latest/meta-data/",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://user:pw@169.254.169.254/",
            "HTTP://169.254.169.254:80/x",
        ] {
            assert!(ai_endpoint_rejected(u).is_some(), "{u} 는 거부돼야 한다");
        }
    }
}
