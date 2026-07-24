-- ML 분류·탐지 Phase 0 — 라벨 보존 (D-136).
-- 글/댓글은 하드 삭제(admin/content.rs·post/write.rs·comment.rs)라 관리자 판정 라벨이 증발했다.
-- 삭제 직전 본문 스냅샷 + 조치 종류를 이 테이블에 남겨, 나중에 학습 라벨로 쓴다.
-- 원본(post/comment)은 삭제되므로 target_id에 FK를 걸지 않는다(보존이 목적).
CREATE TABLE IF NOT EXISTS moderation_events (
    id           BIGSERIAL PRIMARY KEY,
    target_kind  TEXT   NOT NULL,                 -- 'post' | 'comment'
    target_id    BIGINT NOT NULL,                 -- 원본 id (원본은 삭제될 수 있음 → FK 없음)
    action       TEXT   NOT NULL,                 -- 'admin_delete' | 'author_delete' | 'report_spam' | 'report_dismiss'
    actor_id     BIGINT,                          -- 조치한 관리자/작성자 (NULL = 게스트/시스템)
    board_id     BIGINT,                          -- 맥락(게시판별 스팸율·자동 태깅 분석용)
    author_id    BIGINT,                          -- 원본 작성자(회원, 게스트면 NULL)
    guest_name   TEXT   NOT NULL DEFAULT '',
    title        TEXT   NOT NULL DEFAULT '',      -- 스냅샷(글 제목; 댓글은 빈값)
    body         TEXT   NOT NULL DEFAULT '',      -- 스냅샷 본문 — 라벨 학습 입력
    reason       TEXT   NOT NULL DEFAULT '',      -- 내부 메모(관리자 전용, i18n 대상 아님)
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 라벨 추출 쿼리(WHERE action='admin_delete' 등)를 빠르게.
CREATE INDEX IF NOT EXISTS idx_moderation_events_kind_action ON moderation_events (target_kind, action);
CREATE INDEX IF NOT EXISTS idx_moderation_events_created ON moderation_events (created_at);

-- 신고(reports)의 처리 결과를 라벨로 승격. 기존 resolved(bool)는 "처리 여부"만 담아 라벨이 약했다.
-- 'pending' = 미처리, 'spam' = 신고가 정당(악성 확정), 'dismissed' = 기각(오신고).
ALTER TABLE reports ADD COLUMN IF NOT EXISTS resolution TEXT NOT NULL DEFAULT 'pending';
