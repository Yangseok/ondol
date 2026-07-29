//! 예약·예매 경합 중재 스토어 (PSA, D-104) — Mailer(D-034)/FileStore(D-082)와 동형.
//!
//! "같은 좌석을 동시에 누른 수천 명 중 정확히 1명"을 가리는 원자적 승부가 이 포트의
//! 책임이다. 구현은 둘:
//! - [`InMemoryReservationStore`] — 기본값. 단일 서버 소규모(R1)용, 외부 의존 0.
//! - `RedisReservationStore` — `.env REDIS_URL` 설정 시(feature `redis`). 대기열은
//!   ZSet(ZADD NX/ZRANK/ZCARD/ZPOPMIN/ZREM), 좌석 선점은 `SET NX EX`(TTL=자동 복귀),
//!   소유 검증·재고 차감은 Lua(EVALSHA)로 원자화한다. 다중 인스턴스 안전.
//!
//! 어느 구현이든 **확정 예매의 진실은 PG**(`bookings` UNIQUE)다 — 이 스토어가 통째로
//! 유실돼도 이중 예매는 원장이 최종 차단한다(다층 방어, docs/RESERVATIONS.md §2).

use std::future::Future;
use std::pin::Pin;

pub use crate::domain::reservation::{QueuePos, StockOutcome};

/// 스토어 작업의 박싱 future — `Arc<dyn ReservationStore>`용 (mail/storage와 동일 패턴).
pub type RsvFuture<'a, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'a>>;

/// 좌석 선점 시도 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldOutcome {
    /// 선점 성공 — TTL 안에 확정(결제)해야 한다
    Acquired,
    /// 다른 사용자가 이미 선점/판매 중
    Taken,
    /// 1인 최대 선점 수 초과 (RESERVE_MAX_HOLDS_PER_USER)
    CapExceeded,
}

pub trait ReservationStore: Send + Sync {
    // ── 대기열 (R3, queue_enabled 슬롯) ──
    /// 대기열 진입 — 이미 있으면 순번 유지(재진입 새치기 방지, ZADD NX 의미).
    fn enter_queue<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, ()>;
    /// 내 순번 — 없으면 None (이탈됨/입장됨). ZRANK+ZCARD 의미.
    fn queue_position<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, Option<QueuePos>>;
    /// 대기 이탈 (ZREM 의미).
    fn leave_queue<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, ()>;
    /// 선두 k명 입장 처리(ZPOPMIN 의미) — 각자에게 admission_ttl짜리 입장권 발급.
    /// 반환: 실제 입장시킨 수. admission 워커 전용.
    fn admit_batch<'a>(&'a self, slot: i64, k: u32, admission_ttl_secs: u64) -> RsvFuture<'a, u32>;
    /// 입장권 보유 여부 — 선점/좌석맵 API의 게이트 (queue_enabled 슬롯만 검사).
    fn is_admitted<'a>(&'a self, slot: i64, user_key: &'a str) -> RsvFuture<'a, bool>;
    /// 현재 대기 길이 (관리자 지표, ZCARD 의미).
    fn queue_len<'a>(&'a self, slot: i64) -> RsvFuture<'a, u64>;

    // ── 지정석 선점 ──
    /// 좌석 선점 시도 — `SET NX EX` 의미. 1인 상한(max_per_user)도 원자적으로 검사.
    fn hold_seat<'a>(
        &'a self,
        slot: i64,
        seat: &'a str,
        holder: &'a str,
        ttl_secs: u64,
        max_per_user: u32,
    ) -> RsvFuture<'a, HoldOutcome>;
    /// 소유자 본인일 때만 해제 (Lua check-and-del 의미). 반환: 실제로 해제됐는가.
    fn release_hold<'a>(&'a self, slot: i64, seat: &'a str, holder: &'a str) -> RsvFuture<'a, bool>;
    /// 확정 직전 검증 — 내 유효한 선점이면 grace만큼 연장하고 true (PG 기록 동안 만료 방지).
    fn confirm_hold<'a>(
        &'a self,
        slot: i64,
        seat: &'a str,
        holder: &'a str,
        grace_secs: u64,
    ) -> RsvFuture<'a, bool>;
    /// 슬롯의 활성 선점 목록 (seat, holder) — 좌석맵 렌더용.
    fn held_seats<'a>(&'a self, slot: i64) -> RsvFuture<'a, Vec<(String, String)>>;

    // ── 수량형 재고 ──
    /// 재고 카운터 시드 — 없을 때만 설정(SET NX 의미). remain = capacity - 확정 판매분.
    fn ensure_stock<'a>(&'a self, slot: i64, remain: i64) -> RsvFuture<'a, ()>;
    /// 잔여 조회 — 시드 전이면 None.
    fn remaining<'a>(&'a self, slot: i64) -> RsvFuture<'a, Option<i64>>;
    /// 조회-판단-차감 원자 실행 (Lua stock_decr 의미 = domain::decr_stock).
    fn decr_stock<'a>(&'a self, slot: i64, qty: i64) -> RsvFuture<'a, StockOutcome>;
    /// 취소/실패 복원 — 정원 상한 내로 (domain::restore_stock).
    fn restore_stock<'a>(&'a self, slot: i64, qty: i64, capacity: i64) -> RsvFuture<'a, i64>;
}

/// 기동 조립 — REDIS_URL이 있으면 Redis, 없으면 InMemory (소셜 로그인 D-087의
/// "미설정이면 미노출"과 같은 패턴). Redis 접속 실패는 기동 실패로 취급한다:
/// 설정해 놓고 조용히 InMemory로 강등되면 다중 인스턴스에서 정합성이 깨진다(무침묵, D-101).
pub async fn from_config(config: &crate::config::Config) -> anyhow::Result<std::sync::Arc<dyn ReservationStore>> {
    if config.redis_url.is_empty() {
        return Ok(std::sync::Arc::new(InMemoryReservationStore::new()));
    }
    #[cfg(feature = "redis")]
    {
        let store = redis_store::RedisReservationStore::connect(&config.redis_url).await?;
        tracing::info!("[reserve] Redis 스토어 연결: {}", config.redis_url);
        Ok(std::sync::Arc::new(store))
    }
    #[cfg(not(feature = "redis"))]
    {
        anyhow::bail!(
            "REDIS_URL이 설정됐지만 redis feature 없이 빌드됐습니다 — \
             `--features ondol-core/redis`로 빌드하거나 REDIS_URL을 제거하세요"
        )
    }
}

/// admission 워커 advisory lock 키 (D-025) — 다중 인스턴스 중 1개만 입장 처리.
///
/// 727_005 는 집필 워커(`book::worker`)가 쓰고 있었다 — **키가 겹치면 서로를 막는다**.
/// 집필 워커는 LLM 왕복 때문에 한 틱이 수 분이라, 겹친 동안 입장 처리가 통째로 멈췄다 (D-180).
const LOCK_RESERVE_ADMIT: i64 = 727_006;

/// 대기열 입장 처리 1틱 (R3) — 판매 중이고 대기열을 운영하는 슬롯마다 초당 k명을
/// ZPOPMIN으로 입장시킨다. `spawn_periodic("reserve-admit", 1초)`가 호출.
/// 슬롯이 없으면 락도 잡지 않고 즉시 반환(평상시 비용 ≈ SELECT 1회).
pub async fn admission_tick(state: &crate::AppState) -> anyhow::Result<()> {
    let slots: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM reservation_slots
         WHERE queue_enabled AND is_active AND open_at <= now()
           AND (close_at IS NULL OR close_at > now())",
    )
    .fetch_all(&state.pool)
    .await?;
    if slots.is_empty() {
        return Ok(());
    }
    let mut conn = state.pool.acquire().await?;
    let (got,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
        .bind(LOCK_RESERVE_ADMIT)
        .fetch_one(&mut *conn)
        .await?;
    if !got {
        return Ok(()); // 다른 인스턴스가 처리 중
    }
    let result = async {
        for (id,) in &slots {
            let n = state
                .reserve
                .admit_batch(
                    *id,
                    state.config.reserve_admit_per_sec,
                    state.config.reserve_admission_ttl_secs,
                )
                .await?;
            if n > 0 {
                tracing::debug!("[reserve-admit] slot {id}: {n}명 입장");
            }
        }
        Ok(())
    }
    .await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(LOCK_RESERVE_ADMIT)
        .execute(&mut *conn)
        .await;
    result
}

// ════════════════════════════════════════════════════════════════════════
// InMemory 구현 — 단일 서버(R1) 기본값. RateLimiter(D-040)와 같은 급의 주입 상태.
// ════════════════════════════════════════════════════════════════════════

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::domain::reservation as dom;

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

#[cfg(feature = "redis")]
mod redis_store {
    use super::*;
    use redis::aio::ConnectionManager;
    use redis::{AsyncCommands, Script};

    /// 키 설계 — slot을 해시태그로 묶어 Cluster 전환 시에도 다중 키 Lua가 한 슬롯에 놓인다.
    fn k_queue(slot: i64) -> String { format!("rsv:{{{slot}}}:q") }
    fn k_adm(slot: i64, user: &str) -> String { format!("rsv:{{{slot}}}:adm:{user}") }
    fn k_hold(slot: i64, seat: &str) -> String { format!("rsv:{{{slot}}}:hold:{seat}") }
    fn k_helds(slot: i64) -> String { format!("rsv:{{{slot}}}:helds") }
    fn k_mine(slot: i64, holder: &str) -> String { format!("rsv:{{{slot}}}:mine:{holder}") }
    fn k_stock(slot: i64) -> String { format!("rsv:{{{slot}}}:stock") }

    /// 좌석 선점: 1인 상한 검사 + SET NX EX + 좌석맵 인덱스(helds)·내 선점(mine) 갱신을 원자로.
    /// 반환 1=선점, 0=이미 선점됨, -1=상한 초과.
    const LUA_HOLD: &str = r#"
        local time = redis.call('TIME')
        local now_ms = time[1] * 1000 + math.floor(time[2] / 1000)
        redis.call('ZREMRANGEBYSCORE', KEYS[3], '-inf', now_ms)
        if tonumber(redis.call('ZCARD', KEYS[3])) >= tonumber(ARGV[3]) then return -1 end
        if redis.call('SET', KEYS[1], ARGV[1], 'NX', 'EX', ARGV[2]) then
            local exp = now_ms + tonumber(ARGV[2]) * 1000
            redis.call('HSET', KEYS[2], ARGV[4], ARGV[1] .. '|' .. exp)
            redis.call('ZADD', KEYS[3], exp, ARGV[4])
            redis.call('PEXPIREAT', KEYS[3], exp + 60000)
            return 1
        end
        return 0
    "#;

    /// 소유자 검증 해제(check-and-del) — GET/DEL을 나누면 만료→타인 선점된 키를 지우는 사고가 난다.
    const LUA_RELEASE: &str = r#"
        if redis.call('GET', KEYS[1]) == ARGV[1] then
            redis.call('DEL', KEYS[1])
            redis.call('HDEL', KEYS[2], ARGV[2])
            redis.call('ZREM', KEYS[3], ARGV[2])
            return 1
        end
        return 0
    "#;

    /// 확정 직전 검증+유예 연장 — PG 기록 도중 TTL이 끊기지 않게.
    ///
    /// **파생 인덱스도 함께 옮긴다** (D-154). 예전에는 hold 키의 TTL 만 연장하고
    /// 1인 상한 판정용 `mine`(ZSet score = 만료시각)과 좌석맵 `helds`(`holder|exp`)는
    /// 그대로 뒀다. 그래서 원래 TTL 이 지나면 확정 유예 중인 좌석이 **상한 계산에서 사라져**
    /// (`ZREMRANGEBYSCORE` 가 지운다) 1인 상한을 우회할 수 있었고, 좌석맵에서도 잠깐
    /// `free` 로 깜빡였다. 세 자료구조는 같은 만료시각을 가리켜야 한다.
    ///
    /// `mine` 키의 수명은 **가장 늦은 항목 기준**으로 잡는다 — 유예(짧음)로 덮어쓰면
    /// 아직 살아 있는 다른 좌석의 상한 기록까지 조기 소멸한다.
    const LUA_CONFIRM: &str = r#"
        if redis.call('GET', KEYS[1]) == ARGV[1] then
            local time = redis.call('TIME')
            local now_ms = time[1] * 1000 + math.floor(time[2] / 1000)
            local exp = now_ms + tonumber(ARGV[2]) * 1000
            redis.call('EXPIRE', KEYS[1], ARGV[2])
            redis.call('HSET', KEYS[2], ARGV[3], ARGV[1] .. '|' .. exp)
            redis.call('ZADD', KEYS[3], exp, ARGV[3])
            local top = redis.call('ZREVRANGE', KEYS[3], 0, 0, 'WITHSCORES')
            if top[2] then
                redis.call('PEXPIREAT', KEYS[3], math.floor(tonumber(top[2])) + 60000)
            end
            return 1
        end
        return 0
    "#;

    /// 좌석맵용 활성 선점 나열 — 만료 항목은 지나는 길에 청소(진실은 hold 키 TTL).
    const LUA_HELDS: &str = r#"
        local time = redis.call('TIME')
        local now_ms = time[1] * 1000 + math.floor(time[2] / 1000)
        local all = redis.call('HGETALL', KEYS[1])
        local out = {}
        for i = 1, #all, 2 do
            local seat, v = all[i], all[i + 1]
            local bar = string.find(v, '|', 1, true)
            if bar then
                local exp = tonumber(string.sub(v, bar + 1))
                if exp and exp > now_ms then
                    out[#out + 1] = seat
                    out[#out + 1] = string.sub(v, 1, bar - 1)
                else
                    redis.call('HDEL', KEYS[1], seat)
                end
            end
        end
        return out
    "#;

    /// 재고 조회-판단-차감 원자화 (domain::decr_stock의 Lua 이식) — 부족하면 무변경 -1.
    const LUA_STOCK_DECR: &str = r#"
        local remain = tonumber(redis.call('GET', KEYS[1]) or '0')
        local qty = tonumber(ARGV[1])
        if qty > 0 and remain >= qty then
            return redis.call('DECRBY', KEYS[1], qty)
        end
        return -1
    "#;

    /// 재고 복원 — 정원 상한 내로 (domain::restore_stock의 Lua 이식).
    const LUA_STOCK_RESTORE: &str = r#"
        local cur = tonumber(redis.call('GET', KEYS[1]) or '0')
        local qty = math.max(0, tonumber(ARGV[1]))
        local new = math.min(cur + qty, tonumber(ARGV[2]))
        redis.call('SET', KEYS[1], new)
        return new
    "#;

    /// ZPOPMIN k명 + 각자 입장권 발급을 원자로 (admission 워커 전용).
    const LUA_ADMIT: &str = r#"
        local admitted = redis.call('ZPOPMIN', KEYS[1], ARGV[1])
        local n = 0
        for i = 1, #admitted, 2 do
            local user = string.match(admitted[i], '^([^:]+):') or admitted[i]
            redis.call('SET', 'rsv:{' .. ARGV[3] .. '}:adm:' .. user, admitted[i], 'EX', ARGV[2])
            n = n + 1
        end
        return n
    "#;

    pub struct RedisReservationStore {
        conn: ConnectionManager,
        hold: Script,
        release: Script,
        confirm: Script,
        helds: Script,
        stock_decr: Script,
        stock_restore: Script,
        admit: Script,
    }

    impl RedisReservationStore {
        /// 접속 + 스크립트 준비. `Script`는 EVALSHA 시도 후 NOSCRIPT면 자동 재로드한다.
        pub async fn connect(url: &str) -> anyhow::Result<Self> {
            let client = redis::Client::open(url)?;
            let conn = ConnectionManager::new(client).await?;
            Ok(Self {
                conn,
                hold: Script::new(LUA_HOLD),
                release: Script::new(LUA_RELEASE),
                confirm: Script::new(LUA_CONFIRM),
                helds: Script::new(LUA_HELDS),
                stock_decr: Script::new(LUA_STOCK_DECR),
                stock_restore: Script::new(LUA_STOCK_RESTORE),
                admit: Script::new(LUA_ADMIT),
            })
        }
    }

    impl ReservationStore for RedisReservationStore {
        fn enter_queue<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, ()> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let now_ms = chrono::Utc::now().timestamp_millis();
                // ZADD NX — 재진입해도 최초 진입 시각(=순번) 유지
                let _: i64 = redis::cmd("ZADD")
                    .arg(k_queue(slot))
                    .arg("NX")
                    .arg(now_ms)
                    .arg(token)
                    .query_async(&mut c)
                    .await?;
                Ok(())
            })
        }

        fn queue_position<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, Option<QueuePos>> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let rank: Option<u64> = c.zrank(k_queue(slot), token).await?;
                match rank {
                    None => Ok(None),
                    Some(ahead) => {
                        let total: u64 = c.zcard(k_queue(slot)).await?;
                        Ok(Some(QueuePos { ahead, total }))
                    }
                }
            })
        }

        fn leave_queue<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, ()> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let _: i64 = c.zrem(k_queue(slot), token).await?;
                Ok(())
            })
        }

        fn admit_batch<'a>(&'a self, slot: i64, k: u32, admission_ttl_secs: u64) -> RsvFuture<'a, u32> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let n: u32 = self
                    .admit
                    .key(k_queue(slot))
                    .arg(k)
                    .arg(admission_ttl_secs)
                    .arg(slot)
                    .invoke_async(&mut c)
                    .await?;
                Ok(n)
            })
        }

        fn is_admitted<'a>(&'a self, slot: i64, user_key: &'a str) -> RsvFuture<'a, bool> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let v: Option<String> = c.get(k_adm(slot, user_key)).await?;
                Ok(v.is_some())
            })
        }

        fn queue_len<'a>(&'a self, slot: i64) -> RsvFuture<'a, u64> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                Ok(c.zcard(k_queue(slot)).await?)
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
                let mut c = self.conn.clone();
                let r: i64 = self
                    .hold
                    .key(k_hold(slot, seat))
                    .key(k_helds(slot))
                    .key(k_mine(slot, holder))
                    .arg(holder)
                    .arg(ttl_secs)
                    .arg(max_per_user)
                    .arg(seat)
                    .invoke_async(&mut c)
                    .await?;
                Ok(match r {
                    1 => HoldOutcome::Acquired,
                    -1 => HoldOutcome::CapExceeded,
                    _ => HoldOutcome::Taken,
                })
            })
        }

        fn release_hold<'a>(&'a self, slot: i64, seat: &'a str, holder: &'a str) -> RsvFuture<'a, bool> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let r: i64 = self
                    .release
                    .key(k_hold(slot, seat))
                    .key(k_helds(slot))
                    .key(k_mine(slot, holder))
                    .arg(holder)
                    .arg(seat)
                    .invoke_async(&mut c)
                    .await?;
                Ok(r == 1)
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
                let mut c = self.conn.clone();
                let r: i64 = self
                    .confirm
                    .key(k_hold(slot, seat))
                    .key(k_helds(slot))
                    .key(k_mine(slot, holder))
                    .arg(holder)
                    .arg(grace_secs)
                    .arg(seat)
                    .invoke_async(&mut c)
                    .await?;
                Ok(r == 1)
            })
        }

        fn held_seats<'a>(&'a self, slot: i64) -> RsvFuture<'a, Vec<(String, String)>> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let flat: Vec<String> = self.helds.key(k_helds(slot)).invoke_async(&mut c).await?;
                Ok(flat.chunks_exact(2).map(|p| (p[0].clone(), p[1].clone())).collect())
            })
        }

        fn ensure_stock<'a>(&'a self, slot: i64, remain: i64) -> RsvFuture<'a, ()> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                // SET NX — 이미 있으면 유지(운영 중 카운터를 되돌리지 않는다)
                let _: bool = redis::cmd("SET")
                    .arg(k_stock(slot))
                    .arg(remain)
                    .arg("NX")
                    .query_async(&mut c)
                    .await?;
                Ok(())
            })
        }

        fn remaining<'a>(&'a self, slot: i64) -> RsvFuture<'a, Option<i64>> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                Ok(c.get(k_stock(slot)).await?)
            })
        }

        fn decr_stock<'a>(&'a self, slot: i64, qty: i64) -> RsvFuture<'a, StockOutcome> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let r: i64 = self.stock_decr.key(k_stock(slot)).arg(qty).invoke_async(&mut c).await?;
                Ok(if r < 0 { StockOutcome::SoldOut } else { StockOutcome::Decremented(r) })
            })
        }

        fn restore_stock<'a>(&'a self, slot: i64, qty: i64, capacity: i64) -> RsvFuture<'a, i64> {
            Box::pin(async move {
                let mut c = self.conn.clone();
                let r: i64 = self
                    .stock_restore
                    .key(k_stock(slot))
                    .arg(qty)
                    .arg(capacity)
                    .invoke_async(&mut c)
                    .await?;
                Ok(r)
            })
        }
    }
}

#[cfg(feature = "redis")]
pub use redis_store::RedisReservationStore;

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
