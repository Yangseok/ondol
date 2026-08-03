-- 채팅 신고의 시스템 등재 (§16-2, D-136 연결). feature `chat` 전용.
--
-- 지금까지 `chat_reports.reporter_id`는 사람만 전제했다(NOT NULL). ML/LLM 이 임계를 넘겨
-- 스스로 신고 큐에 올리는 경로를 열려면 "신고한 사람이 없는 신고"를 표현할 수 있어야 한다 —
-- `moderation_events.actor_id`가 이미 같은 이유로 nullable 이다(D-136, 사람이 없으면 시스템).
-- 새 컬럼을 만들지 않고 `reporter_id IS NULL`을 "시스템 등재"로 삼는다: 이미 있는 UNIQUE
-- 인덱스(reporter_id, message_id)는 NULL 을 서로 다른 값으로 보므로, 사람 신고의 중복 방지
-- 규칙에는 영향이 없다(시스템 등재는 메시지 전송 시점에 단 한 번만 판정되어 중복 소지도 없다).

ALTER TABLE chat_reports ALTER COLUMN reporter_id DROP NOT NULL;
