-- D-253: SNS 홍보 발행 (Phase 1) — 설계는 docs/SOCIAL-PUBLISHING.md.
--
-- 아웃바운드 전송에 필요한 것은 이미 다 있었다: 큐/재시도는 api_webhook_deliveries,
-- 클레임/좀비회수는 mail_queue, 자격증명 암호화는 crypto.rs(D-071), 워커는 spawn_periodic.
-- 그래서 이 스키마는 새 발명이 아니라 **기존 두 큐의 모양을 그대로 따른 것**이다.

-- 채널 계정 — 자격증명은 crypto.rs(AES-256-GCM)로 암호화해 넣는다.
-- 평문 보관은 하지 않는다: 유출 시 SNS 계정 자체가 넘어가고, 웹훅 URL처럼
-- "URL 자체가 자격증명"인 채널도 있다.
CREATE TABLE IF NOT EXISTS social_accounts (
    id             BIGSERIAL PRIMARY KEY,
    kind           TEXT NOT NULL,                    -- telegram | discord
    label          TEXT NOT NULL DEFAULT '',         -- 운영자가 알아볼 이름
    credential     TEXT NOT NULL,                    -- base64(nonce || ciphertext)
    target         TEXT NOT NULL DEFAULT '',         -- telegram: chat_id (discord는 URL에 포함)
    is_active      BOOLEAN NOT NULL DEFAULT TRUE,
    -- 401/403을 받으면 켠다. 재시도로는 절대 풀리지 않는 상태라 사람이 봐야 한다(§7-1 Auth).
    needs_reauth   BOOLEAN NOT NULL DEFAULT FALSE,
    last_error     TEXT NOT NULL DEFAULT '',
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 발행 단위 — 운영자가 한 번 "올려"라고 한 것.
CREATE TABLE IF NOT EXISTS social_posts (
    id            BIGSERIAL PRIMARY KEY,
    author_id     BIGINT REFERENCES users(id) ON DELETE SET NULL,
    body          TEXT NOT NULL DEFAULT '',
    link_url      TEXT NOT NULL DEFAULT '',
    image_path    TEXT NOT NULL DEFAULT '',
    utm_campaign  TEXT NOT NULL DEFAULT '',
    -- 자동 초안(Phase 2)의 원본. 발행 직전 "원본이 아직 살아있나"를 확인하는 근거가 된다.
    source_kind   TEXT NOT NULL DEFAULT 'manual',    -- manual | post | product
    source_id     BIGINT,
    -- AI 초안 여부(Phase 2, §12-4). 성과 비교("AI 초안이 실제로 나은가")에 쓰려고 미리 둔다.
    origin        TEXT NOT NULL DEFAULT 'manual',    -- manual | ai_edited | ai_asis
    -- draft → scheduled → publishing → done | failed
    status        TEXT NOT NULL DEFAULT 'draft',
    scheduled_at  TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- 캘린더가 기본 화면이라(§4-1) 기간 조회가 가장 잦다. 초안은 캘린더에 뜨지 않으므로 제외.
CREATE INDEX IF NOT EXISTS idx_social_posts_cal
    ON social_posts (scheduled_at) WHERE status <> 'draft';

-- 전달 = (발행 단위 × 채널). 재시도·성공·실패는 전부 이 단위로 기록된다.
-- api_webhook_deliveries 와 같은 모양(status/attempts/next_attempt_at/부분 인덱스).
CREATE TABLE IF NOT EXISTS social_deliveries (
    id              BIGSERIAL PRIMARY KEY,
    post_id         BIGINT NOT NULL REFERENCES social_posts(id) ON DELETE CASCADE,
    account_id      BIGINT NOT NULL REFERENCES social_accounts(id) ON DELETE CASCADE,
    -- 이 채널에 **실제로 나갈 문구**. 발행 시점이 아니라 큐 적재 시점에 확정한다(§7-2) —
    -- 발행 때 잘라내면 무엇이 나갔는지 아무도 모르고, 미리보기가 거짓말이 된다.
    rendered_body   TEXT NOT NULL DEFAULT '',
    status          TEXT NOT NULL DEFAULT 'pending', -- pending | sending | sent | failed
    attempts        INT NOT NULL DEFAULT 0,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    claimed_at      TIMESTAMPTZ,                     -- 죽은 프로세스가 남긴 claim 회수용
    failure_kind    TEXT NOT NULL DEFAULT '',        -- transient | auth | invalid (§7-1)
    external_ref    TEXT NOT NULL DEFAULT '',        -- 외부 포스트 ID
    last_error      TEXT NOT NULL DEFAULT '',
    sent_at         TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- 워커가 매 틱마다 던지는 "지금 보낼 것" 질의 전용.
CREATE INDEX IF NOT EXISTS idx_social_deliv_due
    ON social_deliveries (status, next_attempt_at);
CREATE INDEX IF NOT EXISTS idx_social_deliv_post
    ON social_deliveries (post_id, id);
