-- 채팅 (D-169, 기획 D-137 §5-B) — **그룹이 기본**이고 1:1 은 참여자 2명인 대화의 특수 케이스다.
-- 기존 세션 기반 쪽지(messages)와는 별개 스키마다: 쪽지는 sender/receiver 고정 1:1 이라
-- 참여자가 늘어나는 순간 구조가 깨진다.
--
-- feature `chat` 이 켜졌을 때만 적용된다 (D-163) — 게시판만 쓰는 파생 사이트가
-- 채팅 4테이블을 떠안을 이유가 없다.

CREATE TABLE IF NOT EXISTS chat_conversations (
    id BIGSERIAL PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('direct', 'group')),
    -- 그룹명. direct 는 상대 이름을 클라이언트가 그리므로 빈 문자열.
    title TEXT NOT NULL DEFAULT '' CHECK (length(title) <= 100),
    created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- 목록 정렬용 — 마지막 메시지 시각(없으면 생성 시각으로 대체해 정렬).
    last_message_at TIMESTAMPTZ,
    -- 1:1 중복 방지의 **DB 방어선** (D-138 의 원칙: 응용이 먼저 확인해도 경합은 DB 가 막는다).
    -- 'min:max' 로 정규화한 두 회원 id. group 은 NULL 이며 PG 의 UNIQUE 는 NULL 을 서로 다른
    -- 값으로 보므로 그룹 대화는 얼마든지 만들 수 있다.
    direct_key TEXT UNIQUE
);
CREATE INDEX IF NOT EXISTS idx_chat_conversations_created_by ON chat_conversations(created_by);

CREATE TABLE IF NOT EXISTS chat_participants (
    conversation_id BIGINT NOT NULL REFERENCES chat_conversations(id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'member')),
    -- 안읽음 = 이 값보다 큰 id 의 메시지 중 내가 보내지 않은 것 (domain::chat::is_unread 와 동일 규칙)
    last_read_message_id BIGINT,
    joined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (conversation_id, user_id)
);
-- "내 대화 목록"이 매번 도는 경로 — user_id 선행 인덱스가 FK 커버까지 겸한다 (D-138 3주차).
CREATE INDEX IF NOT EXISTS idx_chat_participants_user ON chat_participants(user_id, conversation_id);

CREATE TABLE IF NOT EXISTS chat_messages (
    id BIGSERIAL PRIMARY KEY,
    conversation_id BIGINT NOT NULL REFERENCES chat_conversations(id) ON DELETE CASCADE,
    -- 탈퇴 회원의 메시지는 남기고 작성자만 지운다(대화 맥락이 통째로 사라지면 남은 참여자가 곤란).
    sender_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    content TEXT NOT NULL CHECK (length(content) BETWEEN 1 AND 4000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- 커서 페이지네이션(before=<id> 로 과거 방향) 전용 — (대화, id DESC)
CREATE INDEX IF NOT EXISTS idx_chat_messages_conv ON chat_messages(conversation_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_chat_messages_sender ON chat_messages(sender_id);

-- Expo 푸시 토큰 (D-137 §5-E) — 회원 1명이 기기 여러 대를 가질 수 있다.
CREATE TABLE IF NOT EXISTS chat_push_tokens (
    id BIGSERIAL PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token TEXT NOT NULL UNIQUE,
    platform TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_chat_push_tokens_user ON chat_push_tokens(user_id);
