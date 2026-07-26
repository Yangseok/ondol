-- 관리자 감사 로그 (D-138) — 권한·금전 조작의 행위자 추적.
--
-- 배경: is_admin 변경·강제탈퇴·계정병합·포인트 수동조정·역할 권한 변경은 되돌리기 어렵고
-- 분쟁의 소지가 큰데, **누가 언제 무엇을 했는지 남는 곳이 전혀 없었다**.
-- 권한 경계 수선(D-138 5~9)으로 승격 경로는 막았지만, 사고가 나면 원인 규명이 불가능한 상태는
-- 그대로다 — 방어와 추적은 별개의 층이다.
--
-- 범위는 **권한·금전에 한정**한다. 모든 관리자 쓰기를 미들웨어로 기록하면 커버리지는 넓지만
-- "무엇을 어떻게 바꿨는지"를 알 수 없어(경로만 남음) 정작 원인 규명에 쓸 수 없고 테이블만 커진다.
CREATE TABLE IF NOT EXISTS admin_audit_log (
    id BIGSERIAL PRIMARY KEY,
    -- 행위자. 계정이 나중에 삭제돼도 기록은 남아야 하므로 SET NULL + 이름 스냅샷.
    actor_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    actor_name TEXT NOT NULL DEFAULT '',
    -- 조작 종류: admin_grant | admin_revoke | member_delete | member_merge
    --          | point_adjust | role_caps_change
    action TEXT NOT NULL,
    -- 대상(회원 id·그룹 id 등). 대상이 지워질 수 있으므로 FK 를 걸지 않는다.
    target_kind TEXT NOT NULL DEFAULT '',
    target_id BIGINT,
    target_name TEXT NOT NULL DEFAULT '',
    -- 사람이 읽을 상세(변경 전후·사유·금액). 자유 텍스트 — 조회는 목록/필터로 충분하다.
    detail TEXT NOT NULL DEFAULT '',
    ip TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_admin_audit_created ON admin_audit_log (id DESC);
CREATE INDEX IF NOT EXISTS idx_admin_audit_actor ON admin_audit_log (actor_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_admin_audit_action ON admin_audit_log (action, id DESC);
