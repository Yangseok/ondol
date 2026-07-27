//! AI 글쓰기 보조 위젯 API (D-064 Step 0) — /ai/assist. 긴 입력은 2단계 reduce.

use super::*;

#[derive(Deserialize)]
pub struct AssistForm {
    /// prompt | summarize | synthesize | draft | expand | proofread | title
    pub task: String,
    /// 대상 텍스트(원문/요약 묶음 등)
    #[serde(default)]
    pub context: String,
    /// 추가 지시(제목/관점/말투 등)
    #[serde(default)]
    pub instruction: String,
    /// 말투 프리셋: ""(기본) | formal | friendly | concise | blog
    #[serde(default)]
    pub tone: String,
    /// 길이 프리셋: ""(기본) | short | medium | long
    #[serde(default)]
    pub length: String,
    /// 커스텀 생성 토큰 상한. 있으면 길이 프리셋보다 우선(안전 범위로 clamp).
    /// compose 작성기의 "커스텀" 길이에서 지정한다.
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

/// 말투/길이 프리셋 → 한국어 스타일 지시 문구.
fn style_hint(tone: &str, length: &str) -> String {
    let mut parts = Vec::new();
    match tone {
        "formal" => parts.push("격식 있는 공지/안내 말투로"),
        "friendly" => parts.push("친근하고 대화하듯"),
        "concise" => parts.push("군더더기 없이 간결하게"),
        "blog" => parts.push("읽기 쉬운 블로그체로"),
        _ => {}
    }
    match length {
        "short" => parts.push("짧게(2~3문장)"),
        "medium" => parts.push("적당한 분량으로"),
        "long" => parts.push("충분히 자세하게"),
        _ => {}
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" {} 작성해줘.", parts.join(", "))
    }
}

/// 길이 프리셋 → 생성 토큰 상한. 기본도 넉넉히 줘 긴 글이 중간에 잘리는 것을 막는다.
/// (이전엔 호출부에 1200으로 하드코딩돼 "길게"를 골라도 잘렸다.)
fn max_tokens_for(length: &str) -> u32 {
    match length {
        "short" => 800,
        "long" => 4096,
        _ => 2000, // ""(기본) · medium
    }
}

/// 이 요청의 실효 생성 토큰 상한. 커스텀 값이 있으면 안전 범위로 clamp, 없으면 길이 프리셋.
fn effective_max_tokens(form: &AssistForm) -> u32 {
    match form.max_tokens {
        Some(n) => n.clamp(MIN_MAX_TOKENS, MAX_MAX_TOKENS),
        None => max_tokens_for(&form.length),
    }
}

/// 작업 유형 → (시스템 지시, 사용자 프롬프트). 한국어 글쓰기 보조.
fn build_prompt(f: &AssistForm) -> (String, String) {
    let ctx = f.context.trim();
    let ins = f.instruction.trim();
    let style = style_hint(&f.tone, &f.length);
    let extra = format!(
        "{}{}",
        if ins.is_empty() { String::new() } else { format!(" 추가 지시: {ins}.") },
        style
    );
    let sys = "당신은 한국어 글쓰기를 돕는 보조자입니다. 사실에 근거해 자연스럽고 간결하게 쓰고, \
               결과 텍스트만 출력하세요(머리말/사족 금지)."
        .to_string();
    let user = match f.task.as_str() {
        // 자유 프롬프트(레이어 팝업): instruction이 사용자의 요청. context는 선택적 참고 본문.
        "prompt" => {
            if ctx.is_empty() {
                format!("{ins}{style}")
            } else {
                format!("{ins}{style}\n\n[참고할 현재 본문]\n---\n{ctx}")
            }
        }
        "summarize" => format!("다음 글을 핵심만 간결히 요약해줘.{extra}\n\n---\n{ctx}"),
        "synthesize" => format!(
            "다음은 여러 글(원문 또는 요약)이야. 핵심 내용을 빠짐없이 살려 하나의 일관된 글로 작성해줘.{extra}\n\n---\n{ctx}"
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
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let Some(user) = current_user(&state.db, &session).await? else {
        return Ok(err(StatusCode::UNAUTHORIZED, &crate::i18n::translate(&ui, "common.login_required")));
    };
    if !user.is_admin {
        return Ok(err(StatusCode::FORBIDDEN, &crate::i18n::translate(&ui, "aj.err.admin_only")));
    }
    if form.context.trim().is_empty() && form.instruction.trim().is_empty() {
        return Ok(err(StatusCode::BAD_REQUEST, &crate::i18n::translate(&ui, "aj.err.empty_input")));
    }
    // 묶기 입력이 한 번에 넣기엔 크면 2단계 reduce(그룹 중간합성 → 최종합성)로 토큰 한도 흡수.
    let long_synthesis = form.task == "synthesize" && form.context.chars().count() > 6000;
    let groups = long_synthesis.then(|| synthesis_groups(&form.context));
    // 크기 거절은 **모델 설정과 무관**하다 — 모델을 찾기도 전에 답하는 편이 정직하고,
    // 배정이 없을 때 "AI 미설정(503)"으로 뭉뚱그려지지도 않는다 (D-156).
    if let Some(g) = &groups {
        if g.len() > MAX_SYNTHESIS_GROUPS {
            return Ok(err(
                StatusCode::PAYLOAD_TOO_LARGE,
                &crate::i18n::translate(&ui, "aj.err.too_long")
                    .replace("{max}", &MAX_SYNTHESIS_GROUPS.to_string()),
            ));
        }
    }
    // D-071: 관리자 보조는 'admin_assist' 배정 프리셋 사용 — 배정 없으면 비활성(.env 폴백은 폐지됨).
    // D-149: 예산은 writer 에 붙는다 — `synthesize_long`은 LLM 을 N회 부르는데
    // 핸들러 앞단에서 한 번만 세면 실제 비용과 카운트가 어긋난다.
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
        return Ok(err(
            StatusCode::SERVICE_UNAVAILABLE,
            &crate::i18n::translate(&ui, "aj.err.no_model"),
        ));
    };
    let result = if let Some(groups) = groups {
        synthesize_long(&writer, &form, groups).await
    } else {
        let (system, prompt) = build_prompt(&form);
        writer.generate(&system, &prompt, effective_max_tokens(&form)).await
    };
    match result {
        Ok(text) => Ok(Json(json!({ "text": text })).into_response()),
        // 예산 소진은 모델 장애가 아니다 — 429로 구분해야 사용자가 "내일 다시"를 안다 (D-149).
        Err(e) if crate::ai::is_quota_exceeded(&e) => {
            Ok(err(StatusCode::TOO_MANY_REQUESTS, &crate::i18n::translate(&ui, "aj.err.quota")))
        }
        // 입력이 너무 커서 시작조차 하지 않은 경우 (D-156) — 사용자가 나눠 넣으면 된다.
        Err(e) if e.downcast_ref::<SynthesisTooLarge>().is_some() => Ok(err(
            StatusCode::PAYLOAD_TOO_LARGE,
            &crate::i18n::translate(&ui, "aj.err.too_long")
                .replace("{max}", &MAX_SYNTHESIS_GROUPS.to_string()),
        )),
        Err(e) => {
            tracing::warn!("[ai] 생성 실패(user {}): {e}", user.id);
            Ok(err(StatusCode::BAD_GATEWAY, &crate::i18n::translate(&ui, "aj.err.gen_fail")))
        }
    }
}

/// 2단계 reduce: 요약 블록([1]...[2]...)을 글자수 예산으로 그룹핑 → 그룹별 중간 합성 →
/// 그 결과들을 최종 합성. 입력이 토큰 한도를 넘어도 안정적으로 묶는다.
///
/// 호출 수는 **그룹 수 + 1** 이다. 예산은 호출 단위로 차감되므로(D-149) 과금은 이미 정확하지만,
/// 그룹 수 자체에 상한이 없으면 대용량 붙여넣기 한 번이 수천 회 호출로 번져 **일일 한도를
/// 통째로 태우고 프로세스를 몇 시간 점유**한다(본문 한도가 기본 40MB). 실수 한 번의 대가가
/// 지나치게 크므로, 상한을 넘으면 **아예 시작하지 않고** 안내한다 — 앞부분만 조용히 묶어
/// 돌려주면 사용자는 나머지가 사라진 줄 모른다 (D-156).
const MAX_SYNTHESIS_GROUPS: usize = 20;

/// 묶기 입력이 상한을 넘었다 — 모델 장애와 구분해 안내하기 위한 타입 (D-156).
#[derive(Debug)]
pub struct SynthesisTooLarge {
    pub groups: usize,
    pub max: usize,
}

impl std::fmt::Display for SynthesisTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "묶기 입력이 너무 큽니다({}그룹 > 상한 {})", self.groups, self.max)
    }
}

impl std::error::Error for SynthesisTooLarge {}

/// 묶기 입력을 글자수 예산 단위 그룹으로 나눈다 — 순수 함수(D-035).
/// 호출 수 = 그룹 수 + 1 이므로, 이 개수가 곧 비용이자 소요 시간이다.
fn synthesis_groups(context: &str) -> Vec<String> {
    const BUDGET: usize = 5000;
    let blocks: Vec<&str> = context.split("\n\n").map(str::trim).filter(|b| !b.is_empty()).collect();
    let mut groups: Vec<String> = Vec::new();
    let mut cur = String::new();
    for b in blocks {
        if !cur.is_empty() && cur.chars().count() + b.chars().count() > BUDGET {
            groups.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
        }
        cur.push_str(b);
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    groups
}

async fn synthesize_long(
    writer: &std::sync::Arc<dyn crate::ai::AiWriter>,
    form: &AssistForm,
    groups: Vec<String>,
) -> anyhow::Result<String> {
    let (system, _) = build_prompt(form);
    // 그룹별 중간 합성 — 원문이 들어올 수 있어 핵심 보존을 명시하고 토큰도 넉넉히.
    let mut partials = Vec::new();
    for g in &groups {
        let p = format!("다음 내용들을 핵심을 빠짐없이 살려 하나의 단락으로 묶어줘.\n\n---\n{g}");
        partials.push(writer.generate(&system, &p, 1500).await?);
    }
    // 최종 합성(프리셋/지시 반영) — 길이 프리셋으로 토큰 상한을 결정해 긴 글 잘림 방지.
    let joined = partials.join("\n\n");
    let final_form = AssistForm {
        task: "synthesize".into(),
        context: joined,
        instruction: form.instruction.clone(),
        tone: form.tone.clone(),
        length: form.length.clone(),
        max_tokens: form.max_tokens,
    };
    let (sys2, prompt2) = build_prompt(&final_form);
    writer.generate(&sys2, &prompt2, effective_max_tokens(form)).await
}

// ── 묶음 작성기 /admin/compose (D-064 Step 1) ──────────────────────
// 여러 소스의 원문을 그대로 묶어 합성(reduce, JS가 /ai/assist synthesize 호출, 휘발성) →
// 결과를 임시저장 초안으로 만들어 편집 페이지로 보낸다(검토 후 발행).
// 원문이 길면 소스별 요약(map)은 선택 — 요약칸을 채운 소스만 요약이 쓰인다.
// 입력이 토큰 한도를 넘으면 synthesize_long이 2단계 reduce로 흡수한다.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesis_groups_split_by_budget_and_drop_blanks() {
        // 호출 수 = 그룹 수 + 1 이므로, 이 계산이 곧 비용이자 소요 시간이다 (D-156).
        let one = "a".repeat(100);
        assert_eq!(synthesis_groups(&one).len(), 1);
        // 5,000자 예산 — 4,000자 블록 두 개는 서로 다른 그룹으로 나뉜다.
        let two = format!("{}\n\n{}", "a".repeat(4000), "b".repeat(4000));
        assert_eq!(synthesis_groups(&two).len(), 2);
        // 빈 블록·공백만 있는 블록은 호출을 만들지 않는다.
        assert!(synthesis_groups("\n\n   \n\n").is_empty());
    }

    fn form(task: &str, context: &str, instruction: &str) -> AssistForm {
        AssistForm {
            task: task.into(),
            context: context.into(),
            instruction: instruction.into(),
            tone: String::new(),
            length: String::new(),
            max_tokens: None,
        }
    }

    #[test]
    fn prompt_without_context_uses_instruction_only() {
        let (sys, user) = build_prompt(&form("prompt", "", "니콘 ZR 카메라 설명 150자"));
        assert!(sys.contains("한국어 글쓰기"), "시스템 지시 유지");
        assert_eq!(user, "니콘 ZR 카메라 설명 150자", "참고 본문 없으면 지시 그대로");
        assert!(!user.contains("참고할 현재 본문"), "참고 블록 미포함");
    }

    #[test]
    fn prompt_with_context_appends_reference_block() {
        let (_, user) = build_prompt(&form("prompt", "기존 본문입니다.", "더 친근하게 고쳐줘"));
        assert!(user.starts_with("더 친근하게 고쳐줘"), "지시가 앞에");
        assert!(user.contains("[참고할 현재 본문]"), "참고 블록 헤더 포함");
        assert!(user.contains("기존 본문입니다."), "참고 본문 포함");
    }

    #[test]
    fn prompt_applies_style_hint() {
        let mut f = form("prompt", "", "공지 작성");
        f.length = "short".into();
        let (_, user) = build_prompt(&f);
        assert!(user.contains("짧게"), "길이 프리셋이 프롬프트에 반영");
    }

    #[test]
    fn max_tokens_scales_with_length() {
        // 길게 > 기본 > 짧게. 기본도 넉넉(중간 잘림 방지)해야 한다.
        assert!(max_tokens_for("long") > max_tokens_for(""));
        assert!(max_tokens_for("") > max_tokens_for("short"));
        assert!(max_tokens_for("") >= 1500, "기본 토큰 상한이 충분히 커야 함");
        assert_eq!(max_tokens_for("medium"), max_tokens_for(""), "medium은 기본과 동일");
    }

    #[test]
    fn custom_max_tokens_overrides_preset_and_clamps() {
        let mut f = form("synthesize", "x", "");
        f.length = "short".into(); // 프리셋은 800이지만
        f.max_tokens = Some(6000); // 커스텀이 우선
        assert_eq!(effective_max_tokens(&f), 6000);
        f.max_tokens = Some(999_999); // 상한 clamp
        assert_eq!(effective_max_tokens(&f), MAX_MAX_TOKENS);
        f.max_tokens = Some(1); // 하한 clamp
        assert_eq!(effective_max_tokens(&f), MIN_MAX_TOKENS);
        f.max_tokens = None; // 없으면 프리셋
        assert_eq!(effective_max_tokens(&f), max_tokens_for("short"));
    }

    #[test]
    fn synthesize_prompt_mentions_original_text() {
        // 묶기는 요약 전용이 아니라 원문도 묶을 수 있어야 한다.
        let (_, user) = build_prompt(&form("synthesize", "[1] 원문A\n\n[2] 원문B", ""));
        assert!(user.contains("원문 또는 요약"), "원문 묶기를 허용하는 문구");
        assert!(!user.contains("요약 모음"), "요약 전용 문구 제거됨");
    }
}
