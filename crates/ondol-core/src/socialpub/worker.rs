//! SNS 발행 워커 (D-253) — 예약 도래 → 큐 적재 → 전송 → 결과 반영.
//!
//! 큐 처리 골격은 `mail::process_queue`(claim + 좀비 회수)와
//! `deliver_pending_webhooks`(지수 백오프)를 그대로 따른다. 새 발명이 아니다.

use chrono::{Datelike, Timelike};

use crate::domain::social::{self, Failure};
use crate::domain::social_rule;
use crate::AppState;

/// 한 틱에 처리할 전달 수. 채널 API 호출이 초 단위라 배치를 크게 잡으면 틱이 길어진다.
const BATCH_SIZE: i64 = 20;

/// 이보다 오래 `sending` 인 건은 죽은 프로세스가 남긴 것으로 보고 되돌린다.
const CLAIM_STALE_SECS: i64 = 300;

/// 워커 진입점 — `spawn_periodic("social", 20, ...)`이 호출한다.
pub async fn process_queue(state: &AppState) -> anyhow::Result<()> {
    // 죽은 claim 회수는 전송 가능 여부와 **무관하게** 먼저 한다.
    // 안 하면 그 전달은 영영 안 나간다(mail 큐와 같은 이유).
    reclaim_stale(state).await;
    fail_undeliverable(state).await;
    fail_posts_whose_source_vanished(state).await;
    // 일정 트리거 규칙 평가 (D-258, Phase 2) — 이벤트 트리거는 events::emit_event 가 부른다.
    super::rules::evaluate_scheduled_rules(state).await;
    // 슬롯 큐 채움 + 주간 리듬 (D-260, Phase 3).
    evaluate_slots(state).await;
    maybe_send_weekly_digest(state).await;
    promote_due_posts(state).await?;
    deliver_batch(state).await
}

/// 슬롯 큐 채움(§10-3) — 빈 슬롯이 도래하면 재활용 큐에서 가장 오래 안 꺼낸 에버그린
/// 글을 하나 꺼내 새 초안을 만든다.
///
/// **L1(제안)으로 만든다** — PRD §10-2는 "이미 한 번 사람이 승인한 콘텐츠"라 L3(즉시 발행)도
/// 된다고 하지만, §10-4는 동시에 "같은 문구·같은 링크가 반복되면 스팸 신호"라며 재활용 시
/// 문구 변형을 요구한다. 이 세션에서는 자동 문구 변형(AI 재작성)을 구현하지 않았으므로,
/// 검증 없이 원문 그대로를 L3로 내보내면 §10-4가 경고한 사고를 그대로 낸다. 안전한 쪽인
/// L1을 택했다 — 규칙 L1(`insert_rule_post`, "draft")과 정확히 같은 모양이다(D-260).
async fn evaluate_slots(state: &AppState) {
    let slots: Vec<(i64, String, String, Option<chrono::DateTime<chrono::Utc>>)> =
        match sqlx::query_as("SELECT id, trigger_spec, account_ids, last_filled_at FROM social_slots WHERE is_active")
            .fetch_all(&state.pool)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                tracing::error!(target: "ondol_core::worker", "[social-slots] 조회 실패: {e}");
                return;
            }
        };
    let tz = state.config.timezone();
    let now = chrono::Utc::now();
    for (id, trigger_spec, account_ids, last_filled_at) in slots {
        let Some(spec) = social_rule::parse_schedule(&trigger_spec) else {
            tracing::warn!(target: "ondol_core::worker", "[social-slots] 슬롯 {id} trigger_spec 파싱 실패: {trigger_spec}");
            continue;
        };
        if !social_rule::schedule_due(&spec, now, tz, last_filled_at) {
            continue;
        }
        // 재활용 큐에서 가장 오래 안 꺼낸 것 — NULLS FIRST라 한 번도 안 꺼낸 것이 먼저 나간다.
        let candidate: Option<(i64, String, String, String, Option<i64>)> = match sqlx::query_as(
            "SELECT id, body, link_url, utm_campaign, campaign_id FROM social_posts
              WHERE is_evergreen AND status = 'done'
              ORDER BY evergreen_recycled_at NULLS FIRST, id LIMIT 1",
        )
        .fetch_optional(&state.pool)
        .await
        {
            Ok(v) => v,
            Err(e) => {
                tracing::error!(target: "ondol_core::worker", "[social-slots] 재활용 후보 조회 실패: {e}");
                continue;
            }
        };
        let Some((src_id, body, link_url, utm_campaign, campaign_id)) = candidate else {
            // 큐가 비었다 — last_filled_at을 안 건드린다. 다음 틱에 다시 채워질 때까지
            // 재시도한다(오늘 채우지 못했다고 다음 주까지 포기하지 않는다).
            continue;
        };
        if let Err(e) = sqlx::query(
            "INSERT INTO social_posts (body, link_url, utm_campaign, campaign_id,
                                        origin, status, slot_id)
             VALUES ($1, $2, $3, $4, 'manual', 'draft', $5)",
        )
        .bind(&body)
        .bind(&link_url)
        .bind(&utm_campaign)
        .bind(campaign_id)
        .bind(id)
        .execute(&state.pool)
        .await
        {
            tracing::error!(target: "ondol_core::worker", "[social-slots] 슬롯 {id} 초안 생성 실패: {e}");
            continue;
        }
        let _ = sqlx::query("UPDATE social_posts SET evergreen_recycled_at = now() WHERE id = $1").bind(src_id).execute(&state.pool).await;
        let _ = sqlx::query("UPDATE social_slots SET last_filled_at = now() WHERE id = $1").bind(id).execute(&state.pool).await;
        let _ = account_ids; // 초안 단계에서는 채널을 아직 확정하지 않는다(사람이 발행 화면에서 고른다).
        super::rules::notify_admins(state, "nt.social_slot_draft_ready").await;
    }
}

/// 주간 리듬(§11-3 D) — 월요일 오전 알림 한 번. 세션당 하루 1회 중복 방지와 같은 이유로,
/// site_settings에 마지막으로 보낸 날짜를 남겨 같은 월요일에 여러 번 안 보낸다.
async fn maybe_send_weekly_digest(state: &AppState) {
    let tz = state.config.timezone();
    let now = chrono::Utc::now().with_timezone(&tz);
    let last_sent_raw: Option<String> =
        sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'social_weekly_digest_sent_on'").fetch_optional(&state.pool).await.unwrap_or(None);
    let last_sent = last_sent_raw.as_deref().and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
    if !crate::domain::social_timing::weekly_digest_due(now.weekday(), now.hour(), now.date_naive(), last_sent) {
        return;
    }
    let today = now.date_naive().to_string();

    let week_ago = chrono::Utc::now() - chrono::Duration::days(7);
    let sent_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM social_deliveries WHERE status = 'sent' AND sent_at >= $1")
        .bind(week_ago)
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    // overview.rs의 30일 집계와 같은 방식 — SQL로 리퍼러를 분류할 수 없으므로(순수 함수라
    // Rust에만 있다) 행을 가져와 domain::geo::social_referrer로 센다.
    let referral_rows: Vec<(String,)> = sqlx::query_as("SELECT referer FROM visitor_log WHERE created_at >= $1 AND referer <> ''").bind(week_ago).fetch_all(&state.pool).await.unwrap_or_default();
    let referral_count = referral_rows.iter().filter(|(r,)| crate::domain::geo::social_referrer(r).is_some()).count();
    let empty_slots: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM social_slots s WHERE s.is_active
           AND (s.last_filled_at IS NULL OR s.last_filled_at < $1)",
    )
    .bind(week_ago)
    .fetch_one(&state.pool)
    .await
    .unwrap_or(0);
    let queue_remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM social_posts WHERE is_evergreen AND status = 'done'").fetch_one(&state.pool).await.unwrap_or(0);

    super::rules::notify_admins(
        state,
        &format!("nt.social_weekly_digest\u{1f}{sent_count}\u{1f}{referral_count}\u{1f}{empty_slots}\u{1f}{queue_remaining}"),
    )
    .await;
    let _ = sqlx::query(
        "INSERT INTO site_settings (key, value) VALUES ('social_weekly_digest_sent_on', $1)
           ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(&today)
    .execute(&state.pool)
    .await;
}

/// 발행 직전 원본 재확인 (D-258 §10-5 #2) — 규칙이 만든 글은 예약해 둔 사이 원본 게시글이
/// 삭제되거나 비밀글·임시저장으로 바뀔 수 있다. 그러면 죽은 링크가 SNS로 나간다.
///
/// `deliver_batch`에서 claim 한 뒤에 검사하지 않고 **여기서 미리 걸러낸다** —
/// `fail_undeliverable`과 같은 이유다. claim 배치는 `BATCH_SIZE`(20건)로 잘리는데,
/// 그 안에서 검사하면 밀린 pending 전달이 많을 때 이 검사까지 도달하지 못하는 건들이
/// 조용히 통과할 수 있다(실제로 겪었다 — 다른 테스트가 남긴 pending 이 많을 때만
/// 간헐적으로 재현됐다). 수동 작성 글(`source_kind='manual'`)은 원본이라는 개념이
/// 없으므로 대상이 아니다.
async fn fail_posts_whose_source_vanished(state: &AppState) {
    if let Err(e) = sqlx::query(
        "UPDATE social_deliveries d
            SET status = 'failed', failure_kind = 'invalid', claimed_at = NULL,
                last_error = 'source post no longer public'
           FROM social_posts p
          WHERE p.id = d.post_id AND d.status = 'pending'
            AND p.source_kind = 'post' AND p.source_id IS NOT NULL
            AND NOT EXISTS (
                SELECT 1 FROM posts po
                 WHERE po.id = p.source_id AND NOT po.is_secret AND NOT po.is_draft
            )",
    )
    .execute(&state.pool)
    .await
    {
        tracing::warn!(target: "ondol_core::worker", "[social] 원본 소멸 확인 실패: {e}");
    }
}

/// 보낼 수 없게 된 전달을 실패로 확정한다.
///
/// `deliver_batch` 는 비활성 계정(`a.is_active = false`)의 전달을 집지 않는다. 그런데 그것만으로는
/// 그 전달이 **영원히 `pending` 으로 남고**, `settle_posts` 도 글을 확정하지 못해 글이 영원히
/// `publishing` 에 갇힌다 — 화면에는 "발행 중"으로 멈춰 있고 아무도 이유를 모른다.
///
/// 채널을 껐다는 것은 "이리로 보내지 마라"는 뜻이므로 그 발행은 **실패한 것이 맞다**.
/// 실패로 확정하면 화면에 드러나고, 운영자는 계정을 켜고 `재시도` 를 누르면 된다.
/// 조용한 좀비보다 명시적 실패가 낫다(§4-1: 실패는 눈에 띄어야 한다).
async fn fail_undeliverable(state: &AppState) {
    if let Err(e) = sqlx::query(
        "UPDATE social_deliveries d
            SET status = 'failed', failure_kind = 'invalid', claimed_at = NULL,
                last_error = 'channel disabled'
           FROM social_accounts a
          WHERE a.id = d.account_id AND d.status = 'pending' AND NOT a.is_active",
    )
    .execute(&state.pool)
    .await
    {
        tracing::warn!(target: "ondol_core::worker", "[social] 비활성 채널 전달 정리 실패: {e}");
    }
}

/// 예약 시각이 지난 `scheduled` 글을 `publishing` 으로 올리고 전달을 대기로 푼다.
///
/// 전달 행 자체는 **작성 시점에 이미 만들어져 있다**(렌더 확정 — §7-2).
/// 여기서는 "아직 때가 아니어서 미뤄 둔" 것을 푸는 일만 한다.
async fn promote_due_posts(state: &AppState) -> anyhow::Result<()> {
    let due: Vec<(i64,)> = sqlx::query_as(
        "UPDATE social_posts SET status = 'publishing'
          WHERE status = 'scheduled' AND scheduled_at IS NOT NULL AND scheduled_at <= now()
        RETURNING id",
    )
    .fetch_all(&state.pool)
    .await?;
    for (post_id,) in due {
        sqlx::query(
            "UPDATE social_deliveries SET next_attempt_at = now()
              WHERE post_id = $1 AND status = 'pending'",
        )
        .bind(post_id)
        .execute(&state.pool)
        .await?;
    }
    Ok(())
}

/// 오래 잡혀 있는 `sending` 을 되돌린다 (best-effort).
async fn reclaim_stale(state: &AppState) {
    let stale = format!("{CLAIM_STALE_SECS} seconds");
    match sqlx::query(
        "UPDATE social_deliveries SET status = 'pending', claimed_at = NULL
          WHERE status = 'sending' AND claimed_at < now() - $1::interval",
    )
    .bind(&stale)
    .execute(&state.pool)
    .await
    {
        Ok(r) if r.rows_affected() > 0 => tracing::warn!(
            target: "ondol_core::worker",
            "[social] 중단된 발행 {}건 회수",
            r.rows_affected()
        ),
        Ok(_) => {}
        Err(e) => tracing::warn!(target: "ondol_core::worker", "[social] 고아 회수 실패: {e}"),
    }
}

/// 지금 보낼 전달을 집어(claim) 채널로 보낸다. 원본 재확인은 여기가 아니라
/// `fail_posts_whose_source_vanished`가 claim 전에 미리 걸러낸다.
async fn deliver_batch(state: &AppState) -> anyhow::Result<()> {
    // 집으면서 상태를 바꾼다(D-180) — SKIP LOCKED 라 다른 인스턴스가 보고 있는 행은 건너뛴다.
    let batch: Vec<(i64, i64, String, i32, String)> = sqlx::query_as(
        r#"UPDATE social_deliveries SET status = 'sending', claimed_at = now()
            WHERE id IN (
                SELECT d.id FROM social_deliveries d
                  JOIN social_posts p ON p.id = d.post_id
                  JOIN social_accounts a ON a.id = d.account_id
                 WHERE d.status = 'pending'
                   AND d.next_attempt_at <= now()
                   AND p.status = 'publishing'
                   AND a.is_active
                 ORDER BY d.next_attempt_at, d.id
                 LIMIT $1 FOR UPDATE OF d SKIP LOCKED
            )
        RETURNING id, account_id, rendered_body, attempts,
                  (SELECT p.image_path FROM social_posts p WHERE p.id = social_deliveries.post_id)"#,
    )
    .bind(BATCH_SIZE)
    .fetch_all(&state.pool)
    .await?;

    for (id, account_id, body, attempts, image_path) in batch {
        // 인스타그램/스레드처럼 이미지가 필요한 채널을 위해 절대 URL로 바꿔 둔다(D-259).
        // 이미지가 없는 게시물은 None — 채널이 알아서 텍스트 전용으로 다루거나 거부한다.
        let image_url = (!image_path.trim().is_empty()).then(|| crate::seo::abs_url(&state.config.site_url, &image_path));
        let account: Option<(String, String, String)> = sqlx::query_as(
            "SELECT kind, credential, target FROM social_accounts WHERE id = $1",
        )
        .bind(account_id)
        .fetch_optional(&state.pool)
        .await?;

        let Some((kind, credential, target)) = account else {
            // 계정이 사라졌다면 CASCADE 로 이 행도 곧 지워지지만, 그 사이 틱에서 조용히 도는 것보다
            // 실패로 못박아 두는 편이 낫다.
            fail(state, id, Failure::Invalid, "account not found", attempts).await?;
            continue;
        };

        // Tier D(§6-3, D-260) — 발행 API가 없는 채널. HTTP를 쏘지 않고 사람의 마지막
        // 클릭을 기다리는 상태로 둔다. `fail()`을 타면 재시도·최종실패로 흘러가 버리므로
        // 여기서 갈라야 한다(어댑터가 없다는 사실만으로는 "모르는 채널"과 구분이 안 된다).
        if social::is_manual_kind(&kind) {
            sqlx::query("UPDATE social_deliveries SET status = $2, claimed_at = NULL WHERE id = $1")
                .bind(id)
                .bind(social::MANUAL_PENDING)
                .execute(&state.pool)
                .await?;
            continue;
        }

        let Some(adapter) = super::adapter(&kind) else {
            fail(state, id, Failure::Invalid, &format!("unknown channel: {kind}"), attempts).await?;
            continue;
        };

        // 자격증명은 저장 시 암호화했다(D-071). APP_SECRET 이 바뀌면 복호화가 실패하는데,
        // 그건 재시도로 풀리지 않으므로 Auth 로 분류해 사람이 재등록하게 한다.
        let secret = &state.config.app_secret;
        let credential = match crate::crypto::decrypt(secret, &credential) {
            Ok(v) => v,
            Err(e) => {
                fail(state, id, Failure::Auth, &format!("credential decrypt failed: {e}"), attempts).await?;
                mark_reauth(state, account_id, "credential decrypt failed").await;
                continue;
            }
        };

        match adapter.publish(&state.http, &credential, &target, &body, image_url.as_deref()).await {
            Ok(published) => {
                sqlx::query(
                    "UPDATE social_deliveries
                        SET status = 'sent', sent_at = now(), claimed_at = NULL,
                            external_ref = $2, last_error = '', failure_kind = ''
                      WHERE id = $1",
                )
                .bind(id)
                .bind(&published.external_ref)
                .execute(&state.pool)
                .await?;
                // 성공했으면 그 계정의 재인증 표시는 걷는다.
                sqlx::query(
                    "UPDATE social_accounts SET needs_reauth = FALSE, last_error = ''
                      WHERE id = $1 AND needs_reauth",
                )
                .bind(account_id)
                .execute(&state.pool)
                .await?;
            }
            Err(err) => {
                fail(state, id, err.kind, &err.detail, attempts).await?;
                if err.kind == Failure::Auth {
                    // 작성자가 아니라 **운영자**가 봐야 하는 상태다(§4-5 S3).
                    mark_reauth(state, account_id, &err.detail).await;
                }
            }
        }
    }

    settle_posts(state).await
}

/// 실패 기록 — 분류에 따라 다시 대기로 돌리거나 최종 실패로 못박는다.
async fn fail(
    state: &AppState,
    id: i64,
    kind: Failure,
    detail: &str,
    attempts: i32,
) -> anyhow::Result<()> {
    let next = attempts + 1;
    let retry = social::should_retry(kind, next);
    let status = if retry { "pending" } else { "failed" };
    let backoff = format!("{} seconds", social::backoff_secs(next));
    sqlx::query(
        "UPDATE social_deliveries
            SET status = $2, attempts = $3, last_error = $4, failure_kind = $5,
                claimed_at = NULL, next_attempt_at = now() + $6::interval
          WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .bind(next)
    .bind(detail)
    .bind(kind.as_str())
    .bind(&backoff)
    .execute(&state.pool)
    .await?;
    Ok(())
}

async fn mark_reauth(state: &AppState, account_id: i64, detail: &str) {
    if let Err(e) = sqlx::query(
        "UPDATE social_accounts SET needs_reauth = TRUE, last_error = $2 WHERE id = $1",
    )
    .bind(account_id)
    .bind(detail)
    .execute(&state.pool)
    .await
    {
        tracing::warn!(target: "ondol_core::worker", "[social] 재인증 표시 실패: {e}");
    }
}

/// 전달이 전부 끝난 글의 상태를 확정한다.
///
/// **하나라도 실패면 글 전체를 `failed` 로 둔다** — 부분 성공을 `done` 으로 덮으면
/// 실패가 화면에서 사라지고, 사라진 실패는 아무도 고치지 않는다(§4-1: 실패는 눈에 띄어야 한다).
async fn settle_posts(state: &AppState) -> anyhow::Result<()> {
    let settled: Vec<(String, Option<i64>)> = sqlx::query_as(
        "UPDATE social_posts p
            SET status = CASE
                WHEN EXISTS (SELECT 1 FROM social_deliveries d
                              WHERE d.post_id = p.id AND d.status = 'failed')
                THEN 'failed' ELSE 'done' END
          WHERE p.status = 'publishing'
            AND NOT EXISTS (
                -- manual_pending(D-260, §6-3)도 아직 끝나지 않은 전달이다 —
                -- 사람이 완료 처리를 누르기 전까지는 확정하지 않는다.
                SELECT 1 FROM social_deliveries d
                 WHERE d.post_id = p.id AND d.status IN ('pending', 'sending', 'manual_pending')
            )
            -- 전달이 **하나도 없는** 글은 확정하지 않는다. 계정을 지우면 CASCADE 로 전달이
            -- 사라지는데, 그때 이 조건이 없으면 아무 데도 안 보낸 글이 '발행 완료'가 된다.
            AND EXISTS (SELECT 1 FROM social_deliveries d WHERE d.post_id = p.id)
        RETURNING p.status, p.rule_id",
    )
    .fetch_all(&state.pool)
    .await?;
    // 규칙이 만든 글의 확정 결과를 규칙의 연속 실패 카운터로 되돌린다 (D-258 §10-5 #5).
    // 포스트 생성 성공과는 다른 층이다 — 채널 전송이 실제로 실패했는지가 여기서 나온다.
    for (status, rule_id) in settled {
        if let Some(rule_id) = rule_id {
            super::rules::record_rule_delivery_outcome(state, rule_id, status == "done").await;
        }
    }
    Ok(())
}
