-- 대화별 설정 + 메시지 검색 (§11-4 2-6/2-7, D-171). feature `chat` 전용.

-- ── 알림 끄기 · 고정 · 숨김 (2-6) ────────────────────────────────────────────
-- **참여자 행에 둔다**: 사람마다 다른 값이다. 대화 행에 두면 한 사람이 고정하면 모두에게
-- 고정되고, 한 사람이 알림을 끄면 모두가 못 받는다.

-- **시각이지 불리언이 아니다** — "1시간만 끄기"처럼 기간을 고를 수 있어야 하고, 그러려면
-- 켜고 끄는 두 상태로는 표현되지 않는다. 지난 시각은 자동으로 풀린다(판정이 시각 비교라
-- 별도의 해제 작업이 필요 없다). 무기한은 아주 먼 미래 시각으로 표현한다.
ALTER TABLE chat_participants ADD COLUMN IF NOT EXISTS muted_until TIMESTAMPTZ;

-- 고정 시각. 고정끼리는 **나중에 고정한 것이 위**라서 불리언이 아니라 시각이다
-- (가장 최근 의도를 존중한다).
ALTER TABLE chat_participants ADD COLUMN IF NOT EXISTS pinned_at TIMESTAMPTZ;

-- 숨김 시각. **숨김은 나가기와 다르다** — 대화에서 빠지는 것이 아니라 목록에서 잠시 치우는
-- 것이고, 새 메시지가 오면 돌아온다. 그래서 판정은 "숨겼는가"가 아니라
-- "숨긴 뒤로 새 메시지가 없었는가"다(`domain::chat::is_hidden_from_list`).
--
-- 값을 비우는 방식(새 메시지가 오면 UPDATE)이 아니라 **비교로** 판정하는 이유:
-- 비우려면 메시지가 올 때마다 모든 참여자의 행을 고쳐야 하고, 그건 메시지 한 건이 만드는
-- 일을 참여자 수에 비례하게 만든다(D-156 "상한 없는 증폭"과 같은 함정).
ALTER TABLE chat_participants ADD COLUMN IF NOT EXISTS hidden_at TIMESTAMPTZ;

-- 목록 정렬이 "고정 먼저, 그다음 최근 활동순"이라 고정 여부가 인덱스에 들어가야 한다.
CREATE INDEX IF NOT EXISTS idx_chat_participants_pinned
    ON chat_participants(user_id, pinned_at DESC NULLS LAST);

-- ── 메시지 검색 (2-7) ────────────────────────────────────────────────────────
-- 검색 방식은 게시글 검색과 **같다**(D-083 pg_trgm GIN) — 두 검색이 다른 방식이면
-- "게시판에서는 찾아지는데 대화에서는 안 찾아지는" 말이 생긴다.
--
-- 부분 인덱스가 아닌 이유: 삭제된 메시지를 제외하는 조건(`deleted_at IS NULL`)은 쿼리에
-- 있지만, 인덱스에 넣으면 삭제 시 인덱스가 갱신되며 잠금 범위가 넓어진다. 삭제는 드물고
-- 검색은 잦으므로 인덱스는 단순하게 둔다.
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE INDEX IF NOT EXISTS idx_chat_messages_content_trgm
    ON chat_messages USING gin (content gin_trgm_ops);
