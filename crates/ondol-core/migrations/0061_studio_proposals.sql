-- 원고에서 뽑은 설정 제안 카드 (D-325).
-- 모델이 낸 제안은 여기에만 쌓인다. 설정 자료 표는 작가가 카드를 눌렀을 때만 바뀐다.
-- 추가만 한다 — 옛 코드는 이 표를 모른 채 그대로 돈다.
-- 되돌리기: 코드만 옛 것으로 돌리면 된다. 표를 지우려면 `DROP TABLE book_proposals` 하나다
-- (다른 표가 이 표를 가리키지 않는다). 지우면 "버린 제안" 기억도 함께 사라진다.

CREATE TABLE IF NOT EXISTS book_proposals (
  id              BIGSERIAL PRIMARY KEY,
  project_id      BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
  -- 뽑은 회차. 회차를 지워도 버린 기억은 남아야 하므로 행을 지우지 않고 비운다.
  -- 비어 있는 대기 카드는 화면에 나오지 않고, 같은 내용을 다시 뽑으면 그 회차의 카드로 되살아난다.
  node_id         BIGINT REFERENCES book_nodes(id) ON DELETE SET NULL,
  -- relation·event 는 관계·사건 표가 생긴 뒤에 쓴다. 그 전에는 받지 않는다.
  kind            TEXT NOT NULL CHECK (kind IN ('canon','character','lore','thread','relation','event')),
  -- JSON. 종류마다 정해 둔 칸만 담는다(book_critiques.findings 와 같은 방식).
  payload         TEXT NOT NULL,
  -- "같은 내용"을 견주는 열쇠 — 표기 차이(공백·대소문자·따옴표·끝 문장부호)를 없앤 이름.
  dedupe_key      TEXT NOT NULL,
  quote           TEXT NOT NULL DEFAULT '',
  -- 뽑을 때의 원고에 근거 구절이 있었는가. 모델의 말이 아니라 서버가 본 값이다.
  quote_found     BOOLEAN NOT NULL,
  -- 뽑을 때의 본문 판. 지금 판과 다르면 "이전 판 기준"이다.
  content_version BIGINT NOT NULL,
  status          TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','accepted','dismissed')),
  created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
  decided_at      TIMESTAMPTZ
);
-- 같은 내용의 대기 카드는 책에 한 장뿐이다.
CREATE UNIQUE INDEX IF NOT EXISTS uq_book_proposals_pending
  ON book_proposals(project_id, kind, dedupe_key) WHERE status = 'pending';
-- 버린 적이 있는 내용인지 찾는다.
CREATE INDEX IF NOT EXISTS idx_book_proposals_dismissed
  ON book_proposals(project_id, kind, dedupe_key) WHERE status = 'dismissed';
-- 회차의 카드 목록과 회차별 장수.
CREATE INDEX IF NOT EXISTS idx_book_proposals_list ON book_proposals(project_id, status, id);
CREATE INDEX IF NOT EXISTS idx_book_proposals_node ON book_proposals(node_id);
