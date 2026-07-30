-- 친구 (§11-2, D-171) — 승인제. feature `chat` 전용.
--
-- **관계는 행 하나다.** 양방향으로 미러링하지 않는다: 두 행으로 두면 수락·거절·차단이 두 곳을
-- 고쳐야 하고, 한쪽만 고쳐지는 순간 "나는 친구인데 상대는 아니다"가 생긴다.
-- 방향은 `requester_id` 가 갖고, 조회하는 쪽이 자기 기준으로 해석한다
-- (`domain::chat::friend_request_outcome` 이 그 해석의 정본).

CREATE TABLE IF NOT EXISTS chat_friends (
    id BIGSERIAL PRIMARY KEY,
    -- 요청을 **보낸** 사람. 이 값이 방향의 유일한 근거다.
    requester_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- 요청을 **받은** 사람.
    addressee_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- 순서 무관 정규화 키 'min:max' (`domain::chat::pair_key`).
    --
    -- **UNIQUE 의 근거이자 이 테이블의 핵심 방어선이다.** 같은 두 사람 사이에 행이 둘 생기면
    -- 한쪽은 친구이고 한쪽은 아닌 상태가 만들어진다. 응용이 먼저 확인해도 **동시 요청은 DB 가
    -- 막는다**(D-138 의 원칙) — 특히 교차 요청은 두 사람이 같은 순간에 누르는 흐름이라
    -- 경합이 이론이 아니라 일상이다.
    pair_key TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'accepted', 'rejected')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- 수락·거절 시각. 거절 유예(7일)의 기준점이며, 아직 응답이 없으면 NULL.
    responded_at TIMESTAMPTZ,
    -- 자기 자신과는 친구가 될 수 없다 — 도메인도 막지만 DB 도 막는다(경로가 늘어도 유지된다).
    CONSTRAINT chat_friends_not_self CHECK (requester_id <> addressee_id)
);

-- "내 친구 목록"과 "받은 요청함"이 매번 도는 경로. 관계가 행 하나이므로 **두 방향 모두**
-- 인덱스가 필요하다 — 한쪽만 두면 다른 방향 조회가 전체 스캔이 된다.
CREATE INDEX IF NOT EXISTS idx_chat_friends_requester ON chat_friends(requester_id, status);
CREATE INDEX IF NOT EXISTS idx_chat_friends_addressee ON chat_friends(addressee_id, status);

-- 차단 (§11-3) — 친구보다 **센** 관계다. 여기 행이 있으면 친구 요청도, direct 대화도 막힌다.
--
-- 방향이 있다: 내가 차단한 것과 상대가 나를 차단한 것은 다른 사실이다(해제할 수 있는 사람이
-- 다르다). 다만 **판정은 어느 방향이든 차단으로 본다** — 차단한 쪽만 막으면 차단당한 쪽이
-- 계속 말을 걸 수 있다.
CREATE TABLE IF NOT EXISTS chat_blocks (
    id BIGSERIAL PRIMARY KEY,
    -- 차단한 사람
    blocker_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- 차단된 사람
    blocked_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- 같은 사람을 두 번 차단할 수는 없다(해제가 애매해진다).
    UNIQUE (blocker_id, blocked_id),
    CONSTRAINT chat_blocks_not_self CHECK (blocker_id <> blocked_id)
);
-- "내가 차단한 목록"(설정 화면)과 "나를 차단한 사람"(판정) 양방향.
CREATE INDEX IF NOT EXISTS idx_chat_blocks_blocker ON chat_blocks(blocker_id);
CREATE INDEX IF NOT EXISTS idx_chat_blocks_blocked ON chat_blocks(blocked_id);
