//! 채팅 푸시 발송 워커 (§5-E, D-137, M5) — feature `chat` 전용.
//!
//! 메시지 저장 직후(`send_message` 핸들러) `chat_push_deliveries`에 한 행을 적재하고,
//! 실제 Expo 발송은 이 워커가 주기 처리한다 — 웹훅 전송 큐
//! (`handlers::api::deliver_pending_webhooks`)와 같은 골격이다.
//!
//! **수신자 계산(안읽음·뮤트 판정)은 적재 시점이 아니라 발송 시점에 한다**: 적재와 발송
//! 사이에 참여자가 이미 웹소켓으로 읽었으면 조용히 건너뛴다 — "오프라인 참여자에게만"이라는
//! 설계 의도(CHAT-APP-PLAN.md §5-E)는 그 순간의 상태를 봐야 성립한다.
//!
//! **수신자 언어는 지금은 알 수 없다** — 메일(D-151)은 그 메일을 유발한 **보낸 사람**의
//! UI 언어를 쓰지만, 푸시는 **받는 사람**의 화면에 뜬다. 회원별 언어 컬럼이 없으므로
//! 사이트 기본 언어(`DEFAULT_LANG`, D-095)로 보낸다 — 나중에 회원별 언어를 저장하게 되면
//! 이 한 줄만 바뀐다.

use chrono::{DateTime, Utc};

use crate::AppState;

const EXPO_PUSH_URL: &str = "https://exp.host/--/api/v2/push/send";

/// 이 횟수만큼 실패하면 데드레터(`status='failed'`)로 내린다 (D-150과 같은 원칙).
const MAX_ATTEMPTS: i32 = 6;

/// 알림 본문에 담는 최대 글자 수 — 넘으면 말줄임표로 자른다.
const BODY_MAX_CHARS: usize = 120;

/// (시도 횟수, message id, conversation id, sender id, 본문, 삭제 시각)
type PendingRow = (i32, i64, i64, Option<i64>, String, Option<DateTime<Utc>>);

/// `send_message` 핸들러가 저장 직후 호출한다 — 발송 대기열에 메시지 하나를 적재한다.
pub async fn enqueue(pool: &sqlx::PgPool, message_id: i64) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO chat_push_deliveries (message_id) VALUES ($1)")
        .bind(message_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// 대기 중인 푸시 발송을 한 배치 처리한다(백그라운드 워커가 주기 호출) — **어떤 행을
/// 처리할지**만 고르고, 실제 판정·발송은 [`deliver_one_delivery`]에 위임한다. 이렇게
/// 나누면 "이 특정 배송 하나가 옳게 처리되는가"를 다른 테스트/인스턴스가 동시에 적재한
/// 대기 행 수와 무관하게 통합 테스트로 확인할 수 있다.
pub async fn deliver_pending(state: &AppState, client: &reqwest::Client) -> anyhow::Result<()> {
    let ids: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM chat_push_deliveries
          WHERE status = 'pending' AND next_attempt_at <= now()
          ORDER BY id LIMIT 20",
    )
    .fetch_all(&state.pool)
    .await?;
    for (delivery_id,) in ids {
        deliver_one_delivery(state, client, delivery_id).await;
    }
    Ok(())
}

/// 배송 행 하나를 처리한다 — 이미 처리됐거나(다른 인스턴스가 먼저 집었거나) 존재하지 않으면
/// 조용히 반환한다(경합은 오류가 아니다).
pub async fn deliver_one_delivery(state: &AppState, client: &reqwest::Client, delivery_id: i64) {
    let row: Option<PendingRow> = sqlx::query_as(
        r#"SELECT d.attempts, m.id, m.conversation_id, m.sender_id, m.content, m.deleted_at
           FROM chat_push_deliveries d JOIN chat_messages m ON m.id = d.message_id
           WHERE d.id = $1 AND d.status = 'pending'"#,
    )
    .bind(delivery_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((attempts, message_id, conversation_id, sender_id, content, deleted_at)) = row else {
        return;
    };

    // 발송 전에 이미 지워졌으면(§11-4 2-2) 보낼 본문이 없다 — 그냥 완료 처리.
    if deleted_at.is_some() {
        mark_delivered(state, delivery_id).await;
        return;
    }
    // 탈퇴한 발신자(sender_id NULL, D-169) — 알림에 이름을 붙일 신원이 없다.
    let Some(sender_id) = sender_id else {
        mark_delivered(state, delivery_id).await;
        return;
    };
    match deliver_one(state, client, message_id, conversation_id, sender_id, &content).await {
        Ok(()) => mark_delivered(state, delivery_id).await,
        Err(e) => mark_failure(state, delivery_id, attempts, &e.to_string()).await,
    }
}

/// 이 메시지를 받아야 할 (회원, 토큰) 목록 — 안읽음·뮤트 판정을 실제 DB 상태로 계산한다.
/// `domain::chat::should_push`가 발신자 본인도 걸러낸다.
pub async fn recipients_with_tokens(
    state: &AppState,
    conversation_id: i64,
    message_id: i64,
    sender_id: i64,
) -> anyhow::Result<Vec<(i64, String)>> {
    let participants: Vec<(i64, Option<i64>, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT user_id, last_read_message_id, muted_until FROM chat_participants WHERE conversation_id = $1",
    )
    .bind(conversation_id)
    .fetch_all(&state.pool)
    .await?;

    let now_unix = Utc::now().timestamp();
    let recipients: Vec<i64> = participants
        .into_iter()
        .filter_map(|(uid, last_read, muted_until)| {
            let settings = crate::domain::chat::MySettings {
                muted_until: muted_until.map(|t| t.timestamp()),
                pinned_at: None,
                hidden_at: None,
            };
            crate::domain::chat::should_push(last_read, message_id, Some(sender_id), uid, &settings, now_unix)
                .then_some(uid)
        })
        .collect();
    if recipients.is_empty() {
        return Ok(Vec::new());
    }

    sqlx::query_as("SELECT user_id, token FROM chat_push_tokens WHERE user_id = ANY($1)")
        .bind(&recipients)
        .fetch_all(&state.pool)
        .await
        .map_err(Into::into)
}

async fn deliver_one(
    state: &AppState,
    client: &reqwest::Client,
    message_id: i64,
    conversation_id: i64,
    sender_id: i64,
    content: &str,
) -> anyhow::Result<()> {
    let tokens = recipients_with_tokens(state, conversation_id, message_id, sender_id).await?;
    if tokens.is_empty() {
        return Ok(()); // 안읽은 참여자가 없거나, 있어도 등록된 기기가 없다.
    }

    let (sender_name,): (String,) =
        sqlx::query_as("SELECT COALESCE(NULLIF(nickname, ''), username) FROM users WHERE id = $1")
            .bind(sender_id)
            .fetch_optional(&state.pool)
            .await?
            .unwrap_or_default();

    let lang = &state.config.default_lang;
    let body = if content.trim().is_empty() {
        crate::i18n::translate(lang, "push.chat.attachment_body")
    } else {
        truncate_body(content)
    };

    let payload: Vec<serde_json::Value> = tokens
        .iter()
        .map(|(_, token)| {
            serde_json::json!({
                "to": token,
                "title": sender_name,
                "body": body,
                "data": { "type": "chat_message", "conversationId": conversation_id, "messageId": message_id },
            })
        })
        .collect();

    let resp = client
        .post(EXPO_PUSH_URL)
        .timeout(std::time::Duration::from_secs(10))
        .json(&payload)
        .send()
        .await?;
    if !resp.status().is_success() {
        anyhow::bail!("Expo push API 응답 {}", resp.status());
    }
    let parsed: serde_json::Value = resp.json().await?;
    forget_dead_tokens(state, &tokens, &parsed).await;
    Ok(())
}

/// Expo 응답 티켓을 훑어 `DeviceNotRegistered`로 답한 토큰을 지운다 — 실패해도(응답 형식이
/// 예상과 다르면) 이번 발송 자체를 실패로 되돌리지 않는다(이미 보낸 알림은 보낸 것이다).
async fn forget_dead_tokens(state: &AppState, tokens: &[(i64, String)], parsed: &serde_json::Value) {
    let Some(tickets) = parsed.get("data").and_then(|d| d.as_array()) else {
        return;
    };
    for (ticket, (_, token)) in tickets.iter().zip(tokens.iter()) {
        if ticket.get("status").and_then(|s| s.as_str()) != Some("error") {
            continue;
        }
        let code = ticket.get("details").and_then(|d| d.get("error")).and_then(|e| e.as_str()).unwrap_or("");
        if crate::domain::chat::should_forget_push_token(code) {
            if let Err(e) = sqlx::query("DELETE FROM chat_push_tokens WHERE token = $1")
                .bind(token)
                .execute(&state.pool)
                .await
            {
                tracing::warn!("[chat-push] 죽은 토큰 정리 실패: {e}");
            }
        }
    }
}

fn truncate_body(content: &str) -> String {
    if content.chars().count() <= BODY_MAX_CHARS {
        content.to_string()
    } else {
        let head: String = content.chars().take(BODY_MAX_CHARS).collect();
        format!("{head}…")
    }
}

async fn mark_delivered(state: &AppState, id: i64) {
    if let Err(e) = sqlx::query("UPDATE chat_push_deliveries SET status = 'delivered' WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await
    {
        tracing::error!("[chat-push] 상태 갱신 실패 (delivery {id}): {e}");
    }
}

/// 발송 실패를 기록한다 — 지수 백오프로 재시도하고, 상한을 넘으면 데드레터로 내린다.
async fn mark_failure(state: &AppState, id: i64, attempts: i32, err: &str) {
    let next = attempts + 1;
    if next >= MAX_ATTEMPTS {
        tracing::error!("[chat-push] 발송 {MAX_ATTEMPTS}회 실패 — 데드레터(delivery {id}): {err}");
        if let Err(e) = sqlx::query(
            "UPDATE chat_push_deliveries SET status = 'failed', attempts = $2, last_error = $3 WHERE id = $1",
        )
        .bind(id)
        .bind(next)
        .bind(err.chars().take(500).collect::<String>())
        .execute(&state.pool)
        .await
        {
            tracing::error!("[chat-push] 실패 기록 갱신 실패(delivery {id}): {e}");
        }
        return;
    }
    let backoff = 30i32 * (1 << (next - 1)); // 30s,60s,120s,240s,480s
    tracing::warn!("[chat-push] 발송 실패({next}회차) — {backoff}초 뒤 재시도(delivery {id}): {err}");
    if let Err(e) = sqlx::query(
        "UPDATE chat_push_deliveries
         SET attempts = $2, last_error = $3, next_attempt_at = now() + make_interval(secs => $4)
         WHERE id = $1",
    )
    .bind(id)
    .bind(next)
    .bind(err.chars().take(500).collect::<String>())
    .bind(backoff)
    .execute(&state.pool)
    .await
    {
        tracing::error!("[chat-push] 실패 기록 갱신 실패(delivery {id}): {e}");
    }
}
