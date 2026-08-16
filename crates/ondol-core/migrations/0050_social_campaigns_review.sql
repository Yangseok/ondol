-- D-259: SNS 마케팅 Phase 2.5 — 캠페인(social_campaigns) + 승인 흐름(social_post_revisions).

-- 캠페인 — 마케터의 사고 단위(§4-2). 선택 사항이라 포스트는 campaign_id NULL이어도 성립한다.
CREATE TABLE IF NOT EXISTS social_campaigns (
    id           BIGSERIAL PRIMARY KEY,
    name         TEXT NOT NULL,
    utm_source   TEXT NOT NULL DEFAULT '',   -- 비우면 채널 kind를 자동 사용
    utm_campaign TEXT NOT NULL DEFAULT '',   -- 비우면 슬러그 자동 사용(아래 slugify)
    starts_on    DATE,
    ends_on      DATE,
    is_archived  BOOLEAN NOT NULL DEFAULT FALSE,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 수정 이력(§4-4) — wiki_revisions 와 같은 모양. 검토 화면에서 승인자가 직접 고칠 수 있으므로
-- "누가 무엇을 바꿨나"가 남지 않으면 분쟁이 해결되지 않는다.
CREATE TABLE IF NOT EXISTS social_post_revisions (
    id          BIGSERIAL PRIMARY KEY,
    post_id     BIGINT NOT NULL REFERENCES social_posts(id) ON DELETE CASCADE,
    body        TEXT NOT NULL,
    editor_id   BIGINT REFERENCES users(id) ON DELETE SET NULL,
    editor_name TEXT NOT NULL DEFAULT '',   -- 탈퇴 후에도 이력이 읽히도록(wiki 관례)
    reason      TEXT NOT NULL DEFAULT '',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_social_rev_post ON social_post_revisions (post_id, id DESC);

-- social_posts 확장: 캠페인 연결 + 반려 사유(작성자에게 보일 문구) +
-- 승인자(누가 승인했나, 승인자 본인 재수정 시 승인 유지 판정에 씀).
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS campaign_id BIGINT REFERENCES social_campaigns(id) ON DELETE SET NULL;
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS reject_reason TEXT NOT NULL DEFAULT '';
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS approved_by BIGINT REFERENCES users(id) ON DELETE SET NULL;
-- review 상태에는 social_deliveries 를 아직 만들지 않는다 — 검토 중 문구가 바뀔 수 있고,
-- §7-2 는 "확정 시점"에 채널별 문구를 굳히는 것이지 검토 대기 중에 굳히라는 뜻이 아니다.
-- 그래서 작성 시점에 고른 채널을 여기 임시로 들고 있다가, 승인 시점에 delivery로 바꾼다.
ALTER TABLE social_posts ADD COLUMN IF NOT EXISTS pending_account_ids TEXT NOT NULL DEFAULT '';

-- status 는 CHECK 제약이 없는 TEXT라(기존 draft/scheduled/publishing/done/failed) 스키마
-- 변경 없이 'review' 값을 코드에서 더 쓴다 — draft → review → scheduled → publishing → done|failed.
