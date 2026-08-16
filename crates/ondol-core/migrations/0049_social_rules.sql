-- D-258: SNS 마케팅 Phase 2 — 자동화 규칙(social_rules) + 문구 템플릿(social_templates).
--
-- 슬롯 큐(social_slots)는 여기 없다 — 별도 테이블 + 성과 측정(§9)이 전제라 Phase 3다(D-256).
-- 여기 있는 "일정 트리거"는 trigger_spec 문자열 하나로 판정하는 순수 함수
-- (domain::social_rule::schedule_due)가 다루고, 슬롯 큐와는 다른 것이다.

-- 문구 템플릿 — mail_templates보다 단순하다. 언어 분기 없음(§18 다국어 발행은 여전히 미정,
-- D-256): 운영자가 템플릿 문구 자체에 어떤 언어로 쓰느냐에 맡긴다.
CREATE TABLE IF NOT EXISTS social_templates (
    id         BIGSERIAL PRIMARY KEY,
    name       TEXT NOT NULL,
    body       TEXT NOT NULL DEFAULT '',   -- mail::substitute() 의 {{key}} 치환 재사용
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 자동화 규칙 — PRD §10-7 그대로. 트리거 3종(event|schedule|condition, condition 은 Phase 3
-- 이후) · 필터(옵트인 화이트리스트) · 템플릿 · 채널 · 단계(L1/L2/L3) · 방어 6종의 설정값.
CREATE TABLE IF NOT EXISTS social_rules (
    id            BIGSERIAL PRIMARY KEY,
    name          TEXT NOT NULL,
    trigger_kind  TEXT NOT NULL,                    -- event | schedule | condition
    trigger_spec  TEXT NOT NULL DEFAULT '',          -- "post.created" | "TUE,THU@20:00"
    filter_json   TEXT NOT NULL DEFAULT '{}',        -- 대상 게시판 화이트리스트 등
    template_id   BIGINT REFERENCES social_templates(id) ON DELETE SET NULL,
    account_ids   TEXT NOT NULL DEFAULT '',          -- 공백 구분 (webhooks.events 관례와 동일)
    -- suggest=L1(제안, 사람이 눌러야 나감) | hold=L2(유예 예약) | publish=L3(즉시 발행, 화이트리스트만)
    auto_level    TEXT NOT NULL DEFAULT 'suggest',
    hold_minutes  INT NOT NULL DEFAULT 30,           -- L2 유예 (§18 결정: 기본값 그대로 채택)
    max_per_hour  INT NOT NULL DEFAULT 3,            -- 폭주 방어 (§10-5 #1)
    quiet_from    TIME,
    quiet_to      TIME,                              -- 발행 금지 시간대 (§10-5 #6)
    is_active     BOOLEAN NOT NULL DEFAULT TRUE,
    last_run_at   TIMESTAMPTZ,                       -- 조용한 정지 감지 (§10-5 #5)
    fail_streak   INT NOT NULL DEFAULT 0,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_social_rules_active ON social_rules (is_active) WHERE is_active;

-- social_posts 확장: 어느 규칙이 만들었나(추적·자동정지에 필수) + L2 유예 만료 시각 +
-- 이 포스트가 몇 건의 트리거를 흡수했나(폭주 방어의 묶음 카운터, §10-5 #1).
-- 묶음(digest)은 새 행을 안 만들고 기존 포스트에 병합하므로, "이번 시간에 몇 건 나갔나"를
-- social_posts 행 수로 세면 병합된 항목이 안 잡혀 상한이 사실상 무제한이 된다 —
-- trigger_count 합산으로 세어야 한다.
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS rule_id BIGINT REFERENCES social_rules(id) ON DELETE SET NULL;
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS hold_until TIMESTAMPTZ;
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS trigger_count INT NOT NULL DEFAULT 1;
