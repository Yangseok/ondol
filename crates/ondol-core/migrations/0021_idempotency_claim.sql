-- 멱등키 선점 (D-148) — 재시도 중복 실행 차단.
--
-- 배경: 멱등키는 **작업이 끝난 뒤에** 기록되고 있었다(조회 → 실행 → 기록).
-- 조회와 기록 사이에 창이 열려 있어, 클라이언트가 타임아웃으로 같은 키를 재전송하면
-- 두 요청이 모두 "기록 없음"을 보고 **둘 다 주문을 생성**한다 — 멱등키가 막아야 할
-- 바로 그 사고다(느린 결제/주문일수록 창이 넓다).
--
-- 해결: 실행 **전에** 행을 선점(in_flight)하고, 성공 시 응답으로 확정(done)한다.
-- 선점은 UNIQUE(client_id, endpoint, idem_key) 위의 INSERT 이므로 DB 가 승자를 하나만 뽑는다.
--
-- 기존 행은 모두 완료된 응답이므로 기본값 'done'.

ALTER TABLE api_idempotency_keys
    ADD COLUMN IF NOT EXISTS state TEXT NOT NULL DEFAULT 'done';

-- 오타/미지의 값이 조용히 섞이면 재생·차단 판정이 무너진다 — 두 값만 허용한다.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'ck_api_idem_state'
    ) THEN
        ALTER TABLE api_idempotency_keys
            ADD CONSTRAINT ck_api_idem_state CHECK (state IN ('in_flight', 'done'));
    END IF;
END $$;
