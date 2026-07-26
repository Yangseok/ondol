//! GEO 관리 (D-110) — AI 크롤러 차단 정책 + llms.txt 편집. `domain::geo`(순수)에 규칙을 위임.
//!
//! 봇 카탈로그는 코드 상수라 화면은 "차단 체크박스"만 다룬다. 저장 시 보안 규칙 캐시(D-085)를
//! 무효화해 강제 차단(WAF 연동)이 다음 요청부터 반영되게 한다.

use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::upsert_setting;
use crate::domain::geo;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render, setting_value};
use crate::AppState;

#[derive(Serialize)]
struct BotRow {
    name: &'static str,
    operator: &'static str,
    /// "training" | "search" | "user" — 템플릿이 i18n 라벨로 변환.
    category: &'static str,
    /// robots 토큰 전용(실제 UA 없음)이라 강제 차단이 무의미함을 화면에 표시.
    robots_only: bool,
    blocked: bool,
}

pub async fn geo_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
) -> Result<Response> {
    let policy = geo::BotPolicy::from_json(&setting_value(&state, "geo_bot_blocked", "[]").await?);
    let rows: Vec<BotRow> = geo::CATALOG
        .iter()
        .map(|b| BotRow {
            name: b.name,
            operator: b.operator,
            category: b.category.as_str(),
            robots_only: b.ua_match.is_none(),
            blocked: policy.is_blocked(b.name),
        })
        .collect();
    // 저장된 정책 기준 robots.txt 미리보기(저장 후 갱신 — JS 없이 동작, D-053).
    let robots_preview = geo::render_robots(&policy, geo::DEFAULT_DISALLOW, &state.config.site_url);

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("bots", &rows);
    ctx.insert("robots_preview", &robots_preview);
    ctx.insert("geo_enforce", &(setting_value(&state, "geo_bot_enforce", "0").await? == "1"));
    ctx.insert("geo_llms_enabled", &(setting_value(&state, "geo_llms_enabled", "1").await? == "1"));
    ctx.insert("geo_llms_intro", &setting_value(&state, "geo_llms_intro", "").await?);
    ctx.insert("geo_llms_extra", &setting_value(&state, "geo_llms_extra", "").await?);
    ctx.insert("llms_url", &format!("{}/llms.txt", state.config.site_url));
    // sameAs(P2) — 저장은 JSON 배열, 편집은 줄 단위 텍스트
    let sameas: Vec<String> =
        serde_json::from_str(&setting_value(&state, "geo_org_sameas", "[]").await?).unwrap_or_default();
    ctx.insert("geo_sameas", &sameas.join("\n"));
    // 점검기(P3) — admin_assist 프리셋 배정이 있을 때만 폼 노출
    let audit_ready = crate::ai::resolve_preset(&state.pool, &state.config.app_secret, "admin_assist")
        .await
        .ok()
        .flatten()
        .is_some();
    ctx.insert("audit_ready", &audit_ready);
    Ok(render(&state, "admin/geo.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct BotsForm {
    /// 차단할 봇 이름들(체크박스 다중). 카탈로그 밖 이름은 `BotPolicy`가 필터.
    #[serde(default)]
    pub blocked: Vec<String>,
    #[serde(default)]
    pub enforce: Option<String>,
}

pub async fn geo_bots_update(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<BotsForm>,
) -> Result<Redirect> {
    let policy = geo::BotPolicy::from_names(form.blocked);
    upsert_setting(&state, "geo_bot_blocked", &policy.to_json()).await?;
    upsert_setting(&state, "geo_bot_enforce", if form.enforce.is_some() { "1" } else { "0" }).await?;
    // 강제 차단은 WAF 규칙 캐시(D-085)를 타므로 즉시 반영되도록 무효화.
    state.rules_cache.invalidate();
    Ok(Redirect::to("/admin/geo"))
}

#[derive(Deserialize)]
pub struct LlmsForm {
    #[serde(default)]
    pub enabled: Option<String>,
    #[serde(default)]
    pub intro: String,
    #[serde(default)]
    pub extra: String,
}

pub async fn geo_llms_update(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<LlmsForm>,
) -> Result<Redirect> {
    upsert_setting(&state, "geo_llms_enabled", if form.enabled.is_some() { "1" } else { "0" }).await?;
    upsert_setting(&state, "geo_llms_intro", form.intro.trim()).await?;
    upsert_setting(&state, "geo_llms_extra", form.extra.trim()).await?;
    Ok(Redirect::to("/admin/geo"))
}

#[derive(Deserialize)]
pub struct SameAsForm {
    /// 외부 프로필 URL — 한 줄에 하나.
    #[serde(default)]
    pub urls: String,
}

/// sameAs 저장 (P2) — http(s) URL만 수용해 JSON 배열로 저장(홈 Organization JSON-LD 주입용).
pub async fn geo_sameas_update(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<SameAsForm>,
) -> Result<Redirect> {
    let urls: Vec<&str> = form
        .urls
        .lines()
        .map(str::trim)
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .collect();
    upsert_setting(&state, "geo_org_sameas", &serde_json::to_string(&urls).unwrap_or_else(|_| "[]".into()))
        .await?;
    Ok(Redirect::to("/admin/geo"))
}

// ── GEO 점검기 (P3) ───────────────────────────────────────────
// 글 하나를 AI(admin_assist 프리셋)로 감사한다. 단일 페이지 감사는 /ai/assist와 동급
// 길이의 호출이라 **동기**로 처리한다(설계 문서의 잡 큐 안 대신 — D-064 assist와 동형,
// 잡 큐(D-109)는 책 전용 인프라라 범용화가 과설계).

/// 점검 프롬프트 조립(순수) — AI 인용 가능성 체크리스트를 언어 지시와 함께 만든다.
fn build_audit_prompt(title: &str, plain: &str, summary: &str, ui_lang: &str) -> (String, String) {
    let lang_name = match ui_lang {
        "en" => "English",
        "ja" => "日本語",
        _ => "한국어",
    };
    let sys = format!(
        "당신은 GEO(생성형 엔진 최적화) 감사자입니다. 웹 글이 AI 검색(ChatGPT·Perplexity 등)의 \
         답변에 인용되기 좋은 형태인지 평가합니다. 반드시 {lang_name}로만 답하세요."
    );
    let summary_note = if summary.trim().is_empty() { "(없음)" } else { summary };
    let user = format!(
        "다음 글을 GEO 관점에서 감사해줘. 항목별로 ✅/⚠️ 판정과 한 줄 근거, 마지막에 \
         구체적 개선 제안 3가지를 우선순위대로 제시해줘.\n\
         체크리스트: ①질문-답변 구조(핵심 질문에 초반에 답하는가) ②요약/TL;DR 존재 \
         ③명확한 소제목 구조 ④구체적 수치·사실·출처 인용 ⑤정보의 최신성 표시 \
         ⑥용어 정의와 자기완결성(맥락 없이 발췌해도 이해되는가)\n\n\
         [제목] {title}\n[요약] {summary_note}\n[본문]\n---\n{plain}"
    );
    (sys, user)
}

#[derive(Deserialize)]
pub struct AuditForm {
    pub post_id: i64,
}

/// POST /admin/geo/audit — 글 GEO 감사(JSON `{text}` 응답, 화면의 fetch JS가 표시).
pub async fn geo_audit(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Settings>,
    Form(form): Form<AuditForm>,
) -> Result<Response> {
    use axum::http::StatusCode;
    use axum::Json;
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let jerr = |code: StatusCode, key: &str| -> Response {
        (code, Json(serde_json::json!({ "error": crate::i18n::translate(&ui, key) }))).into_response()
    };

    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT title, content, summary FROM posts WHERE id = $1 AND NOT is_draft")
            .bind(form.post_id)
            .fetch_optional(&state.pool)
            .await?;
    let Some((title, content, summary)) = row else {
        return Ok(jerr(StatusCode::NOT_FOUND, "geo.audit_err_no_post"));
    };
    // D-149: 사용자 일일 예산은 writer 데코레이터가 호출 단위로 센다.
    let writer = crate::ai::resolve_writer_metered(
        &state.pool,
        &state.config.app_secret,
        "admin_assist",
        &state.http,
        state.config.ai_timeout(),
        user.id,
        state.config.ai_daily_limit,
    )
    .await
    .ok()
    .flatten();
    let Some(writer) = writer.filter(|w| w.is_enabled()) else {
        return Ok(jerr(StatusCode::SERVICE_UNAVAILABLE, "aj.err.no_model"));
    };
    // 태그 제거 본문(발췌 한도) — RSS 요약과 같은 방식(ammonia 전체 제거)
    let plain: String =
        ammonia::Builder::empty().clean(&content).to_string().chars().take(8000).collect();
    let (sys, prompt) = build_audit_prompt(&title, &plain, &summary, &ui);
    match writer.generate(&sys, &prompt, 2000).await {
        Ok(text) => Ok(Json(serde_json::json!({ "text": text })).into_response()),
        Err(e) if crate::ai::is_quota_exceeded(&e) => {
            Ok(jerr(StatusCode::TOO_MANY_REQUESTS, "aj.err.quota"))
        }
        Err(e) => {
            tracing::warn!("[geo] 감사 생성 실패(post {}): {e}", form.post_id);
            Ok(jerr(StatusCode::BAD_GATEWAY, "aj.err.gen_fail"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_prompt_includes_checklist_content_and_language() {
        let (sys, user) = build_audit_prompt("제목A", "본문 텍스트", "요약B", "en");
        assert!(sys.contains("English"), "UI 언어 지시 반영");
        assert!(user.contains("제목A") && user.contains("본문 텍스트") && user.contains("요약B"));
        assert!(user.contains("질문-답변 구조"), "체크리스트 포함");
    }

    #[test]
    fn audit_prompt_marks_missing_summary() {
        let (_, user) = build_audit_prompt("t", "c", "  ", "ko");
        assert!(user.contains("[요약] (없음)"), "빈 요약은 없음으로 표기");
    }
}
