-- 채팅 푸시 발송 큐 (§5-E, D-137, M5) — feature `chat` 전용.
--
-- 메시지 저장 직후(`send_message` 핸들러) 이 큐에 한 행을 적재하고, 실제 Expo 발송은
-- 백그라운드 워커가 한다 — 웹훅 전송 큐(`api_webhook_deliveries`)와 같은 골격.
--
-- 수신자 계산(안읽음·뮤트 판정)은 **적재 시점이 아니라 발송 시점**에 한다: 적재와 발송
-- 사이에 참여자가 이미 웹소켓으로 읽었으면 조용히 건너뛴다 — "오프라인 참여자에게만"이라는
-- 설계 의도(CHAT-APP-PLAN.md §5-E)가 그 순간의 상태를 봐야 성립한다. 그래서 이 테이블은
-- 수신자 목록이 아니라 **메시지 하나**만 가리킨다.
CREATE TABLE IF NOT EXISTS chat_push_deliveries (
    id BIGSERIAL PRIMARY KEY,
    message_id BIGINT NOT NULL REFERENCES chat_messages(id) ON DELETE CASCADE,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'delivered', 'failed')),
    attempts INT NOT NULL DEFAULT 0,
    last_error TEXT,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_chat_push_deliveries_pending
    ON chat_push_deliveries(next_attempt_at) WHERE status = 'pending';
