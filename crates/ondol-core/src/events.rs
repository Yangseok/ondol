//! 도메인 이벤트 버스 (D-258) — `handlers/api/webhooks.rs`에서 승격.
//!
//! `emit_event()`는 지금 소비자 둘을 직접 호출한다: 구독 중인 웹훅 큐잉(기존) +
//! SNS 자동화 규칙 평가(D-258, Phase 2). 콜백 레지스트리를 만들지 않은 건 의도다 —
//! 소비자가 둘뿐인데 일반화하면 추측성 설계가 된다. 세 번째 소비자가 생기면 그때
//! 레지스트리로 다시 뽑는다(D-030의 "두 번째 소비자가 경계를 증명한 뒤 추출" 그대로,
//! 지금은 그 추출을 한 번 더 미루는 것이 맞다).

use serde_json::json;

use crate::AppState;

/// 이벤트 발생 → ① 구독 중인 활성 웹훅마다 전송 대기(delivery) 적재, ② 매칭되는 SNS 자동화
/// 규칙 평가(D-258). **의도된 best-effort**: 적재/평가 실패가 본 요청(글 작성 등)을 막으면
/// 안 되므로 오류는 전파하지 않는다 — 단 은닉하지 않고 로그로 드러낸다 (D-100 후속).
pub async fn emit_event(state: &AppState, event_type: &str, payload: serde_json::Value) {
    emit_to_webhooks(state, event_type, &payload).await;
    crate::socialpub::rules::evaluate_event_rules(state, event_type, &payload).await;
}

async fn emit_to_webhooks(state: &AppState, event_type: &str, payload: &serde_json::Value) {
    let hooks: Vec<(i64, String)> = match sqlx::query_as("SELECT id, events FROM api_webhooks WHERE is_active")
        .fetch_all(&state.pool)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("[events] 웹훅 구독 조회 실패 — {event_type} 이벤트 유실: {e}");
            return;
        }
    };
    if hooks.is_empty() {
        return;
    }
    let body = json!({ "event": event_type, "data": payload }).to_string();
    for (id, events) in hooks {
        if events.split_whitespace().any(|e| e == event_type) {
            let event_id = uuid::Uuid::new_v4().simple().to_string();
            if let Err(e) = sqlx::query(
                "INSERT INTO api_webhook_deliveries(webhook_id, event_type, event_id, payload) VALUES($1,$2,$3,$4)",
            )
            .bind(id)
            .bind(event_type)
            .bind(&event_id)
            .bind(&body)
            .execute(&state.pool)
            .await
            {
                tracing::error!("[events] 웹훅 전송 적재 실패 (webhook {id}, {event_type}): {e}");
            }
        }
    }
}
