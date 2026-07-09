-- 게시판별 스킨 옵션 (D-097): 스킨이 해석하는 불투명 문자열. 코어는 저장·전달만.
-- 예) photo 스킨: "dark" = 사이트 테마와 무관하게 갤러리 페이지를 강제 다크룸으로.
-- 비우면 스킨 기본(사이트 테마 연동).
ALTER TABLE boards ADD COLUMN IF NOT EXISTS skin_opts TEXT NOT NULL DEFAULT '';
