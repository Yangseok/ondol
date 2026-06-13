//! 포인트 도메인 (D-036) — 포인트 변동을 표현하는 값 객체.
//! 적립은 양수, 회수는 음수. 0은 변동 없음(no-op). 전 컨텍스트(글/댓글/상점/회원)가 공유한다.

/// 포인트 변동량 (부호 있음 — 적립 +, 회수 −)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Points(i64);

impl Points {
    pub fn new(amount: i64) -> Self {
        Points(amount)
    }
    pub fn amount(self) -> i64 {
        self.0
    }
    /// 변동이 없는가 (저장/이력 기록을 건너뛰는 기준)
    pub fn is_zero(self) -> bool {
        self.0 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_is_noop() {
        assert!(Points::new(0).is_zero());
        assert!(!Points::new(10).is_zero());
        assert!(!Points::new(-10).is_zero());
    }

    #[test]
    fn carries_signed_amount() {
        assert_eq!(Points::new(1000).amount(), 1000);
        assert_eq!(Points::new(-50).amount(), -50);
    }
}
