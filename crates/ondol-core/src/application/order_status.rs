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
        let effect = match plan_transition(old, new, earn) {
            Ok(e) => e,
            Err(_) => return Ok(()), // 변화 없음 등
        };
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
    }
    struct FakeRepo {
        snap: Option<OrderSnapshot>,
        transition_ok: bool,
        cancel_ok: bool,
        calls: Mutex<Calls>,
    }
    impl FakeRepo {
        fn admin(status: &str) -> Self {
            Self {
                snap: Some(OrderSnapshot {
                    status: status.into(),
                    user_id: Some(7),
                    total: 12500,
                    ship_fee: 2500,
                    order_no: "ORD-1".into(),
                }),
                transition_ok: true,
                cancel_ok: true,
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
