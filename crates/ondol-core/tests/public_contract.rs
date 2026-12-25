//! 파생 사이트 공개 계약 (D-081/D-161) — **컴파일되는 것 자체가 검증**이다.
//!
//! 통합 테스트는 코어를 외부 크레이트로 링크하므로, 여기서 쓸 수 있는 것 = 파생 사이트가
//! 쓸 수 있는 것이다. `sites/*` 11벌이 실제로 임포트하는 것을 그대로 옮겨 놓았다.
//!
//! **이 파일이 있는 이유**: D-081 은 공개 API 를 `SiteHooks`/`run()`/`build_app()`/재노출/
//! `routes()`/`AppState 공개 필드`로 좁게 정의했는데, 코어에는 `pub` 이 892개 있었다
//! (`pub(crate)` 는 60개). **선언된 계약과 실제 결합면이 어긋나면 정책이 작동할 수 없다** —
//! 무엇을 좁혀도 되는지 아무도 모르기 때문이다. 이제 여기가 그 답이다:
//!
//! - 이 파일이 깨지면 → **파생 사이트를 깨는 변경**이다. D-081 유예 절차를 따른다.
//! - 이 파일이 안 깨지면 → 좁혀도 되는 내부 구현이다.
//!
//! 파생 사이트가 새로 필요로 하는 심볼이 생기면 **여기에 먼저 추가**한다.

// ── 재노출 크레이트 (파생 사이트가 자기 Cargo.toml 에 다시 적지 않아도 되도록) ──
use ondol_core::axum::extract::{Query, State};
use ondol_core::axum::response::{IntoResponse, Response};
use ondol_core::axum::routing::{get, post};
use ondol_core::axum::{Form, Json, Router};
use ondol_core::sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use ondol_core::tower_sessions::Session;
use ondol_core::{anyhow, bcrypt, chrono, serde, serde_json, sqlx, tokio};

// ── 코어 확장점 ──
use ondol_core::entities::{board_groups, boards, posts, site_settings, users};
use ondol_core::handlers::{guard, page_context, render};
use ondol_core::studio::{ProjectFull, StudioProject};
use ondol_core::{AppState, DefaultSite, SiteHooks};

/// `SiteHooks` 5메서드를 파생 사이트와 **같은 형태**로 구현할 수 있는가.
/// 시그니처가 바뀌면 11벌이 전부 컴파일 실패하므로 여기서 먼저 잡는다.
struct ContractSite;

impl SiteHooks for ContractSite {
    fn name(&self) -> &'static str {
        "contract"
    }

    fn routes(&self) -> Router<AppState> {
        Router::new()
            .route("/contract", get(page_handler))
            .route("/contract/json", post(json_handler))
            // 회원 프로필 JSON (D-132) — 사이트가 마운트하는 코어 핸들러 (D-286)
            .route("/profile.json", get(ondol_core::demo::member_profile_json))
            // 책 한 권을 다루는 사이트 화면 — 소유 확인은 추출기가 한다 (D-329)
            .route("/contract/book/{id}", get(book_handler))
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        // 파생 사이트가 자기 테이블을 만드는 방식 — raw SQL 실행 경로가 열려 있어야 한다.
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT 1".to_string(),
        ))
        .await?;
        Ok(())
    }

    async fn hourly(&self, _state: &AppState) -> anyhow::Result<()> {
        Ok(())
    }

    async fn minutely(&self, state: &AppState) -> anyhow::Result<()> {
        sqlx::query("SELECT 1").execute(&state.pool).await?;
        Ok(())
    }

    // ── 확장점 3종 (D-164) — 코어 수정 없이 결제·소셜·권한을 늘리는 통로 ──
    fn payment_gateways(&self) -> Vec<Box<dyn ondol_core::payments::PaymentGateway>> {
        vec![Box::new(ContractGateway)]
    }

    fn oauth_providers(&self) -> Vec<Box<dyn ondol_core::handlers::social::OauthProvider>> {
        vec![Box::new(ContractProvider)]
    }

    fn extra_capabilities(&self) -> &'static [&'static str] {
        &["contract_cap"]
    }
}

/// 파생 사이트가 자기 PG 를 붙이는 형태 — 이게 컴파일되면 코어 수정 없이 확장 가능하다.
struct ContractGateway;

impl ondol_core::payments::PaymentGateway for ContractGateway {
    fn id(&self) -> &'static str {
        "contract"
    }
    fn label(&self) -> &'static str {
        "계약 확인용 PG"
    }
    fn key_fields(&self) -> &'static [ondol_core::payments::KeyField] {
        &[]
    }
    fn ready(&self, _keys: &std::collections::HashMap<String, String>) -> bool {
        true
    }
    fn init(
        &self,
        _keys: &std::collections::HashMap<String, String>,
        _ctx: &ondol_core::payments::PayContext,
    ) -> anyhow::Result<ondol_core::payments::PaymentInit> {
        anyhow::bail!("계약 확인용 — 호출되지 않는다")
    }
    fn confirm<'a>(
        &'a self,
        _http: &'a ondol_core::reqwest::Client,
        _keys: &'a std::collections::HashMap<String, String>,
        _ctx: &'a ondol_core::payments::PayContext,
        _params: &'a std::collections::HashMap<String, String>,
    ) -> ondol_core::payments::PayFuture<'a, ondol_core::payments::PaymentConfirm> {
        Box::pin(async { anyhow::bail!("계약 확인용 — 호출되지 않는다") })
    }
}

/// 파생 사이트가 자기 소셜 로그인을 붙이는 형태.
struct ContractProvider;

impl ondol_core::handlers::social::OauthProvider for ContractProvider {
    fn id(&self) -> &'static str {
        "contract"
    }
    fn label(&self) -> &'static str {
        "계약 확인용"
    }
    fn authorize_url(&self) -> &'static str {
        "https://example.test/authorize"
    }
    fn token_url(&self) -> &'static str {
        "https://example.test/token"
    }
    fn userinfo_url(&self) -> &'static str {
        "https://example.test/userinfo"
    }
    fn parse_userinfo(&self, v: &serde_json::Value) -> Option<(String, String, String)> {
        Some((v.get("id")?.as_str()?.to_string(), String::new(), String::new()))
    }
}

#[derive(serde::Deserialize)]
struct ContractQuery {
    #[allow(dead_code)]
    q: Option<String>,
}

/// 파생 사이트의 전형적인 서버 렌더 핸들러 — 가드 + 공통 컨텍스트 + 렌더.
async fn page_handler(
    State(state): State<AppState>,
    session: Session,
    guard::Member(user): guard::Member,
    Query(_q): Query<ContractQuery>,
) -> ondol_core::error::Result<Response> {
    // 코어 테이블에 직접 질의하는 경로 (D-161: 스키마도 사실상 계약이다)
    let rows: Vec<(i64,)> = sqlx::query_as("SELECT id FROM posts LIMIT 1")
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    let _ = rows.len();
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "index.html", &ctx)?.into_response())
}

/// 스튜디오를 늘리는 사이트의 핸들러 — `StudioProject` 를 받으면 본인(또는 관리자)의 책이다 (D-329).
async fn book_handler(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project, .. }: StudioProject,
) -> ondol_core::error::Result<Response> {
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    Ok(render(&state, "studio/base.html", &ctx)?.into_response())
}

/// 헤드리스(트랙 B) 파생 사이트의 전형적인 JSON 핸들러.
async fn json_handler(
    State(_state): State<AppState>,
    Form(_f): Form<std::collections::HashMap<String, String>>,
) -> Response {
    Json(serde_json::json!({ "ok": true })).into_response()
}

/// 타입 경로만 확인하는 컴파일 시간 참조 — 런타임 동작은 각 도메인 테스트가 본다.
#[allow(dead_code)]
fn type_paths_exist() {
    fn assert_hooks<T: SiteHooks>() {}
    assert_hooks::<ContractSite>();
    assert_hooks::<DefaultSite>();

    // 엔티티 모듈 경로 (파생 사이트가 SeaORM 으로 코어 테이블을 다룬다)
    let _ = (
        std::any::type_name::<users::Model>(),
        std::any::type_name::<posts::Model>(),
        std::any::type_name::<boards::Model>(),
        std::any::type_name::<board_groups::Model>(),
        std::any::type_name::<site_settings::Model>(),
    );
    let _ = std::any::type_name::<ProjectFull>();
    // 사람이 부른 AI 호출은 하루 한도를 세는 이 길로 한다 (D-149) — 스튜디오 사이트의 모델 호출도 같다.
    let _ = ondol_core::ai::resolve_writer_metered;
    let _ = bcrypt::DEFAULT_COST;
    let _: fn() -> chrono::DateTime<chrono::Utc> = chrono::Utc::now;
}

/// 파생 사이트 `main` 의 실제 형태 — 데모 시드 후 `run(Site)`.
/// **호출하지 않는다**(DB·서버가 필요하므로). 시그니처가 맞는지만 컴파일러에게 묻는다.
#[allow(dead_code)]
async fn main_shape(db: &DatabaseConnection) -> anyhow::Result<()> {
    ondol_core::demo::seed_headless_api_client(
        db,
        "contract-demo",
        "secret",
        "계약 확인용",
        "설명",
        "board:read",
    )
    .await?;
    // 시드 툴킷 (D-286) — 사이트 10벌이 쓰는 골격. 시그니처가 바뀌면 여기서 먼저 깨진다.
    use ondol_core::demo::{self, BoardSpec, PostSeed};
    let group = demo::ensure_group(db, "계약", 3).await?;
    let board = demo::ensure_board(
        db,
        group,
        &BoardSpec { slug: "contract", name: "계약", description: "", categories: "a|b", write_level: 1 },
    )
    .await?;
    if demo::board_is_empty(db, board).await? {
        let admin = demo::admin_id(db).await?;
        let member = demo::seed_member(db, "contract_member", "계약 회원").await?;
        let ids = demo::insert_posts(
            db,
            board,
            &[PostSeed::new("t", "c", "a").summary("s").likes(1).hit(1).author(Some(member))],
        )
        .await?;
        if let (Some(uid), Some(&pid)) = (admin, ids.first()) {
            demo::insert_comments(db, pid, uid, &["c"]).await?;
        }
    }
    demo::backfill_covers(db, &[("t", "/themes/contract/assets/photos/1.webp")]).await?;
    demo::activate_theme_once(db, "contract", "seeded_contract").await?;
    demo::set_setting_once(db, "seeded_contract_flag", "contract_key", "v").await?;
    ondol_core::run(ContractSite).await
}

/// 확장점이 실제로 "코어 목록 + 사이트 분"으로 합쳐지는가 (D-164).
#[test]
fn site_extensions_join_core_registries() {
    use ondol_core::domain::access::Capability;

    let gws = ContractSite.payment_gateways();
    assert_eq!(gws.len(), 1, "사이트가 PG 를 더할 수 있다");
    assert_eq!(gws[0].id(), "contract");

    let ps = ContractSite.oauth_providers();
    assert_eq!(ps[0].id(), "contract");
    assert_eq!(
        ps[0].parse_userinfo(&serde_json::json!({"id": "u-1"})).unwrap().0,
        "u-1",
        "제공자마다 다른 userinfo 형태를 사이트가 직접 해석한다"
    );

    let caps = ondol_core::domain::access::all(ContractSite.extra_capabilities());
    assert!(caps.contains(&Capability::Site("contract_cap")));
    assert!(caps.contains(&Capability::Members), "코어 권한도 그대로 남는다");
}

#[tokio::test]
async fn derived_site_contract_compiles() {
    // 컴파일 자체가 검증이라 런타임 단언은 최소로 둔다 —
    // 여기서 확인하는 것은 "계약이 여전히 이 모양인가"뿐이다.
    assert_eq!(ContractSite.name(), "contract");
    assert!(ContractSite.routes().has_routes(), "라우트 병합 경로가 열려 있어야 한다");
}

fn read(path: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// 스튜디오에서 밖으로 여는 것은 두 타입뿐이다 (D-329).
/// 소유 판정(`can_access`)이나 핸들러 모듈을 통째로 열면, 부르는 것을 잊을 수 있는 길이 생긴다 (D-231).
#[test]
fn studio_opens_only_the_project_guard() {
    let window = read("src/studio.rs");
    let code: Vec<&str> = window.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("//")).collect();
    assert_eq!(code, ["pub use crate::handlers::studio::{ProjectFull, StudioProject};"]);
    assert!(read("src/handlers/mod.rs").contains("\npub(crate) mod studio;"), "핸들러 모듈은 크레이트 안에만 둔다");
    let guard = read("src/handlers/studio/mod.rs");
    assert!(guard.contains("\nfn can_access("), "소유 판정은 모듈 밖으로 내보내지 않는다");
    assert!(guard.contains("#[non_exhaustive]\npub struct StudioProject {"), "사이트가 추출기를 지어내지 못하고, 칸이 늘어도 깨지지 않는다");
}

/// 의존은 사이트 → 코어 한쪽뿐이다. 스튜디오 사이트 전용 기능의 주소와 표는 코어에 나오지 않는다 (D-329).
#[test]
fn core_does_not_know_the_studio_site() {
    const SITE_ONLY: [&str; 7] = ["/desk", "studio_section_stage", "studio_goals", "studio_daily_log", "studio_daily_cursor", "studio_releases", "studio_reader_reviews"];
    fn walk(dir: &std::path::Path, seen: &mut usize) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, seen);
            } else if let Ok(text) = std::fs::read_to_string(&path) {
                *seen += 1;
                for name in SITE_ONLY {
                    assert!(!text.contains(name), "{}: 코어에 사이트 전용 이름({name})이 있다", path.display());
                }
            }
        }
    }
    assert!(!read("Cargo.toml").contains("sites/"), "코어가 사이트 크레이트에 기댄다");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut seen = 0;
    for dir in ["src", "migrations", "../../templates", "../../static", "i18n"] {
        walk(&root.join(dir), &mut seen);
    }
    assert!(seen > 200, "코어 소스를 찾지 못했다({seen})");
}
