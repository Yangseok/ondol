//! 로그인 무차별 대입 완화의 판정 규칙 (D-059 → D-179 공유화) — 순수.
//!
//! 카운터를 어디에 두든(인메모리·PG) **판정은 하나**여야 한다. 저장소를 바꿨더니 잠기는 조건이
//! 달라지는 일이 없도록 규칙을 여기 모은다.

/// 잠금까지의 실패 횟수.
pub const MAX_FAILS: i32 = 5;

/// 잠금 창(초) — 임계에 도달한 시점부터 이 시간 동안 시도를 거부한다.
pub const WINDOW_SECS: i64 = 15 * 60;

/// 지금 잠금 상태인가 (순수).
///
/// 키는 `(IP, 아이디)` 쌍이다 — 아이디 하나로 좁히면 **남의 계정을 잠글 수 있는 DoS** 가 되고,
/// IP 하나로 좁히면 공유 IP 뒤의 무고한 사용자가 함께 잠긴다.
pub fn locked(fails: i32, window_start_unix: i64, now_unix: i64) -> bool {
    fails >= MAX_FAILS && now_unix.saturating_sub(window_start_unix) < WINDOW_SECS
}

/// 실패를 하나 더했을 때의 다음 상태 (순수) — 저장소는 이 결과를 그대로 쓰면 된다.
///
/// 창이 지났으면 **누적을 버리고 1부터** 센다. 안 그러면 며칠에 걸쳐 드문드문 실패한 정상
/// 사용자가 어느 날 갑자기 잠긴다. 임계에 도달하는 순간부터 창을 다시 시작해, 잠금이
/// "임계 도달 시점 기준 15분"이 되게 한다.
pub fn next_state(fails: i32, window_start_unix: i64, now_unix: i64) -> (i32, i64) {
    if now_unix.saturating_sub(window_start_unix) >= WINDOW_SECS {
        return (1, now_unix);
    }
    let next = fails + 1;
    let start = if next == MAX_FAILS { now_unix } else { window_start_unix };
    (next, start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_only_at_the_threshold_and_only_inside_the_window() {
        assert!(!locked(MAX_FAILS - 1, 1_000, 1_000), "임계 미만은 잠기지 않는다");
        assert!(locked(MAX_FAILS, 1_000, 1_000), "임계 도달 즉시 잠긴다");
        assert!(locked(MAX_FAILS, 1_000, 1_000 + WINDOW_SECS - 1), "창 안에서는 계속");
        assert!(!locked(MAX_FAILS, 1_000, 1_000 + WINDOW_SECS), "창이 지나면 풀린다");
    }

    #[test]
    fn stale_failures_do_not_accumulate_across_windows() {
        // 창이 지난 뒤의 실패는 **1부터** 다시 센다 — 드문드문 실패한 정상 사용자가
        // 어느 날 갑자기 잠기면 안 된다.
        let (fails, start) = next_state(MAX_FAILS - 1, 1_000, 1_000 + WINDOW_SECS);
        assert_eq!(fails, 1);
        assert_eq!(start, 1_000 + WINDOW_SECS);
        assert!(!locked(fails, start, 1_000 + WINDOW_SECS));
    }

    #[test]
    fn window_restarts_at_the_moment_of_lockout() {
        // 4회까지는 창이 유지되고, 5회째에 그 시점부터 15분이 시작된다.
        let (f4, s4) = next_state(3, 1_000, 1_500);
        assert_eq!((f4, s4), (4, 1_000), "임계 전에는 창을 건드리지 않는다");
        let (f5, s5) = next_state(4, 1_000, 1_500);
        assert_eq!((f5, s5), (MAX_FAILS, 1_500), "임계 도달 시점부터 잠금 창");
        assert!(locked(f5, s5, 1_500 + WINDOW_SECS - 1));
        assert!(!locked(f5, s5, 1_500 + WINDOW_SECS));
    }

    #[test]
    fn clock_going_backwards_does_not_unlock() {
        // 시계가 뒤로 가도(now < window_start) 음수 경과로 잠금이 풀리면 안 된다.
        assert!(locked(MAX_FAILS, 2_000, 1_000));
    }
}
