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
                (api_key_enc <> '') AS has_key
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
}

fn norm_provider(p: &str) -> &'static str {
    if p.trim() == "anthropic" { "anthropic" } else { "openai_compat" }
}

/// POST /admin/ai/preset — 새 프리셋 생성.
pub async fn ai_preset_create(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<AiPresetForm>,
) -> Result<Redirect> {
    let name = form.name.trim();
    if name.is_empty() {
        session.insert("ai_msg", "aim.msg.name_required").await?;
        return Ok(Redirect::to("/admin/ai"));
    }
    let key_enc = match crate::crypto::encrypt(&state.config.app_secret, form.key.trim()) {
        Ok(v) => v,
        Err(_) => {
            session.insert("ai_msg", "aim.msg.enc_fail_create").await?;
            return Ok(Redirect::to("/admin/ai"));
        }
    };
    let cw = form.context_window.unwrap_or(32000).clamp(1, 1_000_000);
    let ot = form.output_tokens.unwrap_or(4000).clamp(1, 1_000_000);
    let limit = form.limit_output.is_some();
    let res = sqlx::query(
        "INSERT INTO ai_presets (name, provider, model, base_url, api_key_enc, context_window, limit_output, output_tokens)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(name)
    .bind(norm_provider(&form.provider))
    .bind(form.model.trim())
    .bind(form.base_url.trim())
    .bind(&key_enc)
    .bind(cw)
    .bind(limit)
    .bind(ot)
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
    let name = form.name.trim();
    if name.is_empty() {
        session.insert("ai_msg", "aim.msg.name_required").await?;
        return Ok(Redirect::to("/admin/ai"));
    }
    let cw = form.context_window.unwrap_or(32000).clamp(1, 1_000_000);
    let ot = form.output_tokens.unwrap_or(4000).clamp(1, 1_000_000);
    let limit = form.limit_output.is_some();
    // 공통 필드 업데이트.
    if sqlx::query(
        "UPDATE ai_presets SET name=$2, provider=$3, model=$4, base_url=$5,
           context_window=$6, limit_output=$7, output_tokens=$8 WHERE id=$1",
    )
    .bind(id)
    .bind(name)
    .bind(norm_provider(&form.provider))
    .bind(form.model.trim())
    .bind(form.base_url.trim())
    .bind(cw)
    .bind(limit)
    .bind(ot)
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
    if !matches!(
        purpose,
        "studio" | "studio_planner" | "studio_writer" | "studio_summarizer" | "studio_critic" | "admin_assist" | "embedder" | "classify"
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

/// POST /admin/ai/risk-scoring — 표 계열 위험 판정(가입·주문) on/off (D-136).
pub async fn ai_risk_scoring(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<RiskScoringForm>,
) -> Result<Redirect> {
    let value = if form.enabled == "on" { "on" } else { "off" };
    crate::handlers::admin::upsert_setting(&state, "risk_scoring", value).await?;
    session.insert("ai_msg", "aim.msg.classify_saved").await?;
    Ok(Redirect::to("/admin/ai"))
}

/// POST /admin/ai/autotag — 자동 태깅 on/off (D-136 F).
pub async fn ai_autotag(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<RiskScoringForm>,
) -> Result<Redirect> {
    let value = if form.enabled == "on" { "on" } else { "off" };
    crate::handlers::admin::upsert_setting(&state, "autotag", value).await?;
    session.insert("ai_msg", "aim.msg.classify_saved").await?;
    Ok(Redirect::to("/admin/ai"))
}
