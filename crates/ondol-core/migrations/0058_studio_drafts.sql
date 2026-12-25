-- 절 본문의 판 번호와 미확정 초안 (D-313, D-314).

-- 본문이 바뀔 때마다 1씩 오르는 번호. 본문을 쓰는 쪽은 자기가 읽은 판일 때만 쓴다.
ALTER TABLE book_nodes ADD COLUMN IF NOT EXISTS content_version BIGINT NOT NULL DEFAULT 0;

-- 번호는 트리거가 올린다 — 본문을 바꾸는 UPDATE 가 여러 곳이라 코드로 올리면 하나씩 빠진다.
CREATE OR REPLACE FUNCTION book_nodes_bump_content_version() RETURNS trigger AS $$
BEGIN
  IF NEW.content IS DISTINCT FROM OLD.content THEN
    NEW.content_version := OLD.content_version + 1;
  END IF;
  RETURN NEW;
END $$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS trg_book_nodes_content_version ON book_nodes;
CREATE TRIGGER trg_book_nodes_content_version
  BEFORE UPDATE OF content ON book_nodes
  FOR EACH ROW EXECUTE FUNCTION book_nodes_bump_content_version();

-- 자동 저장이 쓰는 자리. 본문(book_nodes.content)은 확정 저장 때만 바뀐다.
CREATE TABLE IF NOT EXISTS book_node_drafts (
  node_id       BIGINT PRIMARY KEY REFERENCES book_nodes(id) ON DELETE CASCADE,
  content       TEXT   NOT NULL,
  -- 이 초안을 쓰기 시작한 본문의 판
  base_version  BIGINT NOT NULL,
  -- 저장할 때마다 새 번호. 시퀀스라서 초안을 지우고 새로 만들어도 옛 번호가 되풀이되지 않는다.
  draft_version BIGSERIAL,
  updated_by    BIGINT REFERENCES users(id) ON DELETE SET NULL,
  updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
