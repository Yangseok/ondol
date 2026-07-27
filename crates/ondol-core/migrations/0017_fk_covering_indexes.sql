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
CREATE INDEX IF NOT EXISTS idx_user_groups_group_id ON user_groups (group_id);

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
