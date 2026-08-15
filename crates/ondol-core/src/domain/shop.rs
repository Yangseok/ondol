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
    /// 금액 계산이 i64 범위를 넘었다 (D-153)
    AmountOverflow,
    /// 한 주문에 담을 수 있는 줄 수를 넘겼다 (D-250)
    TooManyLines,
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
    /// 단가 × 수량 — **넘치면 오류** (D-153).
    ///
    /// 예전에는 튜플 구조체를 직접 만들어 `Money::new` 의 검증을 우회했고 산술도 검사가
    /// 없었다. 값 객체를 둔 이유가 불변식 보장인데 정작 연산에서 그것이 빠져 있었다:
    /// 오버플로가 debug 에서는 패닉(500), release 에서는 **랩어라운드**(음수 총액)가 된다.
    pub fn times(self, qty: Quantity) -> Result<Money, OrderError> {
        self.0.checked_mul(qty.0).map(Money).ok_or(OrderError::AmountOverflow)
    }

    /// 금액 합산 — 넘치면 오류 (D-153).
    ///
    /// `impl Add` 로 두지 않는 이유: `a + b` 는 실패하지 않는 것처럼 읽히는데 실제로는
    /// 실패할 수 있다. 표준 `i64::checked_add` 와 같은 이름으로 의도를 드러낸다.
    pub fn checked_add(self, other: Money) -> Result<Money, OrderError> {
        self.0.checked_add(other.0).map(Money).ok_or(OrderError::AmountOverflow)
    }
}


/// 사람이 입력한 금액·수량 문자열 → 정수 (D-247).
///
/// 관리자 폼은 화면에 보이는 그대로 입력된다 — 목록이 `10,000` 으로 보이면(D-243 천 단위 구분)
/// 그대로 복사해 넣는다. 그런데 `"10,000".parse::<i64>()` 는 **실패**하고, 실패를 0으로
/// 뭉개면 상품이 조용히 0원이 된다. 그래서 관대하게 읽되, **읽을 수 없으면 `None` 을 돌려
/// 호출부가 거부할 수 있게** 한다 — 0으로 대신하지 않는다.
///
/// 허용: 앞뒤 공백, 천 단위 콤마/공백, 통화 기호(`원`·`₩`), 앞의 `+`.
/// 거부: 음수, 소수점, 그 밖의 문자 — 원 단위 정수만 다루는 도메인이다.
pub fn parse_amount(raw: &str) -> Option<i64> {
    let mut digits = String::with_capacity(raw.len());
    for c in raw.trim().trim_end_matches(['원', '₩']).trim().chars() {
        match c {
            '0'..='9' => digits.push(c),
            // 자릿수 구분자만 건너뛴다. 콤마가 어디에 찍혔는지까지는 따지지 않는다 —
            // `1,0,0` 을 거부해도 사용자가 얻는 것이 없다.
            ',' | ' ' | '_' => {}
            '+' if digits.is_empty() => {}
            _ => return None,
        }
    }
    if digits.is_empty() {
        return None;
    }
    digits.parse::<i64>().ok()
}

/// 주문 수량 — 1 이상 값 객체
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quantity(i64);

impl Quantity {
    /// 한 줄에 담을 수 있는 최대 수량 — 웹 장바구니가 쓰던 상한을 **도메인으로 올린다** (D-153).
    /// 외부 주문 API 는 하한(1)만 봐서 `qty: 9e18` 같은 값이 금액 계산까지 들어왔다.
    pub const MAX: i64 = 999;

    pub fn new(value: i64) -> Result<Self, OrderError> {
        if !(1..=Self::MAX).contains(&value) {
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
    pub fn subtotal(&self) -> Result<Money, OrderError> {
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

/// 한 주문에 담을 수 있는 최대 줄 수 (D-250).
///
/// 사람이 장바구니로 만들 수 있는 규모를 넉넉히 덮으면서, 자동화된 요청이 쿼리·계산을
/// 무한정 늘리지 못하게 하는 선이다.
pub const MAX_ORDER_LINES: usize = 100;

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
        // 줄 수 상한 (D-250) — 외부 주문 API 는 장바구니 UI 를 거치지 않으므로 items 를 무한정
        // 보낼 수 있었다. 품목마다 상품을 조회하던 시절엔 그대로 쿼리 수가 됐다.
        // `Quantity::MAX` 가 한 줄의 상한이듯, 줄 수의 상한도 도메인이 갖는다 — 웹·API 가 같은
        // 경로를 지나므로(D-035) 한 곳에서 막으면 둘 다 막힌다.
        if lines.len() > MAX_ORDER_LINES {
            return Err(OrderError::TooManyLines);
        }
        let mut subtotal = Money::zero();
        for l in &lines {
            subtotal = subtotal.checked_add(l.subtotal()?)?;
        }
        let ship_fee = shipping.fee_for(subtotal);
        let total = subtotal.checked_add(ship_fee)?;
        Ok(DraftOrder { lines, orderer, subtotal, ship_fee, total })
    }
}

#[cfg(test)]
mod tests {

    /// 외부 주문 API 는 장바구니 UI 를 거치지 않는다 — items 를 무한정 보낼 수 있었고,
    /// 품목마다 상품을 조회하던 시절엔 그대로 쿼리 수가 됐다 (D-250).
    #[test]
    fn an_order_cannot_carry_unbounded_lines() {
        let orderer = || {
            OrdererInfo::new("받는이", "010-0000-0000", "주소", "", "").expect("주문자")
        };
        let line = || CartLine {
            product_id: 1,
            option_id: None,
            product_name: "상품".into(),
            option_name: String::new(),
            unit_price: Money::new(1000).unwrap(),
            qty: Quantity::new(1).unwrap(),
        };
        let ship = ShippingPolicy { fee: Money::zero(), free_threshold: None };

        let ok = vec![line(); MAX_ORDER_LINES];
        assert!(DraftOrder::new(ok, orderer(), &ship).is_ok(), "상한까지는 통과한다");

        let too_many = vec![line(); MAX_ORDER_LINES + 1];
        assert_eq!(
            DraftOrder::new(too_many, orderer(), &ship).unwrap_err(),
            OrderError::TooManyLines
        );
    }

    /// 이 파서가 없던 시절, 관리자가 목록에 보이는 `10,000` 을 그대로 붙여넣으면
    /// `parse::<i64>()` 가 실패하고 `unwrap_or(0)` 이 **기존 가격을 0원으로 덮어썼다**.
    /// 저장은 성공한 것처럼 보였다. 그래서 규칙을 여기서 못박는다 (D-247).
    #[test]
    fn amount_reads_what_the_screen_shows() {
        assert_eq!(parse_amount("10000"), Some(10000));
        assert_eq!(parse_amount("10,000"), Some(10000));
        assert_eq!(parse_amount(" 1,234,567 "), Some(1234567));
        assert_eq!(parse_amount("10,000원"), Some(10000));
        assert_eq!(parse_amount("₩10,000"), None, "앞의 통화 기호는 아직 다루지 않는다");
        assert_eq!(parse_amount("10 000"), Some(10000));
        assert_eq!(parse_amount("+500"), Some(500));
        assert_eq!(parse_amount("0"), Some(0));
    }

    #[test]
    fn unreadable_amount_is_none_not_zero() {
        // 0 으로 대신하면 조용한 데이터 파괴가 된다 — 호출부가 거부할 수 있어야 한다.
        for bad in ["", "   ", "abc", "1.5", "-100", "1,0e3", "무료"] {
            assert_eq!(parse_amount(bad), None, "{bad:?} 는 읽을 수 없어야 한다");
        }
    }

    #[test]
    fn amount_overflow_is_rejected_rather_than_wrapped() {
        assert_eq!(parse_amount("9223372036854775808"), None, "i64 를 넘으면 None");
    }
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
    fn arithmetic_reports_overflow_instead_of_wrapping() {
        // 값 객체를 둔 이유가 불변식 보장인데, 예전에는 연산이 생성자를 우회해
        // debug 는 패닉·release 는 랩어라운드(음수 총액)였다 (D-153).
        let huge = won(i64::MAX);
        assert_eq!(huge.times(Quantity::new(2).unwrap()), Err(OrderError::AmountOverflow));
        assert_eq!(huge.checked_add(won(1)), Err(OrderError::AmountOverflow));
        // 정상 범위는 그대로.
        assert_eq!(won(1500).times(Quantity::new(3).unwrap()), Ok(won(4500)));
        assert_eq!(won(1500).checked_add(won(500)), Ok(won(2000)));
    }

    #[test]
    fn quantity_has_upper_bound() {
        // 외부 주문 API 는 하한만 봐서 9e18 같은 수량이 금액 계산까지 들어왔다 (D-153).
        assert_eq!(Quantity::new(0), Err(OrderError::InvalidQuantity));
        assert_eq!(Quantity::new(i64::MAX), Err(OrderError::InvalidQuantity));
        assert_eq!(Quantity::new(Quantity::MAX).map(|q| q.value()), Ok(Quantity::MAX));
    }

    #[test]
    fn line_subtotal_is_price_times_qty() {
        assert_eq!(line(1500, 3).subtotal(), Ok(won(4500)));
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
