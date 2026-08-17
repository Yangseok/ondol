//! 자동화 규칙 (D-258, Phase 2) — `/admin/social/rules`.
//!
//! 템플릿(`social_templates`)은 별도 화면이 없다 — 목업(SOCIAL-PUBLISHING-MOCKUP.html)도
//! 규칙 하나당 문구 하나를 규칙 생성 폼 안에서 관리한다. [`create`] 가 템플릿을 넣고
//! 그 id 를 규칙에 물린다.
//!
//! 규칙의 **판정**(일정 해석·조용시간 회피·시간당 상한·연속 실패 차단)은 전부
//! `domain::social_rule` 의 순수 함수가 갖고, 워커가 그것을 쓴다. 여기는 CRUD 뿐이다.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::{flash_error, FlashQuery};
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

#[derive(Serialize, sqlx::FromRow)]
struct RuleRow {
    id: i64,
    name: String,
    trigger_kind: String,
    trigger_spec: String,
    template_body: String,
    account_ids: String,
    auto_level: String,
    hold_minutes: i32,
    max_per_hour: i32,
    quiet_from: Option<chrono::NaiveTime>,
    quiet_to: Option<chrono::NaiveTime>,
    is_active: bool,
    last_run_at: Option<DateTime<Utc>>,
    fail_streak: i32,
}

#[derive(Deserialize)]
pub struct RuleForm {
    pub name: String,
    pub trigger_kind: String,
    pub trigger_spec: String,
    pub template_body: String,
    #[serde(default)]
    pub account_ids: Vec<i64>,
    pub auto_level: String,
    pub hold_minutes: i32,
    pub max_per_hour: i32,
    #[serde(default)]
    pub quiet_from: String,
    #[serde(default)]
    pub quiet_to: String,
}

fn parse_quiet(s: &str) -> Option<chrono::NaiveTime> {
    chrono::NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

/// 화이트리스트 — 폼 값이 그대로 컬럼에 들어가지 않게 한다.
fn valid_rule_form(form: &RuleForm) -> bool {
    !form.name.trim().is_empty()
        && matches!(form.trigger_kind.as_str(), "event" | "schedule")
        && !form.trigger_spec.trim().is_empty()
        && !form.template_body.trim().is_empty()
        && !form.account_ids.is_empty()
        && matches!(form.auto_level.as_str(), "suggest" | "hold" | "publish")
}

/// GET /admin/social/rules — 목록 + 새 규칙 폼.
pub async fn page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    Query(q): Query<FlashQuery>,
) -> Result<Response> {
    let rules = sqlx::query_as::<_, RuleRow>(
        "SELECT r.id, r.name, r.trigger_kind, r.trigger_spec,
                COALESCE(t.body, '') AS template_body, r.account_ids, r.auto_level,
                r.hold_minutes, r.max_per_hour, r.quiet_from, r.quiet_to,
                r.is_active, r.last_run_at, r.fail_streak
           FROM social_rules r LEFT JOIN social_templates t ON t.id = r.template_id
          ORDER BY r.id DESC",
    )
    .fetch_all(&state.pool)
    .await?;
    let accounts = state.social().active_accounts().await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("rules", &rules);
    ctx.insert("accounts", &accounts);
    ctx.insert("event_kinds", &["post.created", "order.created"]);
    if let Some(e) = flash_error(q.error.as_deref(), &["input"]) {
        ctx.insert("error", e);
    }
    ctx.insert("ok", &q.ok.is_some());
    Ok(render(&state, "admin/social_rules.html", &ctx)?.into_response())
}

/// POST /admin/social/rules — 생성.
pub async fn create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    // account_ids 가 반복 체크박스 필드라 axum_extra::extract::Form 이 필요하다
    // (PostForm 과 같은 이유, D-253) — 일반 axum::Form 은 이걸 시퀀스로 못 읽는다.
    axum_extra::extract::Form(form): axum_extra::extract::Form<RuleForm>,
) -> Result<Redirect> {
    if !valid_rule_form(&form) {
        return Ok(Redirect::to("/admin/social/rules?error=input"));
    }
    let mut tx = state.pool.begin().await?;
    let (template_id,): (i64,) =
        sqlx::query_as("INSERT INTO social_templates (name, body) VALUES ($1, $2) RETURNING id")
            .bind(form.name.trim())
            .bind(form.template_body.trim())
            .fetch_one(&mut *tx)
            .await?;
    let account_ids = form.account_ids.iter().map(i64::to_string).collect::<Vec<_>>().join(" ");
    sqlx::query(
        "INSERT INTO social_rules (name, trigger_kind, trigger_spec, template_id, account_ids,
                                    auto_level, hold_minutes, max_per_hour, quiet_from, quiet_to)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
    )
    .bind(form.name.trim())
    .bind(&form.trigger_kind)
    .bind(form.trigger_spec.trim())
    .bind(template_id)
    .bind(&account_ids)
    .bind(&form.auto_level)
    .bind(form.hold_minutes.max(0))
    .bind(form.max_per_hour.max(0))
    .bind(parse_quiet(&form.quiet_from))
    .bind(parse_quiet(&form.quiet_to))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/admin/social/rules?ok=1"))
}

/// POST /admin/social/rules/{id}/toggle — 활성/비활성 전환. 자동 비활성(D-258 §10-5 #5)된
/// 규칙을 사람이 다시 켤 때도 이 경로다 — 켤 때 연속 실패를 초기화한다(원인을 고쳤다고 보고).
pub async fn toggle(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query(
        "UPDATE social_rules SET is_active = NOT is_active,
                fail_streak = CASE WHEN is_active THEN fail_streak ELSE 0 END
          WHERE id = $1",
    )
    .bind(id)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/social/rules?ok=1"))
}

/// POST /admin/social/rules/{id}/delete.
pub async fn delete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM social_rules WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/social/rules?ok=1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> RuleForm {
        RuleForm {
            name: "새 글 알림".into(),
            trigger_kind: "event".into(),
            trigger_spec: "post.created".into(),
            template_body: "{title}".into(),
            account_ids: vec![1],
            auto_level: "publish".into(),
            hold_minutes: 0,
            max_per_hour: 3,
            quiet_from: String::new(),
            quiet_to: String::new(),
        }
    }

    #[test]
    fn a_complete_rule_form_is_accepted() {
        assert!(valid_rule_form(&form()));
    }

    /// 폼의 한 필드를 망가뜨리는 조작 — 아래 표에서만 쓴다.
    type Sabotage = (&'static str, fn(&mut RuleForm));

    #[test]
    fn every_required_field_is_actually_required() {
        // 하나씩 비워 보며 검증이 실제로 거르는지 확인한다 — 빠진 검증이 있으면
        // 폼 값이 그대로 컬럼에 들어간다.
        let cases: [Sabotage; 6] = [
            ("이름", |f| f.name = "  ".into()),
            ("트리거 종류", |f| f.trigger_kind = "webhook".into()),
            ("트리거 값", |f| f.trigger_spec = " ".into()),
            ("문구", |f| f.template_body = String::new()),
            ("채널", |f| f.account_ids.clear()),
            ("자동화 수준", |f| f.auto_level = "yolo".into()),
        ];
        for (what, break_it) in cases {
            let mut f = form();
            break_it(&mut f);
            assert!(!valid_rule_form(&f), "{what} 이(가) 없는데 통과했다");
        }
    }

    #[test]
    fn quiet_hours_accept_hh_mm_and_reject_the_rest() {
        assert_eq!(parse_quiet("22:30"), chrono::NaiveTime::from_hms_opt(22, 30, 0));
        assert_eq!(parse_quiet(" 07:00 "), chrono::NaiveTime::from_hms_opt(7, 0, 0));
        // 못 읽으면 None = "조용시간 없음". 잘못 읽어 엉뚱한 시간에 막는 것보다 낫다.
        assert_eq!(parse_quiet("25:00"), None);
        assert_eq!(parse_quiet(""), None);
    }
}
