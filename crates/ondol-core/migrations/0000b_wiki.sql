-- 위키 (D-038) — 선택 도메인 스키마 (D-163).
--
-- `0000_baseline.sql` 에서 분리했다. 뼈대는 여러 파생 서비스의 베이스라서(D-026),
-- 블로그 하나 만드는 사이트가 이 테이블들을 강제로 떠안을 이유가 없다.
-- Cargo feature `wiki` 가 꺼져 있으면 러너가 이 파일을 **건너뛴다**(적용 이력도 남기지 않음).
-- 나중에 기능을 켜면 그때 적용된다.
--
-- 기존 배포 DB 는 이미 baseline 에서 이 테이블들을 만들었고, 전부 `IF NOT EXISTS` 라
-- 이 파일이 재실행돼도 no-op 이다 — 별도 흡수 절차가 필요 없다.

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
