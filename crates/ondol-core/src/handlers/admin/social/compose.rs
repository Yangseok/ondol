//! ③ 작성 — `/admin/social/new`, `/preview`, `/ai`.
//!
//! 미리보기와 큐 적재는 **같은 렌더 경로**(`application::social_publish::render_for`)를 탄다
//! (§7-2) — 갈라지면 미리보기가 거짓말이 된다. 그래서 이 파일에는 문구 조립이 없다.

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::{flash_error, lang_of, parse_local, today_local};
use crate::application::social_publish::CreatePost;
use crate::domain::social;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

/// AI 용도 키 — `/admin/ai` 의 용도별 모델 배정에서 이 키로 프리셋을 고른다.
/// 기존 배정 구조(`ai_assignments`)를 그대로 쓴다 — 새 설정 화면을 만들지 않는다.
pub const AI_PURPOSE: &str = "social";

/// 저장 실패로 되돌아왔을 때 화면이 받아들이는 사유들.
const NEW_FORM_ERRORS: [&str; 6] = ["empty", "nochannel", "webhook", "secret", "target", "input"];

#[derive(Deserialize)]
pub struct NewQuery {
    /// 캘린더 빈 칸에서 넘어올 때 그 날짜를 미리 채운다.
    pub date: Option<String>,
    /// 저장 실패 사유(리다이렉트 플래시). 값은 i18n 키 접미사다.
    pub error: Option<String>,
}

/// GET /admin/social/new — 작성 폼.
pub async fn new_form(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(q): Query<NewQuery>,
) -> Result<Response> {
    let accounts = state.social().active_accounts().await?;
    let campaigns: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, name FROM social_campaigns WHERE NOT is_archived ORDER BY id DESC")
            .fetch_all(&state.pool)
            .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    // 기본값이 곧 실력이다(§11-2 ①) — 날짜를 받아오면 그대로, 아니면 내일 저녁으로 채운다.
    let tz = state.config.timezone();
    let default_at = q
        .date
        .as_deref()
        .and_then(|s| chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
        .unwrap_or_else(|| today_local(&state) + chrono::Duration::days(1));
    ctx.insert("accounts", &accounts);
    ctx.insert("campaigns", &campaigns);
    // AI 초안 블록은 **항상 보인다** — 배정이 없으면 버튼 대신 안내를 띄운다.
    // 예전에는 배정 없을 때 블록 자체를 숨겨서, "AI 모델을 지정했는데 왜 안 보이나"가
    // 조용히 사라지는 실패였다(사용자 실제 겪음). 오류도 `.ok()`로 삼키지 않고 남긴다(D-101).
    let ai_assigned =
        match crate::ai::resolve_preset(&state.pool, &state.config.app_secret, AI_PURPOSE).await {
            Ok(preset) => preset.is_some(),
            Err(e) => {
                tracing::warn!("[social] AI 배정 조회 실패({AI_PURPOSE}): {e}");
                false
            }
        };
    ctx.insert("social_ai", &true);
    ctx.insert("social_ai_assigned", &ai_assigned);
    if let Some(e) = flash_error(q.error.as_deref(), &NEW_FORM_ERRORS) {
        ctx.insert("error", e);
    }
    ctx.insert("default_at", &format!("{}T20:00", default_at.format("%Y-%m-%d")));
    ctx.insert("now_local", &Utc::now().with_timezone(&tz).format("%Y-%m-%dT%H:%M").to_string());
    Ok(render(&state, "admin/social_new.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct PostForm {
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub link_url: String,
    #[serde(default)]
    pub utm_campaign: String,
    #[serde(default)]
    pub image_path: String,
    /// 체크된 채널 계정 id (`account_ids` 다중 값)
    #[serde(default)]
    pub account_ids: Vec<i64>,
    /// "now" | "schedule"
    #[serde(default)]
    pub when: String,
    #[serde(default)]
    pub scheduled_at: String,
    /// manual | ai_edited | ai_asis (§12-4) — "AI 초안이 실제로 성과가 좋은가"를
    /// 나중에 우리 데이터로 답하기 위한 표시. 화면이 보내지 않으면 manual.
    #[serde(default)]
    pub origin: String,
    /// 캠페인(§4-2, D-259) — 선택 사항. 비우면 campaign_id NULL로 그냥 존재한다.
    #[serde(default)]
    pub campaign_id: String,
}

impl PostForm {
    fn campaign_id(&self) -> Option<i64> {
        self.campaign_id.trim().parse().ok()
    }
}

/// POST /admin/social/preview — 작성 중 미리보기·점검 갱신 (HTMX 부분 렌더).
pub async fn preview(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    // 채널 체크박스가 같은 이름으로 여러 번 오므로 `Vec<i64>` 를 받는 axum_extra 쪽이 필요하다.
    axum_extra::extract::Form(form): axum_extra::extract::Form<PostForm>,
) -> Result<Response> {
    let previews = state
        .social()
        .preview(
            &form.body,
            &form.link_url,
            &form.utm_campaign,
            &form.account_ids,
            form.campaign_id(),
        )
        .await?;
    let kinds: Vec<String> = previews.iter().map(|p| p.kind.clone()).collect();
    let checks =
        social::checks(&form.body, &form.link_url, !form.image_path.trim().is_empty(), &kinds);

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("previews", &previews);
    ctx.insert("checks", &checks);
    Ok(render(&state, "admin/_social_preview.html", &ctx)?.into_response())
}

/// POST /admin/social/new — 저장 + 큐 적재.
pub async fn create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<PostForm>,
) -> Result<Redirect> {
    // 예약이면 시각을 사이트 시간대로 해석한다. 과거 시각은 즉시 발행으로 본다 —
    // 거부하면 "5분 전 시각을 골랐다"는 이유로 글이 사라진다.
    let scheduled_at = if form.when.trim() == "schedule" {
        parse_local(&state, form.scheduled_at.trim()).unwrap_or_else(Utc::now)
    } else {
        Utc::now()
    };

    // 승인 게이트(§4-4, D-259) — 켜져 있고 승인 권한이 없으면 review 로 멈춘다.
    let requires_review = crate::handlers::setting_value(&state, "social_require_approval", "0")
        .await?
        == "1"
        && !user.access().has(crate::domain::access::Capability::SocialApprove);

    let outcome = state
        .social()
        .create(CreatePost {
            author_id: user.id,
            author_display: user.nickname.clone(),
            body: form.body,
            link_url: form.link_url,
            image_path: form.image_path,
            utm_campaign: form.utm_campaign,
            origin: form.origin,
            account_ids: form.account_ids,
            campaign_id: form.campaign_id.trim().parse().ok(),
            scheduled_at,
            requires_review,
        })
        .await?;

    Ok(match outcome {
        Ok(created) => Redirect::to(&format!("/admin/social/{}", created.id)),
        Err(e) => Redirect::to(&format!("/admin/social/new?error={}", e.as_key())),
    })
}

// ───────────────────────── AI 초안 생성 (§12) ─────────────────────────

/// 한 번에 뽑는 변형 수. **사람이 고르게 하는 것이 목적**이므로 1안은 의미가 없고,
/// 너무 많으면 고르는 일 자체가 부담이 된다(§12-1).
const VARIANT_COUNT: usize = 3;

#[derive(Deserialize)]
pub struct AiForm {
    /// 무엇을 홍보할지 — 원본 글/상품 대신 운영자가 직접 적은 메모도 허용한다.
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub link_url: String,
    /// 이미 쓰던 본문이 있으면 "이걸 다듬어" 로 동작한다(퇴고).
    #[serde(default)]
    pub body: String,
    /// "짧게" 같은 퇴고 지시.
    #[serde(default)]
    pub directive: String,
}

#[derive(Serialize)]
struct Variant {
    text: String,
    len: usize,
    /// 근거에 없는 숫자 — 환각 의심(§12-2). 비어 있으면 표시하지 않는다.
    invented: Vec<String>,
}

/// POST /admin/social/ai — 변형 3안 생성 (HTMX 부분 렌더).
///
/// **초안 생성기이지 최종본 생성기가 아니다**(§12-1): 결과를 본문에 자동으로 넣지 않고,
/// 사람이 하나를 고르는 단계를 건너뛸 수 없게 둔다. 품질 때문이기도 하지만
/// 3안을 놓고 고르는 행위 자체가 훈련이기 때문이다(§11-5).
pub async fn ai_draft(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Form(form): Form<AiForm>,
) -> Result<Response> {
    let uid = user.id;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;

    // 사람이 유발한 호출이므로 예산이 걸린 경로를 쓴다 (D-149) — 한 사람이 하루치를
    // 다 태우는 것을 막는다. 쿼터 초과는 아래에서 오류로 드러난다(§12-5 4).
    let writer = crate::ai::resolve_writer_metered(
        &state.pool,
        &state.config.app_secret,
        AI_PURPOSE,
        &state.http,
        std::time::Duration::from_secs(state.config.ai_timeout_secs),
        uid,
        state.config.ai_daily_limit,
    )
    .await?;
    let Some(writer) = writer.filter(|w| w.is_enabled()) else {
        // 배정이 없으면 조용히 비활성 — 파생 사이트에 LLM 사용을 강제하지 않는다(D-026).
        ctx.insert("ai_unassigned", &true);
        return Ok(render(&state, "admin/_social_ai.html", &ctx)?.into_response());
    };

    // 근거(facts) — 환각 대조의 기준이 된다. 원본이 없으면 대조할 것도 없다(§12-5 3).
    let facts = build_facts(&form);
    let system = crate::i18n::translate(&lang_of(&ctx), "social.ai_system");
    let user_prompt = format!(
        "{facts}\n\n요청: 위 사실만 사용해 SNS 마케팅 문구 {VARIANT_COUNT}개를 서로 다른 톤으로 만들어라. \
         숫자·날짜·가격을 새로 만들지 말 것. 링크는 본문에 넣지 말 것(시스템이 붙인다).{}",
        if form.directive.trim().is_empty() {
            String::new()
        } else {
            format!(" 지시: {}", form.directive.trim())
        }
    );

    let schema = serde_json::json!({
        "name": "social_variants",
        "schema": {
            "type": "object",
            "properties": {
                "variants": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["variants"]
        }
    });

    let raw = writer.generate_json(&system, &user_prompt, 800, schema).await;
    match raw {
        Ok(text) => {
            let variants = parse_variants(&text)
                .into_iter()
                .take(VARIANT_COUNT)
                .map(|t| Variant {
                    len: t.chars().count(),
                    invented: social::invented_numbers(&t, &facts),
                    text: t,
                })
                .collect::<Vec<_>>();
            if variants.is_empty() {
                ctx.insert("ai_error", &"parse");
            } else {
                ctx.insert("variants", &variants);
                ctx.insert("grounded", &!facts.trim().is_empty());
            }
        }
        Err(e) => {
            // 쿼터 초과는 조용히 실패하지 않는다(§12-5 4).
            tracing::warn!("[social] AI 초안 생성 실패: {e}");
            ctx.insert("ai_error", &"call");
        }
    }
    Ok(render(&state, "admin/_social_ai.html", &ctx)?.into_response())
}

/// 프롬프트에 실을 근거. 비어 있으면 대조할 사실이 없다는 뜻이다.
fn build_facts(form: &AiForm) -> String {
    let mut lines = Vec::new();
    if !form.topic.trim().is_empty() {
        lines.push(format!("내용: {}", form.topic.trim()));
    }
    if !form.body.trim().is_empty() {
        lines.push(format!("기존 문구: {}", form.body.trim()));
    }
    if !form.link_url.trim().is_empty() {
        lines.push(format!("링크: {}", form.link_url.trim()));
    }
    lines.join("\n")
}

/// 모델 응답에서 변형 목록을 꺼낸다.
///
/// `generate_json` 은 스키마 미지원 프로바이더에서 **일반 생성으로 폴백**하므로,
/// JSON이 아닐 수 있다. 그때는 줄 단위로 끊어 쓴다 — 폴백 경로에서 화면이 비면
/// "AI가 안 된다"로 보이지만 실제로는 파싱만 실패한 것이다.
fn parse_variants(raw: &str) -> Vec<String> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
        if let Some(arr) = v.get("variants").and_then(|x| x.as_array()) {
            let out: Vec<String> = arr
                .iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !out.is_empty() {
                return out;
            }
        }
    }
    // 폴백: 빈 줄로 나뉜 덩어리 → 없으면 줄 단위. 번호 머리("1. ")는 떼어 낸다.
    let chunks: Vec<String> = raw
        .split("\n\n")
        .map(|c| strip_bullet(c.trim()))
        .filter(|c| !c.is_empty())
        .collect();
    if chunks.len() > 1 {
        return chunks;
    }
    raw.lines().map(|l| strip_bullet(l.trim())).filter(|l| !l.is_empty()).collect()
}

/// "1. ", "- ", "• " 같은 목록 머리 제거.
fn strip_bullet(s: &str) -> String {
    let t = s.trim_start_matches(['-', '*', '•', ' ']);
    let t = match t.find('.') {
        Some(i) if i <= 2 && t[..i].chars().all(|c| c.is_ascii_digit()) => t[i + 1..].trim_start(),
        _ => t,
    };
    t.trim().to_string()
}
