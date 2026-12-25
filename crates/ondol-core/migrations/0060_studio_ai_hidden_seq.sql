-- "AI에 보내지 않기"의 순번 (D-324).
-- 무언가를 숨길 때마다 책의 순번이 하나 오른다. 비평과 비평에서 나온 퇴고 잡은 만들어질 때의 순번을 지니고,
-- 책의 순번보다 작으면(= 그 뒤에 숨긴 것이 있다) 쓰지 않는다. 시각으로 견주면 숨김이 커밋되기 전에
-- 설정을 읽은 비평을 "숨긴 뒤"로 잘못 본다 — 순번은 같은 행의 값이라 그 틈이 없다.
-- 추가만 한다. 옛 코드로 되돌리면 숨긴 자료가 다시 모델로 간다(옛 코드는 이 칸들을 모른다).

ALTER TABLE book_projects  ADD COLUMN IF NOT EXISTS ai_hidden_seq BIGINT NOT NULL DEFAULT 0;
ALTER TABLE book_critiques ADD COLUMN IF NOT EXISTS hidden_seq    BIGINT NOT NULL DEFAULT 0;
ALTER TABLE book_jobs      ADD COLUMN IF NOT EXISTS hidden_seq    BIGINT NOT NULL DEFAULT 0;
