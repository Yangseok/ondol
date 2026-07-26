-- AI 일일 사용량 (D-149) — 유료 API 비용의 유일한 방어선을 프로세스 밖으로 옮긴다.
--
-- 배경: `AI_DAILY_LIMIT` 은 인메모리 카운터(`AiQuota`)로만 강제됐고, 실제 강제 지점은
-- 관리자 보조 2곳뿐이었다. 저작 스튜디오(집필·퇴고·목차·비평·바이블)는 전량 쿼터 밖이라
-- `Capability::Studio` 를 받은 일반 회원이 클릭 한 번으로 수천 회 유료 호출을 큐에 넣을 수 있었다.
--
-- 워커는 재기동으로 인메모리 카운터가 리셋되고 다중 인스턴스에서는 각자 세므로,
-- 비용 방어는 DB 카운터여야 한다. 하루 경계는 UTC(저장 시각 기준, D-006).

CREATE TABLE IF NOT EXISTS ai_usage_daily (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    day DATE NOT NULL,
    calls INT NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, day)
);

-- 오래된 사용량 정리(운영 조회는 오늘치뿐) — 관리 화면에서 최근 추이를 볼 때 쓴다.
CREATE INDEX IF NOT EXISTS idx_ai_usage_day ON ai_usage_daily (day);
