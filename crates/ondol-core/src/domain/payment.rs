//! 결제(PG) 확정 도메인 규칙 (D-092/D-117).
//!
//! 보안 원칙(PAYMENTS.md §5)의 순수 판정부:
//! - 금액은 클라이언트를 믿지 않는다 — PG 서버 조회로 확정된 금액과 주문 총액을 **여기서** 대조한다.
//! - paid 전환은 입금대기(pending) 주문에만 — 중복 콜백·상태 경합은 거부한다.
//! - 거래 멱등(tx_id UNIQUE)은 인프라(shop_payments)가, 판정은 이 모듈이 책임진다.

/// PG 확정 거부 사유 — 호출부가 사용자 안내(i18n 키)와 관리자 경고 로그로 변환한다.
#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmError {
    /// PG가 확정한 금액이 주문 총액과 다름 — 위·변조 의심, paid 전환 금지
    AmountMismatch { expected: i64, actual: i64 },
    /// 입금대기 상태가 아님(이미 결제됨/취소됨) — 중복 콜백은 무해하게 거부
    WrongState,
}

/// PG 서버 조회로 확정된 결제를 주문에 반영해도 되는지 판정한다.
/// `order_status`는 주문의 현재 상태, `order_total`은 주문 총액(배송비 포함),
/// `pg_amount`는 **PG 서버가 확정한**(리다이렉트 파라미터가 아닌) 승인 금액.
pub fn validate_confirm(
    order_status: &str,
    order_total: i64,
    pg_amount: i64,
) -> Result<(), ConfirmError> {
    if order_status != "pending" {
        return Err(ConfirmError::WrongState);
    }
    if pg_amount != order_total {
        return Err(ConfirmError::AmountMismatch {
            expected: order_total,
            actual: pg_amount,
        });
    }
    Ok(())
}

/// 체크아웃에서 고른 결제수단이 활성 목록에 있는지 — 없으면 기본(bank)으로 강등하지 않고 거부한다
/// (비활성 수단으로 위조 제출 시 무통장으로 슬쩍 처리되는 것을 막는다).
pub fn resolve_method<'a>(requested: &str, enabled: &[&'a str]) -> Option<&'a str> {
    enabled.iter().copied().find(|id| *id == requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_only_when_pending_and_amount_matches() {
        assert_eq!(validate_confirm("pending", 58000, 58000), Ok(()));
    }

    #[test]
    fn amount_mismatch_is_rejected_with_both_values() {
        assert_eq!(
            validate_confirm("pending", 58000, 1000),
            Err(ConfirmError::AmountMismatch { expected: 58000, actual: 1000 })
        );
        // 초과 결제도 동일하게 거부 — 부분/과다 승인 모두 자동 paid 금지
        assert_eq!(
            validate_confirm("pending", 58000, 60000),
            Err(ConfirmError::AmountMismatch { expected: 58000, actual: 60000 })
        );
    }

    #[test]
    fn non_pending_states_are_rejected() {
        for st in ["paid", "shipping", "done", "cancelled", ""] {
            assert_eq!(validate_confirm(st, 58000, 58000), Err(ConfirmError::WrongState));
        }
    }

    #[test]
    fn method_must_be_enabled_exactly() {
        let enabled = ["bank", "toss"];
        assert_eq!(resolve_method("toss", &enabled), Some("toss"));
        assert_eq!(resolve_method("portone", &enabled), None); // 비활성 수단 위조 제출 거부
        assert_eq!(resolve_method("", &enabled), None);
    }
}
