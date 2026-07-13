-- 장 비평 (D-107) — AI 편집자의 장 단위 비평을 저장해 화면에 표시하고,
-- "지적된 절만 퇴고"가 절별 지시문으로 재사용한다. 장마다 최신 1건을 보여준다(이력 보존).
CREATE TABLE IF NOT EXISTS book_critiques (
    id BIGSERIAL PRIMARY KEY,
    project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
    chapter_id BIGINT NOT NULL REFERENCES book_nodes(id) ON DELETE CASCADE,
    overall TEXT NOT NULL DEFAULT '',        -- 장 전체 소견(문체 등 전 절 공통, 없으면 빈값)
    findings TEXT NOT NULL DEFAULT '[]',     -- JSON: [{node_id, title, issue, suggestion}]
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_book_critiques ON book_critiques(chapter_id, id DESC);
