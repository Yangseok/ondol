use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::auth::CurrentUser;
use crate::entities::{
    site_settings,
    users,
};
use crate::error::Result;
use crate::AppState;
use crate::handlers::{page_context, render};
use super::{upsert_setting, installed_themes};
use crate::handlers::guard::{caps, RequireCap};

#[derive(Deserialize)]
pub struct MailForm {
    /// "1"이면 전체 회원에게. 비어 있으면 아래 ids로 선택 발송.
    #[serde(default)]
    pub all: Option<String>,
    /// 선택 발송 시 받는 회원 id들(체크박스 다중 선택).
    #[serde(default)]
    pub ids: Vec<i64>,
    pub subject: String,
    pub body: String,
}

#[derive(Deserialize)]
pub struct SettingsForm {
    pub theme: String,
    /// 렌더 모드 (D-066 P3): classic(서버 렌더) | headless(외부 Next/Vue가 API로 렌더)
    #[serde(default)]
    pub render_mode: String,
    #[serde(default)]
    pub site_name: String,
    #[serde(default)]
    pub site_description: String,
    #[serde(default)]
    pub footer_text: String,
    // 운영/스팸 방어 (D-021)
    #[serde(default)]
    pub write_interval_sec: String,
    /// 캡차 프로바이더 (D-091): arithmetic | image | turnstile
    #[serde(default)]
    pub captcha_provider: String,
    #[serde(default)]
    pub banned_words: String,
    #[serde(default)]
    pub banned_ips: String,
    #[serde(default)]
    pub admin_ips: String,
    /// 이메일 인증 가입 (D-022)
    #[serde(default)]
    pub require_email_verification: Option<String>,
    /// 휴면/탈퇴 유예 (D-023)
    #[serde(default)]
    pub dormant_days: String,
    #[serde(default)]
    pub withdraw_grace_days: String,
    /// 상점 (D-032/D-033)
    #[serde(default)]
    pub shop_bank_account: String,
    #[serde(default)]
    pub shop_point_rate: String,
    #[serde(default)]
    pub shop_ship_fee: String,
    #[serde(default)]
    pub shop_free_ship_threshold: String,
    /// 검색엔진 사이트 인증 (D-041)
    #[serde(default)]
    pub google_site_verification: String,
    #[serde(default)]
    pub naver_site_verification: String,
    /// 위키 접근제어 (D-047)
    #[serde(default)]
    pub wiki_create_level: String,
    #[serde(default)]
    pub wiki_edit_level: String,
    #[serde(default)]
    pub wiki_require_approval: Option<String>,
    /// SNS 마케팅 발행 승인 게이트 (D-259)
    #[serde(default)]
    pub social_require_approval: Option<String>,
    /// 채팅 공개 채널 생성 레벨 (§16-2, D-201 잔여)
    #[serde(default)]
    pub chat_channel_min_level: String,
    /// 채팅 메시지 보존 정책 (§11-6, D-205)
    #[serde(default)]
    pub chat_retention_days: String,
    #[serde(default)]
    pub chat_retention_mode: String,
    /// 자동 등업 (D-058)
    #[serde(default)]
    pub promotion_allow_demote: Option<String>,
    #[serde(default)]
    pub promotion_bonus_point: String,
    /// 상단 공지 바 (D-063)
    #[serde(default)]
    pub announce_text: String,
    #[serde(default)]
    pub announce_link: String,
}

pub async fn mail_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Mail>) -> Result<Response> {
    mail_page(&state, &session, user, "", "").await
}

async fn mail_page(state: &AppState, session: &Session, user: CurrentUser, error: &str, message: &str) -> Result<Response> {
    let members = users::Entity::find()
        .filter(users::Column::Email.ne(""))
        .order_by_asc(users::Column::Id)
        .all(&state.db)
        .await?;
    // 발송 큐 현황 (D-027)
    #[derive(Serialize, sqlx::FromRow)]
    struct QueueStat {
        status: String,
        cnt: i64,
    }
    let stats = sqlx::query_as::<_, QueueStat>(
        "SELECT status, COUNT(*) AS cnt FROM mail_queue GROUP BY status",
    )
    .fetch_all(&state.pool)
    .await?;
    let stat_of = |s: &str| stats.iter().find(|r| r.status == s).map(|r| r.cnt).unwrap_or(0);
    let mut ctx = page_context(state, session, &Some(user)).await?;
    ctx.insert("queue_pending", &stat_of("pending"));
    ctx.insert("queue_sent", &stat_of("sent"));
    ctx.insert("queue_failed", &stat_of("failed"));
    ctx.insert("members", &members);
    ctx.insert("smtp_configured", &state.mailer.is_enabled());
    if !error.is_empty() {
        ctx.insert("error", error);
    }
    if !message.is_empty() {
        ctx.insert("message", message);
    }
    Ok(render(state, "admin/mail.html", &ctx)?.into_response())
}

pub async fn mail_send(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Mail>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<MailForm>,
) -> Result<Response> {
    if !state.mailer.is_enabled() {
        return mail_page(&state, &session, user, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "adm.err.mail_smtp"), "").await;
    }
    if form.subject.trim().is_empty() || form.body.trim().is_empty() {
        return mail_page(&state, &session, user, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "adm.err.mail_empty"), "").await;
    }

    // 전체 발송이거나(all=1), 선택한 회원(ids)에게. 이메일 미등록자는 제외.
    let recipients: Vec<users::Model> = if form.all.is_some() {
        users::Entity::find()
            .filter(users::Column::Email.ne(""))
            .all(&state.db)
            .await?
    } else if !form.ids.is_empty() {
        users::Entity::find()
            .filter(users::Column::Id.is_in(form.ids.clone()))
            .filter(users::Column::Email.ne(""))
            .all(&state.db)
            .await?
    } else {
        vec![]
    };
    if recipients.is_empty() {
        return mail_page(&state, &session, user, &crate::i18n::translate(&crate::handlers::ui_lang(&state, &session).await, "adm.err.mail_recipients"), "").await;
    }

    // 동기 발송 대신 큐 적재 (D-027): 백그라운드 워커가 60초 주기로 배치 발송한다
    for m in &recipients {
        sqlx::query("INSERT INTO mail_queue (to_email, subject, body) VALUES ($1, $2, $3)")
            .bind(&m.email)
            .bind(form.subject.trim())
            .bind(form.body.trim())
            .execute(&state.pool)
            .await?;
    }
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let msg = crate::i18n::translate(&ui, "adm.msg.mail_queued").replace("{n}", &recipients.len().to_string());
    mail_page(&state, &session, user, "", &msg).await
}

// ----- 메일 템플릿 관리 (시나리오별 제목/본문 — 발송 시 {{변수}} 치환) -----

#[derive(Serialize, sqlx::FromRow)]
struct MailTemplateView {
    scenario: String,
    label: String,
    subject: String,
    body: String,
}

#[derive(Deserialize, Default)]
pub struct MailTemplateQuery {
    /// 편집 대상 언어 (D-151). 빈 값 = 모든 언어 공통 행.
    #[serde(default)]
    pub tpl_lang: Option<String>,
}

/// 편집 대상 언어를 정규화한다 — 카탈로그에 있는 언어이거나 ""(공통)만 허용.
/// 임의 문자열을 그대로 쓰면 아무도 읽지 않는 유령 행이 쌓인다.
fn tpl_lang_of(q: &MailTemplateQuery) -> String {
    match q.tpl_lang.as_deref() {
        Some(l) if crate::i18n::available().iter().any(|a| a == l) => l.to_string(),
        _ => String::new(),
    }
}

/// GET /admin/mail/templates[?tpl_lang=ko] — 시나리오별 템플릿 편집 화면.
///
/// 언어 탭 하나에 시나리오 3개. "모든 언어 공통"(빈 값)을 채우면 언어별 행보다 낮은
/// 우선순위로 전 언어에 쓰이고, 비워 두면 코드 기본값(i18n 카탈로그)이 나간다 (D-151).
pub async fn mail_templates_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Mail>,
    axum::extract::Query(q): axum::extract::Query<MailTemplateQuery>,
) -> Result<Response> {
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let tpl_lang = tpl_lang_of(&q);
    let mut templates = Vec::new();
    for (scenario, label) in crate::mail::MAIL_SCENARIOS {
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT subject, body FROM mail_templates WHERE scenario = $1 AND lang = $2",
        )
        .bind(scenario)
        .bind(&tpl_lang)
        .fetch_optional(&state.pool)
        .await?;
        let (subject, body) = row.unwrap_or_default();
        let _ = label; // 표시명은 카탈로그(D-093) — 상수 라벨은 폴백 참고용
        templates.push(MailTemplateView {
            scenario: scenario.to_string(),
            label: crate::i18n::translate(&ui, &format!("mail.scenario.{scenario}")),
            subject,
            body,
        });
    }
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("templates", &templates);
    ctx.insert("tpl_lang", &tpl_lang);
    ctx.insert("tpl_langs", &crate::i18n::available());
    if let Some(saved) = session.remove::<String>("tpl_saved").await? {
        ctx.insert("message", &saved);
    }
    if let Some(err) = session.remove::<String>("tpl_error").await? {
        ctx.insert("error", &err);
    }
    Ok(render(&state, "admin/mail_templates.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct MailTemplateForm {
    pub subject: String,
    pub body: String,
    /// 저장 대상 언어 (D-151). 빈 값 = 모든 언어 공통.
    #[serde(default)]
    pub tpl_lang: Option<String>,
}

/// POST /admin/mail/templates/{scenario} — 템플릿 저장(upsert). 알려진 시나리오만 허용.
/// 제목·본문을 **둘 다 비우면 그 언어 행을 지운다** — 커스텀을 걷어 코드 기본값으로 되돌리는 길.
/// 한쪽만 채운 저장은 반쪽 템플릿이 되므로 받지 않는다. 예전에는 아무것도 하지 않고도
/// "저장했습니다"를 띄워, 관리자가 반영된 줄 알고 화면을 떠났다 (D-165 후속).
pub async fn mail_template_save(
    State(state): State<AppState>,
    session: Session,
    _: RequireCap<caps::Mail>,
    axum::extract::Path(scenario): axum::extract::Path<String>,
    Form(form): Form<MailTemplateForm>,
) -> Result<Redirect> {
    let known = crate::mail::MAIL_SCENARIOS.iter().any(|(s, _)| *s == scenario);
    let lang = tpl_lang_of(&MailTemplateQuery { tpl_lang: form.tpl_lang.clone() });
    if known {
        let ui = crate::handlers::ui_lang(&state, &session).await;
        let (has_subject, has_body) =
            (!form.subject.trim().is_empty(), !form.body.trim().is_empty());
        match (has_subject, has_body) {
            (false, false) => {
                sqlx::query("DELETE FROM mail_templates WHERE scenario = $1 AND lang = $2")
                    .bind(&scenario)
                    .bind(&lang)
                    .execute(&state.pool)
                    .await?;
                session
                    .insert("tpl_saved", crate::i18n::translate(&ui, "adm.msg.tpl_saved"))
                    .await?;
            }
            (true, true) => {
                sqlx::query(
                    "INSERT INTO mail_templates (scenario, lang, subject, body, updated_at)
                     VALUES ($1, $2, $3, $4, now())
                     ON CONFLICT (scenario, lang)
                     DO UPDATE SET subject = EXCLUDED.subject, body = EXCLUDED.body, updated_at = now()",
                )
                .bind(&scenario)
                .bind(&lang)
                .bind(form.subject.trim())
                .bind(&form.body)
                .execute(&state.pool)
                .await?;
                session
                    .insert("tpl_saved", crate::i18n::translate(&ui, "adm.msg.tpl_saved"))
                    .await?;
            }
            // 한쪽만 채워진 저장은 반영되지 않는다 — 성공으로 위장하지 않고 그렇게 말한다.
            _ => {
                session
                    .insert("tpl_error", crate::i18n::translate(&ui, "adm.msg.tpl_need_both"))
                    .await?;
            }
        }
    }
    Ok(Redirect::to(&format!("/admin/mail/templates?tpl_lang={lang}")))
}

// ----- 사이트 설정 (테마) -----

pub async fn settings_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Settings>) -> Result<Response> {
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    // 설치된 테마 패키지 (id, 표시이름) — 내장 색상 테마도 패키지로 이관됨 (D-066)
    ctx.insert("themes", &installed_themes(&state).await);
    ctx.insert("render_mode", &crate::handlers::setting_value(&state, "render_mode", "classic").await?);
    ctx.insert("op_interval", &crate::handlers::setting_value(&state, "write_interval_sec", "30").await?);
    // 캡차 프로바이더 (D-091) — turnstile은 .env 키가 둘 다 있을 때만 선택지에 노출
    ctx.insert("op_captcha_provider", &crate::security::captcha_provider(&state).await);
    ctx.insert("turnstile_available", &state.config.turnstile_enabled());
    ctx.insert("op_banned_words", &crate::handlers::setting_value(&state, "banned_words", "").await?);
    ctx.insert("op_banned_ips", &crate::handlers::setting_value(&state, "banned_ips", "").await?);
    ctx.insert("op_admin_ips", &crate::handlers::setting_value(&state, "admin_ips", "").await?);
    ctx.insert("op_email_verify", &(crate::handlers::setting_value(&state, "require_email_verification", "0").await? == "1"));
    ctx.insert("op_dormant_days", &crate::handlers::setting_value(&state, "dormant_days", "365").await?);
    ctx.insert("op_grace_days", &crate::handlers::setting_value(&state, "withdraw_grace_days", "7").await?);
    ctx.insert("op_shop_bank", &crate::handlers::setting_value(&state, "shop_bank_account", "").await?);
    ctx.insert("op_shop_point_rate", &crate::handlers::setting_value(&state, "shop_point_rate", "1").await?);
    ctx.insert("op_shop_ship_fee", &crate::handlers::setting_value(&state, "shop_ship_fee", "0").await?);
    ctx.insert("op_shop_free_ship", &crate::handlers::setting_value(&state, "shop_free_ship_threshold", "0").await?);
    ctx.insert("op_google_verify", &crate::handlers::setting_value(&state, "google_site_verification", "").await?);
    ctx.insert("op_naver_verify", &crate::handlers::setting_value(&state, "naver_site_verification", "").await?);
    // 위키 권한 (D-047) — 등급 드롭다운(D-046)
    ctx.insert("tiers", &crate::permissions::TIERS);
    ctx.insert("op_wiki_create_level", &crate::handlers::setting_value(&state, "wiki_create_level", "5").await?.parse::<i64>().unwrap_or(5));
    ctx.insert("op_wiki_edit_level", &crate::handlers::setting_value(&state, "wiki_edit_level", "2").await?.parse::<i64>().unwrap_or(2));
    ctx.insert("op_wiki_approval", &(crate::handlers::setting_value(&state, "wiki_require_approval", "0").await? == "1"));
    ctx.insert("op_social_approval", &(crate::handlers::setting_value(&state, "social_require_approval", "0").await? == "1"));
    // 채팅 공개 채널 생성 레벨 (§16-2, D-201 잔여)
    ctx.insert("op_chat_channel_min_level", &crate::handlers::setting_value(&state, "chat_channel_min_level", "1").await?.parse::<i64>().unwrap_or(1));
    // 채팅 메시지 보존 정책 (§11-6, D-205)
    ctx.insert("op_chat_retention_days", &crate::handlers::setting_value(&state, "chat_retention_days", "0").await?.parse::<i64>().unwrap_or(0));
    ctx.insert("op_chat_retention_mode", &crate::handlers::setting_value(&state, "chat_retention_mode", "anonymize").await?);
    // 자동 등업 (D-058)
    ctx.insert("op_promo_demote", &(crate::handlers::setting_value(&state, "promotion_allow_demote", "0").await? == "1"));
    ctx.insert("op_promo_bonus", &crate::handlers::setting_value(&state, "promotion_bonus_point", "0").await?);
    // 상단 공지 바 (D-063)
    ctx.insert("op_announce_text", &crate::handlers::setting_value(&state, "announce_text", "").await?);
    ctx.insert("op_announce_link", &crate::handlers::setting_value(&state, "announce_link", "").await?);
    Ok(render(&state, "admin/settings.html", &ctx)?.into_response())
}

pub async fn settings_update(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    Form(form): Form<SettingsForm>,
) -> Result<Redirect> {
    async fn upsert(state: &AppState, key: &str, value: &str) -> Result<()> {
        match site_settings::Entity::find_by_id(key.to_string()).one(&state.db).await? {
            Some(row) => {
                let mut am: site_settings::ActiveModel = row.into();
                am.value = Set(value.to_string());
                am.update(&state.db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set(key.to_string()),
                    value: Set(value.to_string()),
                }
                .insert(&state.db)
                .await?;
            }
        }
        Ok(())
    }

    // 내장 테마(색상) 또는 설치된 테마 패키지만 활성화 허용 (D-066).
    // 패키지 테마의 레이아웃 오버레이는 기동 시 적용되므로 활성 변경 후 재시작 필요(P2에서 핫스왑).
    let theme_ok = form.theme == "default"
        || installed_themes(&state).await.iter().any(|(id, _)| id == &form.theme);
    if theme_ok {
        upsert(&state, "theme", &form.theme).await?;
    }
    // 렌더 모드 (D-066 P3) — classic | headless
    let render_mode = if form.render_mode == "headless" { "headless" } else { "classic" };
    upsert(&state, "render_mode", render_mode).await?;
    let site_name = form.site_name.trim();
    if !site_name.is_empty() {
        upsert(&state, "site_name", site_name).await?;
    }
    upsert(&state, "site_description", form.site_description.trim()).await?;
    upsert(&state, "footer_text", form.footer_text.trim()).await?;
    // 운영/스팸 방어 (D-021)
    let interval = form.write_interval_sec.trim().parse::<i64>().unwrap_or(30).max(0);
    upsert(&state, "write_interval_sec", &interval.to_string()).await?;
    // 캡차 프로바이더 (D-091) — 화이트리스트 정규화(키 없는 turnstile은 arithmetic으로)
    upsert(
        &state,
        "captcha_provider",
        crate::security::normalize_provider(&form.captcha_provider, state.config.turnstile_enabled()),
    )
    .await?;
    upsert(&state, "banned_words", form.banned_words.trim()).await?;
    upsert(&state, "banned_ips", form.banned_ips.trim()).await?;
    upsert(&state, "admin_ips", form.admin_ips.trim()).await?;
    upsert(
        &state,
        "require_email_verification",
        if form.require_email_verification.is_some() { "1" } else { "0" },
    )
    .await?;
    let dormant = form.dormant_days.trim().parse::<i64>().unwrap_or(365).max(0);
    upsert(&state, "dormant_days", &dormant.to_string()).await?;
    let grace = form.withdraw_grace_days.trim().parse::<i64>().unwrap_or(7).max(0);
    upsert(&state, "withdraw_grace_days", &grace.to_string()).await?;
    // 상점 (D-032)
    upsert(&state, "shop_bank_account", form.shop_bank_account.trim()).await?;
    let rate = form.shop_point_rate.trim().parse::<i64>().unwrap_or(1).clamp(0, 100);
    upsert(&state, "shop_point_rate", &rate.to_string()).await?;
    let fee = form.shop_ship_fee.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert(&state, "shop_ship_fee", &fee.to_string()).await?;
    let free = form.shop_free_ship_threshold.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert(&state, "shop_free_ship_threshold", &free.to_string()).await?;
    // 검색엔진 사이트 인증 (D-041)
    upsert(&state, "google_site_verification", form.google_site_verification.trim()).await?;
    upsert(&state, "naver_site_verification", form.naver_site_verification.trim()).await?;
    // 위키 접근제어 (D-047)
    let wc = form.wiki_create_level.trim().parse::<i64>().unwrap_or(5).clamp(1, 10);
    upsert(&state, "wiki_create_level", &wc.to_string()).await?;
    let we = form.wiki_edit_level.trim().parse::<i64>().unwrap_or(2).clamp(1, 10);
    upsert(&state, "wiki_edit_level", &we.to_string()).await?;
    upsert(&state, "wiki_require_approval", if form.wiki_require_approval.is_some() { "1" } else { "0" }).await?;
    upsert(&state, "social_require_approval", if form.social_require_approval.is_some() { "1" } else { "0" }).await?;
    // 채팅 공개 채널 생성 레벨 (§16-2, D-201 잔여)
    let ccl = form.chat_channel_min_level.trim().parse::<i64>().unwrap_or(1).clamp(1, 10);
    upsert(&state, "chat_channel_min_level", &ccl.to_string()).await?;
    // 채팅 메시지 보존 정책 (§11-6, D-205) — 모르는 방식 문자열은 도메인이 anonymize 로 눌러 담는다.
    let crd = form.chat_retention_days.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert(&state, "chat_retention_days", &crd.to_string()).await?;
    upsert(
        &state,
        "chat_retention_mode",
        crate::domain::chat::RetentionMode::parse(&form.chat_retention_mode).as_str(),
    )
    .await?;
    // 자동 등업 (D-058)
    upsert(&state, "promotion_allow_demote", if form.promotion_allow_demote.is_some() { "1" } else { "0" }).await?;
    let bonus = form.promotion_bonus_point.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert(&state, "promotion_bonus_point", &bonus.to_string()).await?;
    // 상단 공지 바 (D-063)
    upsert(&state, "announce_text", form.announce_text.trim()).await?;
    upsert(&state, "announce_link", form.announce_link.trim()).await?;
    // 보안 규칙 캐시 무효화 (D-085) — 다음 요청부터 새 규칙 즉시 적용
    state.rules_cache.invalidate();
    Ok(Redirect::to("/admin/settings"))
}

// ----- 페이지(컨텐츠) 관리 (D-020) -----

#[derive(Serialize, sqlx::FromRow)]
struct WafEventRow {
    id: i64,
    ip: String,
    user_agent: String,
    path: String,
    rule: String,
    action: String,
    created_at: DateTime<Utc>,
}

pub async fn waf_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Waf>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM waf_events")
        .fetch_one(&state.pool)
        .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let events = sqlx::query_as::<_, WafEventRow>(
        "SELECT id, ip, user_agent, path, rule, action, created_at
         FROM waf_events ORDER BY id DESC LIMIT $1 OFFSET $2",
    )
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("events", &events);
    ctx.insert("pager", &pager);
    ctx.insert("waf_ua_block", &crate::handlers::setting_value(&state, "waf_ua_block", "").await?);
    ctx.insert("waf_honeypots", &crate::handlers::setting_value(&state, "waf_honeypots", "").await?);
    ctx.insert("waf_rate_limit", &crate::handlers::setting_value(&state, "waf_rate_limit", "0").await?);
    Ok(render(&state, "admin/waf.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct WafForm {
    pub waf_ua_block: String,
    pub waf_honeypots: String,
    pub waf_rate_limit: String,
}

pub async fn waf_update(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Waf>,
    Form(form): Form<WafForm>,
) -> Result<Redirect> {
    upsert_setting(&state, "waf_ua_block", form.waf_ua_block.trim()).await?;
    upsert_setting(&state, "waf_honeypots", form.waf_honeypots.trim()).await?;
    let rate = form.waf_rate_limit.trim().parse::<i64>().unwrap_or(0).max(0);
    upsert_setting(&state, "waf_rate_limit", &rate.to_string()).await?;
    // 보안 규칙 캐시 무효화 (D-085) — 다음 요청부터 새 규칙 즉시 적용
    state.rules_cache.invalidate();
    Ok(Redirect::to("/admin/waf"))
}

// ----- 그룹/권한 관리 (D-048) -----

