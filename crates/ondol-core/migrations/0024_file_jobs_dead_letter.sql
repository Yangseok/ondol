-- 파일 삭제 잡큐 데드레터 (D-150) — 영구 실패 잡이 배치 창을 막지 않게.
--
-- 배경: 워커는 `ORDER BY id LIMIT 200` 으로 뽑고 실패하면 잡을 남긴 채 다음으로 넘어갔다.
-- 퍼미션 오류나 마운트 문제로 **영구 실패하는 잡 200건이 낮은 id 에 쌓이면** 배치 창을
-- 영구 점유해 이후 모든 파일 삭제가 정지한다 — 디스크는 차오르는데 로그는 30초마다 같은 에러뿐.
-- `attempts` 컬럼은 처음부터 있었지만 **아무도 증가시키지 않았다**.
--
-- 메일 큐(mail_queue)·웹훅(api_webhook_deliveries)이 이미 쓰는 패턴을 그대로 맞춘다:
-- N회 재시도 후 `failed` 로 내리고, 대기 조회는 `status='pending'` 만 본다.

ALTER TABLE file_delete_jobs ADD COLUMN IF NOT EXISTS status TEXT NOT NULL DEFAULT 'pending';
ALTER TABLE file_delete_jobs ADD COLUMN IF NOT EXISTS last_error TEXT NOT NULL DEFAULT '';

-- 대기 잡만 훑는 부분 인덱스(실패 잡이 쌓여도 조회 비용이 늘지 않는다).
CREATE INDEX IF NOT EXISTS idx_file_delete_jobs_pending
    ON file_delete_jobs (id) WHERE status = 'pending';
