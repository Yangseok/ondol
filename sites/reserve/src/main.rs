//! Ondol 파생 포트폴리오 — 예약·예매(공연/경기 좌석) 스타터 (D-111/D-112).
//! 예약/예매 컨텍스트(D-104) 재사용: reservation_slots·reservation_seats·bookings + Redis 선점.
//! 트랙 A: 기존 /reserve flow(좌석 선택·대기열)를 `themes/reserve`로 리스타일.
//! 트랙 B: 코어 신규 공개 읽기 API(/api/v1/reserve/*, D-112)로 회차·좌석 가용성 렌더 → 예매는 서버 flow.

use ondol_core::sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use ondol_core::{anyhow, SiteHooks};

const DEMO_CLIENT_ID: &str = "reserve-headless";
const DEMO_CLIENT_SECRET: &str = "reserve-headless-demo-secret";

struct ReserveSite;

impl SiteHooks for ReserveSite {
    fn name(&self) -> &'static str {
        "Reserve"
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_reserve(db).await?;
        seed_grades(db).await?;
        seed_headless_client(db).await
    }
}

/// 좌석 등급별 가격 (D-118) — 시드 공연에 VIP/R/S 차등가. 멱등(기존 DB에도 적용).
async fn seed_grades(db: &DatabaseConnection) -> anyhow::Result<()> {
    db.execute_unprepared(
        "INSERT INTO reservation_grades (slot_id, grade, price)
         SELECT s.id, g.grade, g.price
         FROM reservation_slots s,
              (VALUES ('VIP', 180000::BIGINT), ('R', 129000), ('S', 89000)) AS g(grade, price)
         WHERE s.title = '여름밤 오케스트라' AND s.capacity IS NULL
         ON CONFLICT DO NOTHING",
    )
    .await?;
    Ok(())
}

async fn seed_reserve(db: &DatabaseConnection) -> anyhow::Result<()> {
    let has = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM reservation_slots LIMIT 1".to_string(),
        ))
        .await?
        .is_some();
    if !has {
        // 지정석형 회차(capacity NULL). 판매는 이미 개시(open_at 과거), 공연은 다음 주.
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO reservation_slots(title, description, venue, starts_at, open_at, price, capacity, is_active)
             VALUES('여름밤 오케스트라', '한여름 밤의 클래식 갈라 콘서트.', '예술의전당 콘서트홀',
                    now() + interval '7 days', now() - interval '1 day', 99000, NULL, TRUE)"
                .to_string(),
        ))
        .await?;

        let slot_id: i64 = db
            .query_one(Statement::from_string(
                DatabaseBackend::Postgres,
                "SELECT id FROM reservation_slots ORDER BY id DESC LIMIT 1".to_string(),
            ))
            .await?
            .and_then(|r| r.try_get::<i64>("", "id").ok())
            .unwrap_or_default();

        // 등급별 좌석: VIP/R/S 각 8석. seat_no 접두(VIP-/R-/S-)로 등급 표현.
        for grade in ["VIP", "R", "S"] {
            for n in 1..=8 {
                let seat_no = format!("{grade}-{n:02}");
                db.execute(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "INSERT INTO reservation_seats(slot_id, seat_no) VALUES($1,$2) ON CONFLICT DO NOTHING",
                    [slot_id.into(), seat_no.into()],
                ))
                .await?;
            }
        }

        // 매진 표시용으로 몇 좌석을 admin 예매로 채운다(있으면).
        let admin_id: Option<i64> = db
            .query_one(Statement::from_string(
                DatabaseBackend::Postgres,
                "SELECT id FROM users WHERE username='admin' LIMIT 1".to_string(),
            ))
            .await?
            .and_then(|r| r.try_get::<i64>("", "id").ok());
        if let Some(uid) = admin_id {
            for seat in ["VIP-03", "R-05", "S-02", "S-03"] {
                db.execute(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "INSERT INTO bookings(slot_id, seat_no, qty, user_id, status, booking_no)
                     VALUES($1,$2,1,$3,'confirmed',$4) ON CONFLICT DO NOTHING",
                    [
                        slot_id.into(),
                        seat.into(),
                        uid.into(),
                        format!("DEMO-{slot_id}-{seat}").into(),
                    ],
                ))
                .await?;
            }
        }
    }

    // 기간형(숙박, D-113) 데모 — kind='stay' 회차가 없을 때만 (기존 DB에도 보강)
    let has_stay = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM reservation_slots WHERE kind='stay' LIMIT 1".to_string(),
        ))
        .await?
        .is_some();
    if !has_stay {
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO reservation_slots(title, description, venue, starts_at, open_at, price, capacity, kind, is_active)
             VALUES('바다뷰 스테이 — 성산', '창문 가득 일출봉이 보이는 독채 스테이. 1박 기준 가격입니다.',
                    '제주 성산읍', NULL, now() - interval '1 day', 120000, 3, 'stay', TRUE)"
                .to_string(),
        ))
        .await?;
    }

    // 여행/정원형 데모 — 좌석 없는 수량 예약(하나투어형 상품 카드) 회차가 없을 때만
    let has_tour = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM reservation_slots WHERE kind='event' AND capacity IS NOT NULL LIMIT 1".to_string(),
        ))
        .await?
        .is_some();
    if !has_tour {
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO reservation_slots(title, description, venue, starts_at, open_at, price, capacity, kind, is_active)
             VALUES('제주 미식 버스투어 (1일)', '해녀의 부엌부터 동문시장까지, 가이드와 함께하는 하루.',
                    '제주 출발', now() + interval '14 days', now() - interval '1 day', 59000, 20, 'event', TRUE)"
                .to_string(),
        ))
        .await?;
    }

    // 첫 시드에서만 트랙 A 테마 활성.
    let seeded = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM site_settings WHERE key='seeded_reserve_site'".to_string(),
        ))
        .await?
        .is_some();
    if !seeded {
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO site_settings(key, value) VALUES('theme','reserve')
             ON CONFLICT (key) DO UPDATE SET value='reserve'"
                .to_string(),
        ))
        .await?;
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO site_settings(key, value) VALUES('seeded_reserve_site','1')
             ON CONFLICT (key) DO NOTHING"
                .to_string(),
        ))
        .await?;
    }

    Ok(())
}

async fn seed_headless_client(db: &DatabaseConnection) -> anyhow::Result<()> {
    let exists = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            format!("SELECT 1 FROM api_clients WHERE client_id = '{DEMO_CLIENT_ID}'"),
        ))
        .await?
        .is_some();
    if exists {
        return Ok(());
    }
    let secret_hash = ondol_core::bcrypt::hash(DEMO_CLIENT_SECRET, ondol_core::bcrypt::DEFAULT_COST)?;
    db.execute(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO api_clients(client_id, secret_hash, name, description, scopes, write_mode, is_active, verified, is_test)
         VALUES($1,$2,$3,$4,$5,'user',TRUE,TRUE,TRUE)",
        [
            DEMO_CLIENT_ID.into(),
            secret_hash.into(),
            "Reserve Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "reserve:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(ReserveSite).await
}
