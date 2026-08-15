-- D-246: 관리자 전용(내부) 게시판.
--
-- 게시판 접근을 숫자 등급 하나로만 가르면(D-019) "rank 10 VIP 회원"과 "관리 권한을 위임받은
-- 스태프"가 구분되지 않는다. 등급 축과 직교하는 공개 대상 축을 둔다.
--   audience  = 'site'(사이트 공개, 지금까지와 동일) | 'staff'(관리 화면 안에서만)
--   staff_cap = 관리자 전용일 때 요구할 관리 권한 키. 빈 값이면 스태프 전원.
ALTER TABLE boards ADD COLUMN IF NOT EXISTS audience  TEXT NOT NULL DEFAULT 'site';
ALTER TABLE boards ADD COLUMN IF NOT EXISTS staff_cap TEXT NOT NULL DEFAULT '';

-- 공개 노출 쿼리(홈·검색·RSS·사이트맵·공개 API)는 전부 audience = 'site' 화이트리스트로 걸린다.
-- 내부 게시판은 소수이므로 부분 인덱스로 충분하다.
CREATE INDEX IF NOT EXISTS idx_boards_staff ON boards (id) WHERE audience <> 'site';
