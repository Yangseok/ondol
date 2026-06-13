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
pub fn earn_points(total: i64, ship_fee: i64, point_rate: i64) -> i64 {
    (total - ship_fee).max(0) * point_rate / 100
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
}

/// 상태 전이를 계획한다. earn은 [`earn_points`]로 계산한 적립 예정 포인트.
/// 규칙: 입금대기→결제완료 = 적립, →취소 = 재고 복원(+결제완료 이후였다면 적립 회수),
/// 취소는 종결 상태.
pub fn plan_transition(
    old: OrderStatus,
    new: OrderStatus,
    earn: i64,
) -> Result<TransitionEffect, TransitionError> {
    use OrderStatus::*;
    if old == Cancelled {
        return Err(TransitionError::Terminal);
    }
    if old == new {
        return Err(TransitionError::NoChange);
    }
    let mut effect = TransitionEffect { restore_stock: false, points_delta: 0 };
    if old == Pending && new == Paid {
        effect.points_delta = earn;
    }
    if new == Cancelled {
        effect.restore_stock = true;
        // 결제완료(이상) 후 취소면 적립분 회수, 입금대기 취소면 회수 없음
        if old != Pending {
            effect.points_delta = -earn;
        }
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
        let e = plan_transition(Pending, Paid, 100).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: false, points_delta: 100 });
    }

    #[test]
    fn cancel_from_pending_restores_stock_without_points() {
        let e = plan_transition(Pending, Cancelled, 100).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: true, points_delta: 0 });
    }

    #[test]
    fn cancel_after_paid_restores_stock_and_revokes_points() {
        let e = plan_transition(Paid, Cancelled, 100).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: true, points_delta: -100 });
    }

    #[test]
    fn cancelled_is_terminal() {
        assert_eq!(plan_transition(Cancelled, Paid, 100).unwrap_err(), TransitionError::Terminal);
    }

    #[test]
    fn same_status_is_no_change() {
        assert_eq!(plan_transition(Paid, Paid, 100).unwrap_err(), TransitionError::NoChange);
    }

    #[test]
    fn shipping_to_done_has_no_side_effects() {
        let e = plan_transition(Shipping, Done, 100).unwrap();
        assert_eq!(e, TransitionEffect { restore_stock: false, points_delta: 0 });
    }

    #[test]
    fn status_roundtrips() {
        for s in [Pending, Paid, Shipping, Done, Cancelled] {
            assert_eq!(OrderStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(OrderStatus::parse("bogus"), None);
    }
}
