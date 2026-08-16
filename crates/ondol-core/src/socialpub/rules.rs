//! SNS 자동화 규칙 평가 (D-258, Phase 2) — 이벤트/일정 트리거를 판정해 포스트를 만든다.
//!
//! 순수 판정(quiet hours 이동·상한 판정·조용한 정지 감지·일정 도래)은
//! [`crate::domain::social_rule`]이 하고, 여기서는 DB 조회·게시판 화이트리스트 확인·
//! 포스트/전달 적재만 한다(`docs/SOCIAL-PUBLISHING.md` §10-5의 방어 6종을 전부 구현한다).
//!
//! L2(유예)·L3(즉시)는 **새 기전이 필요 없다** — `social_posts.status='scheduled'` +
//! `scheduled_at`을 넣으면 기존 워커가 그대로 집어간다. 다른 건 "언제로 스케줄하는가"뿐이다.
//! L1(제안)만 특별하다 — 전달을 만들지 않고 `draft`로 멈춘다.

use chrono::{DateTime, Timelike, Utc};
use serde_json::Value;

use crate::domain::{social, social_rule};
use crate::AppState;

#[derive(Debug, sqlx::FromRow)]
struct RuleRow {
    id: i64,
    name: String,
    trigger_spec: String,
    template_id: Option<i64>,
    account_ids: String,
    auto_level: String,
    hold_minutes: i32,
    max_per_hour: i32,
    quiet_from: Option<chrono::NaiveTime>,
    quiet_to: Option<chrono::NaiveTime>,
}

enum FireOutcome {
    Fired,
    SkippedScope,
    SkippedNoAccounts,
    SkippedDuplicate,
}

// ── 진입점 ──

/// 이벤트 발생 시 호출된다(`events::emit_event`가 두 번째 소비자로 부른다). best-effort.
pub async fn evaluate_event_rules(state: &AppState, event_type: &str, payload: &Value) {
    let rules: Vec<RuleRow> = match sqlx::query_as(
        "SELECT id, name, trigger_spec, template_id, account_ids, auto_level, hold_minutes,
                max_per_hour, quiet_from, quiet_to
           FROM social_rules WHERE is_active AND trigger_kind = 'event' AND trigger_spec = $1",
    )
    .bind(event_type)
    .fetch_all(&state.pool)
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(target: "ondol_core::worker", "[social-rules] 이벤트 규칙 조회 실패({event_type}): {e}");
            return;
        }
    };
    for rule in rules {
        match fire_event_rule(state, &rule, event_type, payload).await {
            Ok(FireOutcome::Fired | FireOutcome::SkippedScope | FireOutcome::SkippedDuplicate) => {}
            Ok(FireOutcome::SkippedNoAccounts) => {
                tracing::warn!(target: "ondol_core::worker", "[social-rules] 규칙 {} 연결된 활성 채널 없음", rule.id);
            }
            Err(detail) => record_fire_failure(state, rule.id, &detail).await,
        }
    }
}

/// 일정 트리거 평가 — 워커 틱마다 호출된다(`socialpub::worker::process_queue`). best-effort.
pub async fn evaluate_scheduled_rules(state: &AppState) {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(i64, String, String, Option<i64>, String, String, i32, i32, Option<chrono::NaiveTime>, Option<chrono::NaiveTime>, Option<DateTime<Utc>>)> = match sqlx::query_as(
        "SELECT id, name, trigger_spec, template_id, account_ids, auto_level, hold_minutes,
                max_per_hour, quiet_from, quiet_to, last_run_at
           FROM social_rules WHERE is_active AND trigger_kind = 'schedule'",
    )
    .fetch_all(&state.pool)
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(target: "ondol_core::worker", "[social-rules] 일정 규칙 조회 실패: {e}");
            return;
        }
    };
    let rules: Vec<(RuleRow, Option<DateTime<Utc>>)> = rows
        .into_iter()
        .map(|(id, name, trigger_spec, template_id, account_ids, auto_level, hold_minutes, max_per_hour, quiet_from, quiet_to, last_run_at)| {
            (RuleRow { id, name, trigger_spec, template_id, account_ids, auto_level, hold_minutes, max_per_hour, quiet_from, quiet_to }, last_run_at)
        })
        .collect();
    let tz = state.config.timezone();
    let now = Utc::now();
    for (rule, last_run_at) in rules {
        let Some(spec) = social_rule::parse_schedule(&rule.trigger_spec) else {
            tracing::warn!(target: "ondol_core::worker", "[social-rules] 규칙 {} trigger_spec 파싱 실패: {}", rule.id, rule.trigger_spec);
            continue;
        };
        if !social_rule::schedule_due(&spec, now, tz, last_run_at) {
            continue;
        }
        let body = match render_template_body(state, rule.template_id, &[]).await {
            Ok(b) => b,
            Err(e) => {
                record_fire_failure(state, rule.id, &e).await;
                continue;
            }
        };
        if let Err(e) = fire_common(state, &rule, &body, Source { link_url: "", kind: "manual", id: None }).await {
            record_fire_failure(state, rule.id, &e).await;
        }
    }
}

// ── 이벤트별 렌더 준비 ──

async fn fire_event_rule(state: &AppState, rule: &RuleRow, event_type: &str, payload: &Value) -> Result<FireOutcome, String> {
    let (source_kind, source_id, board_slug, title, link_path) = match event_type {
        "post.created" => {
            let id = payload.get("id").and_then(Value::as_i64);
            let board = payload.get("board").and_then(Value::as_str).map(str::to_string);
            let title = payload.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            ("post", id, board, title, id.map(|i| format!("/post/{i}")))
        }
        "order.created" => {
            let id = payload.get("order_id").and_then(Value::as_i64);
            let order_no = payload.get("order_no").and_then(Value::as_str).unwrap_or("").to_string();
            ("order", id, None, order_no, None) // 주문 상세는 공개 URL이 없다 — 링크 비움
        }
        _ => return Err(format!("unsupported event: {event_type}")),
    };

    // 범위 화이트리스트 (§10-5 #3) — 스태프 전용 게시판(D-246 audience='staff')의 글이
    // SNS로 새는 것을 막는다. 옵트인이 아니라 애초에 공개 게시판만 대상이다.
    if let Some(slug) = &board_slug {
        let audience: Option<(String,)> =
            sqlx::query_as("SELECT audience FROM boards WHERE slug = $1").bind(slug).fetch_optional(&state.pool).await.map_err(|e| e.to_string())?;
        match audience {
            Some((a,)) if a == "site" => {}
            _ => return Ok(FireOutcome::SkippedScope),
        }
    }

    let link = link_path.map(|p| crate::seo::abs_url(&state.config.site_url, &p)).unwrap_or_default();
    let body = render_template_body(state, rule.template_id, &[("title", &title), ("link", &link)]).await?;

    match fire_common(state, rule, &body, Source { link_url: &link, kind: source_kind, id: source_id }).await? {
        FireOutcome::Fired => Ok(FireOutcome::Fired),
        other => Ok(other),
    }
}

async fn render_template_body(state: &AppState, template_id: Option<i64>, vars: &[(&str, &str)]) -> Result<String, String> {
    let Some(tid) = template_id else { return Err("no template configured".to_string()) };
    let tpl: Option<(String,)> =
        sqlx::query_as("SELECT body FROM social_templates WHERE id = $1").bind(tid).fetch_optional(&state.pool).await.map_err(|e| e.to_string())?;
    let Some((body,)) = tpl else { return Err(format!("template {tid} not found")) };
    Ok(crate::mail::substitute(&body, vars))
}

// ── 공통 발행 로직 (L1/L2/L3 + §10-5 방어) ──

/// 같은 링크가 최근 며칠 안에 이미 자동 발행됐으면 다시 내보내지 않는다(§10-5 #7) —
/// **규칙 간 공통 잠금**이다(이 규칙만 보지 않는다). 이벤트 트리거와 슬롯 큐가 같은 링크를
/// 각자 내보내는 사고를 여기서 막는다. 링크가 없는 소스(주문 등)는 검사 대상이 아니다.
const DUPLICATE_LINK_WINDOW_DAYS: i64 = 7;

/// 이벤트가 어디서 왔는지(발행 직전 원본 재확인·중복 링크 억제에 쓰는 것과 같은 정보) —
/// 인자 목록이 7개를 넘어가 클리피가 잡길래(D-089: 경고=실패) 하나로 묶었다.
struct Source<'a> {
    link_url: &'a str,
    kind: &'a str,
    id: Option<i64>,
}

async fn fire_common(state: &AppState, rule: &RuleRow, body: &str, src: Source<'_>) -> Result<FireOutcome, String> {
    let accounts = fetch_rule_accounts(state, &rule.account_ids).await.map_err(|e| e.to_string())?;
    if accounts.is_empty() {
        return Ok(FireOutcome::SkippedNoAccounts);
    }
    if !src.link_url.is_empty() {
        let dup: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM social_posts
                              WHERE link_url = $1 AND rule_id IS NOT NULL
                                AND created_at >= now() - ($2 || ' days')::interval)",
        )
        .bind(src.link_url)
        .bind(DUPLICATE_LINK_WINDOW_DAYS.to_string())
        .fetch_one(&state.pool)
        .await
        .map_err(|e| e.to_string())?;
        if dup {
            return Ok(FireOutcome::SkippedDuplicate);
        }
    }
    let tz = state.config.timezone();
    let now = Utc::now();

    if rule.auto_level == "suggest" {
        // L1 — 초안만 만들고 멈춘다. 전달은 사람이 작성 화면에서 발행을 눌러야 비로소
        // §7-2 렌더 확정이 일어난다(그때는 기존 create() 경로다). 상한/quiet hours는
        // "지금 나가는 것"에 대한 방어라 아직 나가지 않는 L1에는 해당 없음.
        // 딥링크는 만들지 않는다 — 목록/캘린더가 rule_id로 이미 표시하므로 후속 과제로 미룬다(D-258).
        let _post_id = insert_rule_post(state, rule, body, &src, "draft", None, None).await.map_err(|e| e.to_string())?;
        notify_admins(state, &format!("nt.social_rule_draft_ready\u{1f}{}", rule.name)).await;
        touch_last_run(state, rule.id).await.map_err(|e| e.to_string())?;
        return Ok(FireOutcome::Fired);
    }

    // 묶음(digest)은 새 행을 안 만들고 병합하므로 행 수가 아니라 trigger_count 합으로 센다 —
    // 안 그러면 묶음이 시작된 뒤로는 이 카운트가 절대 안 늘어 상한이 무의미해진다.
    let sent_in_last_hour: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(trigger_count), 0) FROM social_posts WHERE rule_id = $1 AND created_at >= now() - interval '1 hour'")
        .bind(rule.id)
        .fetch_one(&state.pool)
        .await
        .map_err(|e| e.to_string())?;
    let throttle = social_rule::allowed_now(sent_in_last_hour as usize, rule.max_per_hour);

    let base_at = if rule.auto_level == "hold" { now + chrono::Duration::minutes(rule.hold_minutes as i64) } else { now };

    let (post_id, effective_body, scheduled_at) = match throttle {
        social_rule::Throttle::Send => {
            let at = social_rule::shift_out_of_quiet_hours(base_at, rule.quiet_from, rule.quiet_to, tz);
            let hold_until = (rule.auto_level == "hold").then_some(at);
            let id = insert_rule_post(state, rule, body, &src, "scheduled", Some(at), hold_until).await.map_err(|e| e.to_string())?;
            (id, body.to_string(), at)
        }
        social_rule::Throttle::Digest => {
            // 상한을 막 넘긴 첫 초과분 — 이번 시간에 이미 열려 있는 이 규칙의 묶음이 있으면
            // 합치고, 없으면 이번 것이 그 묶음의 시작이 된다(§10-5 #1: 버리지 않는다).
            let at = social_rule::shift_out_of_quiet_hours(base_at, rule.quiet_from, rule.quiet_to, tz);
            let hold_until = (rule.auto_level == "hold").then_some(at);
            let (id, merged) = digest_or_create(state, rule, body, &src, at, hold_until).await.map_err(|e| e.to_string())?;
            (id, merged, at)
        }
        social_rule::Throttle::Defer => {
            // 묶음도 이미 나간 뒤의 추가 초과분 — 다음 시간 창으로 민다(버리지 않는다).
            let next_hour = start_of_next_hour(now);
            let at = social_rule::shift_out_of_quiet_hours(next_hour, rule.quiet_from, rule.quiet_to, tz);
            let hold_until = (rule.auto_level == "hold").then_some(at);
            let id = insert_rule_post(state, rule, body, &src, "scheduled", Some(at), hold_until).await.map_err(|e| e.to_string())?;
            (id, body.to_string(), at)
        }
    };

    for (aid, kind) in &accounts {
        upsert_delivery(state, post_id, *aid, kind, &effective_body, src.link_url, scheduled_at).await.map_err(|e| e.to_string())?;
    }
    touch_last_run(state, rule.id).await.map_err(|e| e.to_string())?;
    Ok(FireOutcome::Fired)
}

async fn insert_rule_post(
    state: &AppState,
    rule: &RuleRow,
    body: &str,
    src: &Source<'_>,
    status: &str,
    scheduled_at: Option<DateTime<Utc>>,
    hold_until: Option<DateTime<Utc>>,
) -> anyhow::Result<i64> {
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO social_posts (body, link_url, source_kind, source_id, origin,
                                    status, scheduled_at, hold_until, rule_id)
         VALUES ($1, $2, $3, $4, 'manual', $5, $6, $7, $8) RETURNING id",
    )
    .bind(body)
    .bind(src.link_url)
    .bind(src.kind)
    .bind(src.id)
    .bind(status)
    .bind(scheduled_at)
    .bind(hold_until)
    .bind(rule.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(id)
}

/// 이번 시간에 이미 열려 있는(아직 안 나간) 이 규칙의 묶음 포스트를 찾아 합치거나, 없으면 만든다.
async fn digest_or_create(
    state: &AppState,
    rule: &RuleRow,
    new_line: &str,
    src: &Source<'_>,
    scheduled_at: DateTime<Utc>,
    hold_until: Option<DateTime<Utc>>,
) -> anyhow::Result<(i64, String)> {
    let existing: Option<(i64, String)> = sqlx::query_as(
        "SELECT id, body FROM social_posts
          WHERE rule_id = $1 AND status = 'scheduled'
            AND date_trunc('hour', created_at) = date_trunc('hour', now())
          ORDER BY id DESC LIMIT 1",
    )
    .bind(rule.id)
    .fetch_optional(&state.pool)
    .await?;

    if let Some((id, old_body)) = existing {
        let merged = format!("{old_body}\n{new_line}");
        sqlx::query("UPDATE social_posts SET body = $2, trigger_count = trigger_count + 1 WHERE id = $1").bind(id).bind(&merged).execute(&state.pool).await?;
        Ok((id, merged))
    } else {
        let id = insert_rule_post(state, rule, new_line, src, "scheduled", Some(scheduled_at), hold_until).await?;
        Ok((id, new_line.to_string()))
    }
}

/// 전달을 만들거나(없으면) 갱신한다(있으면 — digest 재렌더). §7-2: 발행 시점이 아니라
/// 이 시점에 채널별 문구를 확정한다.
async fn upsert_delivery(state: &AppState, post_id: i64, account_id: i64, kind: &str, body: &str, link_url: &str, next_attempt_at: DateTime<Utc>) -> anyhow::Result<()> {
    let link = social::append_utm(link_url, kind, "");
    let rendered = social::render(body, &link, kind);
    let updated = sqlx::query(
        "UPDATE social_deliveries SET rendered_body = $3, next_attempt_at = $4
          WHERE post_id = $1 AND account_id = $2 AND status = 'pending'",
    )
    .bind(post_id)
    .bind(account_id)
    .bind(&rendered.body)
    .bind(next_attempt_at)
    .execute(&state.pool)
    .await?;
    if updated.rows_affected() == 0 {
        sqlx::query("INSERT INTO social_deliveries (post_id, account_id, rendered_body, next_attempt_at) VALUES ($1, $2, $3, $4)")
            .bind(post_id)
            .bind(account_id)
            .bind(&rendered.body)
            .bind(next_attempt_at)
            .execute(&state.pool)
            .await?;
    }
    Ok(())
}

/// 공백 구분 계정 ID 목록 → (id, kind). 슬롯 채움(D-260, `worker::evaluate_slots`)도 같은
/// `account_ids` 저장 형식(webhooks.events 관례)을 쓰므로 재사용한다.
pub(crate) async fn fetch_rule_accounts(state: &AppState, account_ids: &str) -> anyhow::Result<Vec<(i64, String)>> {
    let ids: Vec<i64> = account_ids.split_whitespace().filter_map(|s| s.parse().ok()).collect();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    Ok(sqlx::query_as("SELECT id, kind FROM social_accounts WHERE id = ANY($1) AND is_active").bind(&ids).fetch_all(&state.pool).await?)
}

fn start_of_next_hour(now: DateTime<Utc>) -> DateTime<Utc> {
    let base = now.date_naive().and_hms_opt(now.hour(), 0, 0).unwrap();
    chrono::TimeZone::from_utc_datetime(&Utc, &base) + chrono::Duration::hours(1)
}

async fn touch_last_run(state: &AppState, rule_id: i64) -> anyhow::Result<()> {
    sqlx::query("UPDATE social_rules SET last_run_at = now() WHERE id = $1").bind(rule_id).execute(&state.pool).await?;
    Ok(())
}

// ── 조용한 정지 감지 (§10-5 #5) ──

async fn record_fire_failure(state: &AppState, rule_id: i64, detail: &str) {
    tracing::warn!(target: "ondol_core::worker", "[social-rules] 규칙 {rule_id} 실행 실패: {detail}");
    bump_fail_streak_and_maybe_disable(state, rule_id).await;
}

/// `worker::settle_posts`가 규칙이 만든 글의 **최종 발행 결과**(채널로 실제로 나갔는가)를
/// 알려줄 때 호출한다. 포스트 생성 성공(위 `fire_common`)과는 다른 층이다 — 생성은 됐어도
/// 채널 전송이 실패할 수 있고, 마케터가 실제로 신경 쓰는 실패는 후자다(목업의 "웹훅 URL이
/// 삭제된 것으로 보입니다" 예시가 바로 이 경로).
pub async fn record_rule_delivery_outcome(state: &AppState, rule_id: i64, succeeded: bool) {
    if succeeded {
        if let Err(e) = sqlx::query("UPDATE social_rules SET fail_streak = 0 WHERE id = $1").bind(rule_id).execute(&state.pool).await {
            tracing::warn!(target: "ondol_core::worker", "[social-rules] fail_streak 초기화 실패: {e}");
        }
        return;
    }
    bump_fail_streak_and_maybe_disable(state, rule_id).await;
}

async fn bump_fail_streak_and_maybe_disable(state: &AppState, rule_id: i64) {
    let row: Option<(i32, String, bool)> = match sqlx::query_as("UPDATE social_rules SET fail_streak = fail_streak + 1 WHERE id = $1 RETURNING fail_streak, name, is_active")
        .bind(rule_id)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(target: "ondol_core::worker", "[social-rules] fail_streak 갱신 실패: {e}");
            return;
        }
    };
    let Some((fail_streak, name, was_active)) = row else { return };
    if was_active && social_rule::should_disable(fail_streak) {
        if let Err(e) = sqlx::query("UPDATE social_rules SET is_active = FALSE WHERE id = $1").bind(rule_id).execute(&state.pool).await {
            tracing::warn!(target: "ondol_core::worker", "[social-rules] 자동 비활성 갱신 실패: {e}");
            return;
        }
        notify_admins(state, &format!("nt.social_rule_disabled\u{1f}{name}\u{1f}{fail_streak}")).await;
    }
}

/// 운영자 알림 (D-093: `key\u{1f}params` 인코딩, `pay.rs::notify_admins`와 같은 패턴).
/// 슬롯 채움·주간 리듬(D-260, `worker.rs`)도 재사용한다.
pub(crate) async fn notify_admins(state: &AppState, message: &str) {
    if let Err(e) = sqlx::query("INSERT INTO notifications (user_id, message) SELECT id, $1 FROM users WHERE is_admin").bind(message).execute(&state.pool).await {
        tracing::warn!(target: "ondol_core::worker", "[social-rules] 알림 실패: {e}");
    }
}
