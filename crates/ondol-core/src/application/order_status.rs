//! 유스케이스: 주문 상태 변경(관리자) / 주문 취소(사용자) (D-036).
//! 상태 전이 규칙·적립/회수/재고 효과는 도메인([`crate::domain::order`])이, 영속(조건부 전이·
//! 재고 복원·포인트·알림)은 [`OrderRepository`] 포트가 담당한다.

use std::future::Future;

use crate::domain::order::{earn_points, plan_transition, OrderStatus};

/// 전이 판정에 필요한 주문 스냅샷
pub struct OrderSnapshot {
    pub status: String,
    pub user_id: Option<i64>,
    pub total: i64,
    pub ship_fee: i64,
    pub order_no: String,
    /// 이 주문에 **실제로 지급된** 누적 적립 포인트 (D-138).
    /// 회수는 현재 적립률로 재계산한 값이 아니라 이 값을 따른다.
    pub points_earned: i64,
}

/// 전이 1건과 그 부수효과 — 영속 계층이 **원자적으로** 적용한다 (D-140).
pub struct TransitionCommand<'a> {
    pub order_id: i64,
    /// 조건부 전이의 기대 현재 상태(경합 방지)
    pub from: &'a str,
    pub to: &'a str,
    /// 취소 시 재고 복원 여부
    pub restore_stock: bool,
    /// 포인트 변동(+적립 / -회수 / 0 없음). 주문 적립 스냅샷에도 같은 값이 누적된다.
    pub points_delta: i64,
    /// 포인트를 받을 회원(비회원 주문이면 None — 지급도 스냅샷도 없음)
    pub points_user: Option<i64>,
    /// 포인트 내역 사유(D-093 인코딩 문자열)
    pub points_reason: &'a str,
}

pub trait OrderRepository {
    fn snapshot(
        &self,
        order_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<OrderSnapshot>>> + Send;

    fn update_tracking(
        &self,
        order_id: i64,
        courier: &str,
        tracking_no: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 상태 전이와 **그 부수효과 전부**를 한 트랜잭션으로 적용한다 (D-140).
    ///
    /// 예전에는 전이·재고복원·포인트·적립스냅샷이 각각 독립 문장이라, 중간에 DB 가 순단하면
    /// 주문만 바뀌고 **포인트나 재고가 영구히 유실**됐다(재시도해도 전이가 NoChange 라 복구 불가).
    /// 환불(D-139)이 붙은 뒤로는 "환불은 됐는데 주문은 paid" 라는 더 나쁜 창까지 생겼다.
    /// 결정은 도메인이 하고(`TransitionEffect`), **적용의 원자성은 영속 계층이 보장한다**.
    ///
    /// 조건부 전이(`WHERE status = from`)가 걸리지 않으면 아무것도 하지 않고 `false`.
    fn apply_transition(
        &self,
        cmd: TransitionCommand<'_>,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 사용자 취소: 본인 + 입금대기일 때만 취소하고 **같은 트랜잭션에서 재고를 복원**한다 (D-140).
    /// 성공 시 true. 입금대기 주문은 적립이 없고(적립은 paid 시점) 결제도 없으므로
    /// 포인트·환불 처리는 필요 없다.
    fn cancel_owned_pending(
        &self,
        order_id: i64,
        user_id: i64,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 결제된 주문이면 PG 취소(환불)를 시도한다 (D-139).
    ///
    /// 취소는 되돌릴 수 없고 돈이 걸린 조작이라, **환불이 필요한데 할 수 없으면 취소 자체를 막는다** —
    /// 그러지 않으면 재고·포인트만 원복되고 돈은 PG 에 남는다.
    /// 반환값: `Ok(true)` = 진행해도 됨(환불 불필요 또는 성공), `Ok(false)` = 취소를 중단해야 함.
    fn refund_if_paid(&self, order_id: i64) -> impl Future<Output = anyhow::Result<bool>> + Send;

    fn notify(
        &self,
        user_id: Option<i64>,
        message: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

pub struct ChangeStatusRequest {
    pub order_id: i64,
    pub new_status: String,
    pub courier: String,
    pub tracking_no: String,
    pub point_rate: i64,
}

pub struct ChangeOrderStatusService<R> {
    repo: R,
}

impl<R: OrderRepository> ChangeOrderStatusService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn change(&self, req: ChangeStatusRequest) -> anyhow::Result<()> {
        let Some(snap) = self.repo.snapshot(req.order_id).await? else {
            return Ok(());
        };
        let (Some(new), Some(old)) = (
            OrderStatus::parse(&req.new_status),
            OrderStatus::parse(&snap.status),
        ) else {
            return Ok(());
        };
        // 취소된 주문은 되살리지 않는다 (운송장도 갱신하지 않음)
        if old == OrderStatus::Cancelled {
            return Ok(());
        }
        // 운송장은 상태와 무관하게 입력되면 갱신
        if !req.courier.trim().is_empty() || !req.tracking_no.trim().is_empty() {
            self.repo
                .update_tracking(req.order_id, req.courier.trim(), req.tracking_no.trim())
                .await?;
        }
        let earn = earn_points(snap.total, snap.ship_fee, req.point_rate);
        let effect = match plan_transition(old, new, earn, snap.points_earned) {
            Ok(e) => e,
            // 변화 없음·종결·생명주기에 없는 전이(되감기/건너뛰기, D-138)는 조용히 무시한다 —
            // 관리자 드롭다운이 5개 상태를 상시 노출하므로 오조작이 정상 경로다.
            Err(_) => return Ok(()),
        };
        // 취소는 **환불이 끝난 뒤에만** 성립한다 (D-139) — 전이보다 먼저 시도해서,
        // 실패하면 주문을 그대로 둔다(돈은 PG 에 남았는데 주문만 취소되는 상태를 만들지 않는다).
        if new == OrderStatus::Cancelled && !self.repo.refund_if_paid(req.order_id).await? {
            return Ok(());
        }
        // 전이 + 재고 복원 + 포인트 + 적립 스냅샷을 **한 트랜잭션**으로 (D-140).
        // 조건부 전이가 걸리지 않으면(경합) 아무것도 적용되지 않는다.
        let reason = if effect.points_delta >= 0 {
            format!("상품 구매 적립 ({})", snap.order_no)
        } else {
            format!("pt.order_cancel_reclaim\u{1f}{}", snap.order_no)
        };
        let applied = self
            .repo
            .apply_transition(TransitionCommand {
                order_id: req.order_id,
                from: old.as_str(),
                to: new.as_str(),
                restore_stock: effect.restore_stock,
                points_delta: effect.points_delta,
                points_user: snap.user_id,
                points_reason: &reason,
            })
            .await?;
        if !applied {
            return Ok(());
        }
        self.repo
            .notify(
                snap.user_id,
                &format!("nt.order_status\u{1f}{}\u{1f}@shop.status.{}", snap.order_no, new.as_str()),
            )
            .await?;
        Ok(())
    }
}

pub struct CancelOrderService<R> {
    repo: R,
}

impl<R: OrderRepository> CancelOrderService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 사용자 본인의 입금대기 주문만 취소한다(재고 복원 포함 — 영속 계층이 원자적으로 수행).
    pub async fn cancel(&self, order_id: i64, user_id: i64) -> anyhow::Result<()> {
        self.repo.cancel_owned_pending(order_id, user_id).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Calls {
        transitioned: Option<(String, String)>,
        restored: bool,
        points: Option<i64>,
        notified: bool,
        cancelled_owned: bool,
        /// 주문 적립 스냅샷에 누적된 변동분 (D-138)
        earned_delta: Option<i64>,
        /// 환불이 시도됐는가 (D-139)
        refund_attempted: bool,
    }
    struct FakeRepo {
        snap: Option<OrderSnapshot>,
        transition_ok: bool,
        cancel_ok: bool,
        /// 환불 성공 여부 — false 면 "환불 불가"를 흉내낸다 (D-139)
        refund_ok: bool,
        calls: Mutex<Calls>,
    }
    impl FakeRepo {
        fn admin(status: &str) -> Self {
            // 결제완료 이상이면 적립이 이미 지급된 상태로 둔다(12500-2500의 1% = 100)
            let earned = if matches!(status, "paid" | "shipping" | "done") { 100 } else { 0 };
            Self::admin_with_earned(status, earned)
        }
        fn admin_with_earned(status: &str, points_earned: i64) -> Self {
            Self {
                snap: Some(OrderSnapshot {
                    status: status.into(),
                    user_id: Some(7),
                    total: 12500,
                    ship_fee: 2500,
                    order_no: "ORD-1".into(),
                    points_earned,
                }),
                transition_ok: true,
                cancel_ok: true,
                refund_ok: true,
                calls: Mutex::new(Calls::default()),
            }
        }
    }
    impl OrderRepository for FakeRepo {
        async fn snapshot(&self, _id: i64) -> anyhow::Result<Option<OrderSnapshot>> {
            Ok(self.snap.as_ref().map(|s| OrderSnapshot {
                status: s.status.clone(),
                user_id: s.user_id,
                total: s.total,
                ship_fee: s.ship_fee,
                order_no: s.order_no.clone(),
                points_earned: s.points_earned,
            }))
        }
        async fn update_tracking(&self, _id: i64, _c: &str, _t: &str) -> anyhow::Result<()> {
            Ok(())
        }
        async fn apply_transition(&self, cmd: TransitionCommand<'_>) -> anyhow::Result<bool> {
            // 실제 구현이 한 트랜잭션으로 처리하므로, 가짜도 "전이가 걸려야 부수효과가 있다"를 지킨다
            let mut c = self.calls.lock().unwrap();
            c.transitioned = Some((cmd.from.into(), cmd.to.into()));
            if !self.transition_ok {
                return Ok(false);
            }
            c.restored = cmd.restore_stock;
            if cmd.points_delta != 0 && cmd.points_user.is_some() {
                c.points = Some(cmd.points_delta);
                c.earned_delta = Some(cmd.points_delta);
            }
            Ok(true)
        }
        async fn cancel_owned_pending(&self, _id: i64, _u: i64) -> anyhow::Result<bool> {
            self.calls.lock().unwrap().cancelled_owned = true;
            Ok(self.cancel_ok)
        }
        async fn refund_if_paid(&self, _id: i64) -> anyhow::Result<bool> {
            self.calls.lock().unwrap().refund_attempted = true;
            Ok(self.refund_ok)
        }
        async fn notify(&self, _u: Option<i64>, _m: &str) -> anyhow::Result<()> {
            self.calls.lock().unwrap().notified = true;
            Ok(())
        }
    }

    fn change(status: &str, new: &str) -> (FakeRepo, ChangeStatusRequest) {
        (
            FakeRepo::admin(status),
            ChangeStatusRequest {
                order_id: 1,
                new_status: new.into(),
                courier: String::new(),
                tracking_no: String::new(),
                point_rate: 1,
            },
        )
    }

    #[tokio::test]
    async fn paid_accrues_points_and_notifies() {
        let (repo, req) = change("pending", "paid");
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert_eq!(c.points, Some(100), "12500-2500=10000의 1%");
        assert!(c.notified);
        assert!(!c.restored);
    }

    #[tokio::test]
    async fn cancel_after_paid_restores_and_revokes() {
        let (repo, req) = change("paid", "cancelled");
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert!(c.restored);
        assert_eq!(c.points, Some(-100), "결제완료 후 취소는 적립 회수");
    }

    // ── D-138 회귀: 되감기 이중 적립 / 미지급분 회수 ──────────────────────────

    #[tokio::test]
    async fn rewind_to_pending_is_a_no_op() {
        // 되감기가 통과하면 부수효과 없이 상태만 내려가고, 다시 올릴 때 재적립돼 무한 발행이 된다
        let (repo, req) = change("paid", "pending");
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert!(c.transitioned.is_none(), "되감기는 전이 자체가 일어나면 안 된다");
        assert_eq!(c.points, None);
        assert!(!c.notified);
    }

    #[tokio::test]
    async fn cancel_without_prior_accrual_revokes_nothing() {
        // 적립을 건너뛴 주문(예: 백필 전 데이터)을 취소해도 준 적 없는 포인트를 빼앗지 않는다
        let repo = FakeRepo::admin_with_earned("shipping", 0);
        let req = ChangeStatusRequest {
            order_id: 1,
            new_status: "cancelled".into(),
            courier: String::new(),
            tracking_no: String::new(),
            point_rate: 1,
        };
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert!(c.restored, "재고는 복원한다");
        assert_eq!(c.points, None, "회수할 적립분이 없으므로 포인트 변동 없음");
    }

    #[tokio::test]
    async fn cancel_revokes_snapshot_not_recomputed_amount() {
        // 적립 당시 400p 지급 후 적립률이 1%로 내려가도(earn=100) 회수는 400
        let repo = FakeRepo::admin_with_earned("paid", 400);
        let req = ChangeStatusRequest {
            order_id: 1,
            new_status: "cancelled".into(),
            courier: String::new(),
            tracking_no: String::new(),
            point_rate: 1,
        };
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert_eq!(c.points, Some(-400), "회수는 실지급 스냅샷을 따른다");
        assert_eq!(c.earned_delta, Some(-400), "스냅샷도 같은 값으로 상쇄된다");
    }

    // ── D-139 회귀: 환불이 안 되면 취소도 안 된다 ──────────────────────────

    #[tokio::test]
    async fn cancel_is_blocked_when_refund_fails() {
        // 환불 불가인데 취소가 성립하면 재고·포인트만 원복되고 **돈은 PG 에 남는다**
        let mut repo = FakeRepo::admin_with_earned("paid", 100);
        repo.refund_ok = false;
        let req = ChangeStatusRequest {
            order_id: 1,
            new_status: "cancelled".into(),
            courier: String::new(),
            tracking_no: String::new(),
            point_rate: 1,
        };
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert!(c.refund_attempted, "환불을 시도는 해야 한다");
        assert!(c.transitioned.is_none(), "환불 실패 시 상태 전이가 일어나면 안 된다");
        assert!(!c.restored, "재고도 원복되면 안 된다");
        assert_eq!(c.points, None, "포인트도 건드리면 안 된다");
    }

    #[tokio::test]
    async fn cancel_proceeds_when_refund_succeeds() {
        let (repo, mut req) = change("paid", "cancelled");
        req.new_status = "cancelled".into();
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert!(c.refund_attempted);
        assert!(c.transitioned.is_some(), "환불 성공 시 취소가 성립해야 한다");
        assert!(c.restored);
    }

    #[tokio::test]
    async fn non_cancel_transitions_do_not_refund() {
        let (repo, req) = change("pending", "paid");
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert!(!c.refund_attempted, "취소가 아닌 전이는 환불을 건드리지 않는다");
    }

    #[tokio::test]
    async fn accrual_records_snapshot() {
        let (repo, req) = change("pending", "paid");
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert_eq!(c.points, Some(100));
        assert_eq!(c.earned_delta, Some(100), "지급과 같은 값이 주문에 기록돼야 한다");
    }

    #[tokio::test]
    async fn no_change_does_not_transition() {
        let (repo, req) = change("paid", "paid");
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        assert!(svc.repo.calls.lock().unwrap().transitioned.is_none());
    }

    #[tokio::test]
    async fn cancelled_order_is_not_revived() {
        let (repo, req) = change("cancelled", "paid");
        let svc = ChangeOrderStatusService::new(repo);
        svc.change(req).await.unwrap();
        assert!(svc.repo.calls.lock().unwrap().transitioned.is_none());
    }

    #[tokio::test]
    async fn user_cancel_delegates_to_atomic_port() {
        // 재고 복원은 이제 `cancel_owned_pending` 이 **같은 트랜잭션에서** 수행한다 (D-140).
        // 유스케이스는 포트를 한 번 부르는 것으로 끝나야 한다(별도 복원 호출이 있으면 비원자).
        let svc = CancelOrderService::new(FakeRepo::admin("pending"));
        svc.cancel(1, 7).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert!(c.cancelled_owned, "소유·상태 조건부 취소 포트를 호출해야 한다");
        assert!(c.transitioned.is_none(), "관리자 전이 경로를 타면 안 된다");
    }
}
