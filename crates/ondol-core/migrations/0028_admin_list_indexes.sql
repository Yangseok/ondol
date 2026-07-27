-- 관리자 목록의 인덱스 공백 메우기 + moderation_events 참조 정합 (D-165).
--
-- ① `moderation_events` 는 인덱스가 3개나 있는데 관리자 목록이 **어느 것도 못 썼다**:
--    쿼리는 `WHERE action IN (...) ORDER BY (review='pending') DESC, id DESC` 인데
--    - kind_action 인덱스는 선행이 `target_kind` 라 `action` 만으로는 안 걸리고,
--    - review 인덱스는 정렬 키가 컬럼이 아니라 **표현식**이라 안 걸린다.
--    무한 증가 테이블(D-136 라벨 아카이브)에 전체 스캔 + 전체 정렬이 매 조회마다 돌았다.
--    정렬 표현식을 그대로 담은 인덱스를 만들어 계획과 쿼리를 일치시킨다.
CREATE INDEX IF NOT EXISTS idx_moderation_events_action_review_id
    ON moderation_events (action, ((review = 'pending')) DESC, id DESC);

-- ② FK 0개 문제 — 다형 참조(`target_id`+`target_kind`)는 구조상 FK 를 걸 수 없지만
--    `board_id` 는 걸 수 있다. 게시판을 지우면 라벨의 board_id 는 의미를 잃으므로
--    **행을 지우지 않고 NULL 로 끊는다** — 라벨 보존이 목적인 테이블이라 CASCADE 는 틀린 답이다.
--    `actor_id`/`author_id` 는 의도적으로 FK 를 걸지 않는다(D-005 의 명시적 예외):
--    회원이 탈퇴해도 "이 글은 스팸이었다"는 학습 라벨은 남아야 한다.
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'fk_moderation_events_board') THEN
        -- 이미 사라진 게시판을 가리키는 행이 있으면 먼저 끊는다(전진 전용 — 실패하면 안 된다).
        UPDATE moderation_events e SET board_id = NULL
         WHERE board_id IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM boards b WHERE b.id = e.board_id);
        ALTER TABLE moderation_events
            ADD CONSTRAINT fk_moderation_events_board
            FOREIGN KEY (board_id) REFERENCES boards(id) ON DELETE SET NULL;
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_moderation_events_board_id
    ON moderation_events (board_id);

-- ③ 감사 로그 필터 — `($1='' OR action=$1)` 관용구를 코드에서 두 갈래로 나눴으므로
--    이제 이 인덱스가 실제로 쓰인다.
CREATE INDEX IF NOT EXISTS idx_admin_audit_log_action_id
    ON admin_audit_log (action, id DESC);

-- ④ 회원 검색(아이디/닉네임/이메일 부분일치) — pg_trgm 이 있을 때만 의미가 있다.
--    확장이 없는 환경(alpine 등)에서도 기동이 실패하면 안 되므로 조건부로 만든다.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pg_trgm') THEN
        CREATE INDEX IF NOT EXISTS idx_users_username_trgm ON users USING gin (username gin_trgm_ops);
        CREATE INDEX IF NOT EXISTS idx_users_nickname_trgm ON users USING gin (nickname gin_trgm_ops);
    END IF;
END $$;
