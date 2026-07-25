//! 주문 생명주기 도메인 (D-036) — 상태 전이 규칙과 포인트/재고 효과(순수).
//! 입금확인 적립, 취소 시 재고 복원·적립 회수, 취소 종결성 같은 규칙을 단위 테스트로 못박는다.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderStatus {
    Pending,
    Paid,
    Shipping,
    Done,
    Cancelled,
}

impl OrderStatus {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(OrderStatus::Pending),
            "paid" => Some(OrderStatus::Paid),
            "shipping" => Some(OrderStatus::Shipping),
            "done" => Some(OrderStatus::Done),
            "cancelled" => Some(OrderStatus::Cancelled),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            OrderStatus::Pending => "pending",
            OrderStatus::Paid => "paid",
            OrderStatus::Shipping => "shipping",
            OrderStatus::Done => "done",
            OrderStatus::Cancelled => "cancelled",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            OrderStatus::Pending => "입금대기",
            OrderStatus::Paid => "결제완료",
            OrderStatus::Shipping => "배송중",
            OrderStatus::Done => "배송완료",
            OrderStatus::Cancelled => "취소",
        }
    }
}

/// 구매 적립 포인트 (배송비 제외 상품 금액의 적립률%, D-033)
///
/// 금액×적립률은 i64 를 넘길 수 있어 i128 로 중간 계산 후 포화시킨다 (D-138) —
/// 디버그 패닉·릴리스 랩어라운드(음수 적립)를 막는다.
pub fn earn_points(total: i64, ship_fee: i64, point_rate: i64) -> i64 {
    let base = (total - ship_fee).max(0) as i128;
    let earned = base * (point_rate.max(0) as i128) / 100;
    earned.clamp(0, i64::MAX as i128) as i64
}

/// 상태 전이가 일으키는 부수효과
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionEffect {
    pub restore_stock: bool,
    /// 주문자에게 적용할 포인트 변동(+적립 / -회수 / 0 없음)
    pub points_delta: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransitionError {
    /// 취소된 주문은 되살릴 수 없다
    Terminal,
    /// 같은 상태로의 전이(변화 없음)
    NoChange,
    /// 생명주기에 없는 전이 — 되감기(결제완료→입금대기 등)나 건너뛰기(입금대기→배송중) (D-138)
    Invalid,
}

/// 허용되는 전이인지 판정한다 (D-138).
///
/// 주문 생명주기는 **단방향**이다: 입금대기 → 결제완료 → 배송중 → 배송완료.
/// 취소는 종결 전 어느 지점에서든 가능하고, 취소된 주문은 되살릴 수 없다.
///
/// 되감기를 막는 이유는 편의가 아니라 정합성이다 — 되감기 전이는 부수효과가 없어
/// 기적립 포인트가 남는데, 다시 앞으로 보내면 또 적립돼 **무한 발행**이 된다.
/// 건너뛰기를 막는 이유는 적립 기회를 잃은 주문이 회수 대상과 어긋나기 때문이다.
fn is_allowed(old: OrderStatus, new: OrderStatus) -> bool {
    use OrderStatus::*;
    matches!(
        (old, new),
        (Pending, Paid) | (Paid, Shipping) | (Shipping, Done)
            // 취소는 종결(Cancelled) 이전 어느 상태에서든
            | (Pending | Paid | Shipping | Done, Cancelled)
    )
}

/// 상태 전이를 계획한다.
///
/// - `earn`: [`earn_points`]로 계산한 **적립 예정** 포인트(현재 설정 기준)
/// - `earned_already`: 이 주문에 **실제로 지급된** 누적 포인트(주문에 스냅샷된 값)
///
/// 회수는 `earn`(현재 설정으로 재계산한 값)이 아니라 `earned_already`(실지급분)를 따른다 —
/// 적립률이 바뀌어도 준 만큼만 회수하고, 준 적 없으면 회수하지 않는다 (D-138).
/// 호출자는 `points_delta`를 주문의 적립 스냅샷에도 누적 반영해야 한다.
pub fn plan_transition(
    old: OrderStatus,
    new: OrderStatus,
    earn: i64,
    earned_already: i64,
) -> Result<TransitionEffect, TransitionError> {
    use OrderStatus::*;
    if old == Cancelled {
        return Err(TransitionError::Terminal);
    }
    if old == new {
        return Err(TransitionError::NoChange);
    }
    if !is_allowed(old, new) {
        return Err(TransitionError::Invalid);
    }
    let mut effect = TransitionEffect { restore_stock: false, points_delta: 0 };
    if old == Pending && new == Paid {
        // 이미 지급된 적립이 있으면 추가 발행하지 않는다(멱등)
        effect.points_delta = if earned_already > 0 { 0 } else { earn };
    }
    if new == Cancelled {
        effect.restore_stock = true;
        // 실제 지급분만 회수 — 준 적 없으면 0 (잔액 음수 방지)
        effect.points_delta = -earned_already;
    }
    Ok(effect)
}

#[cfg(test)]
mod tests {
    use super::OrderStatus::*;
    use super::*;

    #[test]
    fn earn_is_rate_of_amount_excluding_shipping() {
        // 상품 10000 + 배송 2500, 적립률 1% → 100
        assert_eq!(earn_points(12500, 2500, 1), 100);
        assert_eq!(earn_points(2500, 2500, 1), 0, "상품금액 0이면 적립 0");
        assert_eq!(earn_points(10000, 0, 5), 500);
    }

    #[test]
    fn paid_accrues_points() {
        let e = plan_transition(Pending, Paid, 100, 0).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: false, points_delta: 100 });
    }

    #[test]
    fn cancel_from_pending_restores_stock_without_points() {
        let e = plan_transition(Pending, Cancelled, 100, 0).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: true, points_delta: 0 });
    }

    #[test]
    fn cancel_after_paid_restores_stock_and_revokes_points() {
        // 적립 100이 실제로 지급된 상태(earned_already=100)에서 취소 → 그만큼만 회수
        let e = plan_transition(Paid, Cancelled, 100, 100).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: true, points_delta: -100 });
    }

    #[test]
    fn cancelled_is_terminal() {
        assert_eq!(plan_transition(Cancelled, Paid, 100, 0).unwrap_err(), TransitionError::Terminal);
    }

    #[test]
    fn same_status_is_no_change() {
        assert_eq!(plan_transition(Paid, Paid, 100, 100).unwrap_err(), TransitionError::NoChange);
    }

    #[test]
    fn shipping_to_done_has_no_side_effects() {
        let e = plan_transition(Shipping, Done, 100, 100).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: false, points_delta: 0 });
    }

    // ── 되감기(rewind) 차단 — 이중 적립의 근원 ────────────────────────────────
    // 과거에는 `old == Cancelled` / `old == new` 두 가지만 막아 나머지 20개 전이가 전부
    // 허용됐다. 되감기 전이는 부수효과가 0이라 기적립분이 남고, 다시 결제완료로 올리면
    // 또 적립돼 **무한 발행**이 가능했다.

    #[test]
    fn rewind_transitions_are_rejected() {
        for (old, new) in [(Paid, Pending), (Shipping, Paid), (Done, Shipping), (Done, Pending)] {
            assert_eq!(
                plan_transition(old, new, 100, 100).unwrap_err(),
                TransitionError::Invalid,
                "되감기 {old:?}→{new:?} 는 허용되면 안 된다"
            );
        }
    }

    #[test]
    fn skipping_payment_is_rejected() {
        // 입금 없이 배송/완료로 건너뛰면 적립 기회를 잃고, 이후 취소 시 회수 대상이 어긋난다
        for (old, new) in [(Pending, Shipping), (Pending, Done), (Paid, Done)] {
            assert_eq!(
                plan_transition(old, new, 100, 0).unwrap_err(),
                TransitionError::Invalid,
                "건너뛰기 {old:?}→{new:?} 는 허용되면 안 된다"
            );
        }
    }

    #[test]
    fn rewind_then_repay_cannot_double_accrue() {
        // 되감기가 막혔으므로 재적립 경로 자체가 없다. 설령 같은 상태를 다시 지정해도 NoChange.
        assert_eq!(plan_transition(Paid, Pending, 100, 100).unwrap_err(), TransitionError::Invalid);
        assert_eq!(plan_transition(Paid, Paid, 100, 100).unwrap_err(), TransitionError::NoChange);
    }

    // ── 회수는 "실제 지급분"만 ────────────────────────────────────────────────
    // 과거에는 `old != Pending` 이면 무조건 -earn 을 회수해, 적립을 건너뛴 주문을 취소하면
    // 준 적 없는 포인트를 빼앗아 **잔액이 음수**가 될 수 있었다.

    #[test]
    fn cancel_revokes_only_what_was_actually_granted() {
        // 적립이 없었던 주문(earned_already=0)을 배송 단계에서 취소 → 회수 0
        let e = plan_transition(Shipping, Cancelled, 100, 0).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: true, points_delta: 0 });
    }

    #[test]
    fn cancel_uses_snapshot_not_current_rate() {
        // 적립 당시 400p 지급 → 이후 적립률이 내려가 earn 이 100으로 계산돼도 회수는 400
        let e = plan_transition(Paid, Cancelled, 100, 400).unwrap();
        assert_eq!(e.points_delta, -400, "회수는 적립 시점 스냅샷을 따른다");
    }

    #[test]
    fn accrual_is_idempotent_against_existing_snapshot() {
        // 이미 적립된 주문에 대해 적립 경로가 다시 계획돼도 추가 발행은 없다
        let e = plan_transition(Pending, Paid, 100, 100).unwrap();
        assert_eq!(e.points_delta, 0);
    }

    #[test]
    fn earn_points_saturates_instead_of_overflowing() {
        // 금액×적립률이 i64 를 넘겨도 패닉(디버그)·랩어라운드(릴리스) 대신 포화
        assert_eq!(earn_points(i64::MAX, 0, 100), i64::MAX);
        assert_eq!(earn_points(i64::MAX, 0, 0), 0);
    }

    #[test]
    fn status_roundtrips() {
        for s in [Pending, Paid, Shipping, Done, Cancelled] {
            assert_eq!(OrderStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(OrderStatus::parse("bogus"), None);
    }
}
