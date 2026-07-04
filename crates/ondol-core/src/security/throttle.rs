//! 인메모리 카운터 — WAF 레이트리밋(D-040)·로그인 실패 잠금(D-059). 단일 서버 전제.

use super::*;

/// IP별 고정 1분 윈도 요청 카운터. 단일 서버 전제(인메모리) — 다중 인스턴스로 가면
/// 공유 저장소로 교체(Phase 6). 차단 판정은 요청마다, 만료 청소는 워커가 주기 호출.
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
        let now = Instant::now();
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

/// 로그인 무차별 대입(brute-force) 완화 (보안 D-059). (IP, 아이디) 쌍별로 실패를 세고,
/// 임계치(5회)를 넘기면 잠금 창(15분) 동안 시도를 거부한다. 단일 서버 전제(인메모리).
/// 키를 (IP, username)으로 좁혀 한 계정 전체가 잠기는 DoS를 피한다. 성공 시 즉시 해제.
#[derive(Default)]
pub struct LoginThrottle {
    inner: Mutex<HashMap<String, (Instant, u32)>>,
}

impl LoginThrottle {
    const MAX_FAILS: u32 = 5;
    const WINDOW: Duration = Duration::from_secs(15 * 60);

    pub fn new() -> Self {
        Self::default()
    }

    /// 현재 잠금 상태인가(시도 거부 대상).
    pub fn is_locked(&self, key: &str) -> bool {
        let now = Instant::now();
        let map = self.inner.lock().unwrap();
        matches!(map.get(key), Some((start, count))
            if *count >= Self::MAX_FAILS && now.duration_since(*start) < Self::WINDOW)
    }

    /// 실패 1회 기록. 임계 도달 시 그 시점부터 잠금 창을 시작한다.
    pub fn note_failure(&self, key: &str) {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        let e = map.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(e.0) >= Self::WINDOW {
            *e = (now, 0); // 창 만료 → 리셋
        }
        e.1 += 1;
        if e.1 == Self::MAX_FAILS {
            e.0 = now; // 임계 도달 시점부터 15분 잠금
        }
    }

    /// 로그인 성공 시 해당 키 해제.
    pub fn reset(&self, key: &str) {
        self.inner.lock().unwrap().remove(key);
    }

    /// 잠금 창 지난 항목 제거 — 정리 워커가 호출
    pub fn cleanup(&self) {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        map.retain(|_, (start, _)| now.duration_since(*start) < Self::WINDOW);
    }
}

// ----- 보안 규칙 캐시 (D-085) -----
