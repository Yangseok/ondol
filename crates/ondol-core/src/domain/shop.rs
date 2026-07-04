//! 상점(주문) 도메인 모델 (D-035) — 값 객체 + 애그리거트(주문 초안) + 불변식.
//! 순수 코드: DB/HTTP 의존 없음. 모든 규칙은 단위 테스트로 검증된다.

/// 도메인 규칙 위반
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrderError {
    /// 금액은 음수가 될 수 없다
    NegativeMoney,
    /// 수량은 1 이상이어야 한다
    InvalidQuantity,
    /// 주문자 필수 정보(이름/연락처/주소) 누락
    MissingOrdererInfo,
    /// 빈 장바구니로는 주문할 수 없다
    EmptyCart,
}

/// 금액(원) — 음수 불가 값 객체
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Money(i64);

impl Money {
    pub fn new(won: i64) -> Result<Self, OrderError> {
        if won < 0 {
            Err(OrderError::NegativeMoney)
        } else {
            Ok(Money(won))
        }
    }
    pub const fn zero() -> Self {
        Money(0)
    }
    pub fn won(self) -> i64 {
        self.0
    }
    pub fn times(self, qty: Quantity) -> Money {
        Money(self.0 * qty.0)
    }
}

/// 금액 합산 — 값 객체가 `a + b`로 읽히도록 표준 연산자 구현.
impl std::ops::Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        Money(self.0 + other.0)
    }
}


/// 주문 수량 — 1 이상 값 객체
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quantity(i64);

impl Quantity {
    pub fn new(value: i64) -> Result<Self, OrderError> {
        if value < 1 {
            Err(OrderError::InvalidQuantity)
        } else {
            Ok(Quantity(value))
        }
    }
    pub fn value(self) -> i64 {
        self.0
    }
}

/// 배송비 정책 — 순수 계산(설정값에서 구성).
pub struct ShippingPolicy {
    pub fee: Money,
    /// 이 금액 이상이면 무료배송 (None이면 무료 기준 없음)
    pub free_threshold: Option<Money>,
}

impl ShippingPolicy {
    /// 상품 합계(subtotal)에 대한 실제 배송비.
    /// 규칙: 기본 배송비가 0이면 항상 무료. 무료 기준 이상이면 무료. 그 외엔 기본 배송비.
    pub fn fee_for(&self, subtotal: Money) -> Money {
        if self.fee.won() <= 0 {
            return Money::zero();
        }
        match self.free_threshold {
            Some(t) if subtotal.won() >= t.won() => Money::zero(),
            _ => self.fee,
        }
    }
}

/// 장바구니 한 줄(주문 품목의 원천). 옵션 단가가 이미 반영된 unit_price를 받는다.
#[derive(Debug, Clone)]
pub struct CartLine {
    pub product_id: i64,
    pub option_id: Option<i64>,
    pub product_name: String,
    pub option_name: String,
    pub unit_price: Money,
    pub qty: Quantity,
}

impl CartLine {
    pub fn subtotal(&self) -> Money {
        self.unit_price.times(self.qty)
    }
}

/// 주문자 정보 — 생성 시 필수 항목을 검증하고 입금자명 기본값을 채운다.
#[derive(Debug, Clone)]
pub struct OrdererInfo {
    pub name: String,
    pub phone: String,
    pub address: String,
    pub memo: String,
    pub depositor: String,
}

impl OrdererInfo {
    /// 이름/연락처/주소는 필수. depositor가 비면 주문자명으로 채운다.
    pub fn new(
        name: &str,
        phone: &str,
        address: &str,
        memo: &str,
        depositor: &str,
    ) -> Result<Self, OrderError> {
        let name = name.trim();
        let phone = phone.trim();
        let address = address.trim();
        if name.is_empty() || phone.is_empty() || address.is_empty() {
            return Err(OrderError::MissingOrdererInfo);
        }
        let depositor = if depositor.trim().is_empty() {
            name.to_string()
        } else {
            depositor.trim().to_string()
        };
        Ok(OrdererInfo {
            name: name.to_string(),
            phone: phone.to_string(),
            address: address.to_string(),
            memo: memo.trim().to_string(),
            depositor,
        })
    }
}

/// 주문 초안(애그리거트) — 장바구니 + 배송정책으로부터 합계/배송비/총액을 계산한다.
/// 빈 장바구니 등 불변식을 생성 시점에 강제한다.
#[derive(Debug)]
pub struct DraftOrder {
    pub lines: Vec<CartLine>,
    pub orderer: OrdererInfo,
    pub subtotal: Money,
    pub ship_fee: Money,
    pub total: Money,
}

impl DraftOrder {
    pub fn new(
        lines: Vec<CartLine>,
        orderer: OrdererInfo,
        shipping: &ShippingPolicy,
    ) -> Result<Self, OrderError> {
        if lines.is_empty() {
            return Err(OrderError::EmptyCart);
        }
        let subtotal = lines
            .iter()
            .fold(Money::zero(), |acc, l| acc + l.subtotal());
        let ship_fee = shipping.fee_for(subtotal);
        let total = subtotal + ship_fee;
        Ok(DraftOrder { lines, orderer, subtotal, ship_fee, total })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qty(n: i64) -> Quantity {
        Quantity::new(n).unwrap()
    }
    fn won(n: i64) -> Money {
        Money::new(n).unwrap()
    }
    fn line(price: i64, q: i64) -> CartLine {
        CartLine {
            product_id: 1,
            option_id: None,
            product_name: "상품".into(),
            option_name: String::new(),
            unit_price: won(price),
            qty: qty(q),
        }
    }

    #[test]
    fn money_rejects_negative() {
        assert_eq!(Money::new(-1), Err(OrderError::NegativeMoney));
        assert_eq!(won(0).won(), 0);
    }

    #[test]
    fn quantity_must_be_positive() {
        assert_eq!(Quantity::new(0), Err(OrderError::InvalidQuantity));
        assert_eq!(Quantity::new(-3), Err(OrderError::InvalidQuantity));
        assert_eq!(qty(2).value(), 2);
    }

    #[test]
    fn line_subtotal_is_price_times_qty() {
        assert_eq!(line(1500, 3).subtotal(), won(4500));
    }

    #[test]
    fn shipping_free_when_fee_zero() {
        let p = ShippingPolicy { fee: won(0), free_threshold: Some(won(50000)) };
        assert_eq!(p.fee_for(won(1000)), won(0));
    }

    #[test]
    fn shipping_charged_below_threshold_free_at_or_above() {
        let p = ShippingPolicy { fee: won(3000), free_threshold: Some(won(50000)) };
        assert_eq!(p.fee_for(won(49999)), won(3000));
        assert_eq!(p.fee_for(won(50000)), won(0));
        assert_eq!(p.fee_for(won(60000)), won(0));
    }

    #[test]
    fn shipping_always_charged_without_threshold() {
        let p = ShippingPolicy { fee: won(3000), free_threshold: None };
        assert_eq!(p.fee_for(won(999999)), won(3000));
    }

    #[test]
    fn orderer_requires_core_fields_and_defaults_depositor() {
        assert_eq!(
            OrdererInfo::new("", "010", "주소", "", "").unwrap_err(),
            OrderError::MissingOrdererInfo
        );
        let o = OrdererInfo::new("홍길동", "010", "서울", "메모", "  ").unwrap();
        assert_eq!(o.depositor, "홍길동", "입금자명 미입력 시 주문자명으로 채움");
        let o2 = OrdererInfo::new("홍길동", "010", "서울", "", "김영수").unwrap();
        assert_eq!(o2.depositor, "김영수");
    }

    #[test]
    fn draft_rejects_empty_cart() {
        let o = OrdererInfo::new("홍", "010", "서울", "", "").unwrap();
        let p = ShippingPolicy { fee: won(0), free_threshold: None };
        assert_eq!(DraftOrder::new(vec![], o, &p).unwrap_err(), OrderError::EmptyCart);
    }

    #[test]
    fn draft_totals_include_shipping() {
        let o = OrdererInfo::new("홍", "010", "서울", "", "").unwrap();
        let p = ShippingPolicy { fee: won(3000), free_threshold: Some(won(50000)) };
        let draft = DraftOrder::new(vec![line(10000, 2), line(5000, 1)], o, &p).unwrap();
        assert_eq!(draft.subtotal, won(25000));
        assert_eq!(draft.ship_fee, won(3000), "5만원 미만이라 배송비 부과");
        assert_eq!(draft.total, won(28000));
    }

    #[test]
    fn draft_free_shipping_over_threshold() {
        let o = OrdererInfo::new("홍", "010", "서울", "", "").unwrap();
        let p = ShippingPolicy { fee: won(3000), free_threshold: Some(won(50000)) };
        let draft = DraftOrder::new(vec![line(60000, 1)], o, &p).unwrap();
        assert_eq!(draft.ship_fee, won(0));
        assert_eq!(draft.total, won(60000));
    }
}
