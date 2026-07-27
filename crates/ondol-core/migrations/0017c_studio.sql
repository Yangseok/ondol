-- FK 커버링 인덱스 — studio 도메인분 (D-163 분리).
--
-- 원래 `0017_fk_covering_indexes.sql` 한 파일이었는데, 여러 도메인의 테이블을 함께 건드려
-- 기능을 끈 빌드에서 **없는 테이블에 ALTER 를 걸어 실패**했다. 도메인별로 갈라
-- feature 게이트를 걸 수 있게 했다.
--
-- 기존 배포 DB 는 원본 파일로 이미 적용했고, 이 파일의 문장은 전부 재실행 안전
-- (`DROP CONSTRAINT IF EXISTS` + `ADD`, `CREATE INDEX IF NOT EXISTS`)이라 no-op 이다.

CREATE INDEX IF NOT EXISTS idx_book_canon_node_id ON book_canon (node_id);
CREATE INDEX IF NOT EXISTS idx_book_canon_project_id ON book_canon (project_id);
CREATE INDEX IF NOT EXISTS idx_book_characters_project_id ON book_characters (project_id);
CREATE INDEX IF NOT EXISTS idx_book_critiques_project_id ON book_critiques (project_id);
CREATE INDEX IF NOT EXISTS idx_book_exports_project_id ON book_exports (project_id);
CREATE INDEX IF NOT EXISTS idx_book_jobs_node_id ON book_jobs (node_id);
CREATE INDEX IF NOT EXISTS idx_book_jobs_project_id ON book_jobs (project_id);
CREATE INDEX IF NOT EXISTS idx_book_lore_project_id ON book_lore (project_id);
CREATE INDEX IF NOT EXISTS idx_book_node_media_node_id ON book_node_media (node_id);
CREATE INDEX IF NOT EXISTS idx_book_nodes_parent_id ON book_nodes (parent_id);
CREATE INDEX IF NOT EXISTS idx_book_plot_beats_project_id ON book_plot_beats (project_id);
CREATE INDEX IF NOT EXISTS idx_book_projects_created_by ON book_projects (created_by);
CREATE INDEX IF NOT EXISTS idx_book_threads_planted_node ON book_threads (planted_node);
CREATE INDEX IF NOT EXISTS idx_book_threads_project_id ON book_threads (project_id);
CREATE INDEX IF NOT EXISTS idx_book_threads_resolved_node ON book_threads (resolved_node);
