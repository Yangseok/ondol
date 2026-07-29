-- 잡 큐를 여러 인스턴스가 나눠 먹게 한다 (D-180).
--
-- 지금까지는 advisory lock 으로 **한 대만** 처리했다(D-025/D-027). 중복 실행은 막지만
-- 인스턴스를 늘려도 **처리량이 늘지 않는다** — 메일 배치는 60초에 20건으로 고정이었다.
--
-- 전환 방식은 `FOR UPDATE SKIP LOCKED` 로 **집어서 상태를 바꾸는**(claim) 것이다. 잠금을
-- 처리 내내 쥐고 있으면(메일 발송은 초 단위) 커넥션과 락이 오래 묶이므로, 상태 전환만
-- 짧은 트랜잭션으로 하고 처리는 그 밖에서 한다.
--
-- 그 대가로 **크래시 시 claim 에 갇힌 잡**이 생긴다 → `claimed_at` 을 두고 오래된 claim 은
-- 정리 워커가 되돌린다(고아 회수). 스튜디오 워커가 이미 쓰는 방식이다(D-070/D-154).

-- 메일 큐: pending → sending(claim) → sent | failed
ALTER TABLE mail_queue ADD COLUMN IF NOT EXISTS claimed_at TIMESTAMPTZ;
-- 대기 조회 전용 부분 인덱스 — 처리 끝난 행(대부분)을 인덱스에서 뺀다.
CREATE INDEX IF NOT EXISTS idx_mail_queue_pending ON mail_queue (id) WHERE status = 'pending';
-- 고아 회수가 훑는 경로.
CREATE INDEX IF NOT EXISTS idx_mail_queue_claimed ON mail_queue (claimed_at) WHERE status = 'sending';

-- 파일 삭제 잡 큐: pending → deleting(claim) → (삭제 완료 시 행 제거) | failed(데드레터, D-150)
ALTER TABLE file_delete_jobs ADD COLUMN IF NOT EXISTS claimed_at TIMESTAMPTZ;
CREATE INDEX IF NOT EXISTS idx_file_jobs_claimed ON file_delete_jobs (claimed_at)
    WHERE status = 'deleting';

-- 기동 시점에 이전 프로세스가 남긴 claim 이 있으면 되돌린다(멱등 — 매번 적용해도 무해).
UPDATE mail_queue SET status = 'pending', claimed_at = NULL WHERE status = 'sending';
UPDATE file_delete_jobs SET status = 'pending', claimed_at = NULL WHERE status = 'deleting';
