-- 트랜잭션 메일 다국어 (D-151) — 사용자에게 나가는 메일만 한국어 고정이던 것을 푼다.
--
-- 배경: UI 는 ko/en/ja 3언어가 완비인데(D-093), 가입 인증·비밀번호 재설정·주문 완료 메일은
-- `mail_templates` 행 하나(시나리오당 1개)와 코드 기본값이 **모두 한국어**였다.
-- 영어로 가입한 사용자도 한국어 인증 메일을 받는다.
--
-- 시나리오당 **언어별 1행**으로 바꾼다. `lang=''` 은 "모든 언어 공통"(관리자가 명시 지정)이며,
-- 조회는 요청 언어 → 공통 → 코드 기본값(i18n 카탈로그) 순으로 폴백한다.

ALTER TABLE mail_templates ADD COLUMN IF NOT EXISTS lang TEXT NOT NULL DEFAULT '';

-- 기존 행의 언어 판정: **시드값 그대로면** 한국어 템플릿이 확실하므로 'ko' 로 옮긴다.
-- 관리자가 고친 행은 무슨 언어인지 알 수 없으므로 '' (공통)으로 남긴다 —
-- 추측해서 특정 언어에 묶으면 그 관리자의 문구가 조용히 사라진다.
UPDATE mail_templates SET lang = 'ko'
WHERE lang = '' AND (scenario, subject, body) IN (
    ('verify_email', '[가입 인증] 이메일 주소를 확인해 주세요',
     E'{{nickname}}님, 아래 링크를 눌러 가입을 완료해 주세요 (24시간 유효):\n\n{{link}}'),
    ('password_reset', '[비밀번호 재설정] 안내',
     E'{{nickname}}님, 아래 링크에서 비밀번호를 재설정할 수 있습니다 (1시간 유효):\n\n{{link}}\n\n본인이 요청하지 않았다면 이 메일을 무시하세요.'),
    ('order_complete', '[{{site_name}}] 주문이 완료되었습니다 ({{order_no}})',
     E'{{nickname}}님, 주문이 정상 접수되었습니다.\n\n주문번호: {{order_no}}\n결제금액: {{total}}원\n\n아래 링크에서 주문 내역을 확인하실 수 있습니다:\n{{link}}')
);

-- 기본키를 (시나리오) → (시나리오, 언어)로.
ALTER TABLE mail_templates DROP CONSTRAINT IF EXISTS mail_templates_pkey;
ALTER TABLE mail_templates ADD PRIMARY KEY (scenario, lang);
