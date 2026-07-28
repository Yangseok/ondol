-- 로그인 실패 카운터를 인스턴스 사이에서 공유한다 (D-179).
--
-- 인메모리였을 때(D-059)의 문제: 인스턴스가 N 대면 공격자는 라운드로빈으로 **임계의 N 배**를
-- 시도할 수 있었다. 계정 탈취로 직결되는 방어가 배포 형태 때문에 조용히 약해진다.
--
-- **WAF 레이트리밋(`RateLimiter`)은 여기 오지 않는다** — 그건 모든 요청마다 세므로 PG 에 쓰면
-- 요청당 쓰기가 한 번씩 늘어난다. 성격이 다른 둘을 같은 저장소에 밀어 넣지 않는다(D-179 참고).
CREATE TABLE IF NOT EXISTS login_attempts (
    -- "ip|아이디" — 아이디만으로 좁히면 남의 계정을 잠그는 DoS 가 되고,
    -- IP 만으로 좁히면 공유 IP 뒤의 무고한 사용자가 함께 잠긴다.
    key TEXT PRIMARY KEY,
    fails INT NOT NULL DEFAULT 0,
    -- 실패 누적 창의 시작. 임계에 도달하는 순간 이 값이 now() 로 옮겨가 "그때부터 15분"이 된다.
    window_start TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- 정리 워커가 창 지난 행을 지운다 — 없으면 실패 키가 영원히 쌓인다.
CREATE INDEX IF NOT EXISTS idx_login_attempts_window ON login_attempts(window_start);
