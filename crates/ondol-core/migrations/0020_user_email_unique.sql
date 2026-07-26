-- 이메일 유일성 (D-147) — 중복 가입 차단의 **최종 방어선**.
--
-- 배경: `users.email` 에 인덱스도 UNIQUE 도 없었고 가입 시 중복 확인 코드도 없었다.
-- 이메일은 비밀번호 재설정·알림의 계정 식별자라, 중복되면 어느 계정 것인지 모호해지고
-- 한 사람이 같은 메일로 계정을 무한히 만드는 어뷰징 통로가 된다.
--
-- 이메일은 **선택 항목**이므로 빈 값은 여러 개 있을 수 있다 → 부분 유니크 인덱스.
-- 대소문자는 사용자가 같은 주소로 인식하므로 lower() 식으로 건다(애플리케이션 검사와 동일 기준).

-- 기존 중복은 제약 추가 전에 정리한다(마이그레이션은 트랜잭션 단위라 하나라도 남으면 전체 실패).
-- 가장 오래된 계정의 이메일만 남기고 나머지는 비운다 — 계정 자체는 보존하고 식별자만 해제한다.
UPDATE users u
SET email = ''
WHERE u.email <> ''
  AND EXISTS (
    SELECT 1 FROM users k
    WHERE k.id < u.id AND lower(k.email) = lower(u.email) AND k.email <> ''
  );

CREATE UNIQUE INDEX IF NOT EXISTS uq_users_email_ci
    ON users (lower(email)) WHERE email <> '';
