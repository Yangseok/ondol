//! Ondol 파생 포트폴리오 — 구인구직(잡코리아·원티드형) 스타터 (D-111).
//!
//! MVP 범위: **게시판 인프라를 재사용**해 채용 공고를 다룬다(각 글 = 공고).
//! 구조화 필드(회사·지역·경력·연봉)는 category(직무) + summary/본문 규약으로 표현한다.
//! 진짜 도메인 테이블(jobs/companies/applications)·필터·지원 플로우는 후속 심화 과제.
//! 트랙 A: `themes/jobs`(공고 카드) / 트랙 B: `fronts/jobs`. 코어 무수정.

use std::collections::HashMap;

use ondol_core::axum::extract::{Path, Query, State};
use ondol_core::axum::response::{IntoResponse, Redirect, Response};
use ondol_core::axum::routing::{get, post};
use ondol_core::axum::{Form, Json, Router};
use ondol_core::entities::{board_groups, boards, posts, site_settings, users};
use ondol_core::handlers::{guard, page_context, render};
use ondol_core::sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, Set, Statement,
};
use ondol_core::tower_sessions::Session;
use ondol_core::{anyhow, AppState, SiteHooks};

const DEMO_CLIENT_ID: &str = "jobs-headless";
const DEMO_CLIENT_SECRET: &str = "jobs-headless-demo-secret";

struct JobsSite;

impl SiteHooks for JobsSite {
    fn name(&self) -> &'static str {
        "Jobs"
    }

    /// 채용 도메인 라우트 (D-114) — 공고 상세(+지원 폼) / 지원 접수 / 구조화 검색. 코어와 겹치지 않는 새 경로.
    fn routes(&self) -> Router<AppState> {
        Router::new()
            .route("/jobs/{id}", get(job_view))
            .route("/jobs/apply/{id}", post(job_apply))
            // 구조화 검색 (D-128) — 지역·경력 고급 필터. 트랙 B 프런트가 소비(re/geo.json 패턴).
            .route("/jobs/search.json", get(jobs_search))
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        // 지원(이력) 도메인 테이블 (D-114) — 사이트 전용, 멱등. 1인 1공고 1지원(UNIQUE).
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS job_applications (
                id BIGSERIAL PRIMARY KEY,
                post_id BIGINT NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
                user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                message TEXT NOT NULL DEFAULT '',
                created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                UNIQUE(post_id, user_id)
            )",
        )
        .await?;
        // 구조화 공고 상세 도메인 테이블 (D-128) — 문자열 인코딩(summary) 대신 컬럼으로.
        // 게시글(공고)을 1:1로 보강하며, 지역·경력 고급 필터의 소스가 된다.
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS job_details (
                post_id BIGINT PRIMARY KEY REFERENCES posts(id) ON DELETE CASCADE,
                company TEXT NOT NULL DEFAULT '',
                location TEXT NOT NULL DEFAULT '',
                region TEXT NOT NULL DEFAULT '',
                career TEXT NOT NULL DEFAULT '',
                salary TEXT NOT NULL DEFAULT ''
            )",
        )
        .await?;
        seed_jobs(db).await?;
        seed_job_details(db).await?;
        seed_headless_client(db).await
    }
}

/// 구조화 검색 (D-128) — 직무(cat)·지역(region)·경력(career) 필터.
/// 게시글 + job_details 조인. 트랙 B 프런트의 지역/경력 필터가 이 계약을 소비한다.
async fn jobs_search(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    #[derive(ondol_core::serde::Serialize)]
    #[serde(crate = "ondol_core::serde")]
    struct Job {
        id: i64,
        title: String,
        category: String,
        company: String,
        location: String,
        region: String,
        career: String,
        salary: String,
    }
    // (id, title, category, company, location, region, career, salary)
    type Row = (i64, String, String, String, String, String, String, String);
    let cat = q.get("cat").cloned().unwrap_or_default();
    let region = q.get("region").cloned().unwrap_or_default();
    // career 필터: "신입"이면 신입가능 공고만, "경력"이면 경력 공고만
    let career = q.get("career").cloned().unwrap_or_default();
    let rows: Vec<Row> = ondol_core::sqlx::query_as(
        "SELECT p.id, p.title, p.category,
                COALESCE(d.company,''), COALESCE(d.location,''), COALESCE(d.region,''),
                COALESCE(d.career,''), COALESCE(d.salary,'')
         FROM posts p
         JOIN boards b ON b.id = p.board_id AND b.slug = 'jobs' AND b.list_level <= 1
         LEFT JOIN job_details d ON d.post_id = p.id
         WHERE NOT p.is_secret AND NOT p.is_draft
           AND ($1 = '' OR p.category = $1)
           AND ($2 = '' OR d.region = $2)
           AND ($3 = '' OR d.career = $3)
         ORDER BY p.id DESC LIMIT 100",
    )
    .bind(&cat)
    .bind(&region)
    .bind(&career)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let jobs: Vec<Job> = rows
        .into_iter()
        .map(|(id, title, category, company, location, region, career, salary)| Job {
            id,
            title,
            category,
            company,
            location,
            region,
            career,
            salary,
        })
        .collect();
    Json(jobs)
}

/// 데모 공고의 문자열 메타(summary "회사 · 지역 · 경력 · 연봉")를 구조화 컬럼으로 파싱해 채운다.
/// 제목 매칭으로 멱등(구조화 도입 전 시드된 기존 DB에도 보강). region 은 지역 문자열에서 파생.
async fn seed_job_details(db: &DatabaseConnection) -> anyhow::Result<()> {
    let rows: Vec<(i64, String)> = ondol_core::sqlx::query_as(
        "SELECT p.id, p.summary FROM posts p JOIN boards b ON b.id = p.board_id
         WHERE b.slug = 'jobs' AND p.summary <> ''",
    )
    .fetch_all(&db.get_postgres_connection_pool().clone())
    .await
    .unwrap_or_default();
    for (post_id, summary) in rows {
        // "회사 · 지역 · 경력 · 연봉"
        let parts: Vec<&str> = summary.split(" · ").map(str::trim).collect();
        let company = parts.first().copied().unwrap_or("").to_string();
        let location = parts.get(1).copied().unwrap_or("").to_string();
        let career_raw = parts.get(2).copied().unwrap_or("").to_string();
        let salary = parts.get(3).copied().unwrap_or("").to_string();
        // region: 지역 문자열에서 대표 권역 파생(판교 우선, 그 외 서울권은 '서울')
        let region = if location.contains("판교") {
            "판교"
        } else if location.contains("서울") {
            "서울"
        } else {
            ""
        }
        .to_string();
        // career: 신입가능 여부로 정규화(고급 필터용)
        let career = if career_raw.contains("신입") { "신입가능" } else { "경력" }.to_string();
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO job_details (post_id, company, location, region, career, salary)
             VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (post_id) DO UPDATE SET
                company=EXCLUDED.company, location=EXCLUDED.location, region=EXCLUDED.region,
                career=EXCLUDED.career, salary=EXCLUDED.salary",
            [
                post_id.into(),
                company.into(),
                location.into(),
                region.into(),
                career.into(),
                salary.into(),
            ],
        ))
        .await?;
    }
    Ok(())
}

/// 공고 상세 + 지원 폼 (트랙 A) — 템플릿은 jobs 테마 패키지(themes/jobs/templates/jobs_view.html).
async fn job_view(
    State(state): State<AppState>,
    session: Session,
    Path(id): Path<i64>,
    Query(q): Query<HashMap<String, String>>,
) -> ondol_core::error::Result<Response> {
    let user = ondol_core::auth::current_user(&state.db, &session).await?;
    let row: Option<(String, String, String, String)> = ondol_core::sqlx::query_as(
        "SELECT p.title, p.content, p.category, p.summary
         FROM posts p JOIN boards b ON b.id = p.board_id
         WHERE p.id = $1 AND b.slug = 'jobs' AND NOT p.is_draft",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((title, content, category, summary)) = row else {
        return Ok(Redirect::to("/board/jobs").into_response());
    };
    let (applicants,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM job_applications WHERE post_id = $1")
            .bind(id)
            .fetch_one(&state.pool)
            .await?;
    let already = if let Some(u) = &user {
        ondol_core::sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM job_applications WHERE post_id = $1 AND user_id = $2",
        )
        .bind(id)
        .bind(u.id)
        .fetch_one(&state.pool)
        .await?
            > 0
    } else {
        false
    };
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("job_id", &id);
    ctx.insert("job_title", &title);
    ctx.insert("job_meta", &summary);
    ctx.insert("job_category", &category);
    // 본문 첫 줄은 메타(요약과 동일 규약) — 표시 본문에선 제외
    let body: String = content.split_once('\n').map(|(_, b)| b).unwrap_or("").trim().to_string();
    ctx.insert("job_body", &body);
    ctx.insert("applicants", &applicants);
    ctx.insert("already_applied", &already);
    ctx.insert("applied", &q.get("applied").map(String::as_str));
    Ok(render(&state, "jobs_view.html", &ctx)?.into_response())
}

/// 지원 접수 (회원) — 중복 지원은 UNIQUE가 거른다(ON CONFLICT DO NOTHING).
async fn job_apply(
    State(state): State<AppState>,
    guard::Member(user): guard::Member,
    Path(id): Path<i64>,
    Form(form): Form<HashMap<String, String>>,
) -> ondol_core::error::Result<Redirect> {
    let message = form.get("message").map(String::as_str).unwrap_or("").trim().to_string();
    let inserted = ondol_core::sqlx::query(
        "INSERT INTO job_applications (post_id, user_id, message)
         SELECT p.id, $2, $3 FROM posts p JOIN boards b ON b.id = p.board_id
         WHERE p.id = $1 AND b.slug = 'jobs'
         ON CONFLICT (post_id, user_id) DO NOTHING",
    )
    .bind(id)
    .bind(user.id)
    .bind(&message)
    .execute(&state.pool)
    .await?;
    let flag = if inserted.rows_affected() > 0 { "1" } else { "dup" };
    Ok(Redirect::to(&format!("/jobs/{id}?applied={flag}")))
}

async fn seed_jobs(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group_id = match board_groups::Entity::find()
        .filter(board_groups::Column::Name.eq("채용"))
        .one(db)
        .await?
    {
        Some(g) => g.id,
        None => {
            board_groups::ActiveModel {
                name: Set("채용".to_string()),
                sort_order: Set(3),
                ..Default::default()
            }
            .insert(db)
            .await?
            .id
        }
    };

    if boards::Entity::find()
        .filter(boards::Column::Slug.eq("jobs"))
        .one(db)
        .await?
        .is_none()
    {
        boards::ActiveModel {
            slug: Set("jobs".to_string()),
            name: Set("채용 공고".to_string()),
            description: Set("지금 뽑는 포지션. 직무·지역·경력으로 살펴보세요.".to_string()),
            group_id: Set(Some(group_id)),
            categories: Set("개발|디자인|마케팅|기획".to_string()),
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
        .filter(boards::Column::Slug.eq("jobs"))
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

            // (포지션, 직무, "회사 · 지역 · 경력 · 연봉")
            // summary 와 본문 첫 줄에 같은 메타를 넣어 트랙 A(list summary)·트랙 B(본문) 모두에서 보이게 한다.
            let demo = [
                ("프론트엔드 개발자", "개발", "토스뱅크 · 서울 강남 · 경력 3~5년 · 6,000만원~"),
                ("Rust 백엔드 엔지니어", "개발", "우아한형제들 · 서울 · 신입가능 · 협의"),
                ("프로덕트 디자이너", "디자인", "당근 · 서울 서초 · 경력 3년+ · 5,500만원~"),
                ("그로스 마케터", "마케팅", "리디 · 서울 · 경력 2년+ · 협의"),
                ("프로덕트 매니저", "기획", "쿠팡 · 서울 송파 · 경력 5년+ · 7,000만원~"),
                ("데이터 엔지니어", "개발", "카카오 · 판교 · 경력 3년+ · 6,500만원~"),
            ];
            for (title, category, meta) in demo {
                let content = format!("{meta}\n\n이 포지션에 지원하려면 이력서를 등록하고 지원하기를 눌러주세요.");
                posts::ActiveModel {
                    board_id: Set(board.id),
                    user_id: Set(admin_id),
                    guest_name: Set(String::new()),
                    guest_password: Set(String::new()),
                    title: Set(title.to_string()),
                    content: Set(content),
                    category: Set(category.to_string()),
                    summary: Set(meta.to_string()),
                    cover_image: Set(String::new()),
                    ..Default::default()
                }
                .insert(db)
                .await?;
            }
        }
    }

    if site_settings::Entity::find_by_id("seeded_jobs".to_string())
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
                am.value = Set("jobs".to_string());
                am.update(db).await?;
            }
            None => {
                site_settings::ActiveModel {
                    key: Set("theme".to_string()),
                    value: Set("jobs".to_string()),
                }
                .insert(db)
                .await?;
            }
        }
        site_settings::ActiveModel {
            key: Set("seeded_jobs".to_string()),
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
            "Jobs Headless Front".into(),
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)".into(),
            "board:read".into(),
        ],
    ))
    .await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(JobsSite).await
}
