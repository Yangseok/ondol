-- 방의 정원 · 비밀번호 (Phase 16-3 A, D-219/D-221) — feature `chat` 전용.
--
-- 로비 모델(D-219)에서 방장이 자기 방의 인원수를 조정하고, 목록엔 보이되 비밀번호로
-- 잠그는 방을 만들 수 있어야 한다. 실제로 값을 갖는 건 `kind='channel'` 뿐이다(direct·group은
-- 각자의 고정 규칙을 그대로 쓴다, `domain::chat::effective_capacity`) — 그래도 컬럼은 대화
-- 전체에 둔다: kind 별로 다른 테이블을 만들 이유가 없고, 나중에 group 도 정원을 쓰고 싶어지면
-- 컬럼이 이미 있다.
--
-- max_members: NULL = "커스텀 정원 없음" → 전역 상한(MAX_PARTICIPANTS=100)을 그대로 쓴다.
--   0 이하는 저장하지 않는다(도메인이 생성/수정 시점에 걸러 애초에 여기 오지 않는다) — 그래도
--   운영 DB에 잘못된 값이 들어올 경우를 대비해 CHECK 로 한 번 더 막는다.
ALTER TABLE chat_conversations ADD COLUMN IF NOT EXISTS max_members INT;
ALTER TABLE chat_conversations DROP CONSTRAINT IF EXISTS chat_conversations_max_members_check;
ALTER TABLE chat_conversations ADD CONSTRAINT chat_conversations_max_members_check
    CHECK (max_members IS NULL OR max_members >= 2);

-- password_hash: NULL = 자유 입장. `visibility` 와는 **직교한 축**이다 — 3-state로 만들지
-- 않는다: public+NULL=자유방, public+있음=비밀방(목록엔 뜨되 입장 시 확인), private=초대 링크
-- 전용(비밀번호는 뜻이 없다, 아는 사람만 여는 링크가 이미 그 역할이다).
ALTER TABLE chat_conversations ADD COLUMN IF NOT EXISTS password_hash TEXT;
