-- 푸시 토큰을 기기에 잇는다 (D-172) — feature `chat` 전용.
--
-- `user_devices` 와 `chat_push_tokens` 를 **합치지 않는 이유**: 푸시 토큰은 feature `chat` 뒤에
-- 있고(D-163) 기기 관리는 코어다 — 채팅을 쓰지 않는 파생 사이트도 기기 목록·원격 로그아웃은
-- 필요하다. 그래서 통합 대신 `device_id` 로 잇는다.
ALTER TABLE chat_push_tokens ADD COLUMN IF NOT EXISTS device_id TEXT;
CREATE INDEX IF NOT EXISTS idx_chat_push_tokens_device ON chat_push_tokens(user_id, device_id)
    WHERE device_id IS NOT NULL;
