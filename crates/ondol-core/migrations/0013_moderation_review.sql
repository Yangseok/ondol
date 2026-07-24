-- AI 판정 기록(moderation_events)의 관리자 검토 결과 (D-136 1순위 — 검토 루프 완성).
-- 관리자가 "스팸 맞음/오탐"을 표시하면 그게 재학습용 정답 라벨이 된다.
--   'pending'   = 미검토 (AI가 방금 플래그)
--   'confirmed' = 실제 스팸 맞음 (재학습 정답: spam)
--   'rejected'  = 오탐 (재학습 정답: ham)
-- 사람 조치(admin_delete 등)는 이미 정답이라 검토 대상이 아니지만 컬럼은 공유(기본 'pending').
ALTER TABLE moderation_events ADD COLUMN IF NOT EXISTS review TEXT NOT NULL DEFAULT 'pending';

-- 미검토 AI 플래그를 빠르게 뽑기 위한 인덱스(검토 화면 기본 필터).
CREATE INDEX IF NOT EXISTS idx_moderation_events_review ON moderation_events (review, id DESC);
