//! 요청·시도 카운터 — WAF 레이트리밋(D-040)과 로그인 실패 잠금(D-059).
//!
//! **둘의 저장소가 다른 이유** (D-179): 성격이 달라 같은 답이 맞지 않는다.
//!
//! | | 세는 시점 | 빈도 | 틀렸을 때 | 저장소 |
//! |---|---|---|---|---|
//! | `RateLimiter`(WAF) | **모든 요청** | 초당 수백~수천 | 봇이 조금 더 통과 | **인메모리** |
//! | `LoginThrottle` | 로그인 실패 시 | 초당 수십 | **계정 탈취** | **PG 공유** |
//!
//! WAF 카운터를 PG 로 옮기면 요청마다 쓰기가 한 번씩 늘어난다 — 방어하려다 서비스를 느리게
//! 만드는 거래다. 다중 인스턴스에서 임계가 실질 N 배가 되는 것은 **임계값을 N 으로 나눠**
//! 운영으로 흡수하고, 정밀한 차단이 필요하면 외부 WAF 를 앞에 둔다(모델 A, D-040).
//! 반면 로그인 잠금은 계정 탈취로 직결되므로 배포 형태 때문에 약해지면 안 된다.

use super::*;

/// IP별 고정 1분 윈도 요청 카운터 — **의도적으로 인메모리**다 (D-179, 위 표 참고).
/// 차단 판정은 요청마다, 만료 청소는 워커가 주기 호출.
#[derive(Default)]
pub struct RateLimiter {
    inner: Mutex<HashMap<String, (Instant, u32)>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 이번 요청을 포함한 현재 윈도의 카운트를 반환(윈도가 지났으면 리셋).
    pub fn hit(&self, ip: &str) -> u32 {
        self.hit_at(ip, Instant::now())
    }

    /// 시각 주입 버전 — 윈도 만료를 시간 대기 없이 단위 테스트하기 위한 내부 진입점(D-103).
    fn hit_at(&self, ip: &str, now: Instant) -> u32 {
        let mut map = self.inner.lock().unwrap();
        let e = map.entry(ip.to_string()).or_insert((now, 0));
        if now.duration_since(e.0) >= Duration::from_secs(60) {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1
    }

    /// 1분 지난 항목 제거(메모리 누수 방지) — 정리 워커가 호출
    pub fn cleanup(&self) {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        map.retain(|_, (start, _)| now.duration_since(*start) < Duration::from_secs(60));
    }
}

/// 로그인 무차별 대입 완화 (D-059) — **인스턴스 사이에서 공유되는** 카운터 (D-179).
///
/// 인메모리였을 때는 인스턴스가 N 대면 공격자가 라운드로빈으로 **임계의 N 배**를 시도할 수
/// 있었다. 계정 탈취로 직결되는 방어가 배포 형태 때문에 조용히 약해지므로 PG 로 옮겼다.
/// 로그인 시도할 때만 닿는 경로라(초당 수십) 왕복 비용은 bcrypt 옆에서 무시할 수준이다.
///
/// **판정 규칙은 [`crate::domain::throttle`]** 에 있다 — 저장소를 바꿨더니 잠기는 조건이
/// 달라지는 일이 없어야 한다.
///
/// DB 오류는 **fail-open**(잠그지 않음)이다. 이 쿼리 하나의 실패가 전 사용자의 로그인을
/// 막으면 방어가 곧 장애가 된다 — WAF 와 같은 정책(D-040).
pub struct LoginThrottle {
    pool: sqlx::PgPool,
}

impl LoginThrottle {
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 현재 잠금 상태인가(시도 거부 대상).
    pub async fn is_locked(&self, key: &str) -> bool {
        let row: Option<(i32, chrono::DateTime<chrono::Utc>)> =
            match sqlx::query_as("SELECT fails, window_start FROM login_attempts WHERE key = $1")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!("[throttle] 조회 실패: {e} — 통과시킨다(fail-open)");
                    return false;
                }
            };
        match row {
            Some((fails, start)) => crate::domain::throttle::locked(
                fails,
                start.timestamp(),
                chrono::Utc::now().timestamp(),
            ),
            None => false,
        }
    }

    /// 실패 1회 기록. 임계 도달 시 그 시점부터 잠금 창을 시작한다.
    ///
    /// **검사와 쓰기를 한 문장으로**(D-152) — 읽고 계산해 쓰면 동시 시도가 서로의 증가를
    /// 덮어써서, 병렬로 때리는 공격자가 임계에 늦게 닿는다. 창 리셋과 임계 시점 갱신을
    /// 하나의 UPSERT 안에서 계산한다(규칙은 `domain::throttle::next_state` 와 같다).
    pub async fn note_failure(&self, key: &str) {
        let window = format!("{} seconds", crate::domain::throttle::WINDOW_SECS);
        let r = sqlx::query(
            "INSERT INTO login_attempts (key, fails, window_start) VALUES ($1, 1, now())
             ON CONFLICT (key) DO UPDATE SET
               fails = CASE
                   WHEN now() - login_attempts.window_start >= $2::interval THEN 1
                   ELSE login_attempts.fails + 1 END,
               window_start = CASE
                   WHEN now() - login_attempts.window_start >= $2::interval THEN now()
                   WHEN login_attempts.fails + 1 = $3 THEN now()
                   ELSE login_attempts.window_start END",
        )
        .bind(key)
        .bind(&window)
        .bind(crate::domain::throttle::MAX_FAILS)
        .execute(&self.pool)
        .await;
        if let Err(e) = r {
            // 삼키지 않는다(D-102) — 기록이 안 되면 방어가 없는 것과 같다.
            tracing::warn!("[throttle] 실패 기록 실패: {e}");
        }
    }

    /// 로그인 성공 시 해당 키 해제.
    pub async fn reset(&self, key: &str) {
        if let Err(e) = sqlx::query("DELETE FROM login_attempts WHERE key = $1")
            .bind(key)
            .execute(&self.pool)
            .await
        {
            tracing::warn!("[throttle] 해제 실패: {e}");
        }
    }

    /// 창 지난 행 제거 — 정리 워커가 호출. 없으면 실패 키가 영원히 쌓인다.
    pub async fn cleanup(&self) {
        let window = format!("{} seconds", crate::domain::throttle::WINDOW_SECS);
        if let Err(e) =
            sqlx::query("DELETE FROM login_attempts WHERE now() - window_start >= $1::interval")
                .bind(&window)
                .execute(&self.pool)
                .await
        {
            tracing::warn!("[throttle] 정리 실패: {e}");
        }
    }
}

// ----- 보안 규칙 캐시 (D-085) -----

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_resets_after_window_expiry() {
        let rl = RateLimiter::new();
        let t0 = Instant::now();
        assert_eq!(rl.hit_at("1.1.1.1", t0), 1);
        assert_eq!(rl.hit_at("1.1.1.1", t0), 2);
        // 60초 경과 → 새 윈도에서 1부터
        let later = t0 + Duration::from_secs(61);
        assert_eq!(rl.hit_at("1.1.1.1", later), 1);
    }

    #[test]
    fn rate_limiter_cleanup_drops_only_expired_entries() {
        let rl = RateLimiter::new();
        let t0 = Instant::now();
        rl.hit_at("old", t0);
        rl.hit_at("old", t0);
        rl.cleanup(); // t0 직후라 아직 유효 → 카운트 유지
        assert_eq!(rl.hit_at("old", t0), 3);
    }

}
