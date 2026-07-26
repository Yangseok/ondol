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

    /// 상태를 from→to로 조건부 전이(동시 변경 경합 방지). 성공 시 true.
    fn transition(
        &self,
        order_id: i64,
        from: &str,
        to: &str,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 사용자 취소: 본인 + 입금대기일 때만 취소. 성공 시 true.
    fn cancel_owned_pending(
        &self,
        order_id: i64,
        user_id: i64,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    fn restore_stock(&self, order_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;

    fn give_points(
        &self,
        user_id: i64,
        amount: i64,
        reason: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 결제된 주문이면 PG 취소(환불)를 시도한다 (D-139).
    ///
    /// 취소는 되돌릴 수 없고 돈이 걸린 조작이라, **환불이 필요한데 할 수 없으면 취소 자체를 막는다** —
    /// 그러지 않으면 재고·포인트만 원복되고 돈은 PG 에 남는다.
    /// 반환값: `Ok(true)` = 진행해도 됨(환불 불필요 또는 성공), `Ok(false)` = 취소를 중단해야 함.
    fn refund_if_paid(&self, order_id: i64) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 주문의 적립 스냅샷에 변동분을 누적한다 (D-138).
    /// 실제 지급/회수와 같은 값을 기록해야 다음 전이가 올바른 기준을 본다.
    fn add_points_earned(
        &self,
        order_id: i64,
        delta: i64,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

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
        // 조건부 전이 — 사용자 취소 등과 경합하면 한쪽만 성공
        if !self.repo.transition(req.order_id, old.as_str(), new.as_str()).await? {
            return Ok(());
        }
        if effect.restore_stock {
            self.repo.restore_stock(req.order_id).await?;
        }
        if effect.points_delta != 0 {
            if let Some(uid) = snap.user_id {
                let reason = if effect.points_delta >= 0 {
                    format!("상품 구매 적립 ({})", snap.order_no)
                } else {
                    format!("pt.order_cancel_reclaim\u{1f}{}", snap.order_no)
                };
                self.repo.give_points(uid, effect.points_delta, &reason).await?;
            }
            // 지급/회수와 같은 값을 주문에 누적 — 다음 전이가 올바른 기준을 본다 (D-138).
            // 비회원 주문(user_id 없음)은 지급 자체가 없으므로 스냅샷도 움직이지 않는다.
            if snap.user_id.is_some() {
                self.repo.add_points_earned(req.order_id, effect.points_delta).await?;
            }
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

    /// 사용자 본인의 입금대기 주문만 취소하고 재고를 복원한다.
    pub async fn cancel(&self, order_id: i64, user_id: i64) -> anyhow::Result<()> {
        if self.repo.cancel_owned_pending(order_id, user_id).await? {
            self.repo.restore_stock(order_id).await?;
        }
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
        async fn transition(&self, _id: i64, from: &str, to: &str) -> anyhow::Result<bool> {
            self.calls.lock().unwrap().transitioned = Some((from.into(), to.into()));
            Ok(self.transition_ok)
        }
        async fn cancel_owned_pending(&self, _id: i64, _u: i64) -> anyhow::Result<bool> {
            self.calls.lock().unwrap().cancelled_owned = true;
            Ok(self.cancel_ok)
        }
        async fn restore_stock(&self, _id: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().restored = true;
            Ok(())
        }
        async fn give_points(&self, _u: i64, amount: i64, _r: &str) -> anyhow::Result<()> {
            self.calls.lock().unwrap().points = Some(amount);
            Ok(())
        }
        async fn refund_if_paid(&self, _id: i64) -> anyhow::Result<bool> {
            self.calls.lock().unwrap().refund_attempted = true;
            Ok(self.refund_ok)
        }
        async fn add_points_earned(&self, _id: i64, delta: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().earned_delta = Some(delta);
            Ok(())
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
    async fn user_cancel_restores_stock() {
        let svc = CancelOrderService::new(FakeRepo::admin("pending"));
        svc.cancel(1, 7).await.unwrap();
        let c = svc.repo.calls.lock().unwrap();
        assert!(c.cancelled_owned && c.restored);
    }
}
