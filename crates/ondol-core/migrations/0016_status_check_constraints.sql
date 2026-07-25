-- 상태값 CHECK 제약 (D-138) — 오타가 조용히 통과하던 것을 DB가 막는다.
--
-- 배경: 저장소 전체에 CHECK 제약이 0개였고 상태값은 전부 자유 TEXT 였다.
-- 특히 `bookings.status` 는 좌석 중복 방지의 **부분 유니크 인덱스 조건**에 쓰인다:
--   uq_bookings_seat ... WHERE seat_no IS NOT NULL AND status = 'confirmed'
-- 여기에 'confirmd' 같은 오타가 들어가면 그 행은 인덱스 대상에서 빠져
-- **좌석 중복 방지가 통째로 무력화**된다. 애플리케이션이 리터럴만 쓰더라도,
-- 방어선이 값의 정확성에 의존하는 이상 DB가 함께 보증해야 한다.
--
-- 기존 데이터에 어긋나는 값이 있으면 마이그레이션이 실패하므로(전진 전용, 트랜잭션 적용)
-- 먼저 정규화한다 — 알 수 없는 값은 각 도메인의 안전한 기본값으로 모은다.

-- 예약: confirmed | canceled
UPDATE bookings SET status = 'canceled'
 WHERE status NOT IN ('confirmed', 'canceled');

ALTER TABLE bookings DROP CONSTRAINT IF EXISTS ck_bookings_status;
ALTER TABLE bookings ADD CONSTRAINT ck_bookings_status
    CHECK (status IN ('confirmed', 'canceled'));

-- 주문: pending | paid | shipping | done | cancelled
-- (예약의 'canceled' 와 철자가 다르다 — 기존 코드가 그렇게 쓰고 있어 그대로 고정한다.
--  통일은 데이터 마이그레이션이 필요한 별건이라 여기서 건드리지 않는다.)
UPDATE shop_orders SET status = 'pending'
 WHERE status NOT IN ('pending', 'paid', 'shipping', 'done', 'cancelled');

ALTER TABLE shop_orders DROP CONSTRAINT IF EXISTS ck_shop_orders_status;
ALTER TABLE shop_orders ADD CONSTRAINT ck_shop_orders_status
    CHECK (status IN ('pending', 'paid', 'shipping', 'done', 'cancelled'));

-- 적립 스냅샷은 음수가 될 수 없다 (D-138 수선 2의 불변식을 DB에도)
ALTER TABLE shop_orders DROP CONSTRAINT IF EXISTS ck_shop_orders_points_earned;
ALTER TABLE shop_orders ADD CONSTRAINT ck_shop_orders_points_earned
    CHECK (points_earned >= 0);
