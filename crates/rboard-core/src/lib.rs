//! rBoard 코어 (D-026/D-031): 여러 파생 사이트가 공유하는 뼈대 라이브러리.
//! 파생 사이트(bin 크레이트)는 `SiteHooks`를 구현해 `run()`에 넘기는 것으로 시작한다.
//! 확장 방법은 docs/DERIVED-SITES.md 참고.

// 파생 사이트가 코어와 동일한 버전의 의존성을 쓰도록 재노출 (D-031).
// 사이트 크레이트는 `rboard_core::axum::...`처럼 사용 — 버전 불일치(타입 충돌)를 원천 차단한다.
pub use anyhow;
pub use axum;
pub use bcrypt;
pub use chrono;
pub use sea_orm;
pub use serde;
pub use serde_json;
pub use arc_swap;
pub use sqlx;
pub use tera;
pub use tokio;
pub use zip;

pub mod application;
pub mod auth;
pub mod ai;
pub mod config;
pub mod crypto;
pub mod db;
pub mod domain;
pub mod entities;
pub mod error;
pub mod handlers;
pub mod i18n;
pub mod infrastructure;
pub mod mail;
pub mod book;
pub mod file_jobs;
pub mod maintenance;
pub mod permissions;
pub mod points;
pub mod pwhash;
pub mod security;
pub mod seo;

use std::future::Future;
use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::{
    routing::{any, get, post},
    Router,
};
use sea_orm::{Database, DatabaseConnection};
use sqlx::PgPool;
use tera::Tera;
use tower_http::services::ServeDir;
use tower_sessions::{ExpiredDeletion, SessionManagerLayer};
use tower_sessions_sqlx_store::PostgresStore;

#[derive(Clone)]
pub struct AppState {
    /// SeaORM 커넥션 — 단순 CRUD용
    pub db: DatabaseConnection,
    /// 동일한 풀을 공유하는 sqlx 핸들 — 복잡한 쿼리용
    pub pool: PgPool,
    /// 템플릿 엔진 — 무중단 핫스왑을 위해 ArcSwap으로 감싼다 (D-066 P2).
    /// 렌더는 `state.tera.load()`, 테마/스킨 변경 시 `reload_tera`가 교체한다.
    pub tera: Arc<arc_swap::ArcSwap<Tera>>,
    pub config: config::Config,
    /// 메일 발송 추상화 (PSA, D-034) — 기동 시 환경에 맞는 구현체가 주입된다.
    /// 핸들러는 `state.mailer`로만 메일을 보낸다.
    pub mailer: Arc<dyn mail::Mailer>,
    /// WAF 레이트리밋 IP별 카운터 (D-040) — 인메모리, 단일 서버 전제.
    pub waf_rate: Arc<security::RateLimiter>,
    /// 로그인 무차별 대입 완화 (D-059) — (IP,아이디)별 실패 카운터, 인메모리.
    pub login_throttle: Arc<security::LoginThrottle>,
    /// 저작 스튜디오 집필 진행 브로드캐스트 (D-070) — 워커가 절 상태 변화를 발신하면
    /// outline 화면의 WebSocket이 받아 실시간 표시. 인메모리, 단일 서버 전제(폴링 폴백 있음).
    pub book_progress: tokio::sync::broadcast::Sender<book::ProgressEvent>,
}

/// 파생 사이트 확장 지점 (D-031). 모든 메서드에 기본 구현(no-op)이 있으므로
/// 필요한 것만 골라 재정의한다. 코어 파일을 수정하지 않는 것이 원칙 — 코어 수정이
/// 필요해 보이면 뼈대(업스트림)에 일반화해 반영한 뒤 머지로 받는다 (D-030).
pub trait SiteHooks: Send + Sync + Sized + 'static {
    /// 기동 배너 등에 쓰는 사이트 이름
    fn name(&self) -> &'static str {
        "rBoard"
    }

    /// 사이트 전용 라우트 — 코어 라우터에 merge된다.
    /// 코어와 같은 경로를 등록하면 기동 시 패닉(axum 중복 라우트)하므로 새 경로만 추가할 것.
    fn routes(&self) -> Router<AppState> {
        Router::new()
    }

    /// 코어 `db::init` 직후, 같은 advisory lock 안에서 실행되는 사이트 전용
    /// 스키마/시드. 코어와 같은 방식(IF NOT EXISTS)으로 멱등하게 작성할 것.
    fn init_db(&self, _db: &DatabaseConnection) -> impl Future<Output = anyhow::Result<()>> + Send {
        async { Ok(()) }
    }

    /// 1시간 주기 유지보수 직후, 같은 advisory lock 안에서 실행되는 사이트 전용 작업
    /// (다중 인스턴스에서도 1개 인스턴스만 실행됨)
    fn hourly(&self, _state: &AppState) -> impl Future<Output = anyhow::Result<()>> + Send {
        async { Ok(()) }
    }
}

/// 아무 확장도 하지 않는 기본 사이트 — 레퍼런스 사이트(sites/main)가 사용
pub struct DefaultSite;
impl SiteHooks for DefaultSite {}

/// 템플릿 로드 (D-031): 코어 템플릿(TEMPLATE_DIR)을 먼저 읽고,
/// SITE_TEMPLATE_DIR이 있으면 같은 이름의 템플릿을 사이트 것으로 덮어쓴다(오버레이).
/// 파생 사이트는 바꾸고 싶은 템플릿 파일만 사이트 디렉터리에 두면 된다.
/// 커스텀 Tera 필터 등록 (D-046) — run()과 통합 테스트 하네스가 공유한다.
/// 새 필터는 여기에 모아 양쪽에서 동일하게 동작하게 한다.
pub fn register_template_filters(tera: &mut Tera) {
    // {{ level | level_label }} → "회원" 등 권한 등급 이름
    tera.register_filter(
        "level_label",
        |v: &tera::Value, _: &std::collections::HashMap<String, tera::Value>| {
            let n = v.as_i64().unwrap_or(0);
            Ok(tera::Value::String(permissions::level_label(n)))
        },
    );
    // {{ t(key="nav.home", lang=lang) }} → i18n 번역 (D-075). lang 생략 시 기본(ko).
    tera.register_function("t", |args: &std::collections::HashMap<String, tera::Value>| {
        let key = args.get("key").and_then(|v| v.as_str()).unwrap_or("");
        let lang = args.get("lang").and_then(|v| v.as_str()).unwrap_or(i18n::DEFAULT_LANG);
        Ok(tera::Value::String(i18n::translate(lang, key)))
    });
}

/// 템플릿 해석 체인 조립 (D-031/D-066). 나중에 등록된 템플릿이 같은 이름을 이긴다:
///   코어 ▶ 사이트 오버레이 ▶ 활성 테마(크롬 오버라이드) ▶ 설치된 스킨(skins/<id>/ 네임스페이스)
/// `active_theme`은 `site_settings.theme`에서 온 활성 테마 id. 해당 `themes/<id>/templates/`가
/// 없으면(예: 색상만 있는 기존 테마) 오버라이드 없이 코어 레이아웃을 그대로 쓴다.
pub fn build_tera(config: &config::Config, active_theme: Option<&str>) -> anyhow::Result<Tera> {
    let mut tera = Tera::new(&format!("{}/**/*.html", config.template_dir))?;
    register_template_filters(&mut tera);
    // 사이트 오버레이 (D-031)
    if let Some(site_dir) = &config.site_template_dir {
        let base = std::path::Path::new(site_dir);
        let mut files: Vec<(std::path::PathBuf, Option<String>)> = Vec::new();
        collect_templates(base, base, &mut files)?;
        let count = files.len();
        tera.add_template_files(files)?;
        println!("사이트 템플릿 오버레이: {site_dir} ({count}개)");
    }
    // 활성 테마 크롬 오버라이드 (D-066): themes/<id>/templates/* 가 코어 이름(base.html, partials/*)을 덮어씀
    if let Some(theme) = active_theme.filter(|t| !t.is_empty()) {
        let dir = std::path::Path::new(&config.themes_dir).join(theme).join("templates");
        if dir.is_dir() {
            let mut files: Vec<(std::path::PathBuf, Option<String>)> = Vec::new();
            collect_templates(&dir, &dir, &mut files)?;
            let count = files.len();
            if count > 0 {
                tera.add_template_files(files)?;
                println!("테마 '{theme}' 템플릿 오버라이드: {count}개");
            }
        }
    }
    // 설치된 스킨 (D-066): skins/<id>/templates/* 를 "skins/<id>/<상대경로>" 이름으로 등록.
    // 스킨은 게시판별로 선택되므로 모두 적재해두고 핸들러가 board.skin으로 고른다(없으면 코어 폴백).
    let skins_root = std::path::Path::new(&config.skins_dir);
    if skins_root.is_dir() {
        for entry in std::fs::read_dir(skins_root)?.flatten() {
            let tdir = entry.path().join("templates");
            if !tdir.is_dir() {
                continue;
            }
            let id = entry.file_name().to_string_lossy().to_string();
            let mut files: Vec<(std::path::PathBuf, Option<String>)> = Vec::new();
            collect_templates(&tdir, &tdir, &mut files)?;
            // 이름 앞에 "skins/<id>/" 를 붙여 네임스페이스화
            for (_, name) in files.iter_mut() {
                if let Some(n) = name {
                    *n = format!("skins/{id}/{n}");
                }
            }
            tera.add_template_files(files)?;
        }
    }
    Ok(tera)
}

/// 활성 테마를 DB에서 다시 읽어 Tera를 재빌드하고 무중단 교체한다 (D-066 P2 핫스왑).
/// 테마/스킨 설치·활성 변경 후 호출하면 재시작 없이 새 템플릿이 적용된다.
pub async fn reload_tera(state: &AppState) -> anyhow::Result<()> {
    let active_theme: Option<String> =
        sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'theme'")
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let tera = build_tera(&state.config, active_theme.as_deref())?;
    state.tera.store(std::sync::Arc::new(tera));
    Ok(())
}

/// dir 아래 *.html 을 재귀 수집 — 템플릿 이름은 base 기준 상대 경로 (코어와 동일 규칙)
fn collect_templates(
    base: &std::path::Path,
    dir: &std::path::Path,
    out: &mut Vec<(std::path::PathBuf, Option<String>)>,
) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_templates(base, &path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("html") {
            let name = path
                .strip_prefix(base)?
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            out.push((path.clone(), Some(name)));
        }
    }
    Ok(())
}

/// 서버 기동 진입점: 파생 사이트는 `rboard_core::run(MySite).await` 한 줄로 시작한다
/// 구조화 로깅 초기화 (D-072). 콘솔(stderr)은 항상, `LOG_DIR` 설정 시 **파일 롤링**도 추가.
/// - `RUST_LOG`: 레벨/모듈 필터(미설정 시 info). 예 `rboard_core::ai=trace`
/// - `LOG_FORMAT=json`: JSON 라인(콘솔·파일 공통)
/// - `LOG_DIR`: 로그 파일 디렉터리(미설정=콘솔만). 파일명 `rboard.YYYY-MM-DD.log`
/// - `LOG_ROTATION`: daily(기본)|hourly|never — 로테이션 주기
/// - `LOG_KEEP`: 보관할 롤링 파일 개수(기본 14). 초과분 자동 삭제
///
/// 반환한 [`tracing_appender::non_blocking::WorkerGuard`]는 **프로그램 수명 동안 유지**해야
/// 종료 시 버퍼가 flush된다(`run()`이 붙잡는다). 여러 번 호출돼도 안전(try_init).
#[must_use]
pub fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::prelude::*;
    use tracing_subscriber::Layer;

    // RUST_LOG 미설정 시 기본: 앱은 info, sqlx는 warn으로 죽인다.
    // (sqlx가 매 쿼리·기동 시 PostgreSQL "already exists" NOTICE를 info로 쏟아 로그를 뒤덮음.)
    // sqlx 쿼리를 보려면 RUST_LOG=sqlx=debug 처럼 명시.
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,sqlx=warn"));
    let json = std::env::var("LOG_FORMAT").map(|v| v.eq_ignore_ascii_case("json")).unwrap_or(false);

    // 콘솔 레이어(stderr) — json/plain을 boxed로 통일.
    type BoxedLayer = Box<dyn Layer<tracing_subscriber::Registry> + Send + Sync>;
    let console: BoxedLayer = if json {
        tracing_subscriber::fmt::layer().json().with_target(true).boxed()
    } else {
        tracing_subscriber::fmt::layer().with_target(true).boxed()
    };

    // 파일 레이어(선택) — LOG_DIR이 있으면 롤링 파일 + 논블로킹.
    let mut guard = None;
    let file: Option<BoxedLayer> = match std::env::var("LOG_DIR") {
        Ok(dir) if !dir.trim().is_empty() => {
            let dir = dir.trim();
            let rotation = match std::env::var("LOG_ROTATION").ok().as_deref() {
                Some("hourly") => tracing_appender::rolling::Rotation::HOURLY,
                Some("never") => tracing_appender::rolling::Rotation::NEVER,
                _ => tracing_appender::rolling::Rotation::DAILY,
            };
            let keep: usize =
                std::env::var("LOG_KEEP").ok().and_then(|s| s.parse().ok()).unwrap_or(14);
            let _ = std::fs::create_dir_all(dir);
            match tracing_appender::rolling::RollingFileAppender::builder()
                .rotation(rotation)
                .filename_prefix("rboard")
                .filename_suffix("log")
                .max_log_files(keep)
                .build(dir)
            {
                Ok(appender) => {
                    let (nb, g) = tracing_appender::non_blocking(appender);
                    guard = Some(g);
                    let l: BoxedLayer = if json {
                        tracing_subscriber::fmt::layer().json().with_ansi(false).with_writer(nb).boxed()
                    } else {
                        tracing_subscriber::fmt::layer().with_ansi(false).with_writer(nb).boxed()
                    };
                    Some(l)
                }
                Err(e) => {
                    eprintln!("[log] 파일 로깅 초기화 실패({dir}): {e} — 콘솔로만 기록합니다.");
                    None
                }
            }
        }
        _ => None,
    };

    // 레이어(콘솔[+파일])를 먼저 쌓고 EnvFilter를 바깥 전역 필터로 얹는다(다중 출력 + 공통 필터).
    let mut layers: Vec<BoxedLayer> = vec![console];
    if let Some(f) = file {
        layers.push(f);
    }
    let _ = tracing_subscriber::registry().with(layers).with(filter).try_init();
    guard
}

pub async fn run<S: SiteHooks>(site: S) -> anyhow::Result<()> {
    // .env 파일을 프로세스 환경변수로 로드 (파일이 없으면 시스템 환경변수만 사용)
    dotenvy::dotenv().ok();
    // 로깅 초기화 (D-072). 가드는 프로그램 수명 동안 유지해야 종료 시 파일 버퍼가 flush됨.
    let _log_guard = init_logging();
    let config = config::Config::from_env();

    // 풀 크기 설정화 (D-025): 인스턴스 수 × DB_MAX_CONNECTIONS ≤ PG max_connections 가 되도록 운영
    let mut connect_opts = sea_orm::ConnectOptions::new(&config.database_url);
    connect_opts.max_connections(config.db_max_connections);
    let db = Database::connect(connect_opts).await?;
    let pool = db.get_postgres_connection_pool().clone();

    // DB 부트스트랩 경합 방지 (D-025): 동시에 기동한 인스턴스 중 1개씩만 init을 수행
    // (advisory lock은 커넥션 단위이므로 같은 커넥션에서 잠금/해제)
    // 사이트 전용 init_db도 같은 잠금 안에서 실행한다 (D-031)
    {
        const LOCK_DB_INIT: i64 = 727_001;
        let mut lock_conn = pool.acquire().await?;
        sqlx::query("SELECT pg_advisory_lock($1)")
            .bind(LOCK_DB_INIT)
            .execute(&mut *lock_conn)
            .await?;
        let init_result = match db::init(&db).await {
            Ok(()) => site.init_db(&db).await,
            Err(e) => Err(e),
        };
        let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(LOCK_DB_INIT)
            .execute(&mut *lock_conn)
            .await;
        init_result?;
    }

    // 활성 테마 id (site_settings.theme) — 테마가 제공하는 크롬 템플릿을 기동 시 오버레이 (D-066)
    let active_theme: Option<String> =
        sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'theme'")
            .fetch_optional(&pool)
            .await
            .ok()
            .flatten();
    let tera = Arc::new(arc_swap::ArcSwap::from_pointee(build_tera(
        &config,
        active_theme.as_deref(),
    )?));
    // 메일 발송 구현체 주입 (PSA, D-034): SMTP 설정 유무에 따라 SmtpMailer/LogMailer 선택
    let mailer = mail::from_env();
    let state = AppState {
        db,
        pool: pool.clone(),
        tera,
        config: config.clone(),
        mailer,
        waf_rate: Arc::new(security::RateLimiter::new()),
        login_throttle: Arc::new(security::LoginThrottle::new()),
        book_progress: tokio::sync::broadcast::channel(256).0,
    };
    let site = Arc::new(site);

    // 대량 메일 큐 워커 (D-027): 60초 주기 배치 발송, advisory lock으로 1개 인스턴스만 처리
    let mail_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            if let Err(e) = mail::process_queue(&mail_state).await {
                tracing::error!("[mail-queue] 오류: {e}");
            }
        }
    });

    // 파일 삭제 잡큐 워커 (D-065): 30초 주기로 게시판 삭제가 남긴 첨부/에디터 이미지 파일을
    // 비동기 삭제. advisory lock으로 다중 인스턴스 중 1개만 처리.
    let filejob_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            interval.tick().await;
            if let Err(e) = file_jobs::process_queue(&filejob_state).await {
                tracing::error!("[file-jobs] 오류: {e}");
            }
        }
    });

    // 저작 스튜디오 집필 워커 (D-070): 10초 주기로 pending 섹션을 순차 생성(LLM).
    // advisory lock으로 1개 인스턴스만, paused 프로젝트는 건너뜀, heartbeat reclaim.
    let book_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
        loop {
            interval.tick().await;
            if let Err(e) = book::process_queue(&book_state).await {
                tracing::error!("[book] 워커 오류: {e}");
            }
        }
    });

    // 백그라운드 유지보수 (D-023): 시작 직후 1회 + 1시간 주기 (휴면/탈퇴 유예/토큰 정리)
    // 다중 인스턴스에서는 advisory lock을 잡은 1개만 실행된다 (D-025)
    // 사이트 전용 hourly 훅도 같은 잠금 안에서 이어서 실행한다 (D-031)
    let sched_state = state.clone();
    let sched_site = site.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            interval.tick().await;
            if let Err(e) = maintenance::run_locked(&sched_state, sched_site.as_ref()).await {
                tracing::error!("[maintenance] 오류: {e}");
            }
        }
    });

    // HTTP 앱(라우터+계층) 조립은 run()과 테스트가 공유한다 (build_app, D-034)
    let app = build_app(state, site.routes()).await?;

    let listener = tokio::net::TcpListener::bind(&config.bind_addr).await?;
    println!(
        "{} 실행 중: http://{} (업로드 한도 {}MB)",
        site.name(),
        config.bind_addr,
        config.max_upload_mb
    );
    // IP 차단/통계를 위해 클라이언트 주소(ConnectInfo)를 함께 전달한다 (D-021)
    // SIGTERM/Ctrl+C 시 처리 중인 요청을 마치고 종료한다 — 롤링 배포 시 요청 유실 방지 (D-025)
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    println!("{} 종료 완료", site.name());
    Ok(())
}

/// 느린 요청 임계값(ms). `SLOW_REQUEST_MS`(.env)로 조정, 기본 500ms. 프로세스당 1회만 읽는다.
static SLOW_REQUEST_MS: std::sync::LazyLock<u128> = std::sync::LazyLock::new(|| {
    std::env::var("SLOW_REQUEST_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(500)
});

/// 요청 지연 계측 미들웨어 (D-074, "측정 우선"). method/path/status/elapsed를 tracing으로 남긴다.
/// 평소엔 DEBUG(target `rboard_core::perf` — 꺼두면 사실상 비용 0), **느린 요청은 WARN으로 승격**해
/// 병목 엔드포인트를 눈에 띄게 한다. 캐시 등 최적화는 이 계측으로 핫 경로를 확인한 뒤 적용한다.
async fn request_timing(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let start = std::time::Instant::now();
    let resp = next.run(req).await;
    let ms = start.elapsed().as_millis();
    let status = resp.status().as_u16();
    if ms >= *SLOW_REQUEST_MS {
        tracing::warn!(target: "rboard_core::perf", "SLOW {method} {path} → {status} {ms}ms");
    } else {
        tracing::debug!(target: "rboard_core::perf", "{method} {path} → {status} {ms}ms");
    }
    resp
}

/// HTTP 앱(라우터 + 미들웨어 계층)을 조립한다 — `run()`과 통합 테스트가 공유한다 (DRY, D-034).
/// 세션 저장소 마이그레이션과 만료 세션 정리 태스크는 포함하되, 메일 큐/유지보수 같은
/// 도메인 백그라운드 워커는 포함하지 않는다(그건 `run()`의 책임).
pub async fn build_app(state: AppState, site_routes: Router<AppState>) -> anyhow::Result<Router> {
    // 세션을 PostgreSQL에 저장 (D-017): 서버를 재시작해도 로그인이 유지된다
    let session_store = PostgresStore::new(state.pool.clone());
    session_store.migrate().await?;
    let deletion_store = session_store.clone();
    tokio::task::spawn(async move {
        let _ = deletion_store
            .continuously_delete_expired(tokio::time::Duration::from_secs(3600))
            .await;
    });
    // SESSION_SECURE=1 (프록시 HTTPS 종단) 시 쿠키에 Secure 속성 부여 (D-025)
    let session_layer =
        SessionManagerLayer::new(session_store).with_secure(state.config.session_secure);

    // WAF 레이트리밋 카운터 만료 청소 (D-040): 인메모리 누수 방지. WAF 계층이 여기서
    // 조립되므로 세션 정리와 함께 build_app이 책임진다(도메인 워커는 run()).
    let limiter = state.waf_rate.clone();
    let throttle = state.login_throttle.clone();
    tokio::task::spawn(async move {
        let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            limiter.cleanup();
            throttle.cleanup();
        }
    });

    // 웹훅 전송 워커 (D-057 Phase 3a) — 대기 중인 전송을 주기적으로 처리(HMAC·재시도).
    let webhook_state = state.clone();
    tokio::task::spawn(async move {
        // 리다이렉트 추종 금지 (SSRF 방어): 공개 URL이 내부망으로 302되는 우회를 막는다.
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(20));
        loop {
            interval.tick().await;
            handlers::api::deliver_pending_webhooks(&webhook_state, &client).await;
        }
    });

    // 외부 연동 API (D-057). /api/v1/*는 require_api(Bearer 토큰) 미들웨어 안쪽,
    // /api/oauth/token은 client_id/secret로 인증하므로 토큰 미들웨어 밖. CSRF는 경로로 면제됨.
    let api_v1 = Router::new()
        .route("/api/v1/boards", get(handlers::api::boards))
        .route(
            "/api/v1/boards/{slug}/posts",
            get(handlers::api::board_posts).post(handlers::api::create_post),
        )
        .route("/api/v1/posts/{id}", get(handlers::api::post))
        .route("/api/v1/posts/{id}/comments", post(handlers::api::create_comment))
        .route("/api/v1/wiki/pages", get(handlers::api::wiki_pages))
        .route("/api/v1/wiki/pages/{title}", get(handlers::api::wiki_page))
        .route("/api/v1/shop/products", get(handlers::api::products))
        .route("/api/v1/shop/products/{id}", get(handlers::api::product))
        .route("/api/v1/shop/orders", post(handlers::api::create_order))
        .route("/api/v1/shop/orders/{id}", get(handlers::api::order_view))
        .route("/api/v1/search", get(handlers::api::search))
        // route_layer: 미들웨어를 **매칭된 라우트에만** 적용 — 매칭 안 된 경로(fallback)는
        // 통과시켜, /ss 같은 없는 페이지가 API 토큰 검사를 거치지 않고 404로 가게 한다.
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            handlers::api::require_api,
        ));

    // 헤드리스 공개 API (D-066 P3) — 토큰 없이 읽기, CORS 허용(브라우저 SPA/SSR가 직접 호출).
    // 사이트 메타/네비/디자인 토큰/렌더 모드를 한 번에 주는 부트스트랩 엔드포인트.
    let public_api = Router::new()
        .route("/api/site", get(handlers::api::site))
        .layer(tower_http::cors::CorsLayer::permissive());

    let app = core_router()
        .merge(public_api)
        // 사이트 전용 라우트 (D-031) — 코어와 경로가 겹치면 기동 시 패닉하므로 즉시 발견됨
        .merge(site_routes)
        .route("/api/oauth/token", post(handlers::api::oauth_token))
        .route("/api/oauth/revoke", post(handlers::api::oauth_revoke))
        .route("/api/oauth/introspect", post(handlers::api::oauth_introspect))
        .route("/api/openapi.json", get(handlers::api::openapi))
        .merge(api_v1)
        .nest_service("/static", ServeDir::new(&state.config.static_dir))
        // 업로드 파일이 없을 때(관리자가 삭제한 에디터 이미지 등): 이미지 요청이면
        // '삭제된 이미지입니다' 플레이스홀더 SVG를 200으로 돌려준다(본문 URL 미수정·엑박 방지, D-069).
        // fallback(not_found_service 아님)을 써야 플레이스홀더의 200을 보존한다
        // (not_found_service는 응답 코드를 404로 덮어씀 — 그러면 이미지가 안 뜬다).
        .nest_service(
            "/uploads",
            ServeDir::new(&state.config.upload_dir).fallback(any(uploads_placeholder)),
        )
        // 테마/스킨 패키지 자산 (D-066): /themes/<id>/assets/*, /skins/<id>/assets/*
        .nest_service("/themes", ServeDir::new(&state.config.themes_dir))
        .nest_service("/skins", ServeDir::new(&state.config.skins_dir))
        // 매칭되는 라우트가 없으면 404 (웹=HTML 페이지 / API=JSON)
        .fallback(handlers::not_found)
        // 에러 응답(4xx/5xx)을 친절한 HTML 페이지로 변환(웹 한정) — 라우터/fallback 바로 바깥(최내곽 레이어)
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::error_page))
        // 요청 지연 계측(D-074) — error_page 바로 바깥에서 라우팅+핸들러 시간을 측정
        .layer(axum::middleware::from_fn(request_timing))
        // 계층 순서(바깥→안): WAF → IP가드 → 본문제한 → 세션 → 방문자기록 → CSRF (세션이 필요한 층은 세션 안쪽)
        .layer(axum::middleware::from_fn(security::csrf_protect))
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::visitor_track))
        .layer(session_layer)
        .layer(DefaultBodyLimit::max(state.config.max_body_bytes()))
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::ip_guard))
        // 최외곽: 봇/스캐너 차단 (D-040, 모델 B) — nginx 뒤, 모든 요청의 첫 관문
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::waf_guard))
        .with_state(state);
    Ok(app)
}

/// `/uploads`의 ServeDir가 파일을 못 찾았을 때의 폴백 (D-069).
/// 이미지 확장자 요청이면 '삭제된 이미지입니다' 플레이스홀더 SVG를 200으로,
/// 그 외(첨부 등)는 평범한 404를 돌려준다. 본문에 박힌 이미지 URL을 고치지 않고도
/// 관리자가 지운 에디터 이미지가 엑박 대신 안내 박스로 보이게 한다.
async fn uploads_placeholder(uri: axum::http::Uri) -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = uri.path().to_ascii_lowercase();
    let is_image = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".svg", ".avif"]
        .iter()
        .any(|ext| path.ends_with(ext));
    if !is_image {
        return (axum::http::StatusCode::NOT_FOUND, "찾을 수 없습니다").into_response();
    }
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180" viewBox="0 0 320 180">
<rect width="320" height="180" fill="#f1f3f5" stroke="#ced4da" stroke-width="1"/>
<text x="160" y="90" fill="#868e96" font-size="16" text-anchor="middle" dominant-baseline="middle" font-family="-apple-system,sans-serif">🚫 삭제된 이미지입니다</text>
</svg>"##;
    (
        [
            (axum::http::header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        svg,
    )
        .into_response()
}

/// 뼈대가 제공하는 전체 라우트 (게시판/회원/관리자/피드 등)
fn core_router() -> Router<AppState> {
    Router::new()
        .route("/", get(handlers::home::index))
        // LB 헬스체크 (D-025) — ip_guard에서 차단 검사 없이 통과
        .route("/health", get(handlers::health))
        // 회원
        .route(
            "/register",
            get(handlers::user::register_form).post(handlers::user::register),
        )
        .route(
            "/login",
            get(handlers::user::login_form).post(handlers::user::login),
        )
        .route("/logout", get(handlers::user::logout))
        .route(
            "/profile",
            get(handlers::user::profile_form).post(handlers::user::profile_update),
        )
        .route("/profile/delete", post(handlers::user::profile_delete))
        .route("/profile/avatar", post(handlers::user::avatar_upload))
        .route(
            "/find-password",
            get(handlers::user::find_password_form).post(handlers::user::find_password),
        )
        .route(
            "/reset-password",
            get(handlers::user::reset_password_form).post(handlers::user::reset_password),
        )
        // 쪽지
        .route("/messages", get(handlers::message::inbox).post(handlers::message::send))
        .route("/messages/sent", get(handlers::message::sent))
        .route("/messages/{id}/read", post(handlers::message::mark_read))
        .route("/messages/{id}/delete", post(handlers::message::delete))
        // 외부 연동 API — 개발자 셀프서비스 + 관리자 오버사이트 (D-057, 웹 페이지)
        .route(
            "/developer/apps",
            get(handlers::api::developer_apps).post(handlers::api::developer_create),
        )
        .route("/developer/apps/{id}/delete", post(handlers::api::developer_delete))
        .route("/developer/apps/{id}/rotate", post(handlers::api::developer_rotate))
        .route(
            "/developer/apps/{id}/webhooks",
            get(handlers::api::webhooks_page).post(handlers::api::webhook_create),
        )
        .route("/developer/webhooks/{id}/delete", post(handlers::api::webhook_delete))
        .route("/developer/docs", get(handlers::api::developer_docs))
        .route("/admin/api", get(handlers::api::admin_api))
        .route("/admin/api/{id}/approve", post(handlers::api::admin_api_approve))
        .route("/admin/api/{id}/toggle", post(handlers::api::admin_api_toggle))
        // OAuth2 사용자 위임 동의 화면(웹, CSRF+세션) — D-057 Phase 2
        .route(
            "/oauth/authorize",
            get(handlers::api::authorize_get).post(handlers::api::authorize_post),
        )
        // 스크랩 / 페이지 / 통합검색 / FAQ / 문의 / 피드
        .route("/scraps", get(handlers::post::scraps_page))
        .route("/page/{slug}", get(handlers::page::view))
        .route("/search", get(handlers::search::search))
        .route("/verify-email", get(handlers::user::verify_email))
        .route("/faq", get(handlers::faq::list))
        .route(
            "/inquiry",
            get(handlers::inquiry::my_list).post(handlers::inquiry::create),
        )
        .route("/rss/{slug}", get(handlers::feed::rss))
        .route("/sitemap.xml", get(handlers::feed::sitemap))
        .route("/robots.txt", get(handlers::feed::robots))
        .route("/drafts", get(handlers::post::drafts_page))
        .route("/upload/editor-image", post(handlers::upload::editor_image))
        .route("/poll/{id}/vote", post(handlers::poll::vote))
        // 상점 (D-032)
        .route("/shop", get(handlers::shop::list))
        .route("/shop/item/{id}", get(handlers::shop::item))
        .route("/shop/cart", get(handlers::shop::cart_page).post(handlers::shop::cart_add))
        .route("/shop/cart/{id}/update", post(handlers::shop::cart_update))
        .route("/shop/cart/{id}/delete", post(handlers::shop::cart_delete))
        .route(
            "/shop/checkout",
            get(handlers::shop::checkout_form).post(handlers::shop::checkout),
        )
        .route("/shop/orders", get(handlers::shop::my_orders))
        .route("/shop/order/{id}", get(handlers::shop::order_view))
        .route("/shop/order/{id}/cancel", post(handlers::shop::order_cancel))
        .route("/shop/item/{id}/review", post(handlers::shop::review_create))
        .route("/shop/review/{id}/delete", post(handlers::shop::review_delete))
        // 알림
        .route("/notifications", get(handlers::notification::list))
        .route("/notifications/{id}/go", get(handlers::notification::go))
        .route("/notifications/read-all", post(handlers::notification::read_all))
        // 게시판/게시물
        .route("/board/{slug}", get(handlers::post::list))
        .route("/board/{slug}/tag/{tag}", get(handlers::post::tag_list))
        // 위키 (D-038)
        .route("/wiki", get(handlers::wiki::index))
        .route(
            "/wiki/new",
            get(handlers::wiki::new_form).post(handlers::wiki::create),
        )
        .route("/wiki/{title}", get(handlers::wiki::view))
        .route(
            "/wiki/{title}/edit",
            get(handlers::wiki::edit_form).post(handlers::wiki::edit),
        )
        .route("/wiki/{title}/history", get(handlers::wiki::history))
        .route("/wiki/{title}/rev/{id}", get(handlers::wiki::revision))
        .route("/wiki/{title}/revert/{id}", post(handlers::wiki::revert))
        .route("/wiki/{title}/lock", post(handlers::wiki::toggle_lock))
        .route(
            "/board/{slug}/write",
            get(handlers::post::write_form).post(handlers::post::write),
        )
        .route("/post/{id}", get(handlers::post::view))
        .route(
            "/post/{id}/edit",
            get(handlers::post::edit_form).post(handlers::post::edit),
        )
        .route("/post/{id}/delete", post(handlers::post::delete))
        .route("/post/{id}/guest-delete", post(handlers::post::guest_delete))
        .route("/post/{id}/vote", post(handlers::post::vote))
        .route("/post/{id}/scrap", post(handlers::post::scrap_toggle))
        .route("/post/{id}/report", post(handlers::post::report_post))
        .route("/post/{id}/comment", post(handlers::comment::create))
        .route("/post/{id}/move", post(handlers::post::move_post))
        .route("/post/{id}/copy", post(handlers::post::copy_post))
        .route("/comment/{id}/delete", post(handlers::comment::delete))
        .route("/comment/{id}/report", post(handlers::post::report_comment))
        .route("/comment/{id}/like", post(handlers::comment::like))
        .route("/attachment/{id}", get(handlers::post::attachment_download))
        .route("/attachment/{id}/delete", post(handlers::post::attachment_delete))
        // 관리자
        // AI 글쓰기 보조 (D-064) — 로그인 회원, CSRF·세션 계층 안
        .route("/ai/assist", post(handlers::ai::assist))
        .route("/admin/compose", get(handlers::ai::compose_page))
        .route("/admin/compose/draft", post(handlers::ai::compose_draft))
        .route("/admin/compose/search", get(handlers::ai::compose_search))
        .route("/admin/compose/source", get(handlers::ai::compose_source))
        .route("/admin", get(handlers::admin::dashboard))
        .route("/admin/visitors", get(handlers::admin::visitors_page))
        // 상점 관리 (D-032)
        .route("/admin/shop/products/bulk-delete", post(handlers::admin::shop_products_bulk_delete))
        .route("/admin/shop/products", get(handlers::admin::shop_products))
        .route(
            "/admin/shop/products/new",
            get(handlers::admin::shop_product_new_form).post(handlers::admin::shop_product_create),
        )
        .route(
            "/admin/shop/products/{id}/edit",
            get(handlers::admin::shop_product_edit_form).post(handlers::admin::shop_product_edit),
        )
        .route("/admin/shop/products/{id}/delete", post(handlers::admin::shop_product_delete))
        .route(
            "/admin/shop/products/{id}/options",
            post(handlers::admin::shop_option_create),
        )
        .route("/admin/shop/options/{id}/edit", post(handlers::admin::shop_option_edit))
        .route("/admin/shop/options/{id}/delete", post(handlers::admin::shop_option_delete))
        .route("/admin/shop/categories", post(handlers::admin::shop_category_create))
        .route("/admin/shop/categories/{id}/delete", post(handlers::admin::shop_category_delete))
        .route("/admin/shop/orders", get(handlers::admin::shop_orders))
        .route("/admin/shop/orders/{id}/status", post(handlers::admin::shop_order_status))
        .route("/admin/appearance", get(handlers::appearance::page))
        .route("/admin/appearance/install", post(handlers::appearance::install))
        .route("/admin/appearance/install-url", post(handlers::appearance::install_url))
        .route("/admin/appearance/activate", post(handlers::appearance::activate_theme))
        .route("/admin/appearance/{kind}/{id}/export", get(handlers::appearance::export))
        .route("/admin/appearance/{kind}/{id}/delete", post(handlers::appearance::delete))
        .route("/admin/boards", get(handlers::admin::boards))
        .route("/admin/boards/bulk-delete", post(handlers::admin::boards_bulk_delete))
        .route(
            "/admin/boards/new",
            get(handlers::admin::board_new_form).post(handlers::admin::board_create),
        )
        .route(
            "/admin/boards/{id}/edit",
            get(handlers::admin::board_edit_form).post(handlers::admin::board_edit),
        )
        .route("/admin/boards/{id}/delete", post(handlers::admin::board_delete))
        .route(
            "/admin/groups",
            get(handlers::admin::groups).post(handlers::admin::group_create),
        )
        .route("/admin/groups/{id}/edit", post(handlers::admin::group_edit))
        .route("/admin/groups/{id}/delete", post(handlers::admin::group_delete))
        .route("/admin/groups/bulk-delete", post(handlers::admin::groups_bulk_delete))
        .route(
            "/admin/menus",
            get(handlers::admin::menus_page).post(handlers::admin::menu_create),
        )
        .route("/admin/menus/{id}/edit", post(handlers::admin::menu_edit))
        .route("/admin/menus/{id}/delete", post(handlers::admin::menu_delete))
        .route("/admin/menus/{id}/move/{dir}", post(handlers::admin::menu_move))
        .route("/admin/menus/bulk-delete", post(handlers::admin::menus_bulk_delete))
        .route(
            "/admin/members",
            get(handlers::admin::members).post(handlers::admin::member_create),
        )
        .route(
            "/admin/members/{id}",
            get(handlers::admin::member_detail).post(handlers::admin::member_update),
        )
        .route("/admin/members/{id}/point", post(handlers::admin::member_point))
        .route(
            "/admin/members/{id}/toggle-admin",
            post(handlers::admin::member_toggle_admin),
        )
        .route("/admin/members/{id}/delete", post(handlers::admin::member_delete))
        .route("/admin/pages", get(handlers::admin::pages_list))
        .route(
            "/admin/pages/new",
            get(handlers::admin::page_new_form).post(handlers::admin::page_create),
        )
        .route(
            "/admin/pages/{id}/edit",
            get(handlers::admin::page_edit_form).post(handlers::admin::page_edit),
        )
        .route("/admin/pages/{id}/delete", post(handlers::admin::page_delete))
        .route("/admin/pages/bulk-delete", post(handlers::admin::pages_bulk_delete))
        .route("/admin/faqs", get(handlers::admin::faqs_list))
        .route(
            "/admin/faqs/new",
            get(handlers::admin::faq_new_form).post(handlers::admin::faq_create),
        )
        .route(
            "/admin/faqs/{id}/edit",
            get(handlers::admin::faq_edit_form).post(handlers::admin::faq_edit),
        )
        .route("/admin/faqs/{id}/delete", post(handlers::admin::faq_delete))
        .route("/admin/faqs/bulk-delete", post(handlers::admin::faqs_bulk_delete))
        .route("/admin/polls", get(handlers::admin::polls_list))
        .route(
            "/admin/polls/new",
            get(handlers::admin::poll_new_form).post(handlers::admin::poll_create),
        )
        .route("/admin/polls/bulk-delete", post(handlers::admin::polls_bulk_delete))
        .route("/admin/polls/{id}/toggle", post(handlers::admin::poll_toggle))
        .route("/admin/polls/{id}/delete", post(handlers::admin::poll_delete))
        .route("/admin/promo", get(handlers::admin::promo_list))
        .route(
            "/admin/promo/popup/new",
            get(handlers::admin::popup_new_form).post(handlers::admin::popup_create),
        )
        .route("/admin/promo/popup/{id}/toggle", post(handlers::admin::popup_toggle))
        .route("/admin/promo/popup/{id}/delete", post(handlers::admin::popup_delete))
        .route("/admin/promo/popup/bulk-delete", post(handlers::admin::popups_bulk_delete))
        .route(
            "/admin/promo/banner/new",
            get(handlers::admin::banner_new_form).post(handlers::admin::banner_create),
        )
        .route("/admin/promo/banner/{id}/delete", post(handlers::admin::banner_delete))
        .route("/admin/promo/banner/bulk-delete", post(handlers::admin::banners_bulk_delete))
        .route(
            "/admin/posts",
            get(handlers::admin::posts_manage).post(handlers::admin::posts_bulk_delete),
        )
        // AI 장편 저작 스튜디오 (D-070) — 독립 도메인 /studio (Capability::Studio)
        .route("/studio", get(handlers::studio::home).post(handlers::studio::create))
        .route("/studio/new", get(handlers::studio::new_form))
        .route("/studio/{id}", get(handlers::studio::dashboard))
        .route(
            "/studio/{id}/plan",
            get(handlers::studio::plan).post(handlers::studio::plan_save),
        )
        .route("/studio/{id}/plan/draft", post(handlers::studio::plan_draft))
        .route("/studio/{id}/report", get(handlers::studio::report_page))
        .route("/studio/{id}/report/run", post(handlers::studio::report_run))
        .route("/studio/{id}/bible", get(handlers::studio::bible_page))
        .route("/studio/{id}/bible/canon/add", post(handlers::studio::canon_add))
        .route("/studio/{id}/bible/character/add", post(handlers::studio::character_add))
        .route("/studio/{id}/bible/lore/add", post(handlers::studio::lore_add))
        .route("/studio/{id}/bible/beat/add", post(handlers::studio::beat_add))
        .route("/studio/{id}/bible/{kind}/{item}/delete", post(handlers::studio::bible_delete))
        .route("/studio/{id}/suggest", post(handlers::studio::bible_suggest))
        .route("/studio/{id}/threads", get(handlers::studio::threads_page))
        .route("/studio/{id}/threads/add", post(handlers::studio::thread_add))
        .route("/studio/{id}/threads/{tid}/resolve", post(handlers::studio::thread_resolve))
        .route("/studio/{id}/threads/{tid}/reopen", post(handlers::studio::thread_reopen))
        .route("/studio/{id}/threads/{tid}/delete", post(handlers::studio::thread_delete))
        .route("/studio/{id}/outline", get(handlers::studio::outline))
        .route("/studio/{id}/outline/status", get(handlers::studio::outline_status))
        .route("/studio/{id}/outline/ws", get(handlers::studio::outline_ws))
        .route("/studio/{id}/outline/generate", post(handlers::studio::outline_generate))
        .route("/studio/{id}/outline/add", post(handlers::studio::node_add))
        .route("/studio/{id}/outline/clear", post(handlers::studio::outline_clear))
        .route("/studio/{id}/delete", post(handlers::studio::project_delete))
        .route("/studio/{id}/outline/node/{nid}", post(handlers::studio::node_update))
        .route("/studio/{id}/outline/node/{nid}/delete", post(handlers::studio::node_delete))
        .route("/studio/{id}/write/start", post(handlers::studio::write_start))
        .route("/studio/{id}/review/start", post(handlers::studio::review_start))
        .route("/studio/{id}/write/{action}", post(handlers::studio::write_pause))
        .route("/studio/{id}/node/{nid}", get(handlers::studio::node_view))
        .route("/studio/{id}/node/{nid}/panel", get(handlers::studio::node_panel))
        .route("/studio/{id}/node/{nid}/edit", post(handlers::studio::node_edit))
        .route("/studio/{id}/node/{nid}/regenerate", post(handlers::studio::node_regenerate))
        .route("/studio/{id}/node/{nid}/review", post(handlers::studio::node_review))
        .route("/studio/{id}/node/{nid}/approve", post(handlers::studio::node_approve))
        .route("/studio/{id}/node/{nid}/revert/{rev}", post(handlers::studio::node_revert))
        .route("/studio/{id}/node/{nid}/revision/{rev}", get(handlers::studio::node_revision))
        // D-071: 모델 설정은 관리자 ▸ AI 모델 관리(/admin/ai)로 통합(스튜디오별 설정 폐지)
        .route("/studio/{id}/publish", get(handlers::studio::publish))
        .route("/studio/{id}/publish/board", post(handlers::studio::publish_board))
        .route("/studio/{id}/publish/serial", post(handlers::studio::publish_serial))
        .route("/studio/{id}/publish/wiki", post(handlers::studio::publish_wiki))
        .route("/studio/{id}/export/pdf", get(handlers::studio::export_pdf))
        .route("/studio/{id}/export/markdown", get(handlers::studio::export_markdown))
        .route("/studio/{id}/export/print", get(handlers::studio::export_print))
        // 업로드 파일 관리 (D-069) — 에디터 이미지/첨부 갤러리 + 삭제
        .route("/admin/uploads", get(handlers::files::page))
        .route("/admin/uploads/editor/{id}/delete", post(handlers::files::editor_delete))
        .route("/admin/uploads/attachment/{id}/delete", post(handlers::files::attachment_delete))
        .route("/admin/inquiries", get(handlers::admin::inquiries_list))
        .route("/admin/inquiries/bulk-delete", post(handlers::admin::inquiries_bulk_delete))
        .route("/admin/inquiries/{id}/answer", post(handlers::admin::inquiry_answer))
        .route("/admin/inquiries/{id}/delete", post(handlers::admin::inquiry_delete))
        .route("/admin/reports", get(handlers::admin::reports_list))
        .route("/admin/reports/bulk-delete", post(handlers::admin::reports_bulk_delete))
        .route("/admin/reports/{id}/resolve", post(handlers::admin::report_resolve))
        .route("/admin/reports/{id}/delete", post(handlers::admin::report_delete))
        // WAF 관리 (D-040): 봇 차단 규칙 편집 + 차단 로그 조회
        .route(
            "/admin/waf",
            get(handlers::admin::waf_page).post(handlers::admin::waf_update),
        )
        // 그룹/권한 관리 (D-048)
        .route(
            "/admin/roles",
            get(handlers::admin::roles_page).post(handlers::admin::role_create),
        )
        .route("/admin/roles/{id}/edit", post(handlers::admin::role_update))
        .route("/admin/roles/{id}/delete", post(handlers::admin::role_delete))
        .route("/admin/members/{id}/groups", post(handlers::admin::member_groups_update))
        // 자동 등업 (D-058)
        .route(
            "/admin/promotions",
            get(handlers::admin::promotions_page).post(handlers::admin::promotion_save),
        )
        .route("/admin/promotions/{id}/delete", post(handlers::admin::promotion_delete))
        .route("/admin/promotions/reevaluate", post(handlers::admin::promotion_reevaluate))
        .route("/admin/promotions/approve/{user_id}", post(handlers::admin::promotion_approve))
        .route("/admin/members/{id}/promote", post(handlers::admin::member_promote))
        .route("/admin/members/{id}/demote", post(handlers::admin::member_demote))
        // 위키 승인 큐 (D-047)
        .route("/admin/wiki", get(handlers::wiki::admin_queue))
        .route("/admin/wiki/rev/{id}/approve", post(handlers::wiki::approve))
        .route("/admin/wiki/rev/{id}/reject", post(handlers::wiki::reject))
        .route(
            "/admin/mail",
            get(handlers::admin::mail_form).post(handlers::admin::mail_send),
        )
        .route("/admin/mail/templates", get(handlers::admin::mail_templates_page))
        .route(
            "/admin/mail/templates/{scenario}",
            post(handlers::admin::mail_template_save),
        )
        // AI 모델 관리 (D-071) — 프리셋 CRUD + 용도 배정
        .route("/admin/ai", get(handlers::ai::ai_models_page))
        .route("/admin/ai/preset", post(handlers::ai::ai_preset_create))
        .route("/admin/ai/preset/{id}", post(handlers::ai::ai_preset_update))
        .route("/admin/ai/preset/{id}/delete", post(handlers::ai::ai_preset_delete))
        .route("/admin/ai/assign", post(handlers::ai::ai_assign))
        .route(
            "/admin/settings",
            get(handlers::admin::settings_form).post(handlers::admin::settings_update),
        )
}

/// Ctrl+C(SIGINT) 또는 SIGTERM(systemd/k8s 종료 신호)을 기다린다
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c().await.ok();
    };
    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM 핸들러 설치 실패")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[cfg(test)]
mod logging_tests {
    /// 파일 롤링 로깅(tracing-appender)이 실제로 파일에 기록되는지 — winston-daily-rotate 대응 (D-072).
    #[test]
    fn rolling_file_appender_writes_log_line() {
        let dir = std::env::temp_dir().join(format!("rb-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let appender = tracing_appender::rolling::RollingFileAppender::builder()
            .rotation(tracing_appender::rolling::Rotation::DAILY)
            .filename_prefix("rboard")
            .filename_suffix("log")
            .max_log_files(3)
            .build(&dir)
            .expect("build appender");
        let (nb, guard) = tracing_appender::non_blocking(appender);
        // 전역 오염 없이 이 블록에서만 적용.
        let sub = tracing_subscriber::fmt().with_writer(nb).with_ansi(false).finish();
        tracing::subscriber::with_default(sub, || {
            tracing::info!(target: "rboard_core::test", "rolling-file-marker-XYZ");
        });
        drop(guard); // 워커 flush 대기
        std::thread::sleep(std::time::Duration::from_millis(150));
        let found = std::fs::read_dir(&dir)
            .expect("read log dir")
            .flatten()
            .any(|e| std::fs::read_to_string(e.path()).map(|s| s.contains("rolling-file-marker-XYZ")).unwrap_or(false));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(found, "롤링 파일에 로그 라인이 기록돼야 한다");
    }
}
