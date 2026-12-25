-- 인물 관계 · 사건 순서 · 복선의 거둘 회차 (D-326).
-- 관계는 회차마다 달라질 수 있어 "언제부터"를 함께 적는다. 어느 회차를 쓸 때는 그 회차까지 시작된 것 가운데
-- 가장 나중 것만 모델에 보낸다 — 뒤 회차의 관계·사건은 앞 회차 프롬프트에 들어가지 않는다.
-- 추가만 한다. 옛 코드는 이 표와 칸을 모른 채 그대로 돈다.
-- 되돌리기: 코드만 옛 것으로 돌리면 된다(옛 코드는 관계·사건을 모델에 보내지 않는다 — 숨긴 것이 새지 않는다).
-- 표까지 지우려면 `DROP TABLE book_relations, book_events; ALTER TABLE book_threads DROP COLUMN due_node;`
-- (다른 표가 이 표들을 가리키지 않는다. 적어 둔 관계·사건·거둘 회차는 사라진다).

CREATE TABLE IF NOT EXISTS book_relations (
  id             BIGSERIAL PRIMARY KEY,
  project_id     BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
  -- 인물을 지우면 그 인물이 낀 관계도 함께 지운다 (D-005).
  from_character BIGINT NOT NULL REFERENCES book_characters(id) ON DELETE CASCADE,
  to_character   BIGINT NOT NULL REFERENCES book_characters(id) ON DELETE CASCADE,
  label          TEXT NOT NULL,
  note           TEXT NOT NULL DEFAULT '',
  -- 처음부터인가. 거짓인데 from_node 가 비었으면 시작 회차가 지워진 것이다("위치 없음") —
  -- "처음부터"로 바꾸지 않는다. 뒤 회차의 관계가 말없이 첫 회차부터 모델에 가는 일을 막는다.
  from_start     BOOLEAN NOT NULL DEFAULT true,
  from_node      BIGINT REFERENCES book_nodes(id) ON DELETE SET NULL,
  ai_hidden      BOOLEAN NOT NULL DEFAULT false,
  CHECK (from_character <> to_character),
  CHECK (NOT (from_start AND from_node IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_book_relations_project ON book_relations(project_id);
CREATE INDEX IF NOT EXISTS idx_book_relations_to ON book_relations(to_character);
CREATE INDEX IF NOT EXISTS idx_book_relations_node ON book_relations(from_node);
-- 같은 두 사람 사이에 같은 때 시작하는 관계는 하나다.
CREATE UNIQUE INDEX IF NOT EXISTS uq_book_relations_start
  ON book_relations(from_character, to_character) WHERE from_start;
CREATE UNIQUE INDEX IF NOT EXISTS uq_book_relations_node
  ON book_relations(from_character, to_character, from_node) WHERE from_node IS NOT NULL;

CREATE TABLE IF NOT EXISTS book_events (
  id          BIGSERIAL PRIMARY KEY,
  project_id  BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
  title       TEXT NOT NULL,
  note        TEXT NOT NULL DEFAULT '',
  -- 이야기 속 언제("육 년 전 겨울"). 글자 그대로 보인다.
  story_time  TEXT NOT NULL DEFAULT '',
  -- 이야기 속에서 일어난 차례. 같은 값이면 번호순이다.
  story_order BIGINT NOT NULL DEFAULT 0,
  -- 이 사건이 나오는 회차. 회차를 지우면 비고("위치 없음") 모델에 보내지 않는다.
  node_id     BIGINT REFERENCES book_nodes(id) ON DELETE SET NULL,
  ai_hidden   BOOLEAN NOT NULL DEFAULT false
);
CREATE INDEX IF NOT EXISTS idx_book_events_order ON book_events(project_id, story_order, id);
CREATE INDEX IF NOT EXISTS idx_book_events_node ON book_events(node_id);

-- 복선을 거두기로 한 회차. 회차를 지워도 복선은 남고 예정만 빈다.
ALTER TABLE book_threads ADD COLUMN IF NOT EXISTS due_node BIGINT REFERENCES book_nodes(id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_book_threads_due_node ON book_threads(due_node);
