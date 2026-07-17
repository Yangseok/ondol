-- 좌석 등급별 가격 (D-118). 등급은 seat_no 접두("VIP-03" → VIP) 규약.
-- 등급가가 없는 회차/등급은 회차 기본가(reservation_slots.price)로 동작(하위호환).
CREATE TABLE IF NOT EXISTS reservation_grades (
    slot_id BIGINT NOT NULL REFERENCES reservation_slots(id) ON DELETE CASCADE,
    grade TEXT NOT NULL,
    price BIGINT NOT NULL,
    PRIMARY KEY (slot_id, grade)
);

-- 예매 시점 가격 스냅샷(좌석=등급가, 정원/숙박=단가). 0 = 과거 행(표시 시 회차가로 폴백).
ALTER TABLE bookings ADD COLUMN IF NOT EXISTS price BIGINT NOT NULL DEFAULT 0;
