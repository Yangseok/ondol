-- 연속 거절 횟수 (§11-2, D-226) — 실수로 한 번 거절해도 곧장 다시 요청할 수 있어야 한다.
-- FRIEND_REREQUEST_DAYS 유예는 이 값이 FRIEND_REJECT_STRIKES(3) 이상일 때만 걸린다.
-- 수락되면 0으로 리셋(`set_status` 의 CASE), pending 되살리기(재요청 허용)는 건드리지
-- 않는다 — 지금까지 몇 번 거절당했는지의 기억은 유예 재계산에만 쓰인다.
ALTER TABLE chat_friends ADD COLUMN IF NOT EXISTS reject_streak SMALLINT NOT NULL DEFAULT 0;
