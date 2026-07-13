-- 스튜디오 목차·본문 라이프사이클 정비 (D-105).
-- review_reason: needs_review가 된 구체 사유를 key params 형태로 저장(D-093 humanize로 표시).
--   지금까지는 서버 로그에만 남아 프론트에서 "왜 검토가 필요한지" 알 수 없었다.
ALTER TABLE book_nodes ADD COLUMN IF NOT EXISTS review_reason TEXT NOT NULL DEFAULT '';
-- pause_on_review: 검토 필요 절이 나오면 후속 집필을 자동 일시정지(기본 켬).
--   끄면 예전처럼 끝까지 진행(문제 절의 꼬리를 이어받는 연쇄 오염 위험은 사용자가 감수).
ALTER TABLE book_projects ADD COLUMN IF NOT EXISTS pause_on_review BOOLEAN NOT NULL DEFAULT TRUE;
