-- 그룹 아바타 서버 저장 (§11-4 2-3 뒤쪽 절반, D-206/D-210 잔여 해소) — feature `chat` 전용.
--
-- 앱(목업)은 D-206 때 이미 두 필드(title/avatar)를 다 다뤘는데, 서버에는 이 컬럼이 없어
-- `PATCH /chat/conversations/{id}` 가 title 만 받고 있었다. `users.avatar` 와 같은 규약
-- (TEXT NOT NULL DEFAULT '') — 빈 문자열이 "사진 없음"이고, 화면은 이름 첫 글자로 대신 그린다.
ALTER TABLE chat_conversations ADD COLUMN IF NOT EXISTS avatar TEXT NOT NULL DEFAULT '';
