-- 자동 승격 캐논의 출처 절 기록 (D-106).
-- "완료 보존 초기화"가 보존 구간에서 나온 캐논만 남기고, 리셋된 본문에서 나온
-- 캐논(지워진 텍스트의 사실)을 정확히 걷어낼 수 있게 한다. 기존 행은 NULL(출처 미상)
-- 로 남으며, 초기화 시 출처 미상 자동 캐논(source='writing')은 함께 삭제된다.
ALTER TABLE book_canon ADD COLUMN IF NOT EXISTS node_id BIGINT REFERENCES book_nodes(id) ON DELETE SET NULL;
