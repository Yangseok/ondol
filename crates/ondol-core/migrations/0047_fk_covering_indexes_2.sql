-- D-250: FK 커버링 인덱스 보강 (0017 의 후속).
--
-- 자식 테이블의 FK 열에 인덱스가 없으면 **부모 행을 지울 때마다 자식 전체를 스캔**한다
-- (PostgreSQL 이 참조 무결성을 확인해야 하므로). 0017 이후에 생긴 테이블들이 빠져 있었다.
--
-- 특히 chat_push_deliveries.message_id 가 실질적이다 — 채팅 보존 워커(D-205)가 오래된
-- 메시지를 **대량으로** 지우므로, 삭제 한 건마다 배달 이력 전체를 훑고 있었다.
CREATE INDEX IF NOT EXISTS idx_chat_push_deliveries_message_id ON chat_push_deliveries (message_id);
CREATE INDEX IF NOT EXISTS idx_chat_invite_uses_user_id       ON chat_invite_uses (user_id);
CREATE INDEX IF NOT EXISTS idx_chat_invites_created_by        ON chat_invites (created_by);
-- 회원 가입 채널 추적(D-172). api_clients 를 지울 때 users 전체를 훑지 않도록.
CREATE INDEX IF NOT EXISTS idx_users_signup_client_id         ON users (signup_client_id);
