-- 채팅 신고 (§11-3, D-171) — feature `chat` 전용.
--
-- **기존 `reports` 테이블을 쓰지 않는 이유**: 그 테이블은 `post_id`/`comment_id` 전용이라 대상을
-- 표현할 수 없고, 컬럼을 더 붙이면 게시판 신고와 채팅 신고가 한 테이블에서 섞여 어느 쪽 규칙도
-- 명확하지 않게 된다.

CREATE TABLE IF NOT EXISTS chat_reports (
    id BIGSERIAL PRIMARY KEY,
    reporter_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- 신고 대상 회원. 탈퇴하면 NULL 이 되지만 **신고는 남는다**(패턴 분석·라벨).
    reported_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    conversation_id BIGINT REFERENCES chat_conversations(id) ON DELETE SET NULL,
    -- **FK 를 걸지 않는다**: 원본이 지워져도 신고는 남아야 한다. 삭제가 신고를 지우면
    -- 지우고 도망가는 것이 통한다(§11-4 2-2 로 삭제가 가능해진다).
    message_id BIGINT,
    reason TEXT NOT NULL CHECK (reason IN ('spam', 'abuse', 'sexual', 'illegal', 'other')),
    detail TEXT NOT NULL DEFAULT '' CHECK (length(detail) <= 1000),
    -- **이 테이블의 핵심.** 신고 시점의 메시지 사본(대상 ± 앞뒤 5건).
    --
    -- 두 가지를 동시에 한다: ① 원본이 지워져도 판단할 수 있고, ② 관리자가 **대화 전체를
    -- 열람하지 않아도 된다** — 사적 대화의 열람 범위를 신고된 구간으로 좁히는 것이
    -- 프라이버시 경계다(`domain::chat::REPORT_SNAPSHOT_CONTEXT`).
    snapshot JSONB NOT NULL DEFAULT '[]'::jsonb,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'actioned', 'dismissed')),
    handled_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    handled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 같은 메시지를 같은 사람이 두 번 신고하지 못하게. 대화 전체 신고(message_id NULL)는
-- PG 가 NULL 을 서로 다른 값으로 보므로 여러 번 가능하다 — 맥락이 매번 다를 수 있어 그게 맞다.
CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_reports_dedup
    ON chat_reports (reporter_id, message_id) WHERE message_id IS NOT NULL;

-- 관리자 큐가 도는 경로: 미처리 먼저, 최신순.
CREATE INDEX IF NOT EXISTS idx_chat_reports_queue ON chat_reports (status, id DESC);
-- 같은 사람이 반복 신고당하는 패턴 조회 (FK 커버 겸용).
CREATE INDEX IF NOT EXISTS idx_chat_reports_reported ON chat_reports (reported_user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_chat_reports_reporter ON chat_reports (reporter_id);
CREATE INDEX IF NOT EXISTS idx_chat_reports_conversation ON chat_reports (conversation_id);
CREATE INDEX IF NOT EXISTS idx_chat_reports_handled_by ON chat_reports (handled_by);
