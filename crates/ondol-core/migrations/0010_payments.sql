-- PG 결제 (D-092 설계의 구현, D-117).
-- payment_method: 주문 시점의 수단 스냅샷(D-033 스냅샷 원칙) — 'bank' | 'toss' | 'portone' | ...
ALTER TABLE shop_orders ADD COLUMN IF NOT EXISTS payment_method TEXT NOT NULL DEFAULT 'bank';

-- PG 거래 승인 이력. tx_id UNIQUE 가 콜백/웹훅 중복 수신의 멱등 키다(PAYMENTS.md §5-3).
CREATE TABLE IF NOT EXISTS shop_payments (
    id BIGSERIAL PRIMARY KEY,
    order_id BIGINT NOT NULL REFERENCES shop_orders(id) ON DELETE CASCADE,
    gateway TEXT NOT NULL,
    tx_id TEXT NOT NULL UNIQUE,
    amount BIGINT NOT NULL,
    status TEXT NOT NULL DEFAULT 'approved',
    raw JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_shop_payments_order ON shop_payments(order_id);
