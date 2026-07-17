-- 기간형(숙박) 예약 (D-113): 회차 종류 + 예약의 체크인/체크아웃.
-- kind='stay' 회차는 capacity=객실 수, 재고는 "겹치는 confirmed 예약 수 < capacity"
-- (반개구간 [check_in, check_out) — 체크아웃 날 새 체크인 허용).
-- 원자성은 예약 시 slot별 advisory xact lock으로 직렬화한다(단일 PG 전제, D-104 보완).

ALTER TABLE reservation_slots ADD COLUMN IF NOT EXISTS kind TEXT NOT NULL DEFAULT 'event'; -- event | stay
ALTER TABLE bookings ADD COLUMN IF NOT EXISTS check_in DATE;
ALTER TABLE bookings ADD COLUMN IF NOT EXISTS check_out DATE;

-- 기간 겹침 카운트 조회용 (confirmed 숙박 예약만)
CREATE INDEX IF NOT EXISTS idx_bookings_stay
    ON bookings (slot_id, check_in, check_out)
    WHERE status = 'confirmed' AND check_in IS NOT NULL;
