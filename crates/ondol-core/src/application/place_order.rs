//! 유스케이스: 주문하기 (D-035).
//!
//! 표현 층(checkout 핸들러)은 이 서비스를 호출만 한다. 영속화는 [`ShopRepository`] 포트
//! 뒤에 숨고, 합성 시점에 sqlx 구현체가 주입된다. 도메인 규칙(빈 장바구니/배송비/총액)은
//! [`crate::domain::shop`]가 책임진다.

use std::future::Future;

use crate::domain::shop::{DraftOrder, OrdererInfo, OrderError, ShippingPolicy};

/// 영속 계층이 돌려주는 주문 처리 결과
pub enum Placement {
    /// 주문 생성됨(주문 id)
    Placed(i64),
    /// 재고 부족 — 트랜잭션 롤백됨. **어느 품목인지** 함께 돌려준다 (D-153):
    /// 5줄짜리 장바구니에서 1줄만 부족해도 예전에는 전부 지우며 찾아야 했다.
    OutOfStock(String),
    /// 주문할 수 없는 품목이 섞여 있음 — 트랜잭션 롤백됨 (D-138).
    /// 판매중지된 상품이거나, 옵션이 생긴 상품을 옵션 없이 담아둔 경우.
    Unavailable,
}

/// 유스케이스 실패(인프라 오류가 아닌, 사용자에게 안내할 도메인 결과)
#[derive(Debug, PartialEq, Eq)]
pub enum PlaceFailure {
    EmptyCart,
    /// 재고가 부족한 **품목명** (D-153)
    OutOfStock(String),
    /// 판매중지·옵션 불일치 등으로 주문할 수 없는 품목 (D-138)
    Unavailable,
    /// 합계가 표현 가능한 범위를 넘었다 (D-153) — 사용자가 수량을 줄이면 해결된다.
    AmountTooLarge,
    /// 한 주문의 줄 수 상한을 넘었다 (D-250) — 품목을 나눠 주문하면 해결된다.
    TooManyLines,
}

/// 주문 영속 포트 (도메인이 정의하고 인프라가 구현). Send 보장(axum 핸들러 호환).
pub trait ShopRepository {
    /// 장바구니를 도메인 장바구니 줄로 적재한다(옵션 단가/이름 반영).
    fn cart_lines(
        &self,
        owner: &str,
    ) -> impl Future<Output = anyhow::Result<Vec<crate::domain::shop::CartLine>>> + Send;

    /// 트랜잭션 안에서 재고 차감 → 주문/품목 기록 → 장바구니 비움을 원자적으로 수행.
    /// 재고가 모자라면 롤백하고 [`Placement::OutOfStock`].
    fn place_order(
        &self,
        owner: &str,
        draft: &DraftOrder,
    ) -> impl Future<Output = anyhow::Result<Placement>> + Send;

    /// 장바구니 없이 품목을 직접 받은 주문(외부 API, D-057)을 같은 트랜잭션 규칙으로 기록.
    /// [`Self::place_order`]와 동일하되 장바구니 비움만 없다.
    fn place_order_items(
        &self,
        user_id: i64,
        draft: &DraftOrder,
    ) -> impl Future<Output = anyhow::Result<Placement>> + Send;
}

/// 주문하기 유스케이스. 리포지토리와 배송정책을 주입받는다.
pub struct PlaceOrderService<R> {
    repo: R,
    shipping: ShippingPolicy,
}

impl<R: ShopRepository> PlaceOrderService<R> {
    pub fn new(repo: R, shipping: ShippingPolicy) -> Self {
        Self { repo, shipping }
    }

    /// 주문을 시도한다. 인프라 오류는 `Err`(→500)로 전파하고, 사용자 안내가 필요한
    /// 도메인 결과(빈 장바구니/재고부족)는 `Ok(Err(PlaceFailure))`로 돌려준다.
    pub async fn place(
        &self,
        owner: &str,
        orderer: OrdererInfo,
    ) -> anyhow::Result<Result<i64, PlaceFailure>> {
        let lines = self.repo.cart_lines(owner).await?;
        let draft = match DraftOrder::new(lines, orderer, &self.shipping) {
            Ok(d) => d,
            Err(OrderError::EmptyCart) => return Ok(Err(PlaceFailure::EmptyCart)),
            // 금액 폭주는 사용자가 수량을 줄이면 풀리는 상황 — 500이 아니라 안내로 (D-153)
            Err(OrderError::AmountOverflow) => return Ok(Err(PlaceFailure::AmountTooLarge)),
            // 줄 수 상한도 사용자가 나눠 주문하면 풀리는 상황이다 (D-250)
            Err(OrderError::TooManyLines) => return Ok(Err(PlaceFailure::TooManyLines)),
            // CartLine은 적재 시 이미 검증되므로 그 밖의 도메인 오류는 발생하지 않는다
            Err(e) => return Err(anyhow::anyhow!("예상치 못한 도메인 오류: {e:?}")),
        };
        match self.repo.place_order(owner, &draft).await? {
            Placement::Placed(id) => Ok(Ok(id)),
            Placement::OutOfStock(item) => Ok(Err(PlaceFailure::OutOfStock(item))),
            Placement::Unavailable => Ok(Err(PlaceFailure::Unavailable)),
        }
    }

    /// 장바구니를 거치지 않고 품목 줄을 직접 받은 주문(외부 API, D-057).
    /// 배송비/총액 계산과 재고·기록 트랜잭션은 [`Self::place`]와 같은 규칙을 쓴다 —
    /// 웹과 API의 주문 정책이 갈라지지 않게 하는 단일 진입점.
    pub async fn place_lines(
        &self,
        user_id: i64,
        lines: Vec<crate::domain::shop::CartLine>,
        orderer: OrdererInfo,
    ) -> anyhow::Result<Result<i64, PlaceFailure>> {
        let draft = match DraftOrder::new(lines, orderer, &self.shipping) {
            Ok(d) => d,
            Err(OrderError::EmptyCart) => return Ok(Err(PlaceFailure::EmptyCart)),
            Err(OrderError::AmountOverflow) => return Ok(Err(PlaceFailure::AmountTooLarge)), // D-153
            Err(OrderError::TooManyLines) => return Ok(Err(PlaceFailure::TooManyLines)), // D-250
            Err(e) => return Err(anyhow::anyhow!("예상치 못한 도메인 오류: {e:?}")),
        };
        match self.repo.place_order_items(user_id, &draft).await? {
            Placement::Placed(id) => Ok(Ok(id)),
            Placement::OutOfStock(item) => Ok(Err(PlaceFailure::OutOfStock(item))),
            Placement::Unavailable => Ok(Err(PlaceFailure::Unavailable)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::shop::{CartLine, Money, Quantity};
    use std::sync::Mutex;

    /// DB 없이 유스케이스를 검증하기 위한 인메모리 가짜 리포지토리(TDD 테스트 더블).
    struct FakeRepo {
        lines: Vec<CartLine>,
        out_of_stock: bool,
        placed_with_total: Mutex<Option<i64>>,
    }
    impl FakeRepo {
        fn with(lines: Vec<CartLine>) -> Self {
            Self { lines, out_of_stock: false, placed_with_total: Mutex::new(None) }
        }
        fn empty() -> Self {
            Self::with(vec![])
        }
        fn out_of_stock() -> Self {
            Self { lines: vec![sample_line()], out_of_stock: true, placed_with_total: Mutex::new(None) }
        }
    }
    impl ShopRepository for FakeRepo {
        async fn cart_lines(&self, _owner: &str) -> anyhow::Result<Vec<CartLine>> {
            Ok(self.lines.clone())
        }
        async fn place_order(&self, _owner: &str, draft: &DraftOrder) -> anyhow::Result<Placement> {
            if self.out_of_stock {
                return Ok(Placement::OutOfStock("품절상품".into()));
            }
            *self.placed_with_total.lock().unwrap() = Some(draft.total.won());
            Ok(Placement::Placed(42))
        }
        async fn place_order_items(&self, _user_id: i64, draft: &DraftOrder) -> anyhow::Result<Placement> {
            self.place_order("u:0", draft).await
        }
    }

    fn sample_line() -> CartLine {
        CartLine {
            product_id: 1,
            option_id: None,
            product_name: "상품".into(),
            option_name: String::new(),
            unit_price: Money::new(10000).unwrap(),
            qty: Quantity::new(2).unwrap(),
        }
    }
    fn orderer() -> OrdererInfo {
        OrdererInfo::new("홍길동", "010-0000-0000", "서울", "", "").unwrap()
    }
    fn free_shipping() -> ShippingPolicy {
        ShippingPolicy { fee: Money::zero(), free_threshold: None }
    }

    #[tokio::test]
    async fn places_order_and_computes_total() {
        let repo = FakeRepo::with(vec![sample_line()]);
        let svc = PlaceOrderService::new(repo, free_shipping());
        let result = svc.place("u:1", orderer()).await.unwrap();
        assert_eq!(result, Ok(42), "주문 id 반환");
    }

    /// 영속 계층에 넘어간 **총액**을 확인한다 (D-143).
    ///
    /// 예전에는 이 테스트에 단언이 하나도 없었다 — `FakeRepo` 가 `placed_with_total` 에
    /// 기록해두는데 아무도 읽지 않아서, 금액 계산이 어떻게 틀어져도 통과했다.
    /// 이름만 보면 금액 회귀를 막아줄 것 같은데 실제로는 "패닉만 안 나면 성공"이었다.
    #[tokio::test]
    async fn total_passed_to_repository_includes_shipping() {
        let repo = FakeRepo::with(vec![sample_line()]); // 10000 × 2 = 20000
        let svc = PlaceOrderService::new(
            repo,
            ShippingPolicy { fee: Money::new(3000).unwrap(), free_threshold: Some(Money::new(50000).unwrap()) },
        );
        svc.place("u:1", orderer()).await.unwrap().expect("주문 성공");
        let total = *svc.repo.placed_with_total.lock().unwrap();
        assert_eq!(total, Some(23_000), "상품 20000 + 배송 3000 이 그대로 넘어가야 한다");
    }

    /// 무료배송 기준을 넘기면 배송비가 빠진다 — 경계값이 총액에 반영되는지 함께 못박는다.
    #[tokio::test]
    async fn total_drops_shipping_when_free_threshold_is_met() {
        // 10000 × 6 = 60000 ≥ 기준 50000 → 배송비 0
        let mut line = sample_line();
        line.qty = Quantity::new(6).unwrap();
        let svc = PlaceOrderService::new(
            FakeRepo::with(vec![line]),
            ShippingPolicy { fee: Money::new(3000).unwrap(), free_threshold: Some(Money::new(50000).unwrap()) },
        );
        svc.place("u:1", orderer()).await.unwrap().expect("주문 성공");
        let total = *svc.repo.placed_with_total.lock().unwrap();
        assert_eq!(total, Some(60_000), "무료배송 기준 충족 시 배송비가 붙으면 안 된다");
    }

    #[tokio::test]
    async fn empty_cart_is_reported_not_persisted() {
        let svc = PlaceOrderService::new(FakeRepo::empty(), free_shipping());
        let result = svc.place("u:1", orderer()).await.unwrap();
        assert_eq!(result, Err(PlaceFailure::EmptyCart));
    }

    #[tokio::test]
    async fn out_of_stock_reports_which_item() {
        // 어느 품목이 부족한지 그대로 전달돼야 한다 (D-153) — 뭉뚱그리면 사용자가
        // 장바구니를 하나씩 지우며 범인을 찾아야 한다.
        let svc = PlaceOrderService::new(FakeRepo::out_of_stock(), free_shipping());
        let result = svc.place("u:1", orderer()).await.unwrap();
        assert_eq!(result, Err(PlaceFailure::OutOfStock("품절상품".into())));
    }
}
