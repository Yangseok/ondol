-- 주문 적립 포인트 스냅샷 (D-138) — 이중 적립·과다 회수 차단.
--
-- 배경: 회수액을 `earn_points(total, ship_fee, 현재_적립률)`로 **전이 시점에 재계산**했다.
-- 그래서 (1) 적립률이 바뀌면 준 것과 다른 양을 회수하고, (2) 적립을 건너뛴 주문
-- (입금대기→배송중)을 취소하면 준 적 없는 포인트를 빼앗아 잔액이 음수가 됐다.
-- 이제 실제 지급분을 주문에 누적 기록하고, 회수는 이 값만 따른다.
ALTER TABLE shop_orders ADD COLUMN IF NOT EXISTS points_earned BIGINT NOT NULL DEFAULT 0;

-- 기존 주문 백필: 적립이 일어났던 상태(결제완료 이상, 취소 아님)는 종전 로직이 회수 시점에
-- 계산했을 값과 같은 기준(현재 적립률)으로 채운다 — 마이그레이션 전후 동작을 일치시킨다.
-- 적립률은 site_settings.shop_point_rate 이고, 미설정 시 기본값은 코드와 동일하게 1% 다
-- (`setting_value(&state, "shop_point_rate", "1")`).
UPDATE shop_orders o
SET points_earned = GREATEST(o.total - o.ship_fee, 0)
    * COALESCE(NULLIF((SELECT value FROM site_settings WHERE key = 'shop_point_rate'), '')::BIGINT, 1)
    / 100
WHERE o.status IN ('paid', 'shipping', 'done')
  AND o.points_earned = 0;
