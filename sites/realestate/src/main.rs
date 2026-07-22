//! Ondol 파생 포트폴리오 — 부동산(직방·다방형) 스타터 (D-111).
//!
//! MVP 범위: **게시판 인프라 재사용**(각 글 = 매물). 거래유형=category(전세/월세/매매),
//! 가격·면적·층=summary/본문 규약. 진짜 매물 도메인 테이블·**지도(SDK) 연동**은 후속 심화 과제.
//! 트랙 A: `themes/realestate`(매물 카드 그리드) / 트랙 B: `fronts/realestate`. 코어 무수정.

use ondol_core::axum::extract::State;
use ondol_core::axum::response::IntoResponse;
use ondol_core::axum::routing::get;
use ondol_core::axum::{Json, Router};
use ondol_core::entities::{board_groups, boards, posts, site_settings, users};
use ondol_core::sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, Set, Statement,
};
use ondol_core::{anyhow, AppState, SiteHooks};

const DEMO_CLIENT_ID: &str = "realestate-headless";
const DEMO_CLIENT_SECRET: &str = "realestate-headless-demo-secret";

struct RealestateSite;

impl SiteHooks for RealestateSite {
    fn name(&self) -> &'static str {
        "Realestate"
    }

    /// 매물 라우트 (D-114/D-128) — 지도 핀 JSON / 구조화 검색(거래유형·면적 필터).
    fn routes(&self) -> Router<AppState> {
        Router::new()
            .route("/re/geo.json", get(geo_json))
            // 구조화 검색 (D-128) — 거래유형·면적 밴드 고급 필터. 트랙 B가 소비(geo.json 패턴).
            .route("/re/search.json", get(re_search))
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        // 매물 좌표 도메인 테이블 (D-114) — 게시글(매물)에 위경도 부여. 지도(Leaflet) 핀 소스.
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS re_geo (
                post_id BIGINT PRIMARY KEY REFERENCES posts(id) ON DELETE CASCADE,
                lat DOUBLE PRECISION NOT NULL,
                lng DOUBLE PRECISION NOT NULL
            )",
        )
        .await?;
        // 구조화 매물 상세 도메인 테이블 (D-128) — 문자열 인코딩(summary) 대신 컬럼으로.
        // 면적(㎡)·층·지역구를 컬럼화해 면적 밴드 등 고급 필터의 소스가 된다.
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS re_details (
                post_id BIGINT PRIMARY KEY REFERENCES posts(id) ON DELETE CASCADE,
                deal TEXT NOT NULL DEFAULT '',
                price TEXT NOT NULL DEFAULT '',
                area_m2 DOUBLE PRECISION NOT NULL DEFAULT 0,
                floor INTEGER NOT NULL DEFAULT 0,
                district TEXT NOT NULL DEFAULT ''
            )",
        )
        .await?;
        seed_listings(db).await?;
        seed_geo(db).await?;
        seed_re_details(db).await?;
        backfill_covers(db).await?;
        seed_headless_client(db).await
    }
}

/// 구조화 검색 (D-128) — 거래유형(deal)·면적 밴드(area: small≤40 / medium 40~70 / large>70) 필터.
/// 게시글 + re_details 조인. 트랙 B의 면적 필터가 이 계약을 소비한다.
async fn re_search(
    State(state): State<AppState>,
    ondol_core::axum::extract::Query(q): ondol_core::axum::extract::Query<
        std::collections::HashMap<String, String>,
    >,
) -> impl IntoResponse {
    #[derive(ondol_core::serde::Serialize)]
    #[serde(crate = "ondol_core::serde")]
    struct Listing {
        id: i64,
        title: String,
        deal: String,
        price: String,
        area_m2: f64,
        floor: i32,
        district: String,
        cover: String,
    }
    // (id, title, deal, price, area_m2, floor, district, cover)
    type Row = (i64, String, String, String, f64, i32, String, String);
    let deal = q.get("deal").cloned().unwrap_or_default();
    // 면적 밴드 → [min, max) 경계(㎡). 미지정이면 전체.
    let (amin, amax): (f64, f64) = match q.get("area").map(String::as_str) {
        Some("small") => (0.0, 40.0),
        Some("medium") => (40.0, 70.0),
        Some("large") => (70.0, 1e9),
        _ => (0.0, 1e9),
    };
    let rows: Vec<Row> = ondol_core::sqlx::query_as(
        "SELECT p.id, p.title, COALESCE(d.deal, p.category), COALESCE(d.price,''),
                COALESCE(d.area_m2,0), COALESCE(d.floor,0), COALESCE(d.district,''), p.cover_image
         FROM posts p
         JOIN boards b ON b.id = p.board_id AND b.slug = 'listings' AND b.list_level <= 1
         LEFT JOIN re_details d ON d.post_id = p.id
         WHERE NOT p.is_secret AND NOT p.is_draft
           AND ($1 = '' OR p.category = $1)
           AND COALESCE(d.area_m2,0) >= $2 AND COALESCE(d.area_m2,0) < $3
         ORDER BY p.id DESC LIMIT 100",
    )
    .bind(&deal)
    .bind(amin)
    .bind(amax)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let listings: Vec<Listing> = rows
        .into_iter()
        .map(|(id, title, deal, price, area_m2, floor, district, cover)| Listing {
            id,
            title,
            deal,
            price,
            area_m2,
            floor,
            district,
            cover,
        })
        .collect();
    Json(listings)
}

/// 데모 매물의 문자열 메타(summary "가격 · 면적㎡ · 층 · 지역구 동")를 구조화 컬럼으로 파싱.
/// 제목 매칭 멱등(구조화 도입 전 시드된 기존 DB에도 보강).
async fn seed_re_details(db: &DatabaseConnection) -> anyhow::Result<()> {
    let rows: Vec<(i64, String, String)> = ondol_core::sqlx::query_as(
        "SELECT p.id, p.category, p.summary FROM posts p JOIN boards b ON b.id = p.board_id
         WHERE b.slug = 'listings' AND p.summary <> ''",
    )
    .fetch_all(&db.get_postgres_connection_pool().clone())
    .await
    .unwrap_or_default();
    for (post_id, deal, summary) in rows {
        // "가격 · 면적㎡ · 층 · 지역구 동"
        let parts: Vec<&str> = summary.split(" · ").map(str::trim).collect();
        let price = parts.first().copied().unwrap_or("").to_string();
        let area_m2: f64 = parts
            .get(1)
            .and_then(|s| s.trim_end_matches('㎡').trim().parse::<f64>().ok())
            .unwrap_or(0.0);
        let floor: i32 = parts
            .get(2)
            .and_then(|s| s.trim_end_matches('층').trim().parse::<i32>().ok())
            .unwrap_or(0);
        // 지역: "강남구 역삼동"에서 첫 토큰(구) 채택
        let district = parts
            .get(3)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("")
            .to_string();
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO re_details (post_id, deal, price, area_m2, floor, district)
             VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (post_id) DO UPDATE SET
                deal=EXCLUDED.deal, price=EXCLUDED.price, area_m2=EXCLUDED.area_m2,
                floor=EXCLUDED.floor, district=EXCLUDED.district",
            [
                post_id.into(),
                deal.into(),
                price.into(),
                area_m2.into(),
                floor.into(),
                district.into(),
            ],
        ))
        .await?;
    }
    Ok(())
}

/// 시드 매물에 사진 부여 (D-116) — 제목 기준 멱등(사진 도입 전 시드된 기존 DB에도 적용).
async fn backfill_covers(db: &DatabaseConnection) -> anyhow::Result<()> {
    for (title, img) in [
        ("역세권 신축 오피스텔", "/themes/realestate/assets/photos/1.webp"),
        ("볕 잘 드는 투룸 빌라", "/themes/realestate/assets/photos/2.webp"),
        ("한강뷰 아파트", "/themes/realestate/assets/photos/3.webp"),
        ("리모델링 원룸", "/themes/realestate/assets/photos/4.webp"),
        ("조용한 주택가 전세", "/themes/realestate/assets/photos/5.webp"),
        ("신혼 아파트 매매", "/themes/realestate/assets/photos/6.webp"),
    ] {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE posts SET cover_image=$2 WHERE title=$1 AND cover_image=''",
            [title.into(), img.into()],
        ))
        .await?;
    }
    Ok(())
}

/// 지도 핀 소스 — 좌표 있는 공개 매물만. 가격은 summary 첫 토큰(시드 규약).
async fn geo_json(State(state): State<AppState>) -> impl IntoResponse {
    #[derive(ondol_core::serde::Serialize)]
    #[serde(crate = "ondol_core::serde")]
    struct Pin {
        id: i64,
        title: String,
        deal: String,
        price: String,
        lat: f64,
        lng: f64,
    }
    let rows: Vec<(i64, String, String, String, f64, f64)> = ondol_core::sqlx::query_as(
        "SELECT p.id, p.title, p.category, split_part(p.summary, ' · ', 1), g.lat, g.lng
         FROM posts p
         JOIN boards b ON b.id = p.board_id AND b.slug = 'listings' AND b.list_level <= 1
         JOIN re_geo g ON g.post_id = p.id
         WHERE NOT p.is_secret AND NOT p.is_draft
         ORDER BY p.id DESC LIMIT 200",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let pins: Vec<Pin> = rows
        .into_iter()
        .map(|(id, title, deal, price, lat, lng)| Pin { id, title, deal, price, lat, lng })
        .collect();
    Json(pins)
}

/// 데모 매물 좌표 시드 (D-114) — 제목 매칭으로 멱등(기존 DB에도 보강).
async fn seed_geo(db: &DatabaseConnection) -> anyhow::Result<()> {
    let coords = [
        ("역세권 신축 오피스텔", 37.5006, 127.0364), // 강남 역삼
        ("볕 잘 드는 투룸 빌라", 37.5623, 126.9250), // 마포 연남
        ("한강뷰 아파트", 37.5445, 127.0560),        // 성동 성수
        ("리모델링 원룸", 37.4784, 126.9516),        // 관악 봉천
        ("조용한 주택가 전세", 37.5686, 126.9330),   // 서대문 연희
        ("신혼 아파트 매매", 37.4857, 127.1216),     // 송파 문정
    ];
    for (title, lat, lng) in coords {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO re_geo (post_id, lat, lng)
             SELECT id, $2, $3 FROM posts WHERE title = $1
             ON CONFLICT (post_id) DO NOTHING",
            [title.into(), lat.into(), lng.into()],
        ))
        .await?;
    }
    Ok(())
}

async fn seed_listings(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group_id = match board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq("매물"))
        .one(db)
        .await?
    {
        Some(g) => g.id,
        None => {
            board_groups::ActiveModel {
                name: Set("매물".to_string()),
                sort_order: Set(3),
                ..Default::default()
            }
            .insert(db)
            .await?
            .id
        }
    };

    if boards::Entity::find()
        .filter(boards::Column::Slug.eq("listings"))
        .one(db)
        .await?
        .is_none()
    {
        boards::ActiveModel {
            slug: Set("listings".to_string()),
            name: Set("매물".to_string()),
            description: Set("전세·월세·매매 매물. 지역과 조건으로 찾아보세요.".to_string()),
            group_id: Set(Some(group_id)),
            categories: Set("전세|월세|매매".to_string()),
            skin: Set("list".to_string()),
            list_level: Set(1),
            read_level: Set(1),
            write_level: Set(2),
            comment_level: Set(1),
            download_level: Set(1),
            point_write: Set(10),
            point_comment: Set(5),
            point_download: Set(0),
            manager_id: Set(None),
            ..Default::default()
        }
        .insert(db)
        .await?;
    }

    if let Some(board) = boards::Entity::find()
        .filter(boards::Column::Slug.eq("listings"))
        .one(db)
        .await?
    {
        let has_posts = posts::Entity::find()
            .filter(posts::Column::BoardId.eq(board.id))
            .count(db)
            .await?
            > 0;
        if !has_posts {
            let admin_id = users::Entity::find()
                .filter(users::Column::Username.eq("admin"))
                .one(db)
                .await?
                .map(|u| u.id);

            // (제목, 거래유형, 가격, "면적 · 층 · 지역")
            let demo = [
                ("역세권 신축 오피스텔", "전세", "3억 2,000", "33㎡ · 12층 · 강남구 역삼동"),
                ("볕 잘 드는 투룸 빌라", "월세", "1,000 / 70", "45㎡ · 3층 · 마포구 연남동"),
                ("한강뷰 아파트", "매매", "9억 8,000", "84㎡ · 15층 · 성동구 성수동"),
                ("리모델링 원룸", "월세", "500 / 55", "23㎡ · 5층 · 관악구 봉천동"),
                ("조용한 주택가 전세", "전세", "4억 5,000", "59㎡ · 2층 · 서대문구 연희동"),
                ("신혼 아파트 매매", "매매", "6억 2,000", "74㎡ · 9층 · 송파구 문정동"),
            ];
            for (title, deal, price, detail) in demo {
                // 본문 첫 줄 = "거래유형 가격" 메타, 둘째 줄 = 면적/층/지역.
                let content = format!("{deal} {price}\n{detail}\n\n채광과 교통이 좋은 매물입니다. 방문 예약 후 확인하세요.");
                posts::ActiveModel {
                    board_id: Set(board.id),
                    user_id: Set(admin_id),
                    guest_name: Set(String::new()),
                    guest_password: Set(String::new()),
                    title: Set(title.to_string()),
                    content: Set(content),
                    category: Set(deal.to_string()),
                    summary: Set(format!("{price} · {detail}")),
                    cover_image: Set(String::new()),
                    ..Default::default()
                }
                .insert(db)
                .await?;
            }
        }
    }

    if site_settings::Entity::find_by_id("seeded_realestate".to_string())
        .one(db)
        .await?
        .is_none()
    {
        match site_settings::Entity::find_by_id("theme".to_string())
            .one(db)
            .await?
        {
            Some(existing) => {
                let mut am: site_settings::ActiveModel = existing.into();
                am.value = Set("realestate".to_string());
                am.update(db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set("theme".to_string()),
                    value: Set("realestate".to_string()),
                }
                .insert(db)
                .await?;
            }
        }
        site_settings::ActiveModel {
            key: Set("seeded_realestate".to_string()),
            value: Set("1".to_string()),
        }
        .insert(db)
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
            "Realestate Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "board:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(RealestateSite).await
}
