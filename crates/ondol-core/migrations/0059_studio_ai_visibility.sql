-- 설정 자료의 "AI에 보내지 않기" 칸 (D-324).
-- 표시한 항목·칸은 모델에 보내는 어떤 요청에도 넣지 않는다. 조건은 `book/bible.rs` 의 조회 한 곳에 건다.
-- 추가만 한다 — 옛 코드는 새 칸을 모른 채 그대로 돈다.
-- 되돌리기 주의: 코드만 옛 것으로 돌리면 옛 코드는 `ai_hidden` 을 보지 않으므로 숨긴 자료를 다시 모델에 보낸다.
-- 숨긴 자료가 있는 책이 있으면 되돌리기 전에 작가에게 알리거나 그 항목을 비워야 한다.

ALTER TABLE book_canon      ADD COLUMN IF NOT EXISTS ai_hidden BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE book_lore       ADD COLUMN IF NOT EXISTS ai_hidden BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE book_plot_beats ADD COLUMN IF NOT EXISTS ai_hidden BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE book_threads    ADD COLUMN IF NOT EXISTS ai_hidden BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE book_characters ADD COLUMN IF NOT EXISTS ai_hidden BOOLEAN NOT NULL DEFAULT false;

-- 인물의 비밀 — 처음부터 보내지 않는 칸이다. 이미 있던 인물도 기본값으로 같은 상태가 된다.
ALTER TABLE book_characters ADD COLUMN IF NOT EXISTS secret TEXT NOT NULL DEFAULT '';
-- 보내지 않는 칸 이름. 이름(name)은 넣을 수 없다 — 이름을 숨기려면 인물 전체를 숨긴다.
ALTER TABLE book_characters ADD COLUMN IF NOT EXISTS ai_hidden_fields TEXT[] NOT NULL DEFAULT '{secret}';

-- 마지막으로 무언가를 숨긴 때. 그 전에 받은 비평은 숨긴 내용을 담고 있을 수 있어 퇴고 지시로 쓰지 않는다.
ALTER TABLE book_projects   ADD COLUMN IF NOT EXISTS ai_hidden_at TIMESTAMPTZ;
