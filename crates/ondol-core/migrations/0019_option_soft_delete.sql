-- 상품 옵션 소프트삭제 (D-141) — 주문 이력이 있는 옵션을 지워도 재고·이력이 깨지지 않게.
--
-- 배경: `shop_order_items.option_id` 가 ON DELETE SET NULL 이라, 관리자가 옵션을 지우면
-- 과거 주문의 옵션 연결이 끊긴다. 그러면 취소 시 옵션 재고로 되돌릴 대상이 사라져
-- **재고를 복원할 수 없다**(D-138 에서 유령 컬럼 오염만 막고 근본은 남겨뒀다).
--
-- 정공법은 "지우지 않고 숨기는 것"이다 — 판매 목록·장바구니·주문에서는 빠지되,
-- 행 자체는 남아 과거 주문의 옵션명·재고 되돌림 대상이 유지된다.
ALTER TABLE shop_product_options
    ADD COLUMN IF NOT EXISTS is_active BOOLEAN NOT NULL DEFAULT true;

-- 활성 옵션 조회가 상품별로 자주 일어난다(상세·장바구니·주문 검증)
CREATE INDEX IF NOT EXISTS idx_shop_product_options_active
    ON shop_product_options (product_id, is_active);
