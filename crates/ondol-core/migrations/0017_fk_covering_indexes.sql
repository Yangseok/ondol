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
CREATE INDEX IF NOT EXISTS idx_api_auth_codes_client_id ON api_auth_codes (client_id);
CREATE INDEX IF NOT EXISTS idx_api_auth_codes_user_id ON api_auth_codes (user_id);
CREATE INDEX IF NOT EXISTS idx_api_clients_owner_user_id ON api_clients (owner_user_id);
CREATE INDEX IF NOT EXISTS idx_api_clients_service_user_id ON api_clients (service_user_id);
CREATE INDEX IF NOT EXISTS idx_api_request_log_user_id ON api_request_log (user_id);
CREATE INDEX IF NOT EXISTS idx_api_tokens_client_id ON api_tokens (client_id);
CREATE INDEX IF NOT EXISTS idx_api_tokens_user_id ON api_tokens (user_id);
CREATE INDEX IF NOT EXISTS idx_api_webhook_deliveries_webhook_id ON api_webhook_deliveries (webhook_id);
CREATE INDEX IF NOT EXISTS idx_api_webhooks_client_id ON api_webhooks (client_id);
CREATE INDEX IF NOT EXISTS idx_board_managers_user_id ON board_managers (user_id);
CREATE INDEX IF NOT EXISTS idx_boards_group_id ON boards (group_id);
CREATE INDEX IF NOT EXISTS idx_boards_manager_id ON boards (manager_id);
CREATE INDEX IF NOT EXISTS idx_book_canon_node_id ON book_canon (node_id);
CREATE INDEX IF NOT EXISTS idx_book_canon_project_id ON book_canon (project_id);
CREATE INDEX IF NOT EXISTS idx_book_characters_project_id ON book_characters (project_id);
CREATE INDEX IF NOT EXISTS idx_book_critiques_project_id ON book_critiques (project_id);
CREATE INDEX IF NOT EXISTS idx_book_exports_project_id ON book_exports (project_id);
CREATE INDEX IF NOT EXISTS idx_book_jobs_node_id ON book_jobs (node_id);
CREATE INDEX IF NOT EXISTS idx_book_jobs_project_id ON book_jobs (project_id);
CREATE INDEX IF NOT EXISTS idx_book_lore_project_id ON book_lore (project_id);
CREATE INDEX IF NOT EXISTS idx_book_node_media_node_id ON book_node_media (node_id);
CREATE INDEX IF NOT EXISTS idx_book_nodes_parent_id ON book_nodes (parent_id);
CREATE INDEX IF NOT EXISTS idx_book_plot_beats_project_id ON book_plot_beats (project_id);
CREATE INDEX IF NOT EXISTS idx_book_projects_created_by ON book_projects (created_by);
CREATE INDEX IF NOT EXISTS idx_book_threads_planted_node ON book_threads (planted_node);
CREATE INDEX IF NOT EXISTS idx_book_threads_project_id ON book_threads (project_id);
CREATE INDEX IF NOT EXISTS idx_book_threads_resolved_node ON book_threads (resolved_node);
CREATE INDEX IF NOT EXISTS idx_comment_votes_user_id ON comment_votes (user_id);
CREATE INDEX IF NOT EXISTS idx_comments_parent_id ON comments (parent_id);
CREATE INDEX IF NOT EXISTS idx_comments_user_id ON comments (user_id);
CREATE INDEX IF NOT EXISTS idx_editor_images_user_id ON editor_images (user_id);
CREATE INDEX IF NOT EXISTS idx_email_tokens_user_id ON email_tokens (user_id);
CREATE INDEX IF NOT EXISTS idx_inquiries_user_id ON inquiries (user_id);
CREATE INDEX IF NOT EXISTS idx_menus_parent_id ON menus (parent_id);
CREATE INDEX IF NOT EXISTS idx_messages_sender_id ON messages (sender_id);
CREATE INDEX IF NOT EXISTS idx_notifications_post_id ON notifications (post_id);
CREATE INDEX IF NOT EXISTS idx_password_resets_user_id ON password_resets (user_id);
CREATE INDEX IF NOT EXISTS idx_poll_items_poll_id ON poll_items (poll_id);
CREATE INDEX IF NOT EXISTS idx_poll_votes_user_id ON poll_votes (user_id);
CREATE INDEX IF NOT EXISTS idx_post_votes_user_id ON post_votes (user_id);
CREATE INDEX IF NOT EXISTS idx_posts_reply_root ON posts (reply_root);
CREATE INDEX IF NOT EXISTS idx_posts_user_id ON posts (user_id);
CREATE INDEX IF NOT EXISTS idx_promotion_history_group_id ON promotion_history (group_id);
CREATE INDEX IF NOT EXISTS idx_reports_comment_id ON reports (comment_id);
CREATE INDEX IF NOT EXISTS idx_reports_post_id ON reports (post_id);
CREATE INDEX IF NOT EXISTS idx_reports_reporter_id ON reports (reporter_id);
CREATE INDEX IF NOT EXISTS idx_scraps_post_id ON scraps (post_id);
CREATE INDEX IF NOT EXISTS idx_shop_cart_option_id ON shop_cart (option_id);
CREATE INDEX IF NOT EXISTS idx_shop_cart_product_id ON shop_cart (product_id);
CREATE INDEX IF NOT EXISTS idx_shop_order_items_option_id ON shop_order_items (option_id);
CREATE INDEX IF NOT EXISTS idx_shop_order_items_order_id ON shop_order_items (order_id);
CREATE INDEX IF NOT EXISTS idx_shop_order_items_product_id ON shop_order_items (product_id);
CREATE INDEX IF NOT EXISTS idx_shop_product_options_product_id ON shop_product_options (product_id);
CREATE INDEX IF NOT EXISTS idx_shop_products_category_id ON shop_products (category_id);
CREATE INDEX IF NOT EXISTS idx_shop_reviews_user_id ON shop_reviews (user_id);
CREATE INDEX IF NOT EXISTS idx_user_groups_group_id ON user_groups (group_id);
CREATE INDEX IF NOT EXISTS idx_wiki_revisions_editor_id ON wiki_revisions (editor_id);

-- ── 게시판 목록 정렬 인덱스 (D-138) ──────────────────────────────────────────
-- 목록 쿼리는 `ORDER BY COALESCE(reply_root, id) DESC, id ASC` 로 스레드 순서를 만드는데,
-- 이 표현식을 처리할 인덱스가 없어 **매 페이지뷰마다 해당 게시판 전체를 정렬**했다
-- (기존 idx_posts_thread(board_id, reply_root, id) 는 COALESCE 표현식과 형태가 달라 쓰이지 못한다).
-- 목록은 항상 공지·임시저장을 제외하므로 부분 인덱스로 크기를 줄인다.
CREATE INDEX IF NOT EXISTS idx_posts_board_thread
    ON posts (board_id, (COALESCE(reply_root, id)) DESC, id)
    WHERE NOT is_notice AND NOT is_draft;

-- ── 중복·미사용 인덱스 정리 (D-138) ─────────────────────────────────────────
-- 쓰기마다 갱신 비용만 들고 조회에는 기여하지 않는 것들.
DROP INDEX IF EXISTS idx_file_delete_jobs;  -- (id) — pkey 와 완전 중복
DROP INDEX IF EXISTS idx_waf_events_id;     -- (id DESC) — pkey 로 양방향 스캔 가능
DROP INDEX IF EXISTS idx_shop_cart_owner;   -- (owner_key) — uq_shop_cart_owner_item 의 접두사
DROP INDEX IF EXISTS idx_posts_thread;      -- 위 표현식 인덱스로 대체
