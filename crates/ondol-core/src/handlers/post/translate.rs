//! 글 번역 화면 (D-290) — `/post/{id}/translate`.
//!
//! 원문(`posts`)은 기본 언어의 값이고, 다른 언어는 `post_translations` 에 한 줄씩 둔다.
//! 고칠 수 있는 사람은 **원문을 고칠 수 있는 사람과 같다**(글쓴이·게시판 관리자, [`owned_post`]).
//! 번역은 원문의 한 면이라 권한을 따로 두면 "원문은 못 고치는데 영어판은 고치는" 어색한
//! 경우가 생긴다.
//!
//! AI 초안(`/translate/ai`)은 저장하지 않고 칸만 채운다 — 사람이 읽고 저장해야 공개된다.

use axum::Json;
use serde_json::json;

use super::*;
use crate::handlers::localize::{all_post_texts, save_post_text, PostText};

#[derive(Deserialize)]
pub struct TranslateQuery {
    pub lang: Option<String>,
    pub saved: Option<String>,
}

#[derive(Deserialize)]
pub struct TranslateForm {
    pub lang: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Deserialize)]
pub struct TranslateAiForm {
    pub lang: String,
}

#[derive(Serialize)]
struct LangTab {
    code: String,
    name: String,
    done: bool,
    stale: bool,
}

/// 번역할 수 있는 언어 — 지원 언어 중 기본 언어를 뺀 것.
fn target_langs(state: &AppState) -> Vec<String> {
    crate::i18n::available()
        .into_iter()
        .filter(|l| *l != state.config.default_lang)
        .collect()
}

fn lang_name(ui: &str, code: &str) -> String {
    crate::i18n::translate(ui, &format!("st.lang_name.{code}"))
}

/// 제목·요약을 원문 칸과 같은 길이로 자른다 (글쓰기 폼의 maxlength 와 같다).
fn clip(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

/// GET /post/{id}/translate[?lang=en]
pub async fn translate_form(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(q): Query<TranslateQuery>,
) -> Result<Response> {
    let Some((post, board)) = owned_post(&state, &session, id).await? else {
        return Ok(Redirect::to(&format!("/post/{id}")).into_response());
    };
    let langs = target_langs(&state);
    let Some(first) = langs.first().cloned() else {
        return Ok(Redirect::to(&format!("/post/{id}")).into_response());
    };
    let tr_lang = q.lang.filter(|l| langs.contains(l)).unwrap_or(first);
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let all = all_post_texts(&state.pool, id).await?;
    let stale_of = |t: &PostText| crate::domain::localize::translation_is_stale(post.updated_at, t.updated_at);
    let tabs: Vec<LangTab> = langs
        .iter()
        .map(|code| LangTab {
            code: code.clone(),
            name: lang_name(&ui, code),
            done: all.contains_key(code),
            stale: all.get(code).map(stale_of).unwrap_or(false),
        })
        .collect();
    let current = all.get(&tr_lang).cloned();
    let stale = current.as_ref().map(stale_of).unwrap_or(false);

    let user = current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("board", &board);
    ctx.insert("post", &post);
    ctx.insert("tabs", &tabs);
    ctx.insert("tr_lang", &tr_lang);
    ctx.insert("tr_lang_name", &lang_name(&ui, &tr_lang));
    ctx.insert("source_lang_name", &lang_name(&ui, &state.config.default_lang));
    ctx.insert("tr", &current.unwrap_or_default());
    ctx.insert("stale", &stale);
    ctx.insert("saved", &q.saved.is_some());
    Ok(render(&state, "post_translate.html", &ctx)?.into_response())
}

/// POST /post/{id}/translate — 한 언어 저장. 세 칸을 모두 비우면 번역을 지운다.
pub async fn translate_save(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<TranslateForm>,
) -> Result<Response> {
    if owned_post(&state, &session, id).await?.is_none() {
        return Ok(Redirect::to(&format!("/post/{id}")).into_response());
    }
    if !target_langs(&state).contains(&form.lang) {
        return Ok(Redirect::to(&format!("/post/{id}/translate")).into_response());
    }
    // 본문은 원문과 같은 정화 정책을 지난다 (D-008) — 번역문도 화면에 그대로 나간다.
    let content = sanitize_html(&form.content);
    save_post_text(
        &state.pool,
        id,
        &form.lang,
        &clip(&form.title, 200),
        &clip(&form.summary, 300),
        &content,
    )
    .await?;
    Ok(Redirect::to(&format!("/post/{id}/translate?lang={}&saved=1", form.lang)).into_response())
}

fn json_err(code: axum::http::StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// 번역 지시문 (순수) — 출력은 `{title, summary, content}` JSON 하나.
fn build_translate_prompt(target: &str, title: &str, summary: &str, content: &str) -> (String, String) {
    let system = format!(
        "You are a professional translator for a company website. Translate the given post into {target}. \
         Keep every HTML tag, attribute, URL and line break exactly as in the source and translate only \
         the human-readable text. Keep product names, technology names and Latin-script brand names as they are. \
         Reply with one JSON object with the keys \"title\", \"summary\" and \"content\" and nothing else."
    );
    let user = json!({ "title": title, "summary": summary, "content": content }).to_string();
    (system, user)
}

/// 모델이 코드 펜스나 머리말을 붙여도 JSON 객체만 꺼낸다.
fn parse_translation(raw: &str) -> Option<(String, String, String)> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    let v: serde_json::Value = serde_json::from_str(raw.get(start..=end)?).ok()?;
    let field = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let (title, summary, content) = (field("title"), field("summary"), field("content"));
    if title.trim().is_empty() && content.trim().is_empty() {
        return None;
    }
    Some((title, summary, content))
}

/// POST /post/{id}/translate/ai — AI 초안 (저장하지 않는다). AI 보조(D-064)와 같은 규칙:
/// 관리자만, `admin_assist` 배정 모델, 사용자 일일 예산(D-149).
pub async fn translate_ai(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<TranslateAiForm>,
) -> Result<Response> {
    use axum::http::StatusCode;
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let Some((post, _)) = owned_post(&state, &session, id).await? else {
        return Ok(json_err(StatusCode::FORBIDDEN, &crate::i18n::translate(&ui, "aj.err.admin_only")));
    };
    let user = current_user(&state.db, &session).await?;
    let Some(user) = user.filter(|u| u.is_admin) else {
        return Ok(json_err(StatusCode::FORBIDDEN, &crate::i18n::translate(&ui, "aj.err.admin_only")));
    };
    if !target_langs(&state).contains(&form.lang) {
        return Ok(json_err(StatusCode::BAD_REQUEST, &crate::i18n::translate(&ui, "post.tr.bad_lang")));
    }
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
        return Ok(json_err(StatusCode::SERVICE_UNAVAILABLE, &crate::i18n::translate(&ui, "aj.err.no_model")));
    };
    // 지시는 영어로, 대상 언어 이름은 그 언어 자신의 표기로 — 모델이 가장 헷갈리지 않는 조합이다.
    let target = lang_name(&form.lang, &form.lang);
    let (system, prompt) = build_translate_prompt(&target, &post.title, &post.summary, &post.content);
    let schema = json!({
        "type": "object",
        "properties": {
            "title": { "type": "string" },
            "summary": { "type": "string" },
            "content": { "type": "string" }
        },
        "required": ["title", "summary", "content"]
    });
    // 번역은 원문 길이만큼 나온다 — 글자 수의 두 배를 토큰 상한으로 잡고 안전 범위로 묶는다.
    let budget = (post.content.chars().count() as u32).saturating_mul(2).clamp(1024, 8192);
    match writer.generate_json(&system, &prompt, budget, schema).await {
        Ok(raw) => match parse_translation(&raw) {
            Some((title, summary, content)) => Ok(Json(json!({
                "title": clip(&title, 200),
                "summary": clip(&summary, 300),
                "content": sanitize_html(&content),
            }))
            .into_response()),
            None => Ok(json_err(StatusCode::BAD_GATEWAY, &crate::i18n::translate(&ui, "post.tr.ai_failed"))),
        },
        Err(e) if crate::ai::is_quota_exceeded(&e) => {
            Ok(json_err(StatusCode::TOO_MANY_REQUESTS, &crate::i18n::translate(&ui, "aj.err.quota")))
        }
        Err(e) => {
            tracing::warn!("[post-translate] AI 번역 실패(post {id}): {e}");
            Ok(json_err(StatusCode::BAD_GATEWAY, &crate::i18n::translate(&ui, "post.tr.ai_failed")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{build_translate_prompt, clip, parse_translation};

    #[test]
    fn prompt_names_the_target_and_carries_the_source_as_json() {
        let (sys, user) = build_translate_prompt("English", "제목", "", "<p>본문</p>");
        assert!(sys.contains("English"));
        let v: serde_json::Value = serde_json::from_str(&user).unwrap();
        assert_eq!(v["content"], "<p>본문</p>");
    }

    #[test]
    fn model_chatter_around_the_json_is_ignored() {
        let raw = "Sure!\n```json\n{\"title\":\"Hello\",\"summary\":\"\",\"content\":\"<p>Hi</p>\"}\n```";
        let (t, s, c) = parse_translation(raw).unwrap();
        assert_eq!((t.as_str(), s.as_str(), c.as_str()), ("Hello", "", "<p>Hi</p>"));
    }

    #[test]
    fn empty_or_broken_answers_are_failures() {
        assert!(parse_translation("no json here").is_none());
        assert!(parse_translation("{\"title\":\"\",\"content\":\"\"}").is_none());
    }

    #[test]
    fn titles_are_clipped_by_characters_not_bytes() {
        assert_eq!(clip("  가나다라  ", 2), "가나");
    }
}
