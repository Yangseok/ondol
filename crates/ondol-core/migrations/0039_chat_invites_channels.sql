-- 초대 링크 · 공개 채널 (§11-5, D-171). feature `chat` 전용.

-- ── 세 번째 대화 종류 (channel) ──────────────────────────────────────────────
-- direct 는 참여자가 고정이고, group 은 방장이 초대해야 들어온다. **채널은 스스로 들어온다** —
-- 그래서 참여 경로(디렉터리·초대 링크)와 상한 정책이 앞의 둘과 다르다.
ALTER TABLE chat_conversations DROP CONSTRAINT IF EXISTS chat_conversations_kind_check;
ALTER TABLE chat_conversations ADD CONSTRAINT chat_conversations_kind_check
    CHECK (kind IN ('direct', 'group', 'channel'));

-- 공개 여부. **기본은 private** 다 — 뼈대에서 기본값이 공개면, 설정을 모르고 만든 대화가
-- 디렉터리에 나타난다. 열리는 쪽은 언제나 명시적 선택이어야 한다.
ALTER TABLE chat_conversations ADD COLUMN IF NOT EXISTS visibility TEXT NOT NULL
    DEFAULT 'private' CHECK (visibility IN ('private', 'public'));

-- 공개 채널 주소. 링크·검색에 쓰이는 사람이 읽는 식별자라 id 와 별도로 둔다.
-- UNIQUE 지만 NULL 은 서로 다른 값이라, 비공개 대화 수천 개가 NULL 을 공유해도 충돌하지 않는다.
ALTER TABLE chat_conversations ADD COLUMN IF NOT EXISTS slug TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_conversations_slug
    ON chat_conversations(slug) WHERE slug IS NOT NULL;

-- 공지형 — 방장만 쓴다. 판정은 `domain::chat::can_send_in`.
-- 지금까지 응용 계층이 `false` 로 하드코딩하고 있던 값이 여기서 실제 데이터가 된다.
ALTER TABLE chat_conversations ADD COLUMN IF NOT EXISTS read_only BOOLEAN NOT NULL DEFAULT FALSE;

-- 디렉터리 조회 경로: 공개 채널만 훑는다. 부분 인덱스라 비공개 대화는 인덱스에 들어가지 않는다.
CREATE INDEX IF NOT EXISTS idx_chat_conversations_public
    ON chat_conversations(created_at DESC) WHERE visibility = 'public';

-- ── 초대 링크 ────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS chat_invites (
    id BIGSERIAL PRIMARY KEY,
    conversation_id BIGINT NOT NULL REFERENCES chat_conversations(id) ON DELETE CASCADE,
    -- CSPRNG 128bit 를 base64url 로 — 추측으로 남의 대화에 들어올 수 없어야 한다.
    code TEXT NOT NULL UNIQUE,
    created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    -- **NOT NULL 이다**: 무기한 링크는 유출됐을 때 회수 수단이 폐기밖에 없고,
    -- 폐기는 누군가 유출을 알아차려야만 일어난다. 만료는 아무도 알아차리지 못해도 닫힌다.
    expires_at TIMESTAMPTZ NOT NULL,
    -- NULL = 무제한.
    max_uses INT,
    -- 파생 캐시가 아니라 **경합을 막는 카운터**다: 상한 판정과 증가를 한 UPDATE 로 묶어
    -- 동시 수락 둘이 같은 마지막 자리를 먹는 것을 막는다 (D-152).
    used_count INT NOT NULL DEFAULT 0,
    revoked_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_chat_invites_conversation
    ON chat_invites(conversation_id, created_at DESC);

-- 누가 언제 어느 링크로 들어왔는가. `used_count` 는 "몇 자리 썼는가"만 알고,
-- **누가 썼는가는 여기에만 있다** — 문제가 생겼을 때 되짚을 수 있는 유일한 기록이다.
--
-- PK 가 (invite_id, user_id) 인 것이 규칙이다: 같은 사람이 같은 링크를 다시 열어도
-- 자리를 또 먹지 않는다(나갔다 돌아오는 경우).
CREATE TABLE IF NOT EXISTS chat_invite_uses (
    invite_id BIGINT NOT NULL REFERENCES chat_invites(id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    used_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (invite_id, user_id)
);
