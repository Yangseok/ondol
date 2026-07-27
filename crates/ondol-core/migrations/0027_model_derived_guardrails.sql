-- 모델 유래 텍스트의 신뢰 경계 (D-158).
--
-- 배경: 스튜디오에는 **LLM 출력이 다시 프롬프트로 들어가는 두 경로**가 있다.
--   ① 비평 모델이 만든 지적/제안이 퇴고 잡의 `directive` 가 되고,
--      `build_review_prompt` 가 그것을 **system 역할의 "최우선 지시"** 로 심는다.
--   ② 후처리 모델이 뽑은 문장이 `book_canon` 으로 저장돼, 이후 매 집필·퇴고에
--      "절대 지켜야 할 설정(불변)"으로 주입된다. 사람 검토 단계가 없었다.
--
-- 프로젝트가 소유자 1인 데이터라 지금은 교차 사용자 탈취가 성립하지 않는다 —
-- 실질 위험은 **품질 폭주**(잘못된 설정이 자기강화, 지시가 누적 왜곡)다.
-- 다만 공동 저작으로 확장하면 즉시 보안 문제가 되므로 지금 경계를 표시해 둔다.

-- 지시문의 출처: human(작가) | model(비평 등 LLM 산출). 프롬프트에서 다르게 취급한다.
ALTER TABLE book_jobs ADD COLUMN IF NOT EXISTS directive_origin TEXT NOT NULL DEFAULT 'human';

-- 캐논 승인 상태: approved(사람이 쓰거나 승인) | pending(모델 제안 — 주입 대상 아님)
ALTER TABLE book_canon ADD COLUMN IF NOT EXISTS status TEXT NOT NULL DEFAULT 'approved';

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'ck_book_canon_status') THEN
        ALTER TABLE book_canon
            ADD CONSTRAINT ck_book_canon_status CHECK (status IN ('approved', 'pending'));
    END IF;
END $$;

-- 기존 자동 승격분(source='writing')은 **사람이 본 적 없다** — 대기로 내린다.
-- 이미 집필에 반영된 내용이라도, 앞으로의 주입은 승인을 거치는 편이 안전하다(작가가 바이블에서 승인/삭제).
UPDATE book_canon SET status = 'pending' WHERE source = 'writing' AND status = 'approved';
