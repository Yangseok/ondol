-- 책 표지·BGM (D-108 ③) — 책/권/장/절 어디에나 붙는 단일 미디어 모델.
-- node_id NULL = 책 레벨(표지·기본 테마). 노드당 종류별 1개(교체 모델) —
-- 표지는 이미지 없으면 글자 표지가 항상 있으므로 "장식 1장"이면 충분하고,
-- BGM은 리더가 절→장→권→책 순으로 가장 가까운 조상을 상속 재생한다.
CREATE TABLE IF NOT EXISTS book_node_media (
    id BIGSERIAL PRIMARY KEY,
    project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
    node_id BIGINT REFERENCES book_nodes(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,                      -- image(표지) | audio(BGM)
    stored_name TEXT NOT NULL,               -- FileStore 상대 경로 (books/{pid}/uuid.ext)
    orig_name TEXT NOT NULL DEFAULT '',      -- 표시용 원본 파일명(특히 BGM)
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- PG15+: NULL(책 레벨)도 유일성에 포함 — 책 표지/테마도 1개씩.
    UNIQUE NULLS NOT DISTINCT (project_id, node_id, kind)
);
