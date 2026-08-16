-- D-260: SNS 마케팅 Phase 3 — 슬롯 큐(§10-3) + 에버그린 재활용(§10-4).

-- 정기 발행 슬롯. PRD §10-7의 weekday/at_time 두 컬럼 대신 social_rules.trigger_spec과
-- 같은 형식("TUE,THU@20:00")을 쓴다 — domain::social_rule::{parse_schedule,schedule_due}를
-- 그대로 재사용해(D-258에서 이미 TDD로 검증됨) 자정 넘는 경계 같은 걸 또 따로 안 만든다.
CREATE TABLE IF NOT EXISTS social_slots (
    id             BIGSERIAL PRIMARY KEY,
    trigger_spec   TEXT NOT NULL,
    account_ids    TEXT NOT NULL DEFAULT '',
    is_active      BOOLEAN NOT NULL DEFAULT TRUE,
    -- 조용한 정지 감지(social_rules.last_run_at)와 같은 자리 — 슬롯도 마지막으로 채워진
    -- 시각을 몰라 매 틱 재판정해야 한다면 같은 창 안에서 여러 번 채워버린다.
    last_filled_at TIMESTAMPTZ,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 재활용 대상 표시(§10-4) + 큐 순서 + 추적.
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS is_evergreen BOOLEAN NOT NULL DEFAULT FALSE;
-- 이 글을 마지막으로 재활용 큐에서 꺼내 새 초안을 만든 시각. NULL = 한 번도 안 꺼냄.
-- 큐 순서(오래 안 꺼낸 것부터, NULLS FIRST)와 "너무 최근에 또 꺼내지 않기"에 쓴다.
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS evergreen_recycled_at TIMESTAMPTZ;
-- 이 글이 어느 슬롯 채움으로 만들어졌나(추적용 — rule_id와 같은 자리).
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS slot_id BIGINT REFERENCES social_slots(id) ON DELETE SET NULL;
