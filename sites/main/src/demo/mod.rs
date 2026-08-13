//! 종합 데모 콘텐츠 시드 (D-238) — `sites/main` 전용.
//!
//! # 파생 사이트를 시작한다면
//!
//! `init_db()` 안의 **`demo::seed_all(db).await` 한 줄을 지운다.** 그러면 빈 사이트가 된다.
//! (`content/` 폴더와 이 모듈도 함께 지우면 바이너리에서 3MB 가 빠진다.)
//!
//! # 왜 코어가 아니라 여기인가
//!
//! 이 저장소는 파생 서비스의 뼈대다(D-026). 데모 콘텐츠가 코어 `db.rs::seed` 로 새면
//! 모든 파생 사이트가 "자유게시판에 낯선 글 73건"을 떠안는다. 그래서 선이 하나 있다:
//!
//! ```text
//! 코어 db.rs::seed     골격만 — 관리자 1 · 게시판 3 · 메뉴(feature 조건부) · 기본 페이지
//! 여기 demo::seed_all  데모 전부 — 회원 12 · 글 73 · 상품 12 · 위키 14 · 책 3 · 배너 3
//! ```
//!
//! # 멱등
//!
//! 각 영역은 **비어 있을 때만** 넣는다(코어 시드와 같은 규약). 기동마다 도는 코드라
//! 두 번 돌아도 중복이 생기지 않아야 한다.

use ondol_core::anyhow;
use ondol_core::chrono::{DateTime, Duration, FixedOffset, Utc};
use ondol_core::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseBackend,
    DatabaseConnection, EntityTrait, QueryFilter, Statement,
};

mod board;
mod commerce;
mod content;
mod knowledge;

/// 데모 회원의 비밀번호 환경변수. 미설정이면 **아무도 모르는 무작위 값**이 된다 —
/// 시드 계정은 글의 작성자이지 로그인해 쓰라고 만든 계정이 아니다.
const DEMO_PASSWORD_ENV: &str = "DEMO_USER_PASSWORD";

/// 데모 사진이 `uploads/` 안에서 사는 곳.
pub const PHOTO_DIR: &str = "demo";

/// 데모 전체를 적재한다. 순서에 의미가 있다 — 회원과 사진이 먼저 있어야 나머지가 참조한다.
pub async fn seed_all(db: &DatabaseConnection) -> anyhow::Result<()> {
    let files = file_store()?;
    let saved = save_photos(&files).await?;
    if saved > 0 {
        tracing::info!("데모 사진 {saved}장을 uploads/{PHOTO_DIR}/ 에 넣었다");
    }

    // SeaORM 커넥션이 감싸고 있는 풀을 그대로 쓴다 (번역 행은 sqlx 경로로 쓴다, D-244)
    let pool = db.get_postgres_connection_pool();
    let users = seed_users(db).await?;
    board::seed(db, pool, &users).await?;
    commerce::seed(db, &users).await?;
    knowledge::seed(db, &users).await?;
    activate_theme(db).await
}

/// 편집형 홈은 `themes/main` 이 있어야 성립한다 — 코어 기본 홈은 게시판 목록형이다.
///
/// 코어 시드가 `theme = default` 를 이미 넣어 두므로 "값이 없을 때만" 으로는 절대 안 걸린다.
/// 대신 **한 번만 적용하고 플래그를 남긴다**(코어의 메뉴 1회 보강과 같은 패턴) — 관리자가
/// 나중에 다른 테마로 바꿔도 기동할 때마다 되돌리지 않는다.
const THEME_FLAG: &str = "seeded_main_theme";

async fn activate_theme(db: &DatabaseConnection) -> anyhow::Result<()> {
    use ondol_core::entities::site_settings;
    if site_settings::Entity::find_by_id(THEME_FLAG.to_string()).one(db).await?.is_some() {
        return Ok(());
    }
    match site_settings::Entity::find_by_id("theme".to_string()).one(db).await? {
        Some(row) => {
            let mut m: site_settings::ActiveModel = row.into();
            m.value = Set("main".to_string());
            m.update(db).await?;
        }
        None => {
            site_settings::ActiveModel {
                key: Set("theme".to_string()),
                value: Set("main".to_string()),
            }
            .insert(db)
            .await?;
        }
    }
    site_settings::ActiveModel { key: Set(THEME_FLAG.to_string()), value: Set("1".to_string()) }
        .insert(db)
        .await?;
    Ok(())
}

/// 업로드 저장소를 얻는다.
///
/// `SiteHooks::init_db` 는 `AppState` 가 조립되기 **전에** 돌기 때문에 `state.files` 가 아직
/// 없다. 그래서 같은 설정으로 같은 포트를 한 번 더 만든다 — 파일을 `tokio::fs` 로 직접
/// 만지지 않기 위해서다(D-082). 기동 경로라 env 를 읽어도 된다(D-090 은 요청 경로 금지).
fn file_store() -> anyhow::Result<std::sync::Arc<dyn ondol_core::storage::FileStore>> {
    ondol_core::storage::from_config(&ondol_core::config::Config::from_env())
}

/// 임베드된 사진을 업로드 저장소로 옮긴다. 이미 있으면 건너뛴다.
async fn save_photos(
    files: &std::sync::Arc<dyn ondol_core::storage::FileStore>,
) -> anyhow::Result<usize> {
    let mut saved = 0;
    for f in content::PHOTOS.files() {
        let Some(name) = f.path().file_name().and_then(|n| n.to_str()) else { continue };
        let rel = format!("{PHOTO_DIR}/{name}");
        if files.read(&rel).await.is_ok() {
            continue;
        }
        files.save(&rel, f.contents()).await?;
        saved += 1;
    }
    Ok(saved)
}

/// 닉네임 → user_id. 글·댓글·후기가 작성자를 이걸로 찾는다.
pub type Authors = std::collections::HashMap<String, i64>;

async fn seed_users(db: &DatabaseConnection) -> anyhow::Result<Authors> {
    let file: content::UserFile = toml::from_str(content::USERS)?;

    // 12명이 같은 해시를 쓴다 — bcrypt 는 한 번이 250ms 라 12번 돌리면 기동이 3초 늘어난다.
    let password = std::env::var(DEMO_PASSWORD_ENV)
        .ok()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    let hash = ondol_core::bcrypt::hash(&password, ondol_core::bcrypt::DEFAULT_COST)?;

    let mut authors = Authors::new();
    for u in &file.user {
        use ondol_core::entities::users;
        let existing = users::Entity::find()
            .filter(users::Column::Username.eq(u.username.clone()))
            .one(db)
            .await?;
        let id = match existing {
            Some(row) => row.id,
            None => {
                users::ActiveModel {
                    username: Set(u.username.clone()),
                    password_hash: Set(hash.clone()),
                    nickname: Set(u.nickname.clone()),
                    email: Set(u.email.clone()),
                    level: Set(u.level),
                    point: Set(u.point),
                    email_verified: Set(true),
                    created_at: Set(days_ago(u.joined_days_ago, 0)),
                    ..Default::default()
                }
                .insert(db)
                .await?
                .id
            }
        };
        authors.insert(u.nickname.clone(), id);
    }
    Ok(authors)
}

/// `days` 일 전의 시각. `spread` 로 분 단위를 흩어 놓는다 — 전부 정각이면 목록이
/// 데이터처럼 보이지 않고 표처럼 보인다. 재기동해도 같은 값이 나오도록 결정적으로 흩는다.
pub fn days_ago(days: i64, spread: i64) -> DateTime<FixedOffset> {
    let minutes = (spread * 37) % 1_380 + 30;
    (Utc::now() - Duration::days(days) - Duration::minutes(minutes)).fixed_offset()
}

/// `hours` 시간 전.
pub fn hours_ago(hours: i64) -> DateTime<FixedOffset> {
    (Utc::now() - Duration::hours(hours)).fixed_offset()
}

/// `days` 일 뒤 `HH:MM`(사이트 시간대 아님 — UTC 기준의 어림값. 데모 표시용).
pub fn days_ahead(days: i64, hhmm: &str) -> DateTime<FixedOffset> {
    let (h, m) = hhmm.split_once(':').unwrap_or(("12", "00"));
    let base = (Utc::now() + Duration::days(days)).date_naive();
    let time = ondol_core::chrono::NaiveTime::from_hms_opt(
        h.parse().unwrap_or(12),
        m.parse().unwrap_or(0),
        0,
    )
    .unwrap_or_default();
    DateTime::<Utc>::from_naive_utc_and_offset(base.and_time(time), Utc).fixed_offset()
}

/// 업로드된 데모 사진의 **절대 경로** — `posts.cover_image`·`banners.image_url` 처럼
/// 템플릿이 그대로 `src` 에 넣는 자리에 쓴다.
pub fn photo_url(name: &str) -> String {
    format!("/uploads/{PHOTO_DIR}/{name}")
}

/// 업로드된 데모 사진의 **상대 경로** — `attachments.stored_name`·`shop_products.image`
/// 처럼 `/uploads/` 를 렌더 쪽에서 붙이는 자리에 쓴다.
pub fn photo_rel(name: &str) -> String {
    format!("{PHOTO_DIR}/{name}")
}

/// 본문(평문 문단) → HTML. 에디터가 저장하는 형태와 같게 맞춘다.
///
/// `##` 로 시작하는 줄은 소제목으로 올린다 — 위키·매거진 본문이 그 표기를 쓴다.
pub fn to_html(body: &str) -> String {
    body.trim()
        .split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|para| {
            let para = para.trim();
            match para.strip_prefix("## ") {
                Some(h) => format!("<h2>{}</h2>", escape(h)),
                None => format!("<p>{}</p>", escape(para).replace('\n', "<br>")),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 본문에 들어오는 문자열은 우리가 쓴 것이지만, 이스케이프를 건너뛰는 습관이 복사되면
/// 다음 사람이 사용자 입력에도 같은 코드를 쓴다. 여기서부터 지킨다.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 파라미터 바인딩 SQL 한 줄 실행 — 엔티티가 없는 테이블(shop/reserve/wiki/book)용.
pub async fn exec(
    db: &DatabaseConnection,
    sql: &str,
    values: Vec<ondol_core::sea_orm::Value>,
) -> anyhow::Result<()> {
    db.execute(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)).await?;
    Ok(())
}

/// 파라미터 바인딩 SQL 한 줄 실행 + 생성된 id 회수.
pub async fn exec_id(
    db: &DatabaseConnection,
    sql: &str,
    values: Vec<ondol_core::sea_orm::Value>,
) -> anyhow::Result<i64> {
    let row = db
        .query_one(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values))
        .await?
        .ok_or_else(|| anyhow::anyhow!("INSERT ... RETURNING id 가 행을 돌려주지 않았다"))?;
    Ok(row.try_get_by_index::<i64>(0)?)
}

/// 테이블이 비어 있는가 — 각 영역 시드의 멱등 가드.
pub async fn is_empty(db: &DatabaseConnection, table: &str) -> anyhow::Result<bool> {
    let row = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            format!("SELECT COUNT(*)::BIGINT FROM {table}"),
        ))
        .await?;
    Ok(row.map(|r| r.try_get_by_index::<i64>(0).unwrap_or(0)).unwrap_or(0) == 0)
}
