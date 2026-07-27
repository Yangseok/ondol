-- AI 저작 스튜디오 (D-070) — 선택 도메인 스키마 (D-163).
--
-- `0000_baseline.sql` 에서 분리했다. 뼈대는 여러 파생 서비스의 베이스라서(D-026),
-- 블로그 하나 만드는 사이트가 이 테이블들을 강제로 떠안을 이유가 없다.
-- Cargo feature `studio` 가 꺼져 있으면 러너가 이 파일을 **건너뛴다**(적용 이력도 남기지 않음).
-- 나중에 기능을 켜면 그때 적용된다.
--
-- 기존 배포 DB 는 이미 baseline 에서 이 테이블들을 만들었고, 전부 `IF NOT EXISTS` 라
-- 이 파일이 재실행돼도 no-op 이다 — 별도 흡수 절차가 필요 없다.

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
