-- 예약·예매 (D-104): 회차/좌석/예매 원장.
-- Redis는 경합 중재(대기열·선점·재고 카운터)만 담당하고, 확정 예매의 진실은 이 테이블이다.
-- bookings의 UNIQUE (slot_id, seat_no)가 이중 예매의 최종 방어선 — Redis 유실에도 안전.

CREATE TABLE IF NOT EXISTS reservation_slots (
    id BIGSERIAL PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    venue TEXT NOT NULL DEFAULT '',
    starts_at TIMESTAMPTZ,                        -- 행사(수업) 시각 — 표시용
    open_at TIMESTAMPTZ NOT NULL,                 -- 판매 개시 (UTC 저장, D-006)
    close_at TIMESTAMPTZ,                         -- 판매 마감 (NULL = 매진까지)
    capacity BIGINT,                              -- 정원형 총 수량 (지정석형이면 NULL)
    price BIGINT NOT NULL DEFAULT 0,              -- 좌석/1매 가격 (파생에서 등급제로 확장)
    queue_enabled BOOLEAN NOT NULL DEFAULT FALSE, -- R3 대기열 사용 여부
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 지정석형 좌석 정의. seat_no 표기("A-01" 등)는 파생 사이트 소관.
CREATE TABLE IF NOT EXISTS reservation_seats (
    slot_id BIGINT NOT NULL REFERENCES reservation_slots(id) ON DELETE CASCADE,
    seat_no TEXT NOT NULL,
    PRIMARY KEY (slot_id, seat_no)
);

CREATE TABLE IF NOT EXISTS bookings (
    id BIGSERIAL PRIMARY KEY,
    slot_id BIGINT NOT NULL REFERENCES reservation_slots(id) ON DELETE CASCADE,
    seat_no TEXT,                                 -- 정원형은 NULL + qty
    qty BIGINT NOT NULL DEFAULT 1,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    status TEXT NOT NULL DEFAULT 'confirmed',     -- confirmed | canceled
    booking_no TEXT NOT NULL UNIQUE,              -- 사용자 안내용 예매번호
    payment_id BIGINT,                            -- 결제 이력 연동 지점 (D-092)
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    canceled_at TIMESTAMPTZ
);

-- ★ 이중 예매 최종 방어선: 같은 좌석의 '유효한(confirmed)' 예매는 1건만.
--   취소된 좌석은 재판매 가능해야 하므로 부분 유니크 인덱스로 건다.
CREATE UNIQUE INDEX IF NOT EXISTS uq_bookings_seat
    ON bookings (slot_id, seat_no) WHERE seat_no IS NOT NULL AND status = 'confirmed';

CREATE INDEX IF NOT EXISTS idx_bookings_user ON bookings (user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_bookings_slot ON bookings (slot_id, status);
