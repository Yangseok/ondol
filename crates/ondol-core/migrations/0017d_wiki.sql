-- FK 커버링 인덱스 — wiki 도메인분 (D-163 분리).
--
-- 원래 `0017_fk_covering_indexes.sql` 한 파일이었는데, 여러 도메인의 테이블을 함께 건드려
-- 기능을 끈 빌드에서 **없는 테이블에 ALTER 를 걸어 실패**했다. 도메인별로 갈라
-- feature 게이트를 걸 수 있게 했다.
--
-- 기존 배포 DB 는 원본 파일로 이미 적용했고, 이 파일의 문장은 전부 재실행 안전
-- (`DROP CONSTRAINT IF EXISTS` + `ADD`, `CREATE INDEX IF NOT EXISTS`)이라 no-op 이다.

CREATE INDEX IF NOT EXISTS idx_wiki_revisions_editor_id ON wiki_revisions (editor_id);
