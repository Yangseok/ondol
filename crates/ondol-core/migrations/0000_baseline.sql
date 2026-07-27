-- 0000_baseline.sql — Ondol 전체 스키마 기준선 (D-073).
-- db.rs 의 기존 멱등 DDL(12~755줄)을 그대로 옮긴 것. 모든 구문이 IF NOT EXISTS
-- 라서 기존 배포 DB에 재실행돼도 무해 → 마이그레이션 러너가 이 파일을 v0으로 적용.
-- pgvector(book_embeddings)는 확장 미설치 환경 대비로 트랜잭션 밖 best-effort 유지(db.rs).

        CREATE TABLE IF NOT EXISTS users (
            id BIGSERIAL PRIMARY KEY,
            username TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL,
            nickname TEXT NOT NULL,
            email TEXT NOT NULL DEFAULT '',
            is_admin BOOLEAN NOT NULL DEFAULT FALSE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS board_groups (
            id BIGSERIAL PRIMARY KEY,
            name TEXT NOT NULL,
            sort_order BIGINT NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS boards (
            id BIGSERIAL PRIMARY KEY,
            slug TEXT NOT NULL UNIQUE,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS posts (
            id BIGSERIAL PRIMARY KEY,
            board_id BIGINT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            title TEXT NOT NULL,
            content TEXT NOT NULL,
            hit BIGINT NOT NULL DEFAULT 0,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            updated_at TIMESTAMPTZ
        );
        CREATE TABLE IF NOT EXISTS comments (
            id BIGSERIAL PRIMARY KEY,
            post_id BIGINT NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            content TEXT NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS menus (
            id BIGSERIAL PRIMARY KEY,
            title TEXT NOT NULL,
            url TEXT NOT NULL,
            sort_order BIGINT NOT NULL DEFAULT 0
        );
        -- 트리 메뉴 (D-050): 상위 메뉴 안의 서브메뉴. NULL = 최상위
        ALTER TABLE menus ADD COLUMN IF NOT EXISTS parent_id BIGINT REFERENCES menus(id) ON DELETE CASCADE;
        CREATE TABLE IF NOT EXISTS notifications (
            id BIGSERIAL PRIMARY KEY,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            message TEXT NOT NULL,
            post_id BIGINT REFERENCES posts(id) ON DELETE CASCADE,
            is_read BOOLEAN NOT NULL DEFAULT FALSE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS point_history (
            id BIGSERIAL PRIMARY KEY,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            amount BIGINT NOT NULL,
            reason TEXT NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS attachments (
            id BIGSERIAL PRIMARY KEY,
            post_id BIGINT NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
            filename TEXT NOT NULL,
            stored_name TEXT NOT NULL,
            size BIGINT NOT NULL DEFAULT 0,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS site_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS post_votes (
            id BIGSERIAL PRIMARY KEY,
            post_id BIGINT NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            value BIGINT NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE(post_id, user_id)
        );
        CREATE TABLE IF NOT EXISTS password_resets (
            token TEXT PRIMARY KEY,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            expires_at TIMESTAMPTZ NOT NULL,
            used BOOLEAN NOT NULL DEFAULT FALSE
        );
        CREATE TABLE IF NOT EXISTS pages (
            id BIGSERIAL PRIMARY KEY,
            slug TEXT NOT NULL UNIQUE,
            title TEXT NOT NULL,
            content TEXT NOT NULL DEFAULT '',
            updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS scraps (
            id BIGSERIAL PRIMARY KEY,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            post_id BIGINT NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE(user_id, post_id)
        );
        CREATE TABLE IF NOT EXISTS reports (
            id BIGSERIAL PRIMARY KEY,
            reporter_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            post_id BIGINT REFERENCES posts(id) ON DELETE CASCADE,
            comment_id BIGINT REFERENCES comments(id) ON DELETE CASCADE,
            reason TEXT NOT NULL,
            resolved BOOLEAN NOT NULL DEFAULT FALSE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS messages (
            id BIGSERIAL PRIMARY KEY,
            sender_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            receiver_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            content TEXT NOT NULL,
            is_read BOOLEAN NOT NULL DEFAULT FALSE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        ALTER TABLE users ADD COLUMN IF NOT EXISTS point BIGINT NOT NULL DEFAULT 0;
        ALTER TABLE users ADD COLUMN IF NOT EXISTS level BIGINT NOT NULL DEFAULT 2;
        -- 첨부파일 소프트 삭제(관리자 업로드 관리, D-069): 행은 남기고 물리 파일만 지운 뒤
        -- deleted_at으로 '삭제된 파일입니다' 표기. 다운로드는 410으로 차단.
        ALTER TABLE attachments ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;
        UPDATE users SET level = 10 WHERE is_admin AND level < 10;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS group_id BIGINT REFERENCES board_groups(id) ON DELETE SET NULL;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS categories TEXT NOT NULL DEFAULT '';
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS skin TEXT NOT NULL DEFAULT 'list';
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS list_level BIGINT NOT NULL DEFAULT 1;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS read_level BIGINT NOT NULL DEFAULT 1;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS write_level BIGINT NOT NULL DEFAULT 2;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS comment_level BIGINT NOT NULL DEFAULT 2;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS download_level BIGINT NOT NULL DEFAULT 2;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS point_write BIGINT NOT NULL DEFAULT 10;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS point_comment BIGINT NOT NULL DEFAULT 5;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS point_download BIGINT NOT NULL DEFAULT 0;
        ALTER TABLE boards ADD COLUMN IF NOT EXISTS manager_id BIGINT REFERENCES users(id) ON DELETE SET NULL;
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS category TEXT NOT NULL DEFAULT '';
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS is_notice BOOLEAN NOT NULL DEFAULT FALSE;
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS is_secret BOOLEAN NOT NULL DEFAULT FALSE;
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS likes BIGINT NOT NULL DEFAULT 0;
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS dislikes BIGINT NOT NULL DEFAULT 0;
        ALTER TABLE users ADD COLUMN IF NOT EXISTS avatar TEXT NOT NULL DEFAULT '';
        ALTER TABLE users ADD COLUMN IF NOT EXISTS is_blocked BOOLEAN NOT NULL DEFAULT FALSE;
        -- 비회원 글쓰기 (D-021): user_id NULL 허용 + 손님 이름/비밀번호
        ALTER TABLE posts ALTER COLUMN user_id DROP NOT NULL;
        ALTER TABLE comments ALTER COLUMN user_id DROP NOT NULL;
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS guest_name TEXT NOT NULL DEFAULT '';
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS guest_password TEXT NOT NULL DEFAULT '';
        ALTER TABLE comments ADD COLUMN IF NOT EXISTS guest_name TEXT NOT NULL DEFAULT '';
        ALTER TABLE comments ADD COLUMN IF NOT EXISTS guest_password TEXT NOT NULL DEFAULT '';
        CREATE TABLE IF NOT EXISTS visitor_log (
            id BIGSERIAL PRIMARY KEY,
            visit_date DATE NOT NULL,
            visitor_key TEXT NOT NULL,
            UNIQUE(visit_date, visitor_key)
        );
        -- 접속자 상세 (D-029): IP/브라우저/유입경로
        ALTER TABLE visitor_log ADD COLUMN IF NOT EXISTS ip TEXT NOT NULL DEFAULT '';
        ALTER TABLE visitor_log ADD COLUMN IF NOT EXISTS user_agent TEXT NOT NULL DEFAULT '';
        ALTER TABLE visitor_log ADD COLUMN IF NOT EXISTS referer TEXT NOT NULL DEFAULT '';
        ALTER TABLE visitor_log ADD COLUMN IF NOT EXISTS created_at TIMESTAMPTZ NOT NULL DEFAULT now();
        -- Phase 5 (D-022)
        ALTER TABLE users ADD COLUMN IF NOT EXISTS email_verified BOOLEAN NOT NULL DEFAULT TRUE;
        CREATE TABLE IF NOT EXISTS email_tokens (
            token TEXT PRIMARY KEY,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            expires_at TIMESTAMPTZ NOT NULL,
            used BOOLEAN NOT NULL DEFAULT FALSE
        );
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS reply_root BIGINT REFERENCES posts(id) ON DELETE CASCADE;
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS reply_depth BIGINT NOT NULL DEFAULT 0;
        -- 블로그 스킨 (D-037): 대표 이미지/요약/태그
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS summary TEXT NOT NULL DEFAULT '';
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS cover_image TEXT NOT NULL DEFAULT '';
        CREATE TABLE IF NOT EXISTS post_tags (
            post_id BIGINT NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
            tag TEXT NOT NULL,
            PRIMARY KEY (post_id, tag)
        );
        CREATE INDEX IF NOT EXISTS idx_post_tags_tag ON post_tags(tag);
        -- 위키 (D-038): 제목 식별 문서 + 편집 이력(리비전)
        CREATE TABLE IF NOT EXISTS wiki_pages (
            id BIGSERIAL PRIMARY KEY,
            title TEXT NOT NULL UNIQUE,
            content TEXT NOT NULL DEFAULT '',
            updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS wiki_revisions (
            id BIGSERIAL PRIMARY KEY,
            page_id BIGINT NOT NULL REFERENCES wiki_pages(id) ON DELETE CASCADE,
            content TEXT NOT NULL,
            editor_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
            editor_name TEXT NOT NULL DEFAULT '',
            comment TEXT NOT NULL DEFAULT '',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_wiki_rev_page ON wiki_revisions(page_id, id DESC);
        -- 위키 접근제어 (D-047): 문서별 보호(잠금) + 승인 대기 리비전
        ALTER TABLE wiki_pages ADD COLUMN IF NOT EXISTS is_locked BOOLEAN NOT NULL DEFAULT FALSE;
        ALTER TABLE wiki_revisions ADD COLUMN IF NOT EXISTS pending BOOLEAN NOT NULL DEFAULT FALSE;
        CREATE INDEX IF NOT EXISTS idx_wiki_rev_pending ON wiki_revisions(pending) WHERE pending;
        -- WAF 차단 로그 (D-040): 경량 인프로세스 WAF가 차단한 요청 기록
        CREATE TABLE IF NOT EXISTS waf_events (
            id BIGSERIAL PRIMARY KEY,
            ip TEXT NOT NULL,
            user_agent TEXT NOT NULL DEFAULT '',
            path TEXT NOT NULL,
            rule TEXT NOT NULL,
            action TEXT NOT NULL DEFAULT 'block',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_waf_events_id ON waf_events(id DESC);
        -- 통합 그룹 권한 모델 (D-048): 그룹(순위+권한) + 회원-그룹 배정
        CREATE TABLE IF NOT EXISTS member_groups (
            id BIGSERIAL PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            rank BIGINT NOT NULL DEFAULT 2,
            is_system BOOLEAN NOT NULL DEFAULT FALSE,
            sort_order BIGINT NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS member_group_caps (
            group_id BIGINT NOT NULL REFERENCES member_groups(id) ON DELETE CASCADE,
            capability TEXT NOT NULL,
            PRIMARY KEY (group_id, capability)
        );
        CREATE TABLE IF NOT EXISTS user_groups (
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            group_id BIGINT NOT NULL REFERENCES member_groups(id) ON DELETE CASCADE,
            PRIMARY KEY (user_id, group_id)
        );
        -- 시드(멱등): 시스템/기본 그룹 + 전체관리자 권한
        INSERT INTO member_groups (name, rank, is_system, sort_order) VALUES
            ('손님', 1, true, 1), ('회원', 2, true, 2), ('우수회원', 5, false, 3),
            ('운영진', 8, false, 4), ('전체관리자', 10, true, 5)
        ON CONFLICT (name) DO NOTHING;
        INSERT INTO member_group_caps (group_id, capability)
            SELECT id, 'superadmin' FROM member_groups WHERE name = '전체관리자'
        ON CONFLICT DO NOTHING;
        -- 게시판 다중 관리자 (D-049): 게시판당 여러 회원을 관리자로
        CREATE TABLE IF NOT EXISTS board_managers (
            board_id BIGINT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            PRIMARY KEY (board_id, user_id)
        );
        -- 기존 단일 manager_id 이관(멱등)
        INSERT INTO board_managers (board_id, user_id)
            SELECT id, manager_id FROM boards WHERE manager_id IS NOT NULL
        ON CONFLICT DO NOTHING;
        ALTER TABLE comments ADD COLUMN IF NOT EXISTS likes BIGINT NOT NULL DEFAULT 0;
        ALTER TABLE comments ADD COLUMN IF NOT EXISTS is_secret BOOLEAN NOT NULL DEFAULT FALSE;
        CREATE TABLE IF NOT EXISTS comment_votes (
            id BIGSERIAL PRIMARY KEY,
            comment_id BIGINT NOT NULL REFERENCES comments(id) ON DELETE CASCADE,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE(comment_id, user_id)
        );
        CREATE TABLE IF NOT EXISTS search_log (
            id BIGSERIAL PRIMARY KEY,
            keyword TEXT NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS faqs (
            id BIGSERIAL PRIMARY KEY,
            question TEXT NOT NULL,
            answer TEXT NOT NULL,
            sort_order BIGINT NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS inquiries (
            id BIGSERIAL PRIMARY KEY,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            title TEXT NOT NULL,
            content TEXT NOT NULL,
            answer TEXT,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            answered_at TIMESTAMPTZ
        );
        CREATE INDEX IF NOT EXISTS idx_posts_thread ON posts(board_id, reply_root, id);
        CREATE INDEX IF NOT EXISTS idx_search_log ON search_log(created_at, keyword);
        -- Phase 5 추가분 (D-023)
        ALTER TABLE users ADD COLUMN IF NOT EXISTS last_login_at TIMESTAMPTZ;
        ALTER TABLE users ADD COLUMN IF NOT EXISTS last_login_ip TEXT NOT NULL DEFAULT '';
        ALTER TABLE users ADD COLUMN IF NOT EXISTS is_dormant BOOLEAN NOT NULL DEFAULT FALSE;
        ALTER TABLE users ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;
        ALTER TABLE posts ADD COLUMN IF NOT EXISTS is_draft BOOLEAN NOT NULL DEFAULT FALSE;
        CREATE TABLE IF NOT EXISTS polls (
            id BIGSERIAL PRIMARY KEY,
            question TEXT NOT NULL,
            is_active BOOLEAN NOT NULL DEFAULT TRUE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS poll_items (
            id BIGSERIAL PRIMARY KEY,
            poll_id BIGINT NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
            title TEXT NOT NULL,
            votes BIGINT NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS poll_votes (
            id BIGSERIAL PRIMARY KEY,
            poll_id BIGINT NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            UNIQUE(poll_id, user_id)
        );
        CREATE TABLE IF NOT EXISTS popups (
            id BIGSERIAL PRIMARY KEY,
            title TEXT NOT NULL,
            content TEXT NOT NULL DEFAULT '',
            is_active BOOLEAN NOT NULL DEFAULT TRUE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS banners (
            id BIGSERIAL PRIMARY KEY,
            title TEXT NOT NULL,
            image_url TEXT NOT NULL,
            link_url TEXT NOT NULL DEFAULT '',
            sort_order BIGINT NOT NULL DEFAULT 0,
            is_active BOOLEAN NOT NULL DEFAULT TRUE
        );
        CREATE INDEX IF NOT EXISTS idx_messages_receiver ON messages(receiver_id, is_read);
        CREATE INDEX IF NOT EXISTS idx_scraps_user ON scraps(user_id, id DESC);
        ALTER TABLE comments ADD COLUMN IF NOT EXISTS parent_id BIGINT REFERENCES comments(id) ON DELETE CASCADE;
        ALTER TABLE comments ADD COLUMN IF NOT EXISTS depth BIGINT NOT NULL DEFAULT 0;
        -- 레거시 마이그레이션 (D-019): admin_only_write 게시판은 write_level 10으로 옮기고 컬럼 제거
        DO $$ BEGIN
          IF EXISTS (SELECT 1 FROM information_schema.columns
                     WHERE table_name = 'boards' AND column_name = 'admin_only_write') THEN
            UPDATE boards SET write_level = 10 WHERE admin_only_write;
            ALTER TABLE boards DROP COLUMN admin_only_write;
          END IF;
        END $$;
        CREATE TABLE IF NOT EXISTS editor_images (
            id BIGSERIAL PRIMARY KEY,
            stored_name TEXT NOT NULL UNIQUE,
            user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        -- 상점 (D-032, 영카트 대응 MVP)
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
        CREATE TABLE IF NOT EXISTS mail_queue (
            id BIGSERIAL PRIMARY KEY,
            to_email TEXT NOT NULL,
            subject TEXT NOT NULL,
            body TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            attempts BIGINT NOT NULL DEFAULT 0,
            last_error TEXT NOT NULL DEFAULT '',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            sent_at TIMESTAMPTZ
        );
        CREATE INDEX IF NOT EXISTS idx_mail_queue_status ON mail_queue(status, id);
        -- 시나리오별 메일 템플릿 (가입인증/비밀번호재설정 등). 본문의 {{nickname}}·{{username}}·
        -- {{link}}·{{site_name}}은 발송 시 치환된다(crate::mail::render_template).
        CREATE TABLE IF NOT EXISTS mail_templates (
            scenario TEXT PRIMARY KEY,
            subject TEXT NOT NULL,
            body TEXT NOT NULL,
            updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        INSERT INTO mail_templates (scenario, subject, body) VALUES
            ('verify_email', '[가입 인증] 이메일 주소를 확인해 주세요',
             E'{{nickname}}님, 아래 링크를 눌러 가입을 완료해 주세요 (24시간 유효):\n\n{{link}}'),
            ('password_reset', '[비밀번호 재설정] 안내',
             E'{{nickname}}님, 아래 링크에서 비밀번호를 재설정할 수 있습니다 (1시간 유효):\n\n{{link}}\n\n본인이 요청하지 않았다면 이 메일을 무시하세요.'),
            ('order_complete', '[{{site_name}}] 주문이 완료되었습니다 ({{order_no}})',
             E'{{nickname}}님, 주문이 정상 접수되었습니다.\n\n주문번호: {{order_no}}\n결제금액: {{total}}원\n\n아래 링크에서 주문 내역을 확인하실 수 있습니다:\n{{link}}')
        ON CONFLICT (scenario) DO NOTHING;
        -- 파일 삭제 잡큐 (D-065): 게시판 삭제 시 DB는 CASCADE로 즉시 지우되,
        -- 디스크의 첨부/에디터 이미지 파일은 여기 적재해 백그라운드 워커가 비동기로 삭제한다.
        -- kind='attachment'는 글과 1:1이라 무조건 삭제, kind='editor'는 본문 어디에서도
        -- 참조되지 않을 때만 삭제(공유 이미지 보호, D-028 판정과 동일).
        CREATE TABLE IF NOT EXISTS file_delete_jobs (
            id BIGSERIAL PRIMARY KEY,
            stored_name TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'attachment',
            attempts BIGINT NOT NULL DEFAULT 0,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_file_delete_jobs ON file_delete_jobs(id);
        CREATE INDEX IF NOT EXISTS idx_posts_board ON posts(board_id, id DESC);
        CREATE INDEX IF NOT EXISTS idx_comments_post ON comments(post_id);
        CREATE INDEX IF NOT EXISTS idx_notifications_user ON notifications(user_id, is_read);
        CREATE INDEX IF NOT EXISTS idx_point_history_user ON point_history(user_id, id DESC);
        CREATE INDEX IF NOT EXISTS idx_attachments_post ON attachments(post_id);

        -- 외부 연동 API (D-057). Phase 2/3 컬럼도 미리 둔다(추후 ALTER 회피).
        CREATE TABLE IF NOT EXISTS api_clients (
            id BIGSERIAL PRIMARY KEY,
            client_id TEXT NOT NULL UNIQUE,
            secret_hash TEXT NOT NULL,
            secret_hash_prev TEXT,                 -- 무중단 시크릿 로테이션
            owner_user_id BIGINT REFERENCES users(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            logo_url TEXT NOT NULL DEFAULT '',
            privacy_url TEXT NOT NULL DEFAULT '',
            terms_url TEXT NOT NULL DEFAULT '',
            client_type TEXT NOT NULL DEFAULT 'confidential',  -- confidential | public(PKCE)
            redirect_uris TEXT NOT NULL DEFAULT '',
            cors_origins TEXT NOT NULL DEFAULT '',
            scopes TEXT NOT NULL DEFAULT '',         -- 승인되어 활성인 스코프(공백 구분)
            pending_scopes TEXT NOT NULL DEFAULT '', -- 승인 대기 위험 스코프
            write_mode TEXT NOT NULL DEFAULT 'user', -- user | app
            service_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
            is_test BOOLEAN NOT NULL DEFAULT FALSE,
            verified BOOLEAN NOT NULL DEFAULT FALSE,
            rate_limit_per_min INT NOT NULL DEFAULT 120,
            is_active BOOLEAN NOT NULL DEFAULT TRUE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            last_used_at TIMESTAMPTZ
        );
        CREATE TABLE IF NOT EXISTS api_tokens (
            id BIGSERIAL PRIMARY KEY,
            token_hash TEXT NOT NULL UNIQUE,         -- sha256(access token)
            refresh_hash TEXT,                       -- sha256(refresh token), Phase 2
            client_id BIGINT NOT NULL REFERENCES api_clients(id) ON DELETE CASCADE,
            user_id BIGINT REFERENCES users(id) ON DELETE CASCADE,  -- NULL=앱 토큰
            scopes TEXT NOT NULL DEFAULT '',
            is_test BOOLEAN NOT NULL DEFAULT FALSE,
            expires_at TIMESTAMPTZ NOT NULL,
            refresh_expires_at TIMESTAMPTZ,
            revoked BOOLEAN NOT NULL DEFAULT FALSE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_api_tokens_hash ON api_tokens(token_hash) WHERE NOT revoked;
        CREATE TABLE IF NOT EXISTS api_request_log (
            id BIGSERIAL PRIMARY KEY,
            client_id BIGINT REFERENCES api_clients(id) ON DELETE SET NULL,
            user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
            method TEXT NOT NULL,
            path TEXT NOT NULL,
            status INT NOT NULL,
            request_id TEXT NOT NULL DEFAULT '',
            ip TEXT NOT NULL DEFAULT '',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_api_log_client ON api_request_log(client_id, id DESC);
        -- 사용자 위임(Authorization Code) 단기 코드 (D-057 Phase 2)
        CREATE TABLE IF NOT EXISTS api_auth_codes (
            id BIGSERIAL PRIMARY KEY,
            code_hash TEXT NOT NULL UNIQUE,
            client_id BIGINT NOT NULL REFERENCES api_clients(id) ON DELETE CASCADE,
            user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            scopes TEXT NOT NULL DEFAULT '',
            redirect_uri TEXT NOT NULL DEFAULT '',
            code_challenge TEXT NOT NULL DEFAULT '',
            expires_at TIMESTAMPTZ NOT NULL,
            used BOOLEAN NOT NULL DEFAULT FALSE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        -- 멱등키 — 쓰기·주문 재시도 중복 방지 (D-057 Phase 2)
        CREATE TABLE IF NOT EXISTS api_idempotency_keys (
            id BIGSERIAL PRIMARY KEY,
            idem_key TEXT NOT NULL,
            client_id BIGINT NOT NULL REFERENCES api_clients(id) ON DELETE CASCADE,
            endpoint TEXT NOT NULL,
            status INT NOT NULL,
            response_json TEXT NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE(client_id, endpoint, idem_key)
        );
        -- 웹훅 (D-057 Phase 3a) — 이벤트를 앱 URL로 푸시(HMAC 서명·재시도)
        CREATE TABLE IF NOT EXISTS api_webhooks (
            id BIGSERIAL PRIMARY KEY,
            client_id BIGINT NOT NULL REFERENCES api_clients(id) ON DELETE CASCADE,
            url TEXT NOT NULL,
            secret TEXT NOT NULL,           -- 서명용(우리가 서명, 수신측이 검증) — 평문 보관
            events TEXT NOT NULL DEFAULT '', -- 공백 구분: "post.created order.created"
            is_active BOOLEAN NOT NULL DEFAULT TRUE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE TABLE IF NOT EXISTS api_webhook_deliveries (
            id BIGSERIAL PRIMARY KEY,
            webhook_id BIGINT NOT NULL REFERENCES api_webhooks(id) ON DELETE CASCADE,
            event_type TEXT NOT NULL,
            event_id TEXT NOT NULL,
            payload TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',  -- pending | delivered | failed
            attempts INT NOT NULL DEFAULT 0,
            next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            last_code INT,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_webhook_deliv_due ON api_webhook_deliveries(status, next_attempt_at);

        -- 자동 등업 시스템 (D-058). 등업의 실체는 user_groups 행 추가 — rank 엔진 무변경.
        CREATE TABLE IF NOT EXISTS promotion_rules (
            id BIGSERIAL PRIMARY KEY,
            target_group_id BIGINT NOT NULL REFERENCES member_groups(id) ON DELETE CASCADE,
            min_points   BIGINT  NOT NULL DEFAULT 0,
            min_posts    BIGINT  NOT NULL DEFAULT 0,
            min_comments BIGINT  NOT NULL DEFAULT 0,
            min_days     BIGINT  NOT NULL DEFAULT 0,   -- 가입 후 경과일
            is_active    BOOLEAN NOT NULL DEFAULT TRUE,
            auto         BOOLEAN NOT NULL DEFAULT TRUE, -- false=관리자 승인 큐 경유
            sort_order   BIGINT  NOT NULL DEFAULT 0,
            UNIQUE(target_group_id)
        );
        CREATE TABLE IF NOT EXISTS promotion_history (
            id BIGSERIAL PRIMARY KEY,
            user_id  BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            group_id BIGINT NOT NULL REFERENCES member_groups(id) ON DELETE CASCADE,
            kind TEXT NOT NULL,            -- 'auto' | 'manual' | 'demote'
            note TEXT NOT NULL DEFAULT '',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_promotion_history_user ON promotion_history(user_id, id DESC);
        -- 기본 규칙: '우수회원'(rank 5) 자동 등업 (멱등). 운영진 이상은 수동 임명 권장이라 미시드.
        INSERT INTO promotion_rules (target_group_id, min_points, min_posts, min_comments, min_days)
            SELECT id, 3000, 30, 50, 14 FROM member_groups WHERE name = '우수회원'
        ON CONFLICT (target_group_id) DO NOTHING;

        -- ===== AI 장편 저작 스튜디오 (D-070) =====
        -- 책 프로젝트(기획 메타). 모델/컨텍스트 설정은 book_model_config로 분리(D-064와 독립).
        CREATE TABLE IF NOT EXISTS book_projects (
            id BIGSERIAL PRIMARY KEY,
            title TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'fiction',          -- fiction | nonfiction
            genre TEXT NOT NULL DEFAULT '',
            seed TEXT NOT NULL DEFAULT '',                  -- 새 책 생성 시 입력한 아이디어(초안 생성용 씨앗)
            logline TEXT NOT NULL DEFAULT '',
            synopsis TEXT NOT NULL DEFAULT '',
            tone TEXT NOT NULL DEFAULT '',
            audience TEXT NOT NULL DEFAULT '',
            pov TEXT NOT NULL DEFAULT '',
            target_chars BIGINT NOT NULL DEFAULT 100000,
            status TEXT NOT NULL DEFAULT 'planning',        -- planning|outlined|writing|drafted|published
            paused BOOLEAN NOT NULL DEFAULT FALSE,
            created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        -- (D-071에서 book_model_config·book_model_presets 폐지 → ai_presets/ai_assignments로 대체.
        --  기존 DB의 두 테이블은 무해한 잔존물로 남으며 새로 만들지 않는다.)
        -- AI 모델 프리셋 (D-071 재설계) — 관리자가 만드는 재사용 모델 묶음.
        -- API 키는 평문이 아니라 AES-256-GCM 암호화(api_key_enc)로 저장(.env APP_SECRET로 복호화).
        CREATE TABLE IF NOT EXISTS ai_presets (
            id BIGSERIAL PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            provider TEXT NOT NULL DEFAULT 'openai_compat', -- openai_compat | anthropic
            model TEXT NOT NULL DEFAULT '',
            base_url TEXT NOT NULL DEFAULT '',
            api_key_enc TEXT NOT NULL DEFAULT '',           -- 암호화된 API 키(base64). 로컬은 빈값
            context_window BIGINT NOT NULL DEFAULT 32000,
            limit_output BOOLEAN NOT NULL DEFAULT false,    -- true=max_tokens 전송(유료 보호), false=생략(로컬)
            output_tokens BIGINT NOT NULL DEFAULT 4000,     -- limit_output=true일 때만 의미
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        -- AI 용도별 프리셋 배정 (D-071) — purpose: studio | admin_assist | embedder
        CREATE TABLE IF NOT EXISTS ai_assignments (
            purpose TEXT PRIMARY KEY,
            preset_id BIGINT REFERENCES ai_presets(id) ON DELETE SET NULL
        );
        -- 픽션 캐릭터 시트
        CREATE TABLE IF NOT EXISTS book_characters (
            id BIGSERIAL PRIMARY KEY,
            project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            role TEXT NOT NULL DEFAULT '',
            appearance TEXT NOT NULL DEFAULT '',
            personality TEXT NOT NULL DEFAULT '',
            motivation TEXT NOT NULL DEFAULT '',
            flaw TEXT NOT NULL DEFAULT '',
            arc TEXT NOT NULL DEFAULT '',
            voice TEXT NOT NULL DEFAULT '',
            relationships TEXT NOT NULL DEFAULT '',
            order_index BIGINT NOT NULL DEFAULT 0
        );
        -- 세계관/설정/용어/규칙(픽션·논픽션 공통)
        CREATE TABLE IF NOT EXISTS book_lore (
            id BIGSERIAL PRIMARY KEY,
            project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
            kind TEXT NOT NULL DEFAULT 'setting',           -- setting|rule|term|fact
            key TEXT NOT NULL DEFAULT '',
            value TEXT NOT NULL DEFAULT '',
            order_index BIGINT NOT NULL DEFAULT 0
        );
        -- 플롯 비트(픽션) / 논지 개요(논픽션)
        CREATE TABLE IF NOT EXISTS book_plot_beats (
            id BIGSERIAL PRIMARY KEY,
            project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
            order_index BIGINT NOT NULL DEFAULT 0,
            label TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT ''
        );
        -- 캐논(불변 정전): 요약하지 않고 매 생성에 원문 주입(일관성 §3.5)
        CREATE TABLE IF NOT EXISTS book_canon (
            id BIGSERIAL PRIMARY KEY,
            project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
            statement TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT 'plan',            -- plan | writing
            locked BOOLEAN NOT NULL DEFAULT TRUE,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        -- 복선 추적: 회수까지 유지, 미회수는 발행 전 경고(일관성 §3.5)
        CREATE TABLE IF NOT EXISTS book_threads (
            id BIGSERIAL PRIMARY KEY,
            project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
            label TEXT NOT NULL,
            planted_node BIGINT,
            resolved_node BIGINT,
            status TEXT NOT NULL DEFAULT 'open',            -- open | resolved
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        -- 목차 트리(책 구조 — 게시판과 무관). section만 실제 본문 생성 대상.
        CREATE TABLE IF NOT EXISTS book_nodes (
            id BIGSERIAL PRIMARY KEY,
            project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
            parent_id BIGINT REFERENCES book_nodes(id) ON DELETE CASCADE,
            order_index BIGINT NOT NULL DEFAULT 0,
            depth BIGINT NOT NULL DEFAULT 0,
            kind TEXT NOT NULL DEFAULT 'section',           -- part|chapter|section
            title TEXT NOT NULL DEFAULT '',
            brief TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'pending',          -- pending|generating|drafted|approved|stale|needs_review|reviewing|reviewed|failed
            content TEXT NOT NULL DEFAULT '',
            summary TEXT NOT NULL DEFAULT '',
            char_count BIGINT NOT NULL DEFAULT 0,
            target_chars BIGINT NOT NULL DEFAULT 2000,
            updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_book_nodes ON book_nodes(project_id, order_index);
        -- 섹션 버전 보관(되돌리기, §C)
        CREATE TABLE IF NOT EXISTS book_node_revisions (
            id BIGSERIAL PRIMARY KEY,
            node_id BIGINT NOT NULL REFERENCES book_nodes(id) ON DELETE CASCADE,
            content TEXT NOT NULL DEFAULT '',
            summary TEXT NOT NULL DEFAULT '',
            source TEXT NOT NULL DEFAULT 'ai',               -- ai | human | ai_review(퇴고)
            reason TEXT NOT NULL DEFAULT '',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        CREATE INDEX IF NOT EXISTS idx_book_node_rev ON book_node_revisions(node_id, id DESC);
        -- 비동기 생성 잡(전용 워커). 고아 회수는 heartbeat 타임아웃이 아니라
        -- **워커 진입 시 일괄 회수**다(advisory lock 이 유일 처리자를 보장 — D-156에서 정정).
        CREATE TABLE IF NOT EXISTS book_jobs (
            id BIGSERIAL PRIMARY KEY,
            project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
            node_id BIGINT REFERENCES book_nodes(id) ON DELETE CASCADE,
            kind TEXT NOT NULL,                             -- outline|section|summary|review(퇴고)
            status TEXT NOT NULL DEFAULT 'pending',         -- pending|running|done|failed
            attempts BIGINT NOT NULL DEFAULT 0,
            last_error TEXT NOT NULL DEFAULT '',
            directive TEXT NOT NULL DEFAULT '',             -- 퇴고 시 작가의 추가 지시(방향성)
            heartbeat_at TIMESTAMPTZ,   -- 마지막 시작 시각(운영 관찰용). 회수 판정에는 쓰지 않는다
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        ALTER TABLE book_jobs ADD COLUMN IF NOT EXISTS directive TEXT NOT NULL DEFAULT '';
        ALTER TABLE book_projects ADD COLUMN IF NOT EXISTS seed TEXT NOT NULL DEFAULT '';
        CREATE INDEX IF NOT EXISTS idx_book_jobs ON book_jobs(status, id);
        -- 발행 이력(어댑터: markdown|pdf|board|wiki)
        CREATE TABLE IF NOT EXISTS book_exports (
            id BIGSERIAL PRIMARY KEY,
            project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
            format TEXT NOT NULL,
            ref TEXT NOT NULL DEFAULT '',
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        );
        -- book_threads.planted_node/resolved_node는 노드를 가리키나 FK가 없었음(D-005 위배).
        -- 노드 삭제(목차 전체 삭제·절 삭제) 시 dangling 데이터가 남지 않도록 ON DELETE SET NULL FK 추가
        -- (복선 행은 보존하되 죽은 절 포인터만 NULL로). 멱등: 제약이 없을 때만 추가.
        DO $$ BEGIN
          IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname='book_threads_planted_fk') THEN
            ALTER TABLE book_threads ADD CONSTRAINT book_threads_planted_fk
              FOREIGN KEY (planted_node) REFERENCES book_nodes(id) ON DELETE SET NULL;
          END IF;
          IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname='book_threads_resolved_fk') THEN
            ALTER TABLE book_threads ADD CONSTRAINT book_threads_resolved_fk
              FOREIGN KEY (resolved_node) REFERENCES book_nodes(id) ON DELETE SET NULL;
          END IF;
        END $$;
