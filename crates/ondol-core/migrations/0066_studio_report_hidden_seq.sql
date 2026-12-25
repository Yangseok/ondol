-- 점검 리포트가 어느 숨김 순번에서 만들어졌는가 (D-327, D-324).
-- 책의 `ai_hidden_seq` 가 이 값보다 크면 리포트를 만든 뒤에 작가가 설정을 숨긴 것이다 — 본문에 그 설정이 남아 있을 수 있다.
-- 추가만 한다. 순번을 모르는 옛 행은 0 이라, 숨긴 것이 하나라도 있는 책에서는 "뒤에 숨겼다"고 본다.
-- 되돌리기: 코드만 옛 것으로 돌리면 된다. 칸까지 지우려면 `ALTER TABLE book_reports DROP COLUMN hidden_seq;`

ALTER TABLE book_reports ADD COLUMN IF NOT EXISTS hidden_seq BIGINT NOT NULL DEFAULT 0;
