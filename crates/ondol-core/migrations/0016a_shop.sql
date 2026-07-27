-- 상태값 CHECK 제약 — shop 도메인분 (D-163 분리).
--
-- 원래 `0016_status_check_constraints.sql` 한 파일이었는데, 여러 도메인의 테이블을 함께 건드려
-- 기능을 끈 빌드에서 **없는 테이블에 ALTER 를 걸어 실패**했다. 도메인별로 갈라
-- feature 게이트를 걸 수 있게 했다.
--
-- 기존 배포 DB 는 원본 파일로 이미 적용했고, 이 파일의 문장은 전부 재실행 안전
-- (`DROP CONSTRAINT IF EXISTS` + `ADD`, `CREATE INDEX IF NOT EXISTS`)이라 no-op 이다.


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
