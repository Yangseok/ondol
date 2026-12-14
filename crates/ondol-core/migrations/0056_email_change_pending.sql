-- 이메일 변경 확인 대기 (D-306).
-- 회원이 /profile 에서 이메일을 바꾸면 새 주소는 users.email 에 바로 들어가지 않고, 새 주소로 보낸
-- 확인 링크를 눌러야 바뀐다. 대기 중인 새 주소는 기존 이메일 인증 토큰 표(email_tokens)에 함께 둔다:
--   new_email IS NULL  → 가입 인증 토큰(D-022, 기존 그대로)
--   new_email 값 있음   → 이메일 변경 확인 토큰
-- 같은 표를 쓰는 이유: 해시 저장(D-059)·만료·정리 작업(maintenance)·FK CASCADE 를 그대로 재사용한다.
-- 기존 행·회원 인증 상태(users.email_verified)는 바꾸지 않는다(새 컬럼은 NULL·now() 기본값).
ALTER TABLE email_tokens ADD COLUMN IF NOT EXISTS new_email TEXT;
ALTER TABLE email_tokens ADD COLUMN IF NOT EXISTS created_at TIMESTAMPTZ NOT NULL DEFAULT now();
