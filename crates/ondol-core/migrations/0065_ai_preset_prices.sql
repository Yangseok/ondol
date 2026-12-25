-- AI 프리셋의 단가 (D-327) — 실행 전 예상 금액을 낼 때만 쓴다. 청구나 한도에는 쓰지 않는다.
-- 토큰 100만 개당 값을 통화 단위의 백만분의 1 로 적는다($3 → 3000000). 비어 있으면 "모름", 0 은 "공짜"다.
-- 추가만 한다. 옛 코드는 이 칸을 모른 채 그대로 돈다.
-- 되돌리기: 코드만 옛 것으로 돌리면 된다. 칸까지 지우려면
-- `ALTER TABLE ai_presets DROP COLUMN price_in_micros, DROP COLUMN price_out_micros, DROP COLUMN price_currency;`

ALTER TABLE ai_presets ADD COLUMN IF NOT EXISTS price_in_micros  BIGINT;
ALTER TABLE ai_presets ADD COLUMN IF NOT EXISTS price_out_micros BIGINT;
ALTER TABLE ai_presets ADD COLUMN IF NOT EXISTS price_currency   TEXT NOT NULL DEFAULT 'USD';
