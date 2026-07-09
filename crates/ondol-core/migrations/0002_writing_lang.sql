-- AI 집필 언어 (D-094): 프로젝트별 AI 산출물 언어. UI 언어(D-093)와 독립.
-- 프롬프트 지시문은 그대로 두고, 각 프롬프트에 "출력 언어" 지시를 주입해 AI가 이 언어로 쓰게 한다.
-- 기존 책은 한국어로 보존(DEFAULT 'ko'); 새 프로젝트는 생성 시 사이트 기본 언어로 초기화한다.
ALTER TABLE book_projects ADD COLUMN IF NOT EXISTS writing_lang TEXT NOT NULL DEFAULT 'ko';
