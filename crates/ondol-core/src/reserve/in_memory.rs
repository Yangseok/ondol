//! 인메모리 예약 스토어 (D-104) — 기본값. 단일 서버 소규모(R1)용, 외부 의존 0.
//!
//! `reserve.rs` 에서 갈라져 나왔다 (D-249).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::domain::reservation as dom;

use super::*;


#[derive(Default)]
struct MemInner {
    /// slot → 대기 토큰(순서 유지). 짝인 `queued`가 NX 판정을 O(1)로.
    queues: HashMap<i64, VecDeque<String>>,
    queued: HashMap<i64, HashSet<String>>,
    /// (slot, user_key) → 입장권 만료
    admissions: HashMap<(i64, String), Instant>,
    /// (slot, seat) → (holder, 만료)
    holds: HashMap<(i64, String), (String, Instant)>,
    /// slot → 잔여 수량
    stock: HashMap<i64, i64>,
}

#[derive(Default)]
pub struct InMemoryReservationStore {
    inner: Mutex<MemInner>,
}

impl InMemoryReservationStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 시각 주입 내부 진입점들 — 만료 동작을 대기 없이 단위 테스트 (throttle의 `*_at` 패턴, D-103).
    fn hold_seat_at(
        &self,
        slot: i64,
        seat: &str,
        holder: &str,
        ttl: Duration,
        max_per_user: u32,
        now: Instant,
    ) -> HoldOutcome {
        let mut m = self.inner.lock().unwrap();
        // 만료 선점 정리(지연 청소 — Redis의 TTL 자동 소멸에 대응)
        m.holds.retain(|_, (_, exp)| *exp > now);
        let active = m
            .holds
            .iter()
            .filter(|((s, _), (h, _))| *s == slot && h == holder)
            .count() as u32;
        if !dom::can_add_hold(active, max_per_user) {
            return HoldOutcome::CapExceeded;
        }
        match m.holds.entry((slot, seat.to_string())) {
            std::collections::hash_map::Entry::Occupied(_) => HoldOutcome::Taken,
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert((holder.to_string(), now + ttl));
                HoldOutcome::Acquired
            }
        }
    }

    fn confirm_hold_at(&self, slot: i64, seat: &str, holder: &str, grace: Duration, now: Instant) -> bool {
        let mut m = self.inner.lock().unwrap();
        match m.holds.get_mut(&(slot, seat.to_string())) {
            Some((h, exp)) if h == holder && *exp > now => {
                *exp = now + grace;
                true
            }
            _ => false,
        }
    }

    fn is_admitted_at(&self, slot: i64, user_key: &str, now: Instant) -> bool {
        let m = self.inner.lock().unwrap();
        matches!(m.admissions.get(&(slot, user_key.to_string())), Some(exp) if *exp > now)
    }
}

impl ReservationStore for InMemoryReservationStore {
    fn enter_queue<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, ()> {
        Box::pin(async move {
            let mut m = self.inner.lock().unwrap();
            let set = m.queued.entry(slot).or_default();
            if set.insert(token.to_string()) {
                m.queues.entry(slot).or_default().push_back(token.to_string());
            }
            Ok(())
        })
    }

    fn queue_position<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, Option<QueuePos>> {
        Box::pin(async move {
            let m = self.inner.lock().unwrap();
            let Some(q) = m.queues.get(&slot) else { return Ok(None) };
            Ok(q.iter().position(|t| t == token).map(|i| QueuePos {
                ahead: i as u64,
                total: q.len() as u64,
            }))
        })
    }

    fn leave_queue<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, ()> {
        Box::pin(async move {
            let mut m = self.inner.lock().unwrap();
            if let Some(set) = m.queued.get_mut(&slot) {
                if set.remove(token) {
                    if let Some(q) = m.queues.get_mut(&slot) {
                        q.retain(|t| t != token);
                    }
                }
            }
            Ok(())
        })
    }

    fn admit_batch<'a>(&'a self, slot: i64, k: u32, admission_ttl_secs: u64) -> RsvFuture<'a, u32> {
        Box::pin(async move {
            let now = Instant::now();
            let mut m = self.inner.lock().unwrap();
            let mut admitted = 0u32;
            for _ in 0..k {
                let Some(token) = m.queues.get_mut(&slot).and_then(|q| q.pop_front()) else { break };
                if let Some(set) = m.queued.get_mut(&slot) {
                    set.remove(&token);
                }
                // 토큰 형식 "{user_key}:{nonce}" — 입장권은 user 단위
                let user_key = token.split(':').next().unwrap_or(&token).to_string();
                m.admissions
                    .insert((slot, user_key), now + Duration::from_secs(admission_ttl_secs));
                admitted += 1;
            }
            Ok(admitted)
        })
    }

    fn is_admitted<'a>(&'a self, slot: i64, user_key: &'a str) -> RsvFuture<'a, bool> {
        Box::pin(async move { Ok(self.is_admitted_at(slot, user_key, Instant::now())) })
    }

    fn queue_len<'a>(&'a self, slot: i64) -> RsvFuture<'a, u64> {
        Box::pin(async move {
            Ok(self.inner.lock().unwrap().queues.get(&slot).map_or(0, |q| q.len() as u64))
        })
    }

    fn hold_seat<'a>(
        &'a self,
        slot: i64,
        seat: &'a str,
        holder: &'a str,
        ttl_secs: u64,
        max_per_user: u32,
    ) -> RsvFuture<'a, HoldOutcome> {
        Box::pin(async move {
            Ok(self.hold_seat_at(
                slot,
                seat,
                holder,
                Duration::from_secs(ttl_secs),
                max_per_user,
                Instant::now(),
            ))
        })
    }

    fn release_hold<'a>(&'a self, slot: i64, seat: &'a str, holder: &'a str) -> RsvFuture<'a, bool> {
        Box::pin(async move {
            let mut m = self.inner.lock().unwrap();
            match m.holds.get(&(slot, seat.to_string())) {
                Some((h, _)) if h == holder => {
                    m.holds.remove(&(slot, seat.to_string()));
                    Ok(true)
                }
                _ => Ok(false),
            }
        })
    }

    fn confirm_hold<'a>(
        &'a self,
        slot: i64,
        seat: &'a str,
        holder: &'a str,
        grace_secs: u64,
    ) -> RsvFuture<'a, bool> {
        Box::pin(async move {
            Ok(self.confirm_hold_at(slot, seat, holder, Duration::from_secs(grace_secs), Instant::now()))
        })
    }

    fn held_seats<'a>(&'a self, slot: i64) -> RsvFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            let now = Instant::now();
            let m = self.inner.lock().unwrap();
            Ok(m.holds
                .iter()
                .filter(|((s, _), (_, exp))| *s == slot && *exp > now)
                .map(|((_, seat), (h, _))| (seat.clone(), h.clone()))
                .collect())
        })
    }

    fn ensure_stock<'a>(&'a self, slot: i64, remain: i64) -> RsvFuture<'a, ()> {
        Box::pin(async move {
            self.inner.lock().unwrap().stock.entry(slot).or_insert(remain);
            Ok(())
        })
    }

    fn remaining<'a>(&'a self, slot: i64) -> RsvFuture<'a, Option<i64>> {
        Box::pin(async move { Ok(self.inner.lock().unwrap().stock.get(&slot).copied()) })
    }

    fn decr_stock<'a>(&'a self, slot: i64, qty: i64) -> RsvFuture<'a, StockOutcome> {
        Box::pin(async move {
            let mut m = self.inner.lock().unwrap();
            let remain = m.stock.get(&slot).copied().unwrap_or(0);
            let out = dom::decr_stock(remain, qty);
            if let StockOutcome::Decremented(new) = out {
                m.stock.insert(slot, new);
            }
            Ok(out)
        })
    }

    fn restore_stock<'a>(&'a self, slot: i64, qty: i64, capacity: i64) -> RsvFuture<'a, i64> {
        Box::pin(async move {
            let mut m = self.inner.lock().unwrap();
            let cur = m.stock.get(&slot).copied().unwrap_or(0);
            let new = dom::restore_stock(cur, qty, capacity);
            m.stock.insert(slot, new);
            Ok(new)
        })
    }
}

// ════════════════════════════════════════════════════════════════════════
// Redis 구현 (feature "redis") — 다중 인스턴스 안전, 대규모(R2/R3)용.
// ════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> InMemoryReservationStore {
        InMemoryReservationStore::new()
    }

    #[tokio::test]
    async fn queue_keeps_order_and_rank_survives_reentry() {
        let s = store();
        s.enter_queue(1, "10:a").await.unwrap();
        s.enter_queue(1, "20:b").await.unwrap();
        s.enter_queue(1, "10:a").await.unwrap(); // 재진입 — NX라 순번 불변
        assert_eq!(
            s.queue_position(1, "10:a").await.unwrap(),
            Some(QueuePos { ahead: 0, total: 2 })
        );
        assert_eq!(
            s.queue_position(1, "20:b").await.unwrap(),
            Some(QueuePos { ahead: 1, total: 2 })
        );
        s.leave_queue(1, "10:a").await.unwrap();
        assert_eq!(s.queue_position(1, "10:a").await.unwrap(), None);
        assert_eq!(s.queue_len(1).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn admit_batch_grants_admission_in_fifo_order() {
        let s = store();
        for t in ["1:a", "2:b", "3:c"] {
            s.enter_queue(7, t).await.unwrap();
        }
        assert_eq!(s.admit_batch(7, 2, 600).await.unwrap(), 2);
        assert!(s.is_admitted(7, "1").await.unwrap());
        assert!(s.is_admitted(7, "2").await.unwrap());
        assert!(!s.is_admitted(7, "3").await.unwrap(), "아직 대기 중");
        assert_eq!(s.queue_len(7).await.unwrap(), 1);
        // 남은 인원보다 큰 k도 안전
        assert_eq!(s.admit_batch(7, 10, 600).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn seat_hold_has_exactly_one_winner() {
        let s = store();
        assert_eq!(s.hold_seat(1, "A-1", "me", 120, 4).await.unwrap(), HoldOutcome::Acquired);
        assert_eq!(s.hold_seat(1, "A-1", "rival", 120, 4).await.unwrap(), HoldOutcome::Taken);
        // 본인 해제 → 다시 선점 가능, 타인 해제 시도는 무효
        assert!(!s.release_hold(1, "A-1", "rival").await.unwrap());
        assert!(s.release_hold(1, "A-1", "me").await.unwrap());
        assert_eq!(s.hold_seat(1, "A-1", "rival", 120, 4).await.unwrap(), HoldOutcome::Acquired);
    }

    #[tokio::test]
    async fn per_user_hold_cap_is_enforced() {
        let s = store();
        assert_eq!(s.hold_seat(1, "A-1", "me", 120, 2).await.unwrap(), HoldOutcome::Acquired);
        assert_eq!(s.hold_seat(1, "A-2", "me", 120, 2).await.unwrap(), HoldOutcome::Acquired);
        assert_eq!(s.hold_seat(1, "A-3", "me", 120, 2).await.unwrap(), HoldOutcome::CapExceeded);
        // 다른 슬롯은 별개 상한
        assert_eq!(s.hold_seat(2, "A-1", "me", 120, 2).await.unwrap(), HoldOutcome::Acquired);
    }

    #[test]
    fn expired_hold_frees_seat_and_rejects_confirm() {
        let s = store();
        let t0 = Instant::now();
        let ttl = Duration::from_secs(120);
        assert_eq!(s.hold_seat_at(1, "A-1", "me", ttl, 4, t0), HoldOutcome::Acquired);
        let after = t0 + Duration::from_secs(121);
        // 만료 후: 확정 거부 + 타인 선점 가능 (TTL = 자동 좌석 복귀)
        assert!(!s.confirm_hold_at(1, "A-1", "me", Duration::from_secs(30), after));
        assert_eq!(s.hold_seat_at(1, "A-1", "rival", ttl, 4, after), HoldOutcome::Acquired);
    }

    #[tokio::test]
    async fn confirm_extends_valid_hold_only_for_owner() {
        let s = store();
        s.hold_seat(1, "B-1", "me", 120, 4).await.unwrap();
        assert!(s.confirm_hold(1, "B-1", "me", 60).await.unwrap());
        assert!(!s.confirm_hold(1, "B-1", "rival", 60).await.unwrap());
        assert!(!s.confirm_hold(1, "B-9", "me", 60).await.unwrap(), "선점한 적 없는 좌석");
    }

    #[tokio::test]
    async fn stock_is_seeded_once_and_decrements_atomically() {
        let s = store();
        assert_eq!(s.remaining(1).await.unwrap(), None, "시드 전");
        s.ensure_stock(1, 10).await.unwrap();
        s.ensure_stock(1, 999).await.unwrap(); // NX — 이미 있으면 무시
        assert_eq!(s.remaining(1).await.unwrap(), Some(10));
        assert_eq!(s.decr_stock(1, 4).await.unwrap(), StockOutcome::Decremented(6));
        assert_eq!(s.decr_stock(1, 7).await.unwrap(), StockOutcome::SoldOut);
        assert_eq!(s.remaining(1).await.unwrap(), Some(6), "부족 시 무변경");
        assert_eq!(s.restore_stock(1, 100, 10).await.unwrap(), 10, "정원 상한");
    }
}
