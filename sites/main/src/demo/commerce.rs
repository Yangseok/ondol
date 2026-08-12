//! 상점·예약 시드 (D-238). 두 도메인 모두 feature 로 꺼질 수 있고, 꺼지면 **테이블 자체가
//! 없다**(D-163). 그래서 `#[cfg]` 로 통째로 접는다 — 없는 테이블에 INSERT 하면 기동이 죽는다.

use ondol_core::anyhow;
use ondol_core::sea_orm::DatabaseConnection;

#[allow(unused_variables)]
pub async fn seed(db: &DatabaseConnection, authors: &super::Authors) -> anyhow::Result<()> {
    #[cfg(feature = "shop")]
    shop(db, authors).await?;
    #[cfg(feature = "reserve")]
    reserve(db).await?;
    Ok(())
}

/// 상품·옵션·후기.
///
/// 목록은 `created_at DESC` 로 보여 준다 — 그래서 **파일의 첫 항목이 가장 새 상품**이 되도록
/// 뒤로 갈수록 오래된 시각을 준다. 파일을 위에서부터 읽는 사람의 기대와 화면이 같아진다.
#[cfg(feature = "shop")]
async fn shop(db: &DatabaseConnection, authors: &super::Authors) -> anyhow::Result<()> {
    use super::{content, days_ago, exec, exec_id, is_empty, photo_rel, to_html};

    if !is_empty(db, "shop_products").await? {
        return Ok(());
    }
    let file: content::ShopFile = toml::from_str(content::SHOP)?;

    let mut categories: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for (i, p) in file.product.iter().enumerate() {
        let category_id = match p.category.is_empty() {
            true => None,
            false => {
                let next = categories.len() as i64;
                let id = match categories.get(&p.category) {
                    Some(id) => *id,
                    None => {
                        let id = exec_id(
                            db,
                            "INSERT INTO shop_categories(name, sort_order) VALUES($1,$2) RETURNING id",
                            vec![p.category.clone().into(), next.into()],
                        )
                        .await?;
                        categories.insert(p.category.clone(), id);
                        id
                    }
                };
                Some(id)
            }
        };
        let product_id = exec_id(
            db,
            "INSERT INTO shop_products(category_id, name, price, stock, summary, content, image, is_active, created_at)
             VALUES($1,$2,$3,$4,$5,$6,$7,TRUE,$8) RETURNING id",
            vec![
                category_id.into(),
                p.name.clone().into(),
                // 할인가가 있으면 그게 판매가다 — 코어 스키마에 원가 컬럼이 없다.
                p.sale_price.unwrap_or(p.price).into(),
                p.stock.into(),
                p.summary.clone().into(),
                to_html(&p.body).into(),
                photo_rel(&p.image).into(),
                days_ago(i as i64 * 3, i as i64).into(),
            ],
        )
        .await?;

        for (j, name) in p.options.iter().enumerate() {
            exec(
                db,
                "INSERT INTO shop_product_options(product_id, name, extra_price, stock, sort_order)
                 VALUES($1,$2,0,$3,$4)",
                vec![product_id.into(), name.clone().into(), (p.stock / 3).into(), (j as i64).into()],
            )
            .await?;
        }
        for r in &p.review {
            let Some(user_id) = authors.get(&r.author).copied() else { continue };
            exec(
                db,
                "INSERT INTO shop_reviews(product_id, user_id, rating, content, created_at)
                 VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
                vec![
                    product_id.into(),
                    user_id.into(),
                    r.rating.into(),
                    r.body.clone().into(),
                    days_ago(r.days_ago, 0).into(),
                ],
            )
            .await?;
        }
    }
    Ok(())
}

/// 공연·전시 회차.
///
/// `reservation_slots` 는 회차가 곧 한 행이다(행사 테이블이 따로 없다) — 그래서 TOML 의
/// 행사 하나가 회차 수만큼의 행이 된다. 제목·장소·설명은 회차마다 복제된다.
///
/// 잔여 좌석은 **진짜 예매 행으로 재현한다.** `capacity - remaining` 을 그냥 빼서 보여 주는
/// 것과 달리, 예매 화면에서 실제로 그만큼 팔린 상태가 된다.
#[cfg(feature = "reserve")]
async fn reserve(db: &DatabaseConnection) -> anyhow::Result<()> {
    use super::{content, days_ahead, days_ago, exec, exec_id, is_empty, to_html};

    if !is_empty(db, "reservation_slots").await? {
        return Ok(());
    }
    let file: content::ReserveFile = toml::from_str(content::RESERVE)?;

    // 예매자로 쓸 회원 — 없으면 잔여 수량 재현은 건너뛴다(예매는 회원만 할 수 있다).
    let buyers: Vec<i64> = {
        use ondol_core::entities::users;
        use ondol_core::sea_orm::EntityTrait;
        users::Entity::find()
            .all(db)
            .await?
            .into_iter()
            .filter(|u| !u.is_admin)
            .map(|u| u.id)
            .collect()
    };

    for e in &file.event {
        let description = format!(
            "{}{}",
            if e.summary.is_empty() { String::new() } else { format!("<p>{}</p>\n", e.summary) },
            to_html(&e.body)
        );
        for s in &e.slot {
            let seated = !s.grades.is_empty();
            let slot_id = exec_id(
                db,
                "INSERT INTO reservation_slots(title, description, venue, starts_at, open_at, capacity, price, is_active)
                 VALUES($1,$2,$3,$4,$5,$6,$7,TRUE) RETURNING id",
                vec![
                    e.title.clone().into(),
                    description.clone().into(),
                    e.venue.clone().into(),
                    days_ahead(s.days_ahead, &s.time).into(),
                    days_ago(s.open_days_ago, 0).into(),
                    if seated { None } else { s.capacity }.into(),
                    if seated { s.grades.iter().map(|g| g.price).min().unwrap_or(0) } else { s.price }.into(),
                ],
            )
            .await?;

            for g in &s.grades {
                exec(
                    db,
                    "INSERT INTO reservation_grades(slot_id, grade, price) VALUES($1,$2,$3)
                     ON CONFLICT DO NOTHING",
                    vec![slot_id.into(), g.name.clone().into(), g.price.into()],
                )
                .await?;
                // 좌석 번호 규약: "등급-번호" (예: "R석-001"). 등급은 접두로 판정된다(D-118).
                for n in 1..=g.seats {
                    exec(
                        db,
                        "INSERT INTO reservation_seats(slot_id, seat_no) VALUES($1,$2)
                         ON CONFLICT DO NOTHING",
                        vec![slot_id.into(), format!("{}-{n:03}", g.name).into()],
                    )
                    .await?;
                }
            }

            if let (Some(capacity), Some(remaining)) = (s.capacity, s.remaining) {
                sell_out(db, slot_id, capacity - remaining, s.price, &buyers).await?;
            }
        }
    }
    Ok(())
}

/// 정원형 회차에서 `sold` 매를 실제 예매로 만든다. 회원 수가 모자라면 한 사람이 여러 매를 산다.
#[cfg(feature = "reserve")]
async fn sell_out(
    db: &DatabaseConnection,
    slot_id: i64,
    sold: i64,
    price: i64,
    buyers: &[i64],
) -> anyhow::Result<()> {
    if sold <= 0 || buyers.is_empty() {
        return Ok(());
    }
    let per = (sold + buyers.len() as i64 - 1) / buyers.len() as i64;
    let mut left = sold;
    for user_id in buyers {
        if left <= 0 {
            break;
        }
        let qty = per.min(left);
        // 예매번호는 도메인 규약을 그대로 쓴다(D-104) — 데모라고 다른 형식을 만들면
        // 관리자 화면에서 진짜 예매와 섞였을 때 어느 쪽이 규약인지 알 수 없게 된다.
        let no = ondol_core::domain::reservation::booking_no(
            ondol_core::chrono::Utc::now(),
            &uuid::Uuid::new_v4().simple().to_string(),
        );
        super::exec(
            db,
            "INSERT INTO bookings(slot_id, seat_no, qty, user_id, booking_no, status, price)
             VALUES($1, NULL, $2, $3, $4, 'confirmed', $5)",
            vec![slot_id.into(), qty.into(), (*user_id).into(), no.into(), price.into()],
        )
        .await?;
        left -= qty;
    }
    Ok(())
}
