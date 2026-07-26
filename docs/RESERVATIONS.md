# 대규모 예약·예매 시스템 확장 선행 설계 (D-104)

> 뼈대(D-026) 위의 파생 서비스가 **공연/스포츠 예매, 수강신청, 진료·시설 예약**을 붙일 때의
> 실행 문서다. 핵심은 오픈런(판매 개시 순간의 트래픽 절벽)에서도 **이중 예매 0건 + 선착순
> 공정성**을 지키는 것이며, Redis를 "경합 중재자"로 쓰고 PostgreSQL을 원장(진실)으로 유지한다.
> ~~지금은 설계만 확정한다~~ → **뼈대에 선구현한다** (2026-07-11 사용자 결정 — 파생 사이트는
> 디자인만 교체해 즉시 사용). Redis는 docker-compose 선택 서비스, `REDIS_URL` 미설정 시
> InMemory 스토어로 동작한다. UI 목업: [RESERVATIONS-MOCKUP.html](RESERVATIONS-MOCKUP.html)

## 1. 문제 정의 — 예매는 게시판 CRUD와 무엇이 다른가

| 특성 | 게시판/상점(현행) | 예매 |
|---|---|---|
| 트래픽 형태 | 완만 | 개시 후 수 초에 절벽처럼 집중(오픈런) |
| 경합 | 낮음 (재고 차감은 상점 주문 정도) | **극단** — 같은 좌석을 수천 명이 동시 클릭 |
| 실패 허용 | 재시도 가능 | 이중 예매는 **절대 불가**, 순서 뒤집힘은 공정성 문제 |
| 상태 수명 | 영구 | 선점(hold)은 수 분짜리 휘발 상태 |

현 시스템의 관련 자산과 한계:

- **PostgreSQL 단일 원장** (D-002/D-003) — `SELECT ... FOR UPDATE`로 좌석 잠금은 가능하지만,
  오픈런에서는 잠금 대기 행렬이 커넥션 풀(D-015 `DB_MAX_CONNECTIONS`)을 고갈시켜
  **예매와 무관한 페이지까지 함께 죽는다**. 수백 동접까지는 충분, 수만 동접에는 부적합.
- **인메모리 카운터** (RateLimiter/LoginThrottle, D-040/D-059) — 단일 서버 전제. 예매 선점을
  인메모리로 하면 다중 인스턴스(D-025) 확장 시 인스턴스 간 이중 선점이 뚫린다.
- **advisory lock 워커 패턴** (D-025), **PSA 포트** (Mailer D-034 / FileStore D-082 /
  PaymentGateway D-092) — 그대로 재사용한다.

## 2. 설계 원칙

1. **Redis는 캐시가 아니라 경합 중재자다.** 선착순 판정·좌석 선점·재고 차감 같은
   "원자적 승부"만 Redis가 맡고, 확정 예매는 반드시 PG에 동기 기록한다(write-behind 금지).
2. **다층 방어**: Redis가 유실·장애를 겪어도 PG의 `UNIQUE (slot_id, seat_no)` 제약이
   이중 예매를 최종 차단한다. Redis는 성능 계층, 정합성의 최종 책임은 원장(CSRF의
   세션+미들웨어 이중 구조와 같은 정신, D-016).
3. **PSA 포트 뒤에 숨긴다** (D-034/D-082 동형): Redis 미설정 파생 사이트는 인메모리
   구현으로 그대로 동작(단일 서버 소규모 예약), `REDIS_URL` 설정 시 Redis 구현이 조립된다.
   뼈대의 이식성(D-026) — 외부 의존을 강제하지 않는다.
4. **DDD 컨텍스트** (D-036): 선점·확정·만료 규칙은 순수 도메인으로, Redis/SQL은 어댑터로.
   도메인 규칙(불변식 다수)이 명백하므로 풀 4계층 + TDD(테스트 먼저, D-103) 대상이다.
5. **단계 도입**: 파생 사이트의 규모에 맞춰 R1(PG만)→R2(선점/재고)→R3(대기열)로 켠다.
   실운영이 단일 서버로 시작하는 현실을 반영해 R1이 기본값이다.

## 3. 도메인 모델 (`domain/reservation.rs` — 순수, TDD)

```
EventSlot   회차/세션 (공연 1회, 강좌 1개, 진료 시간대). 판매 open_at/close_at
Seat        좌석 (지정석). 비지정/정원형은 Capacity(수량)로 대체
Hold        선점 — (slot, seat|qty, holder_token, expires_at). 좌석당 활성 hold 최대 1
Booking     확정 예매 — hold에서만 전이. PG 원장에 영구 기록
QueueTicket 대기열 토큰 — (slot, member, entered_at). 입장 허가 전 상태
```

**불변식** (단위 테스트 먼저 작성할 목록):
- 좌석 상태는 `available → held → booked` 단방향. `held`는 TTL 만료로만 `available` 복귀
- 한 좌석에 동시에 유효한 hold는 최대 1개 / 한 사용자의 slot당 hold 수 상한(설정)
- confirm은 "그 사용자의 유효한 hold"가 존재할 때만 성립 (만료 후 confirm 거부)
- confirm(유예 연장)은 **hold 키·1인 상한 ZSet·좌석맵 해시의 만료시각을 함께** 옮긴다 (D-154).
  하나만 연장하면 나머지가 먼저 만료돼 상한 우회·좌석맵 깜빡임이 생긴다
- 수량형 재고는 음수 불가, 복원은 차감분 이내
- 대기열 입장 허가 없이 선점 API 진입 불가 (R3 활성 시)

## 4. Redis 자료구조·명령 매핑

### 4.1 대기열(가상 대기실) — Sorted Set

오픈런의 유입 자체를 줄 세우는 계층. key `rsv:q:{slot_id}`, member는 대기 토큰
(`{user_id}:{nonce}`), score는 진입 시각(ms) — ZSet이 곧 선착순 큐다.

| 작업 | 명령 | 비고 |
|---|---|---|
| 대기열 진입 | `ZADD rsv:q:{slot} NX <now_ms> <token>` | NX — 재진입해도 순번 유지(새치기·뒤로가기 방지) |
| 내 순번 조회 | `ZRANK rsv:q:{slot} <token>` | 0-기반 → "앞에 N명" 표시. 폴링(수 초 간격) 또는 SSE |
| 전체 대기 인원 | `ZCARD rsv:q:{slot}` | 대기 화면 "현재 N명 대기 중" |
| 입장 허가(배치) | `ZPOPMIN rsv:q:{slot} <k>` | admission 워커가 초당 k명 — 뒷단 처리량으로 유량 제어 |
| 이탈/무효화 | `ZREM rsv:q:{slot} <token>` | 브라우저 이탈 heartbeat 끊김, 부정 토큰 제거 |

입장이 허가된 사용자에게는 **입장권**을 발급한다:
`SET rsv:adm:{slot}:{user} <nonce> EX {admission_ttl}` — 선점/조회 API는 이 키 존재를
미들웨어에서 검사한다(대기열 우회 차단). R3 미활성 슬롯은 이 검사를 통과 처리.

### 4.2 지정석 선점 — SET NX (원자적 이중 예매 방지)

```
SET rsv:hold:{slot}:{seat} <holder_token> NX EX <hold_ttl>
```

- **NX**: "없을 때만 저장" — 수천 명이 동시에 눌러도 정확히 1명만 성공. 이것이 지정석의
  재고 그 자체다(별도 카운터 불필요).
- **EX(TTL)**: 선점 유효시간(기본 120초 등)이 지나면 키가 스스로 소멸 = **좌석 자동 복귀**.
  TTL이 곧 보상 트랜잭션이라 청소 워커가 필요 없다.
- 해제·확정은 반드시 **소유자 검증과 원자적으로** — 아래 Lua로만 수행한다. `GET` 후 `DEL`
  두 번에 나누면 그 사이 만료→타인 선점된 키를 지우는 사고가 난다.

### 4.3 수량형 재고(비지정석·수강 정원) — Lua EVAL

조회-판단-차감을 한 스크립트로 묶어 원자화한다 (`EVALSHA`로 사전 로드):

```lua
-- stock_decr(keys: [rsv:stock:{slot}], args: [qty])
local remain = tonumber(redis.call('GET', KEYS[1]) or '0')
if remain >= tonumber(ARGV[1]) then
  return redis.call('DECRBY', KEYS[1], ARGV[1])   -- 성공: 차감 후 잔여
end
return -1                                          -- 매진: 아무것도 바꾸지 않음
```

```lua
-- hold_release(keys: [rsv:hold:{slot}:{seat}], args: [holder_token])
-- 소유자 확인 후 삭제(check-and-del) — 타인 hold 삭제 사고 방지
if redis.call('GET', KEYS[1]) == ARGV[1] then
  return redis.call('DEL', KEYS[1])
end
return 0
```

```lua
-- hold_confirm(keys: [rsv:hold:{slot}:{seat}], args: [holder_token, confirm_ttl])
-- 결제 완료 직전 호출: 소유 검증 + 만료 차단을 원자화하고, PG 기록 동안 만료되지 않게
-- 짧은 확정 유예로 연장한다. 반환 1이어야만 PG INSERT로 진행.
if redis.call('GET', KEYS[1]) == ARGV[1] then
  redis.call('EXPIRE', KEYS[1], ARGV[2])
  return 1
end
return 0
```

```lua
-- admit_batch(keys: [rsv:q:{slot}], args: [k, admission_ttl, slot_id])
-- ZPOPMIN k명 + 각자에게 입장권 발급을 한 번에 (워커 전용)
local admitted = redis.call('ZPOPMIN', KEYS[1], ARGV[1])
for i = 1, #admitted, 2 do
  local user = string.match(admitted[i], '^(%d+):')
  redis.call('SET', 'rsv:adm:' .. ARGV[3] .. ':' .. user, admitted[i], 'EX', ARGV[2])
end
return #admitted / 2
```

스크립트는 Rust 소스에 상수로 두고 기동 시 `SCRIPT LOAD` → 이후 `EVALSHA`
(NOSCRIPT 응답 시 재로드 폴백). 모든 키에 slot 해시태그를 쓰면 Redis Cluster로 가도
스크립트의 다중 키가 같은 슬롯에 놓인다: `rsv:{q}:{slot}` 형태는 구현 시 확정.

### 4.4 잔여 좌석 조회

- 수량형: `GET rsv:stock:{slot}` (stock_decr가 유지하는 카운터 그대로)
- 지정석 맵: 좌석별 hold 키 존재 여부 `MGET` + PG의 booked 집합을 겹쳐 렌더.
  좌석맵 응답은 1~2초 캐시로 오픈런 조회 부하를 흡수(정확성은 선점 시점의 SET NX가 보장
  하므로 표시용 지연은 무해 — D-074 "측정 우선" 원칙대로 실측 후 조정)

## 5. 엔드 투 엔드 흐름

```
[오픈 전]  대기열 진입(ZADD NX) ─ 폴링/SSE로 ZRANK("앞에 N명"), ZCARD 표시
[입장]     admission 워커: ZPOPMIN k/초 → 입장권 SET EX → 사용자 자동 진입
[선점]     좌석 클릭 → (입장권 미들웨어) → SET NX EX 120 → 실패: "이미 선점된 좌석"
[결제]     PaymentGateway(D-092) 결제창 → 승인 콜백
[확정]     hold_confirm(Lua)==1 → PG 트랜잭션: bookings INSERT(UNIQUE 최종 방어)
           + 결제 이력 → 성공 시 hold 키 DEL, 실패 시 hold_release + 결제 취소
[만료]     결제 미완료로 TTL 소진 → 키 자동 소멸 = 좌석 복귀 (워커 불필요)
```

**실패 모드와 대응** (모두 도메인/통합 테스트 대상):

| 상황 | 결과 | 방어 |
|---|---|---|
| 결제 도중 hold 만료 | hold_confirm이 0 반환 → 확정 거부 | 재선점 유도 + 결제는 승인 전이므로 무손실. TTL은 결제 소요보다 넉넉히 |
| PG INSERT 실패(장애) | 확정 실패 | hold_release로 좌석 반환, 결제 취소 훅. 잡큐 재시도(D-065 동형) |
| Redis 재시작(hold 유실) | 선점 상태 증발 | 좌석이 잠시 과다 노출될 뿐, 확정 시 PG UNIQUE가 이중 예매 차단 |
| Redis 완전 다운 | 예매 일시 불가 | 예매만 격리 실패(fail-closed) — 나머지 CMS는 무영향. R1 폴백 여부는 운영 선택 |
| 워커 중복 실행 | 입장 초과 | admission은 advisory lock(D-025)으로 단일 실행, ZPOPMIN 자체는 원자적 |
| 대기열 우회 호출 | 부정 선점 | 입장권 미들웨어 + WAF(D-040) + 봇 캡차(D-091)를 대기열 진입에 |

## 6. PG 원장 스키마 (구현 시, 마이그레이션 D-073)

```sql
CREATE TABLE reservation_slots (
  id BIGSERIAL PRIMARY KEY,
  title TEXT NOT NULL,             -- 회차명 (공연명+회차, 강좌명 …)
  open_at TIMESTAMPTZ NOT NULL,    -- 판매 개시 (D-006: UTC 저장)
  close_at TIMESTAMPTZ,
  capacity BIGINT,                 -- 수량형일 때 총 정원 (지정석형이면 NULL)
  queue_enabled BOOLEAN NOT NULL DEFAULT FALSE   -- R3 대기열 사용 여부
);
CREATE TABLE reservation_seats (   -- 지정석형만
  slot_id BIGINT NOT NULL REFERENCES reservation_slots(id) ON DELETE CASCADE,
  seat_no TEXT NOT NULL,           -- "A-12" 등 표기 규칙은 파생 사이트 소관
  PRIMARY KEY (slot_id, seat_no)
);
CREATE TABLE bookings (
  id BIGSERIAL PRIMARY KEY,
  slot_id BIGINT NOT NULL REFERENCES reservation_slots(id) ON DELETE CASCADE,
  seat_no TEXT,                    -- 수량형은 NULL + qty
  qty BIGINT NOT NULL DEFAULT 1,
  user_id BIGINT NOT NULL REFERENCES users(id),
  status TEXT NOT NULL DEFAULT 'confirmed',   -- confirmed | canceled
  payment_id BIGINT,               -- shop_payments 연동 (D-092)
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT uq_seat UNIQUE (slot_id, seat_no)    -- ★ 이중 예매의 최종 방어선
);
```

- 취소는 `status='canceled'` + Redis 재고 복원(수량형 `INCRBY`, 지정석은 키 없음=판매 가능).
- **대사(reconcile) 워커**: 주기적으로 `bookings` 대비 `rsv:stock` 잔여를 재계산해 편차를
  로그(D-101 — 침묵 금지)하고 보정. Redis 재시작 후 재고 카운터 재구축도 이 경로.

## 7. 포트 설계 (PSA — Mailer/FileStore/PaymentGateway와 동형)

```rust
/// 예약 경합 중재 스토어 — 구현: InMemory(기본) | Redis(REDIS_URL 설정 시)
pub trait ReservationStore: Send + Sync {
    fn enter_queue<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, ()>;
    fn queue_position<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, Option<QueuePos>>; // ZRANK+ZCARD
    fn admit_batch<'a>(&'a self, slot: i64, k: u32) -> RsvFuture<'a, u32>;                          // ZPOPMIN
    fn leave_queue<'a>(&'a self, slot: i64, token: &'a str) -> RsvFuture<'a, ()>;                   // ZREM
    fn is_admitted<'a>(&'a self, slot: i64, user: i64) -> RsvFuture<'a, bool>;
    fn hold_seat<'a>(&'a self, slot: i64, seat: &'a str, holder: &'a str) -> RsvFuture<'a, HoldResult>; // SET NX EX
    fn release_hold<'a>(&'a self, slot: i64, seat: &'a str, holder: &'a str) -> RsvFuture<'a, bool>;    // Lua
    fn confirm_hold<'a>(&'a self, slot: i64, seat: &'a str, holder: &'a str) -> RsvFuture<'a, bool>;    // Lua
    fn decr_stock<'a>(&'a self, slot: i64, qty: i64) -> RsvFuture<'a, StockResult>;                     // Lua
    fn restore_stock<'a>(&'a self, slot: i64, qty: i64) -> RsvFuture<'a, ()>;
}
```

- 박싱 future(`RsvFuture`) — Mailer(D-034)와 같은 dyn 호환 방식, async-trait 무의존.
- **InMemoryReservationStore**: `Mutex<HashMap>` + 만료 시각 — 단일 서버 파생 사이트의
  기본값(외부 의존 0, RateLimiter와 같은 급). 다중 인스턴스로 가면 Redis 구현으로 교체.
- **RedisReservationStore**: `redis` 크레이트는 **optional feature**(`ondol-core/redis`)로 —
  의존 최소주의(D-026). `.env REDIS_URL` 존재 시 기동에서 조립(소셜 로그인 D-087의
  "미설정 제공자 미노출"과 동일 패턴).
- 유스케이스(`application/reserve_seat.rs` 등)는 포트만 알고, 가짜 스토어로 단위 테스트
  (D-035 패턴 그대로).

## 8. 워커 (기존 패턴 준수)

| 워커 | 주기 | 역할 | 패턴 |
|---|---|---|---|
| admission | 1초 | `admit_batch(k)` — k는 설정(초당 입장 수) | advisory lock(D-025), tracing(D-072) |
| reconcile | 5분 | Redis 재고 vs PG bookings 대사·보정·경고 로그 | 편차를 삼키지 않는다(D-101) |

hold 만료·좌석 복귀는 **TTL이 처리하므로 워커가 없다** — 상태를 두 곳에서 관리하지 않는
가장 단순한 구조(D-026 KISS).

## 9. 단계별 도입 로드맵

| 단계 | 구성 | 감당 규모(감각치) | 켜는 조건 |
|---|---|---|---|
| **R1** | PG만: `SELECT FOR UPDATE`(수량형) / `INSERT + UNIQUE`(지정석), hold는 InMemory 스토어 | 동접 수백 (수강신청 소규모, 시설 예약) | 기본값 — 예약 컨텍스트 첫 구현과 함께 |
| **R2** | + Redis 선점(SET NX)·재고(Lua) | 동접 수천~수만 (일반 공연) | 오픈 시점 지연·타임아웃이 실측되면 (D-074: 측정 우선) |
| **R3** | + 대기열(ZSet)·admission 워커·입장권 미들웨어 | 오픈런 수십만 (대형 티켓팅) | R2로도 DB/앱이 포화하는 규모가 예고되면 |

세 단계 모두 **핸들러와 도메인은 동일**하고 포트 구현·설정만 바뀐다. R1→R2 전환은
`.env REDIS_URL` 추가, R2→R3는 슬롯의 `queue_enabled` 토글이 전부가 되도록 구현한다.

## 10. 설정 (.env — 이식성 D-026)

```
REDIS_URL=                      # 미설정 시 InMemory 스토어 (R1)
RESERVE_HOLD_TTL_SECS=120       # 좌석 선점 유효시간
RESERVE_ADMIT_PER_SEC=50        # R3: 초당 입장 허가 수
RESERVE_ADMISSION_TTL_SECS=600  # 입장권 유효시간
RESERVE_MAX_HOLDS_PER_USER=4    # 슬롯당 1인 최대 선점 수
```

## 11. 테스트 전략 (D-103 규율)

- **도메인 단위(테스트 먼저)**: 상태 전이 불변식, hold 만료 판정(시각 주입 — throttle의
  `*_at(now)` 패턴), 1인 상한, confirm 조건
- **유스케이스 단위**: 가짜 ReservationStore로 선점→확정→기록 오케스트레이션
- **동시성 통합**: InMemory/Redis 스토어에 태스크 N개가 같은 좌석을 동시 선점 → 정확히
  1승자. Redis 통합 테스트는 `TEST_REDIS_URL` 미설정 시 조용히 skip(DB skip 관례와 동일)
- **E2E**: 대기 화면 순번 표시 → 입장 → 좌석맵 선점 → 이중 클릭 시 안내 (CI는 R1 경로,
  R2/R3는 Redis 서비스 컨테이너 추가)

## 12. 보안·운영

- **봇/매크로**: 대기열 진입에 캡차(D-091 프로바이더 선택제) 옵션, WAF 레이트리밋(D-040)은
  대기열 폴링 경로를 exempt 목록에 추가(순번 조회는 고빈도가 정상)
- **우회 차단**: 선점·확정 API는 입장권 미들웨어 통과 필수(R3), holder_token은 세션 귀속
  nonce — URL로 새어도 타 세션에서 무효
- **관측**(D-072): 대기 길이(ZCARD)·입장 처리율·선점 성공률·confirm 거부율을 주기 로그로,
  매진·오픈 지연은 운영 지표의 1급 시민
- **다중 인스턴스**(D-025): Redis 자체가 공유 상태라 앱 인스턴스 수와 무관. 세션은 이미
  PG(D-017)라 추가 작업 없음

## 13. 대안 검토와 기각 사유

- **PG advisory lock/`FOR UPDATE`만으로 대규모 대응** — 잠금 대기가 커넥션 풀을 잠식해
  사이트 전체 장애로 번짐. R1 규모 한정으로만 채택
- **Kafka 등 메시지 큐 대기열** — 순번 조회(ZRANK)가 1급 요구인데 로그 큐는 임의 멤버의
  순위 조회가 부자연스러움. 운영 의존도 과중(D-026 최소의존)
- **Redis Streams** — 소비 그룹 모델이 입장 배치에 쓸 수는 있으나 역시 순번 조회가 약함.
  ZSet이 진입·순번·입장·이탈을 한 자료구조로 해결
- **Redlock(다중 Redis 분산락)** — 단일 Redis + PG UNIQUE 최종 방어로 충분한 정합성.
  복잡도 대비 이득 없음(실운영 단일 서버 출발 전제)
- **인메모리 선점을 그대로 확장** — 다중 인스턴스에서 정합성 붕괴. InMemory는 R1 전용
