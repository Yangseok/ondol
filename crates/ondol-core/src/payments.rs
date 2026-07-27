//! PG 결제 게이트웨이 추상화 (PSA — Mailer/FileStore 와 동형, D-092 설계의 구현, D-117).
//!
//! ## 구조
//! - [`PaymentGateway`] 트레이트: 결제 페이지 초기화(`init`) + 서버-서버 확정(`confirm`).
//! - [`core_registry()`]: 코어가 기본 제공하는 게이트웨이(무통장·토스·포트원).
//!   **파생 사이트는 `SiteHooks::payment_gateways()` 로 자기 PG 를 더한다 — 코어 수정 불요**
//!   (D-164). 관리자 설정 화면의 키 입력란·체크아웃 선택지·리턴 라우트는 `key_fields()`
//!   메타데이터에서 자동 유도되므로, 구현체 1개만 있으면 나머지는 따라온다.
//! - 활성/키는 **관리자 설정**(site_settings, 사용자 요구): `pay_enabled` CSV +
//!   `pay_<gw>_<field>`(비밀 필드는 D-071 crypto 로 at-rest 암호화).
//!
//! ## 보안 (PAYMENTS.md §5)
//! - 금액·상태 확정은 항상 `confirm()`의 **PG 서버 조회** 결과로 — 리다이렉트 파라미터는
//!   조회 식별자로만 쓴다. 판정은 [`crate::domain::payment::validate_confirm`].
//! - 아웃바운드는 공유 클라이언트(`state.http`, 리다이렉트 추종 금지 — D-090).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;

pub type PayFuture<'a, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'a>>;

/// 관리자 설정 화면에 노출할 키 필드 메타데이터 (확장 지점 — 화면이 자동 생성된다).
pub struct KeyField {
    /// site_settings 키 접미(`pay_<gateway>_<name>`). 예: "secret_key"
    pub name: &'static str,
    /// 라벨은 PG 공식 용어 그대로(고유명사) — i18n 대상 아님
    pub label: &'static str,
    /// true 면 D-071 crypto 로 암호화 저장 + 화면에는 설정 여부만 표시
    pub secret: bool,
}

/// 주문 결제 문맥 — 게이트웨이가 결제 페이지/확정에 필요한 최소 정보.
pub struct PayContext {
    pub order_id: i64,
    /// PG 주문 식별자(merchant uid)로 쓰는 주문번호 — `YYYYMMDD-XXXXXX` (영숫자+대시)
    pub order_no: String,
    /// 주문 총액(배송비 포함) — PG 승인 금액과 대조된다
    pub total: i64,
    pub orderer_name: String,
    pub site_url: String,
}

/// 결제 페이지 초기화 결과.
pub enum PaymentInit {
    /// 무통장: 결제창 없이 입금대기 완료 화면으로 (현행 D-032 동작)
    PendingDeposit,
    /// 클라이언트 SDK 결제창: pay.html 이 `sdk_url` 스크립트를 싣고 게이트웨이별 분기로 띄운다.
    /// `params` 는 템플릿에 그대로 주입되는 공개 파라미터(클라이언트 키 등 — 비밀키 금지).
    ClientSdk { sdk_url: &'static str, params: serde_json::Value },
}

/// 서버-서버 조회로 확정된 승인 — 반드시 PG API 응답에서 만들어야 한다.
pub struct PaymentConfirm {
    /// 게이트웨이 거래 id — `shop_payments.tx_id UNIQUE` 멱등 키
    pub tx_id: String,
    /// PG가 확정한 승인 금액
    pub amount: i64,
    /// 감사용 원문(민감정보 제거 불필요 — 카드번호 등은 PG가 마스킹해 반환)
    pub raw: serde_json::Value,
}

/// 결제 취소(환불) 결과 — PG 서버 응답에서만 만들어야 한다 (D-139).
pub struct PaymentCancel {
    /// 취소 거래 id. `shop_payments.tx_id UNIQUE` 에 들어가므로 승인 거래와 달라야 한다.
    pub tx_id: String,
    /// PG 가 확정한 환불 금액
    pub amount: i64,
    pub raw: serde_json::Value,
}

pub trait PaymentGateway: Send + Sync {
    /// 수단 id — site_settings 키·주문 스냅샷(payment_method)·라우트 경로에 쓰인다
    fn id(&self) -> &'static str;
    /// 체크아웃/관리자 표시명 (브랜드 고유명사)
    fn label(&self) -> &'static str;
    /// 관리자 설정 화면 키 필드 (빈 배열 = 키 불요)
    fn key_fields(&self) -> &'static [KeyField];
    /// 필수 키가 채워져 "활성화 가능"한지 (bank 처럼 키가 없으면 항상 true)
    fn ready(&self, keys: &HashMap<String, String>) -> bool;
    /// 주문 직후 결제 페이지 초기화 (동기 — 파라미터 조립만, 네트워크 없음)
    fn init(&self, keys: &HashMap<String, String>, ctx: &PayContext) -> anyhow::Result<PaymentInit>;
    /// 리턴 쿼리에서 주문번호(merchant uid)를 담는 파라미터명 — 리턴 라우트가 주문을 찾는 키
    fn order_no_param(&self) -> &'static str {
        "order_no"
    }
    /// 승인 취소(환불)를 지원하는가 (D-139).
    ///
    /// 기본 false — 무통장처럼 PG 취소가 없는 수단과, 아직 구현하지 않은 파생 사이트의
    /// 커스텀 게이트웨이가 그대로 동작하도록 한다 (공개 API 추가 규약, D-081).
    /// false 인 수단으로 결제된 주문은 **자동 취소되지 않고 운영자 안내로 빠진다** —
    /// 돈이 PG 에 남은 채 주문만 취소되는 것을 막기 위해서다.
    fn supports_cancel(&self) -> bool {
        false
    }

    /// 승인된 거래를 취소(환불)한다 (D-139). `supports_cancel()` 이 true 인 구현만 재정의한다.
    fn cancel<'a>(
        &'a self,
        _http: &'a reqwest::Client,
        _keys: &'a HashMap<String, String>,
        _tx_id: &'a str,
        _amount: i64,
        _reason: &'a str,
    ) -> PayFuture<'a, PaymentCancel> {
        Box::pin(async { anyhow::bail!("이 결제수단은 취소를 지원하지 않습니다") })
    }

    /// 리턴 파라미터로 PG 서버 조회 → 확정 결과. 서명/상태 검증은 여기서 끝낸다.
    fn confirm<'a>(
        &'a self,
        http: &'a reqwest::Client,
        keys: &'a HashMap<String, String>,
        ctx: &'a PayContext,
        params: &'a HashMap<String, String>,
    ) -> PayFuture<'a, PaymentConfirm>;
}

/// 코어가 아는 전체 게이트웨이 (순서 = 체크아웃 표시 순서).
/// `mock` 은 통합 테스트 전용 — `PAY_MOCK=1` 환경에서만 등록되고 관리자 화면에는 나오지 않는다.
/// 코어가 기본 제공하는 게이트웨이 (D-164).
///
/// **여기 없는 PG 는 파생 사이트가 `SiteHooks::payment_gateways()` 로 더한다** — 코어를
/// 수정할 필요가 없다. 예전에는 이 목록이 유일해서 새 PG 를 붙이려면 코어 파일 3곳을
/// 고쳐야 했고(D-030 "코어 수정 금지"와 충돌), 결국 fork 로 이어졌다.
///
/// 조립은 컴포지션 루트에서 1회 — 요청 경로에서 env 를 읽지 않는다(D-090).
pub fn core_registry(config: &crate::config::Config) -> Vec<Box<dyn PaymentGateway>> {
    let mut v: Vec<Box<dyn PaymentGateway>> =
        vec![Box::new(BankTransfer), Box::new(TossPayments), Box::new(PortOne)];
    if config.pay_mock {
        v.push(Box::new(MockGateway));
    }
    v
}

// ───────────────────────── 관리자 설정 로딩 ─────────────────────────

/// 활성 수단 id 목록 (site_settings `pay_enabled` CSV, 기본 "bank").
pub async fn enabled_ids(state: &crate::AppState) -> crate::error::Result<Vec<String>> {
    let csv = crate::handlers::setting_value(state, "pay_enabled", "bank").await?;
    Ok(csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

/// 게이트웨이의 관리자 저장 키를 읽는다 — 비밀 필드는 `pay_<gw>_<name>_enc` 를 복호화(D-071).
pub async fn gateway_keys(
    state: &crate::AppState,
    gw: &dyn PaymentGateway,
) -> crate::error::Result<HashMap<String, String>> {
    let mut keys = HashMap::new();
    for f in gw.key_fields() {
        let v = if f.secret {
            let enc =
                crate::handlers::setting_value(state, &format!("pay_{}_{}_enc", gw.id(), f.name), "")
                    .await?;
            if enc.is_empty() {
                String::new()
            } else {
                crate::crypto::decrypt(&state.config.app_secret, &enc).unwrap_or_default()
            }
        } else {
            crate::handlers::setting_value(state, &format!("pay_{}_{}", gw.id(), f.name), "").await?
        };
        keys.insert(f.name.to_string(), v);
    }
    Ok(keys)
}

/// 체크아웃/결제에 실제로 노출할 게이트웨이: 관리자 활성(enabled) ∩ 키 완비(ready).
pub async fn active_gateways(
    state: &crate::AppState,
) -> crate::error::Result<Vec<(&dyn PaymentGateway, HashMap<String, String>)>> {
    let enabled = enabled_ids(state).await?;
    let mut out = Vec::new();
    // 레지스트리는 기동 시 조립돼 `AppState` 에 산다 (D-164) — 여기서 만들지 않는다.
    for gw in state.payment_gateways.iter().map(|b| &**b) {
        if !enabled.iter().any(|id| id == gw.id()) {
            continue;
        }
        let keys = gateway_keys(state, gw).await?;
        if gw.ready(&keys) {
            out.push((gw, keys));
        }
    }
    Ok(out)
}

/// id 로 게이트웨이 1개 조회 (활성 목록 안에서 — 비활성 수단 위조 요청은 None).
pub async fn active_gateway<'a>(
    state: &'a crate::AppState,
    id: &str,
) -> crate::error::Result<Option<(&'a dyn PaymentGateway, HashMap<String, String>)>> {
    Ok(active_gateways(state).await?.into_iter().find(|(g, _)| g.id() == id))
}

/// 활성 여부와 **무관하게** id 로 게이트웨이와 키를 찾는다 (D-139).
///
/// 환불은 과거 결제를 되돌리는 일이라, 그 사이 관리자가 해당 수단을 비활성화했더라도
/// 취소는 되어야 한다 — 그래서 `active_gateway`(활성 목록 한정)와 구분한다.
/// 키가 지워졌으면 게이트웨이 구현이 `cancel` 에서 실패를 돌려주고, 호출부가 취소를 막는다.
pub async fn gateway_with_keys<'a>(
    state: &'a crate::AppState,
    id: &str,
) -> crate::error::Result<Option<(&'a dyn PaymentGateway, HashMap<String, String>)>> {
    let Some(gw) = state.payment_gateways.iter().map(|b| &**b).find(|g| g.id() == id) else {
        return Ok(None);
    };
    let keys = gateway_keys(state, gw).await?;
    Ok(Some((gw, keys)))
}

// ───────────────────────── 무통장 (현행 D-032/D-033) ─────────────────────────

pub struct BankTransfer;

impl PaymentGateway for BankTransfer {
    fn id(&self) -> &'static str {
        "bank"
    }
    fn label(&self) -> &'static str {
        "무통장 입금"
    }
    fn key_fields(&self) -> &'static [KeyField] {
        &[] // 입금 계좌는 기존 상점 설정(shop_bank_account)을 그대로 쓴다
    }
    fn ready(&self, _keys: &HashMap<String, String>) -> bool {
        true
    }
    fn init(&self, _keys: &HashMap<String, String>, _ctx: &PayContext) -> anyhow::Result<PaymentInit> {
        Ok(PaymentInit::PendingDeposit)
    }
    fn confirm<'a>(
        &'a self,
        _http: &'a reqwest::Client,
        _keys: &'a HashMap<String, String>,
        _ctx: &'a PayContext,
        _params: &'a HashMap<String, String>,
    ) -> PayFuture<'a, PaymentConfirm> {
        Box::pin(async { anyhow::bail!("무통장은 PG 확정이 없다 — 관리자 입금확인 경로 사용") })
    }
}

// ───────────────────────── 토스페이먼츠 (결제위젯 v2) ─────────────────────────
// 흐름: pay.html 이 SDK(v2/standard)로 결제창 → successUrl 리다이렉트
//       (?paymentKey&orderId&amount) → 서버가 POST /v1/payments/confirm (시크릿 키 Basic)
//       → 응답의 totalAmount 를 확정 금액으로 사용. https://docs.tosspayments.com

pub struct TossPayments;

impl PaymentGateway for TossPayments {
    fn id(&self) -> &'static str {
        "toss"
    }
    fn label(&self) -> &'static str {
        "토스페이먼츠"
    }
    fn key_fields(&self) -> &'static [KeyField] {
        &[
            KeyField { name: "client_key", label: "클라이언트 키 (test_ck_… / live_ck_…)", secret: false },
            KeyField { name: "secret_key", label: "시크릿 키 (test_sk_… / live_sk_…)", secret: true },
        ]
    }
    fn ready(&self, keys: &HashMap<String, String>) -> bool {
        !keys.get("client_key").map(String::as_str).unwrap_or("").is_empty()
            && !keys.get("secret_key").map(String::as_str).unwrap_or("").is_empty()
    }
    fn order_no_param(&self) -> &'static str {
        "orderId"
    }
    fn init(&self, keys: &HashMap<String, String>, ctx: &PayContext) -> anyhow::Result<PaymentInit> {
        Ok(PaymentInit::ClientSdk {
            sdk_url: "https://js.tosspayments.com/v2/standard",
            params: serde_json::json!({
                "client_key": keys.get("client_key").cloned().unwrap_or_default(),
                "order_no": ctx.order_no,
                "amount": ctx.total,
                "orderer": ctx.orderer_name,
                "success_url": format!("{}/shop/pay/toss/return", ctx.site_url),
                "fail_url": format!("{}/shop/pay/{}?err=pay.err_cancelled", ctx.site_url, ctx.order_id),
            }),
        })
    }
    fn supports_cancel(&self) -> bool {
        true
    }

    /// 토스 승인 취소 — `POST /v1/payments/{paymentKey}/cancel` (D-139).
    /// 취소 금액을 명시하지 않으면 전액 취소다. 여기서는 기록된 승인액을 그대로 보내
    /// 부분 취소와 구분되게 한다(부분 환불은 후속 과제).
    fn cancel<'a>(
        &'a self,
        http: &'a reqwest::Client,
        keys: &'a HashMap<String, String>,
        tx_id: &'a str,
        amount: i64,
        reason: &'a str,
    ) -> PayFuture<'a, PaymentCancel> {
        Box::pin(async move {
            let secret = keys.get("secret_key").map(String::as_str).unwrap_or("");
            anyhow::ensure!(!secret.is_empty(), "토스 시크릿 키 미설정");
            // paymentKey 는 경로에 들어가므로 형식을 방어적으로 확인한다
            anyhow::ensure!(
                tx_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
                "paymentKey 형식 오류"
            );
            let res = http
                .post(format!("https://api.tosspayments.com/v1/payments/{tx_id}/cancel"))
                .header("Authorization", format!("Basic {}", B64.encode(format!("{secret}:"))))
                .json(&serde_json::json!({ "cancelReason": reason, "cancelAmount": amount }))
                .timeout(crate::HTTP_DEFAULT_TIMEOUT)
                .send()
                .await?;
            let status = res.status();
            let body: serde_json::Value = res.json().await?;
            anyhow::ensure!(
                status.is_success(),
                "토스 취소 실패 {status}: {}",
                body.get("message").and_then(|v| v.as_str()).unwrap_or("")
            );
            // 취소 내역의 마지막 항목이 이번 취소다. 취소 거래 id 가 없으면 승인 id 로 파생한다
            // (`shop_payments.tx_id` UNIQUE 를 지키기 위해 승인 행과 달라야 한다).
            let cancels = body.get("cancels").and_then(|v| v.as_array());
            let last = cancels.and_then(|a| a.last());
            let cancel_tx = last
                .and_then(|c| c.get("transactionKey"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{tx_id}:cancel"));
            let cancel_amount = last
                .and_then(|c| c.get("cancelAmount"))
                .and_then(|v| v.as_i64())
                .unwrap_or(amount);
            Ok(PaymentCancel { tx_id: cancel_tx, amount: cancel_amount, raw: body })
        })
    }

    fn confirm<'a>(
        &'a self,
        http: &'a reqwest::Client,
        keys: &'a HashMap<String, String>,
        ctx: &'a PayContext,
        params: &'a HashMap<String, String>,
    ) -> PayFuture<'a, PaymentConfirm> {
        Box::pin(async move {
            let payment_key = params.get("paymentKey").map(String::as_str).unwrap_or("");
            let order_id = params.get("orderId").map(String::as_str).unwrap_or("");
            anyhow::ensure!(!payment_key.is_empty(), "paymentKey 누락");
            anyhow::ensure!(order_id == ctx.order_no, "orderId 불일치");
            let secret = keys.get("secret_key").map(String::as_str).unwrap_or("");
            // confirm 은 승인 요청 자체이자 서버-서버 검증이다(시크릿 키 없이는 불가).
            // 금액은 우리 주문 총액을 보내고, PG가 결제창 금액과 다르면 거절한다.
            let res = http
                .post("https://api.tosspayments.com/v1/payments/confirm")
                .header("Authorization", format!("Basic {}", B64.encode(format!("{secret}:"))))
                .json(&serde_json::json!({
                    "paymentKey": payment_key,
                    "orderId": ctx.order_no,
                    "amount": ctx.total,
                }))
                // 사용자 요청 경로에서 실행된다 — PG사 지연이 태스크 누적으로 번지지 않도록 상한을 둔다.
                // (`shared_http_client`의 기본값과 같은 값이지만, 관례대로 호출부에 의도를 남긴다 — D-138)
                .timeout(crate::HTTP_DEFAULT_TIMEOUT)
                .send()
                .await?;
            let status = res.status();
            let body: serde_json::Value = res.json().await?;
            anyhow::ensure!(
                status.is_success(),
                "토스 confirm 실패 {status}: {}",
                body.get("message").and_then(|v| v.as_str()).unwrap_or("")
            );
            anyhow::ensure!(
                body.get("status").and_then(|v| v.as_str()) == Some("DONE"),
                "토스 결제 미완료 상태: {:?}",
                body.get("status")
            );
            Ok(PaymentConfirm {
                tx_id: format!("toss:{payment_key}"),
                amount: body.get("totalAmount").and_then(|v| v.as_i64()).unwrap_or(-1),
                raw: body,
            })
        })
    }
}

// ───────────────────────── 포트원 (V2) ─────────────────────────
// 흐름: pay.html 이 브라우저 SDK(v2)로 결제창(paymentId = 주문번호) → redirectUrl
//       (?paymentId&code…) → 서버가 GET /payments/{paymentId} (API Secret)
//       → status == "PAID" && amount.total 을 확정 금액으로. https://developers.portone.io

pub struct PortOne;

impl PaymentGateway for PortOne {
    fn id(&self) -> &'static str {
        "portone"
    }
    fn label(&self) -> &'static str {
        "포트원"
    }
    fn key_fields(&self) -> &'static [KeyField] {
        &[
            KeyField { name: "store_id", label: "Store ID (store-…)", secret: false },
            KeyField { name: "channel_key", label: "채널 키 (channel-key-…)", secret: false },
            KeyField { name: "api_secret", label: "V2 API Secret", secret: true },
        ]
    }
    fn ready(&self, keys: &HashMap<String, String>) -> bool {
        ["store_id", "channel_key", "api_secret"]
            .iter()
            .all(|k| !keys.get(*k).map(String::as_str).unwrap_or("").is_empty())
    }
    fn order_no_param(&self) -> &'static str {
        "paymentId"
    }
    fn init(&self, keys: &HashMap<String, String>, ctx: &PayContext) -> anyhow::Result<PaymentInit> {
        Ok(PaymentInit::ClientSdk {
            sdk_url: "https://cdn.portone.io/v2/browser-sdk.js",
            params: serde_json::json!({
                "store_id": keys.get("store_id").cloned().unwrap_or_default(),
                "channel_key": keys.get("channel_key").cloned().unwrap_or_default(),
                "order_no": ctx.order_no,
                "amount": ctx.total,
                "orderer": ctx.orderer_name,
                "redirect_url": format!("{}/shop/pay/portone/return", ctx.site_url),
            }),
        })
    }
    fn supports_cancel(&self) -> bool {
        true
    }

    /// 포트원 결제 취소 — `POST /payments/{paymentId}/cancel` (D-139).
    fn cancel<'a>(
        &'a self,
        http: &'a reqwest::Client,
        keys: &'a HashMap<String, String>,
        tx_id: &'a str,
        amount: i64,
        reason: &'a str,
    ) -> PayFuture<'a, PaymentCancel> {
        Box::pin(async move {
            let secret = keys.get("api_secret").map(String::as_str).unwrap_or("");
            anyhow::ensure!(!secret.is_empty(), "포트원 시크릿 미설정");
            anyhow::ensure!(
                tx_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
                "paymentId 형식 오류"
            );
            let res = http
                .post(format!("https://api.portone.io/payments/{tx_id}/cancel"))
                .header("Authorization", format!("PortOne {secret}"))
                .json(&serde_json::json!({ "reason": reason, "amount": amount }))
                .timeout(crate::HTTP_DEFAULT_TIMEOUT)
                .send()
                .await?;
            let status = res.status();
            let body: serde_json::Value = res.json().await?;
            anyhow::ensure!(
                status.is_success(),
                "포트원 취소 실패 {status}: {}",
                body.get("message").and_then(|v| v.as_str()).unwrap_or("")
            );
            let c = body.get("cancellation");
            let cancel_tx = c
                .and_then(|c| c.get("id"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{tx_id}:cancel"));
            let cancel_amount = c
                .and_then(|c| c.get("totalAmount"))
                .and_then(|v| v.as_i64())
                .unwrap_or(amount);
            Ok(PaymentCancel { tx_id: cancel_tx, amount: cancel_amount, raw: body })
        })
    }

    fn confirm<'a>(
        &'a self,
        http: &'a reqwest::Client,
        keys: &'a HashMap<String, String>,
        ctx: &'a PayContext,
        params: &'a HashMap<String, String>,
    ) -> PayFuture<'a, PaymentConfirm> {
        Box::pin(async move {
            let payment_id = params.get("paymentId").map(String::as_str).unwrap_or("");
            anyhow::ensure!(payment_id == ctx.order_no, "paymentId 불일치");
            let secret = keys.get("api_secret").map(String::as_str).unwrap_or("");
            // order_no 는 영숫자+대시(YYYYMMDD-XXXXXX)라 경로 인코딩이 불필요하지만 방어적으로 확인
            anyhow::ensure!(
                payment_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
                "paymentId 형식 오류"
            );
            let res = http
                .get(format!("https://api.portone.io/payments/{payment_id}"))
                .header("Authorization", format!("PortOne {secret}"))
                // 사용자 요청 경로 — 상한 없으면 PG사 지연이 태스크 누적으로 번진다 (D-138)
                .timeout(crate::HTTP_DEFAULT_TIMEOUT)
                .send()
                .await?;
            let status = res.status();
            let body: serde_json::Value = res.json().await?;
            anyhow::ensure!(
                status.is_success(),
                "포트원 조회 실패 {status}: {}",
                body.get("message").and_then(|v| v.as_str()).unwrap_or("")
            );
            anyhow::ensure!(
                body.get("status").and_then(|v| v.as_str()) == Some("PAID"),
                "포트원 결제 미완료 상태: {:?}",
                body.get("status")
            );
            let tx = body
                .get("transactionId")
                .and_then(|v| v.as_str())
                .unwrap_or(payment_id)
                .to_string();
            Ok(PaymentConfirm {
                tx_id: format!("portone:{tx}"),
                amount: body
                    .pointer("/amount/total")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(-1),
                raw: body,
            })
        })
    }
}

// ───────────────────────── 통합 테스트 전용 모의 게이트웨이 ─────────────────────────
// PAY_MOCK=1 일 때만 registry 에 등록된다. 네트워크 없이 리턴 파라미터(tx/amount)를
// "PG 서버 확정값"처럼 돌려줘, 리턴 라우트의 금액 대조·멱등·상태 전이를 실 DB로 검증한다.
// 관리자 화면·체크아웃에는 노출 조건(활성 CSV)이 같아, 테스트가 pay_enabled 에 mock 을 넣어 쓴다.

pub struct MockGateway;

impl PaymentGateway for MockGateway {
    fn id(&self) -> &'static str {
        "mock"
    }
    fn label(&self) -> &'static str {
        "Mock PG (test)"
    }
    fn key_fields(&self) -> &'static [KeyField] {
        &[]
    }
    fn ready(&self, _keys: &HashMap<String, String>) -> bool {
        true
    }
    fn init(&self, _keys: &HashMap<String, String>, ctx: &PayContext) -> anyhow::Result<PaymentInit> {
        Ok(PaymentInit::ClientSdk {
            sdk_url: "data:text/javascript,",
            params: serde_json::json!({ "order_no": ctx.order_no, "amount": ctx.total }),
        })
    }
    fn supports_cancel(&self) -> bool {
        true
    }

    /// 네트워크 없이 취소 성공을 흉내낸다 — 환불 경로(원장 기록·상태 전이)를 실 DB 로 검증하기 위해.
    /// `tx_id` 에 `nocancel` 이 들어 있으면 실패를 흉내내, **환불 실패 시 취소가 막히는지**도 시험한다.
    fn cancel<'a>(
        &'a self,
        _http: &'a reqwest::Client,
        _keys: &'a HashMap<String, String>,
        tx_id: &'a str,
        amount: i64,
        _reason: &'a str,
    ) -> PayFuture<'a, PaymentCancel> {
        Box::pin(async move {
            anyhow::ensure!(!tx_id.contains("nocancel"), "mock 취소 실패(의도된 시나리오)");
            Ok(PaymentCancel {
                tx_id: format!("{tx_id}:cancel"),
                amount,
                raw: serde_json::json!({ "mock": true }),
            })
        })
    }

    fn confirm<'a>(
        &'a self,
        _http: &'a reqwest::Client,
        _keys: &'a HashMap<String, String>,
        _ctx: &'a PayContext,
        params: &'a HashMap<String, String>,
    ) -> PayFuture<'a, PaymentConfirm> {
        Box::pin(async move {
            Ok(PaymentConfirm {
                tx_id: format!("mock:{}", params.get("tx").cloned().unwrap_or_default()),
                amount: params
                    .get("amount")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(-1),
                raw: serde_json::json!({ "mock": true }),
            })
        })
    }
}
