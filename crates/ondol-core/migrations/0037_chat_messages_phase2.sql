-- 대화방 기능 완성 — 메시지 쪽 (§11-4 2-1/2-2/2-8/2-11, D-171). feature `chat` 전용.

-- ── 소프트 삭제 (2-2) ────────────────────────────────────────────────────────
-- **자리를 남긴다**: 흔적 없이 사라지면 대화가 어긋난 것처럼 읽히고, 남은 사람들이
-- "무슨 말에 대한 답이었는지"를 잃는다. 화면은 "삭제된 메시지입니다"를 그린다.
--
-- 본문은 **비운다**(핸들러가 응답에서 뺀다) — 삭제 후에도 본문이 흘러가면 삭제가 아니다.
-- 다만 행은 남으므로 신고 스냅샷(§11-3)과 읽음 커서는 영향받지 않는다.
ALTER TABLE chat_messages ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;
ALTER TABLE chat_messages ADD COLUMN IF NOT EXISTS deleted_by BIGINT
    REFERENCES users(id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_chat_messages_deleted_by ON chat_messages(deleted_by)
    WHERE deleted_by IS NOT NULL;

-- ── 오프라인 큐 멱등키 (2-8) ─────────────────────────────────────────────────
-- 앱이 전송 실패를 재시도할 때 **같은 메시지가 두 번 남지 않게** 한다.
-- 나중에 확인하는 방식(보내고 나서 중복을 지우기)으로는 막히지 않는다 — 두 요청이 동시에
-- 오면 둘 다 "없다"를 보고 둘 다 쓴다. 선점이 유일한 방법이다 (D-148).
ALTER TABLE chat_messages ADD COLUMN IF NOT EXISTS client_message_id UUID;
-- 대화 안에서만 유일하면 된다. NULL 은 서로 다른 값이라 키 없는 전송(웹)은 제약을 받지 않는다.
CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_messages_client_id
    ON chat_messages(conversation_id, client_message_id) WHERE client_message_id IS NOT NULL;

-- ── 본문 하한 완화 (2-1) ─────────────────────────────────────────────────────
-- 첨부만 있는 메시지는 본문이 비어 있다. "본문·첨부 둘 다 빈 메시지 금지"는 스키마로
-- 표현할 수 없으므로(첨부는 다른 테이블에 있다) **도메인 규칙**으로 옮긴다
-- (`domain::chat::is_sendable`). 스키마는 상한만 지킨다.
ALTER TABLE chat_messages DROP CONSTRAINT IF EXISTS chat_messages_content_check;
ALTER TABLE chat_messages ADD CONSTRAINT chat_messages_content_check
    CHECK (length(content) BETWEEN 0 AND 4000);

-- ── 첨부 (2-1) ───────────────────────────────────────────────────────────────
-- 업로드는 **2단계**다: 먼저 파일을 올려 행을 만들고(`message_id` NULL), 그 id 로 메시지를
-- 보낸다. 한 번에 하면 전송이 실패해 재시도할 때 파일을 다시 올려야 한다.
CREATE TABLE IF NOT EXISTS chat_attachments (
    id BIGSERIAL PRIMARY KEY,
    -- NULL = 아직 메시지에 붙지 않은 업로드. 고아 정리 워커가 이 값으로 찾는다.
    message_id BIGINT REFERENCES chat_messages(id) ON DELETE CASCADE,
    -- 올린 사람. 남의 업로드를 자기 메시지에 붙이지 못하게 하는 근거다.
    uploader_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    mime TEXT NOT NULL DEFAULT '',
    size BIGINT NOT NULL DEFAULT 0,
    -- 이미지가 아니면 NULL
    width INT,
    height INT,
    thumb_path TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_chat_attachments_message ON chat_attachments(message_id);
-- 고아 정리: 붙지 않은 채 오래된 업로드를 찾는 경로.
CREATE INDEX IF NOT EXISTS idx_chat_attachments_orphan ON chat_attachments(created_at)
    WHERE message_id IS NULL;
CREATE INDEX IF NOT EXISTS idx_chat_attachments_uploader ON chat_attachments(uploader_id);

-- ── 과거 메시지 열람 범위 (2-11) ─────────────────────────────────────────────
-- 지금은 초대된 사람이 **가입 전 대화 전부를 본다**. 사적 그룹은 그게 자연스럽지만
-- 공개 채널(§11-5)에서는 곤란하다. 기준점은 `chat_participants.joined_at` 이다.
ALTER TABLE chat_conversations ADD COLUMN IF NOT EXISTS history_visibility TEXT NOT NULL
    DEFAULT 'all' CHECK (history_visibility IN ('all', 'since_join'));

-- 전송 레이트리밋(2-4)에는 **별도 카운터를 두지 않는다**: 메시지가 이미 이 테이블에 있으므로
-- 창 안의 건수를 세면 그것이 정확한 카운터다. 인스턴스가 늘어도 답이 갈리지 않는다(D-179 의
-- 함정을 애초에 만들지 않는다). 그 조회가 인덱스를 타도록 (발신자, 시각) 인덱스를 둔다.
CREATE INDEX IF NOT EXISTS idx_chat_messages_sender_recent
    ON chat_messages(sender_id, created_at DESC);
