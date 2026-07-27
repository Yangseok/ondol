-- 상점 (D-032/D-033) — 선택 도메인 스키마 (D-163).
--
-- `0000_baseline.sql` 에서 분리했다. 뼈대는 여러 파생 서비스의 베이스라서(D-026),
-- 블로그 하나 만드는 사이트가 이 테이블들을 강제로 떠안을 이유가 없다.
-- Cargo feature `shop` 가 꺼져 있으면 러너가 이 파일을 **건너뛴다**(적용 이력도 남기지 않음).
-- 나중에 기능을 켜면 그때 적용된다.
--
-- 기존 배포 DB 는 이미 baseline 에서 이 테이블들을 만들었고, 전부 `IF NOT EXISTS` 라
-- 이 파일이 재실행돼도 no-op 이다 — 별도 흡수 절차가 필요 없다.

CREATE TABLE IF NOT EXISTS shop_categories (
            id BIGSERIAL PRIMARY KEY,
            name TEXT NOT NULL,
            sort_order BIGINT NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS shop_products (
            id BIGSERIAL PRIMARY KEY,
            category_id BIGINT REFERENCES shop_categories(id) ON DELETE SET NULL,
            name TEXT NOT NULL,
            price BIGINT NOT NULL DEFAULT 0,
            stock BIGINT NOT NULL DEFAULT 0,
            summary TEXT NOT NULL DEFAULT '',
            content TEXT NOT NULL DEFAULT '',
            image TEXT NOT NULL DEFAULT '',
            is_active BOOLEAN NOT NULL DEFAULT TRUE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS shop_cart (
            id BIGSERIAL PRIMARY KEY,
            owner_key TEXT NOT NULL,
            product_id BIGINT NOT NULL REFERENCES shop_products(id) ON DELETE CASCADE,
            qty BIGINT NOT NULL DEFAULT 1,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE(owner_key, product_id)
        );
        CREATE TABLE IF NOT EXISTS shop_orders (
            id BIGSERIAL PRIMARY KEY,
            order_no TEXT NOT NULL UNIQUE,
            user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
            orderer_name TEXT NOT NULL,
            phone TEXT NOT NULL,
            address TEXT NOT NULL,
            memo TEXT NOT NULL DEFAULT '',
            total BIGINT NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'pending',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS shop_order_items (
            id BIGSERIAL PRIMARY KEY,
            order_id BIGINT NOT NULL REFERENCES shop_orders(id) ON DELETE CASCADE,
            product_id BIGINT REFERENCES shop_products(id) ON DELETE SET NULL,
            product_name TEXT NOT NULL,
            price BIGINT NOT NULL,
            qty BIGINT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_shop_cart_owner ON shop_cart(owner_key);
        CREATE INDEX IF NOT EXISTS idx_shop_orders_user ON shop_orders(user_id, id DESC);
        -- 상점 운영화 (D-033): 옵션/배송비/입금자/운송장/후기
        CREATE TABLE IF NOT EXISTS shop_product_options (
            id BIGSERIAL PRIMARY KEY,
            product_id BIGINT NOT NULL REFERENCES shop_products(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            extra_price BIGINT NOT NULL DEFAULT 0,
            stock BIGINT NOT NULL DEFAULT 0,
            sort_order BIGINT NOT NULL DEFAULT 0
        );
        ALTER TABLE shop_cart ADD COLUMN IF NOT EXISTS option_id BIGINT REFERENCES shop_product_options(id) ON DELETE CASCADE;
        -- 옵션 도입으로 유니크 키 교체: (owner, product) → (owner, product, 옵션[없으면 0])
        ALTER TABLE shop_cart DROP CONSTRAINT IF EXISTS shop_cart_owner_key_product_id_key;
        CREATE UNIQUE INDEX IF NOT EXISTS uq_shop_cart_owner_item
            ON shop_cart(owner_key, product_id, COALESCE(option_id, 0));
        ALTER TABLE shop_order_items ADD COLUMN IF NOT EXISTS option_id BIGINT REFERENCES shop_product_options(id) ON DELETE SET NULL;
        ALTER TABLE shop_order_items ADD COLUMN IF NOT EXISTS option_name TEXT NOT NULL DEFAULT '';
        ALTER TABLE shop_orders ADD COLUMN IF NOT EXISTS depositor_name TEXT NOT NULL DEFAULT '';
        ALTER TABLE shop_orders ADD COLUMN IF NOT EXISTS ship_fee BIGINT NOT NULL DEFAULT 0;
        ALTER TABLE shop_orders ADD COLUMN IF NOT EXISTS courier TEXT NOT NULL DEFAULT '';
        ALTER TABLE shop_orders ADD COLUMN IF NOT EXISTS tracking_no TEXT NOT NULL DEFAULT '';
        CREATE TABLE IF NOT EXISTS shop_reviews (
            id BIGSERIAL PRIMARY KEY,
            product_id BIGINT NOT NULL REFERENCES shop_products(id) ON DELETE CASCADE,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            rating BIGINT NOT NULL DEFAULT 5,
            content TEXT NOT NULL DEFAULT '',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE(product_id, user_id)
        );
        CREATE INDEX IF NOT EXISTS idx_shop_reviews_product ON shop_reviews(product_id, id DESC);
