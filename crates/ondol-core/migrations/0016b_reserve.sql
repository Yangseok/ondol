-- 상태값 CHECK 제약 — reserve 도메인분 (D-163 분리).
--
-- 원래 `0016_status_check_constraints.sql` 한 파일이었는데, 여러 도메인의 테이블을 함께 건드려
-- 기능을 끈 빌드에서 **없는 테이블에 ALTER 를 걸어 실패**했다. 도메인별로 갈라
-- feature 게이트를 걸 수 있게 했다.
--
-- 기존 배포 DB 는 원본 파일로 이미 적용했고, 이 파일의 문장은 전부 재실행 안전
-- (`DROP CONSTRAINT IF EXISTS` + `ADD`, `CREATE INDEX IF NOT EXISTS`)이라 no-op 이다.

-- 상태값 CHECK 제약 (D-138) — 오타가 조용히 통과하던 것을 DB가 막는다.
--
-- 배경: 저장소 전체에 CHECK 제약이 0개였고 상태값은 전부 자유 TEXT 였다.
-- 특히 `bookings.status` 는 좌석 중복 방지의 **부분 유니크 인덱스 조건**에 쓰인다:
--   uq_bookings_seat ... WHERE seat_no IS NOT NULL AND status = 'confirmed'
-- 여기에 'confirmd' 같은 오타가 들어가면 그 행은 인덱스 대상에서 빠져
-- **좌석 중복 방지가 통째로 무력화**된다. 애플리케이션이 리터럴만 쓰더라도,
-- 방어선이 값의 정확성에 의존하는 이상 DB가 함께 보증해야 한다.
--
-- 기존 데이터에 어긋나는 값이 있으면 마이그레이션이 실패하므로(전진 전용, 트랜잭션 적용)
-- 먼저 정규화한다 — 알 수 없는 값은 각 도메인의 안전한 기본값으로 모은다.

-- 예약: confirmed | canceled
UPDATE bookings SET status = 'canceled'
 WHERE status NOT IN ('confirmed', 'canceled');

ALTER TABLE bookings DROP CONSTRAINT IF EXISTS ck_bookings_status;
ALTER TABLE bookings ADD CONSTRAINT ck_bookings_status
    CHECK (status IN ('confirmed', 'canceled'));
