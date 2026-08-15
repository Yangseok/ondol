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

mod in_memory;
#[cfg(feature = "redis")]
mod redis_store;

pub use in_memory::InMemoryReservationStore;
#[cfg(feature = "redis")]
pub use redis_store::RedisReservationStore;
