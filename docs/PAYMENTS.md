# 결제수단 추상화 선행 설계 (D-092) — **구현됨 (D-117, 2026-07-17)**

> D-033이 예고한 "PG 도입 시 결제수단 추상화부터 설계"의 실행 문서다.
> **D-117에서 이 문서대로 구현 완료**: 포트/레지스트리 `crates/ondol-core/src/payments.rs`,
> 결제 페이지·리턴 라우트 `handlers/pay.rs`, 관리자 설정 `/admin/payments`(활성 토글 + 키,
> 비밀 키는 D-071 암호화), 어댑터 = 무통장·**토스페이먼츠**(결제위젯 v2 confirm)·**포트원**(V2 조회).
> 설계 대비 달라진 점: ①키 보관을 .env(§5-5)가 아니라 **관리자 설정**으로(사용자 요구 —
> "관리자에서 PG 변경") ②`mark_paid 추출` 선행 리팩터는 D-036의 `ChangeOrderStatusService`가
> 이미 해소 ③웹훅 대신 **리다이렉트 리턴 + 서버-서버 confirm**(둘 다 서버 확정이라 §5-1 충족,
> 웹훅은 후속 선택지).
>
> **새 PG 추가 방법**: `payments.rs`에 `PaymentGateway` 구현체 1개 + `registry()` 등록 +
> `templates/shop/pay.html` SDK 분기 1개. 관리자 화면 키 입력란·체크아웃 선택지·리턴 라우트는
> `key_fields()`/`order_no_param()` 메타데이터로 자동 유도된다.
> 검증: `tests/payments.rs`(모의 게이트웨이 PAY_MOCK=1 — 금액 대조·tx_id 멱등·비활성 수단 거부).

## 1. 현재 흐름 (무통장, D-032/D-033)

```
checkout 폼 → PlaceOrderService.place()          ← DDD 유스케이스 (D-035)
  └ SqlxShopRepository: 재고 차감 + 주문 기록(status='pending') + 장바구니 비움 (한 트랜잭션)
→ 완료 화면(입금 계좌 안내, depositor_name)
→ [관리자] 주문 목록 ▸ 입금확인 → status='paid' + 포인트 적립(배송비 제외) + 알림
```

정리하면 "결제"는 두 지점에 있다: **주문 직후(수단별 안내/이동)** 와 **paid 전환(입금 확인)**.
추상화는 이 두 지점만 포트로 만들면 된다 — 재고/주문 생성 로직은 수단과 무관하게 현행 유지.

## 2. 포트 설계 (PSA — Mailer/FileStore와 동형)

```rust
/// 주문 직후 결제 개시 결과
pub enum PaymentInit {
    /// 무통장: 입금대기 상태로 두고 계좌 안내 화면으로 (현행 동작)
    PendingDeposit,
    /// PG: 결제창으로 리다이렉트 (URL은 게이트웨이가 생성)
    RedirectToGateway { url: String },
}

/// 콜백/웹훅 검증 결과 — 반드시 서버-서버 조회로 확정된 값이어야 한다
pub struct PaymentConfirm {
    pub order_id: i64,
    pub amount: i64,     // PG가 확정한 금액 (주문 total과 대조)
    pub tx_id: String,   // 게이트웨이 거래 id (멱등 키)
}

pub trait PaymentGateway: Send + Sync {
    fn id(&self) -> &'static str;              // "bank" | "nicepay" | "iamport" | ...
    fn display_name(&self) -> &str;            // 체크아웃 선택지 표시명
    /// 주문 생성 직후 호출 — 결제창 URL 생성 또는 입금대기 확정
    fn init<'a>(&'a self, order: &'a PlacedOrder) -> PayFuture<'a, PaymentInit>;
    /// PG 콜백/웹훅 처리 — 서명 검증 + 거래 조회 후 확정 결과 반환
    fn confirm<'a>(&'a self, payload: &'a ConfirmPayload) -> PayFuture<'a, PaymentConfirm>;
}
```

- dyn 호환은 박싱 future(`PayFuture`) — `Mailer`(D-034)와 같은 방식, async-trait 무의존.
- `BankTransferGateway`가 첫 구현체(현행 동작 그대로), PG 어댑터가 두 번째.
- 등록: `AppState.payments: Vec<Arc<dyn PaymentGateway>>` — 기동 시 키 있는 게이트웨이만 조립
  (소셜 로그인 D-087의 "미설정 제공자 미노출"과 동일).

## 3. 스키마 변경 (구현 시)

- `shop_orders.payment_method TEXT NOT NULL DEFAULT 'bank'` — 수단 스냅샷 (D-033 스냅샷 원칙).
- `shop_payments` (id, order_id FK, gateway, tx_id UNIQUE, amount, status, raw JSONB, created_at)
  — PG 거래 시도/승인 이력. `tx_id UNIQUE`가 웹훅 중복 수신의 멱등 키.

## 4. 흐름 변경 (구현 시)

```
checkout: 수단 선택(활성 수단 1개면 UI 미노출) → place() → gateway.init(order)
  ├ PendingDeposit        → 현행 완료 화면
  └ RedirectToGateway{url} → PG 결제창 → return URL(사용자) + 웹훅(서버)
                              → gateway.confirm(payload)  ← 서명 검증 + 거래 조회
                              → mark_paid 유스케이스       ← 관리자 입금확인과 같은 단일 경로
```

- **mark_paid 유스케이스 추출**이 유일한 선행 리팩터: 현재 관리자 입금확인 핸들러에 있는
  "paid 전환 + 포인트 적립 + 알림"을 `application/`으로 옮겨 관리자·웹훅 두 경로가 공유한다.

## 5. 보안 원칙 (구현 시 체크리스트)

1. **금액은 클라이언트를 믿지 않는다** — return URL 파라미터가 아니라 PG 서버 조회/웹훅으로 확정,
   `PaymentConfirm.amount == 주문 total` 대조 실패 시 paid 전환 금지 + 관리자 알림.
2. **웹훅 서명 검증** — HMAC 검증은 `api/webhooks`(D-057)의 기존 인프라 패턴 재사용.
3. **멱등** — paid 전환은 `UPDATE ... WHERE status='pending'` 조건부(D-033 취소 경합 패턴)
   + `shop_payments.tx_id UNIQUE`로 중복 웹훅 무해화.
4. **아웃바운드는 공유 클라이언트** — `state.http`(리다이렉트 추종 금지, D-090)로 PG API 호출.
5. **키는 .env** (`PG_*`, D-026) / **수단 활성화는 관리자**(site_settings) — 캡차(D-091)와 동일한
   "키=env, 정책=관리자" 분리.

## 6. 구현 트리거

- 가맹점 키(나이스페이/아임포트/토스 등) 확보 시 이 문서 순서대로: 포트+bank 구현체 →
  mark_paid 추출 → 스키마 → PG 어댑터 1종 → 체크아웃 수단 선택 UI.
- 착수 시 D-번호를 새로 발행하고 이 문서 상단에 구현 상태를 기록한다.
