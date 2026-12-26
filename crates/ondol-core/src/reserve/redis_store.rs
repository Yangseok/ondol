//! Redis 예약 스토어 (D-104, feature `redis`) — 다중 인스턴스 안전.
//!
//! 대기열은 ZSet(ZADD NX/ZRANK/ZCARD/ZPOPMIN/ZREM), 좌석 선점은 `SET NX EX`(TTL=자동 복귀),
//! 소유 검증·재고 차감은 Lua(EVALSHA)로 원자화한다.
//! `reserve.rs` 에서 갈라져 나왔다 (D-249) — 포트/구현/구현이 한 파일에 겹쳐 있었다.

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
            Ok(flat.as_chunks::<2>().0.iter().map(|[s, u]| (s.clone(), u.clone())).collect())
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
