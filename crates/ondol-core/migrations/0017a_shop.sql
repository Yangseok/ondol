-- FK 커버링 인덱스 — shop 도메인분 (D-163 분리).
--
-- 원래 `0017_fk_covering_indexes.sql` 한 파일이었는데, 여러 도메인의 테이블을 함께 건드려
-- 기능을 끈 빌드에서 **없는 테이블에 ALTER 를 걸어 실패**했다. 도메인별로 갈라
-- feature 게이트를 걸 수 있게 했다.
--
-- 기존 배포 DB 는 원본 파일로 이미 적용했고, 이 파일의 문장은 전부 재실행 안전
-- (`DROP CONSTRAINT IF EXISTS` + `ADD`, `CREATE INDEX IF NOT EXISTS`)이라 no-op 이다.

-- FK 커버링 인덱스 일괄 추가 (D-138) — CASCADE 삭제와 조인의 순차 스캔 제거.
--
-- 배경: FK 91개 중 58개에 선행 컬럼 인덱스가 없었다. PostgreSQL 은 참조 **대상**에만 인덱스를
-- 요구하고 참조하는 쪽은 만들지 않으므로, 이 저장소처럼 삭제 정합성을 FK ON DELETE CASCADE 에
-- 의존하는 설계(D-005)에서는 직접 만들어야 한다.
--
-- 영향: 회원 1명을 지우면 users 를 참조하는 21개 테이블을 순차 스캔했다. 탈퇴 유예 워커가
-- 이 삭제를 루프로 돌리므로(maintenance), 회원 수가 늘수록 워커 한 틱이 급격히 길어진다.
-- 주문 목록도 shop_order_items.order_id 무인덱스라 50건 조회 = 50회 전체 스캔이었다.
--
-- 인덱스 생성은 테이블 잠금을 유발하지만, 마이그레이션 러너가 트랜잭션 안에서 돌리므로
-- CONCURRENTLY 를 쓸 수 없다(트랜잭션 내 불가). 현재 규모에서는 즉시 완료되며,
-- 대용량 운영 데이터가 쌓인 뒤 도입할 때는 점검 창에서 적용하거나 수동 CONCURRENTLY 를 권한다.

CREATE INDEX IF NOT EXISTS idx_ai_assignments_preset_id ON ai_assignments (preset_id);
CREATE INDEX IF NOT EXISTS idx_shop_cart_option_id ON shop_cart (option_id);
CREATE INDEX IF NOT EXISTS idx_shop_cart_product_id ON shop_cart (product_id);
CREATE INDEX IF NOT EXISTS idx_shop_order_items_option_id ON shop_order_items (option_id);
CREATE INDEX IF NOT EXISTS idx_shop_order_items_order_id ON shop_order_items (order_id);
CREATE INDEX IF NOT EXISTS idx_shop_order_items_product_id ON shop_order_items (product_id);
CREATE INDEX IF NOT EXISTS idx_shop_product_options_product_id ON shop_product_options (product_id);
CREATE INDEX IF NOT EXISTS idx_shop_products_category_id ON shop_products (category_id);
CREATE INDEX IF NOT EXISTS idx_shop_reviews_user_id ON shop_reviews (user_id);
