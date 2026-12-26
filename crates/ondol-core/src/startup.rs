//! 기동 (D-249) — 프로세스 진입점 `run()` 과 그 부속: 로깅 초기화, 백그라운드 워커 스폰,
//! 사이트 확장(결제 게이트웨이·소셜 제공자) 합성.
//!
//! `lib.rs` 에서 갈라져 나왔다. **워커는 전부 여기서 소유한다** — `build_app()` 은 라우터 조립만
//! 하고 워커를 띄우지 않는다(D-034/D-100). 그 경계가 한 파일 안에 섞여 있으면 통합 테스트가
//! `build_app` 을 부를 때 워커가 함께 뜨는 사고로 이어진다.

use std::future::Future;
use std::sync::Arc;

use crate::templating::build_tera;
use sea_orm::Database;
use tower_sessions::ExpiredDeletion;
use tower_sessions_sqlx_store::PostgresStore;

use crate::{
    book, build_app, chat_push, chat_retention, cluster, config, db, file_jobs, handlers, i18n, mail,
    domain, maintenance, observability, payments, realtime, reserve, security, shared_http_client, storage, AppState, SiteHooks,
};

/// 서버 기동 진입점: 파생 사이트는 `ondol_core::run(MySite).await` 한 줄로 시작한다
/// 구조화 로깅 초기화 (D-072). 콘솔(stderr)은 항상, `LOG_DIR` 설정 시 **파일 롤링**도 추가.
/// - `RUST_LOG`: 레벨/모듈 필터(미설정 시 info). 예 `ondol_core::ai=trace`
/// - `LOG_FORMAT=json`: JSON 라인(콘솔·파일 공통)
/// - `LOG_DIR`: 로그 파일 디렉터리(미설정=콘솔만). 파일명 `ondol.YYYY-MM-DD.log`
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
                .filename_prefix("ondol")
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

/// 코어 기본 + 사이트 추가 게이트웨이를 합친다 (D-164).
/// 같은 `id()` 는 **사이트 것이 이긴다** — 코어 구현의 동작만 바꾸고 싶을 때를 위해.
#[cfg(feature = "shop")]
fn compose_gateways<S: SiteHooks>(
    config: &config::Config,
    site: &S,
) -> Vec<Box<dyn payments::PaymentGateway>> {
    let extra = site.payment_gateways();
    let overridden: Vec<&'static str> = extra.iter().map(|g| g.id()).collect();
    let mut v: Vec<Box<dyn payments::PaymentGateway>> = payments::core_registry(config)
        .into_iter()
        .filter(|g| !overridden.contains(&g.id()))
        .collect();
    v.extend(extra);
    v
}

/// 코어 기본 + 사이트 추가 소셜 제공자 (D-164). 덮어쓰기 규칙은 게이트웨이와 동일.
fn compose_oauth<S: SiteHooks>(site: &S) -> Vec<Box<dyn handlers::social::OauthProvider>> {
    let extra = site.oauth_providers();
    let overridden: Vec<&'static str> = extra.iter().map(|p| p.id()).collect();
    let mut v: Vec<Box<dyn handlers::social::OauthProvider>> =
        handlers::social::core_providers()
            .into_iter()
            .filter(|p| !overridden.contains(&p.id()))
            .collect();
    v.extend(extra);
    v
}

pub async fn run<S: SiteHooks>(site: S) -> anyhow::Result<()> {
    // .env 파일을 프로세스 환경변수로 로드 (파일이 없으면 시스템 환경변수만 사용)
    dotenvy::dotenv().ok();
    // 로깅 초기화 (D-072). 가드는 프로그램 수명 동안 유지해야 종료 시 파일 버퍼가 flush됨.
    let _log_guard = init_logging();
    // 메트릭 recorder 전역 설치 (D-123) — request_timing이 기록, /metrics가 렌더(옵트인).
    observability::init();
    // 잘못 적은 한도를 짐작해서 뜨지 않는다 — 한도 없음으로 읽으면 요금이, 금지로 읽으면 기능이 조용히 바뀐다 (D-332).
    config::AiDailyLimit::from_env()?;
    let config = config::Config::from_env();

    // 사이트 i18n 오버레이 적재 (D-146) — 컴포지션 루트에서 1회. 번역 조회보다 먼저 와야 한다.
    if let Some(dir) = config.site_i18n_dir.as_deref() {
        i18n::load_site_overlay(dir);
    }

    // 프로덕션 하드닝: APP_SECRET 미설정 경고. 비어 있으면 민감정보(AI 키·PG 키) 암호화가
    // 빈 키에서 파생돼 사실상 무방비다. HTTPS(SESSION_SECURE=1) 환경이면 더 강하게 경고.
    if config.app_secret.trim().is_empty() {
        if config.session_secure {
            tracing::warn!(
                "APP_SECRET 미설정 — 프로덕션(HTTPS)에서 저장 키 암호화가 무력화됩니다. \
                 .env 에 강한 무작위 APP_SECRET 을 지정하세요."
            );
        } else {
            tracing::warn!("APP_SECRET 미설정 — 저장 키 암호화 비활성(로컬/개발 외에는 지정 권장).");
        }
    }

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
        let init_result = match db::init(&db, &config.default_lang).await {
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
    // 예약 스토어 주입 (PSA, D-104): REDIS_URL 유무에 따라 Redis/InMemory 선택
    #[cfg(feature = "reserve")]
    let reserve = reserve::from_config(&config).await?;
    // 채팅 실시간 버스 주입 (PSA, D-169): REDIS_URL 유무에 따라 Redis/PG LISTEN. 리스너 태스크는
    // 이 안에서 뜨므로 **run()이 소유**한다(build_app 반복 호출로 누적되지 않게 — D-100).
    #[cfg(feature = "chat")]
    let chat_realtime = realtime::from_config(&config, &pool).await?;
    let state = AppState {
        db,
        pool: pool.clone(),
        tera,
        config: config.clone(),
        mailer,
        files: storage::from_config(&config)?,
        waf_rate: Arc::new(security::RateLimiter::new()),
        rules_cache: Arc::new(security::RuleCache::new()),
        login_throttle: Arc::new(security::LoginThrottle::new(pool.clone())),
        http: shared_http_client(),
        #[cfg(feature = "studio")]
        book_progress: Arc::new(cluster::Fanout::start(pool.clone(), book::PROGRESS_CHANNEL, 256)),
        #[cfg(feature = "reserve")]
        reserve,
        #[cfg(feature = "chat")]
        chat_realtime,
        #[cfg(feature = "shop")]
        payment_gateways: Arc::new(compose_gateways(&config, &site)),
        oauth_providers: Arc::new(compose_oauth(&site)),
        capabilities: Arc::new(domain::access::all(site.extra_capabilities())),
        setup_pending: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let site = Arc::new(site);

    // 도메인 백그라운드 워커들 — 전부 "N초 주기 + advisory lock으로 1개 인스턴스만 처리" 골격.
    // 메일 큐(D-027) / 파일 삭제 잡큐(D-065) / 저작 스튜디오 집필(D-070, paused 스킵·진입 시 고아
    // reclaim) / 유지보수(D-023, 기동 직후 1회 + 1시간 주기 — 사이트 hourly 훅 포함 D-031).
    spawn_periodic("mail-queue", 60, state.clone(), |s| async move {
        mail::process_queue(&s).await
    });
    spawn_periodic("file-jobs", 30, state.clone(), |s| async move {
        file_jobs::process_queue(&s).await
    });
    #[cfg(feature = "studio")]
    spawn_periodic("book", 10, state.clone(), |s| async move {
        book::process_queue(&s).await
    });
    // 예매 대기열 입장 (D-104, R3) — 1초마다 queue_enabled 슬롯에 초당 k명 입장.
    // 대기열 운영 슬롯이 없으면 SELECT 1회로 끝나 평상시 비용은 무시할 수준.
    #[cfg(feature = "reserve")]
    spawn_periodic("reserve-admit", 1, state.clone(), |s| async move {
        reserve::admission_tick(&s).await
    });
    let sched_site = site.clone();
    spawn_periodic("maintenance", 3600, state.clone(), move |s| {
        let site = sched_site.clone();
        async move { maintenance::run_locked(&s, site.as_ref()).await }
    });
    // 사이트 전용 1분 작업 (D-329) — 훅을 구현하지 않은 사이트에서는 잠금 조회 1회로 끝난다.
    let minute_site = site.clone();
    spawn_periodic("site-minutely", 60, state.clone(), move |s| {
        let site = minute_site.clone();
        async move { maintenance::run_site_minutely(&s, site.as_ref()).await }
    });
    // 채팅 메시지 보존 (§11-6, D-205) — 기본은 무제한(끔)이라 평상시 비용은 SELECT 1회.
    #[cfg(feature = "chat")]
    spawn_periodic("chat-retention", 3600, state.clone(), |s| async move {
        chat_retention::run_locked(&s).await
    });
    // 채팅 푸시 발송 (§5-E, D-137, M5) — 대기 중인 게 없으면 SELECT 1회. 웹훅(20초)과 같은
    // 주기: 너무 느리면 "오프라인 참여자에게 알림"이 실시간성을 잃는다.
    #[cfg(feature = "chat")]
    spawn_periodic("chat-push", 20, state.clone(), |s| async move {
        let client = s.http.clone();
        chat_push::deliver_pending(&s, &client).await
    });

    // 인프라 워커도 run()이 소유한다 (D-100) — build_app은 라우터 조립만 하므로
    // 테스트가 build_app을 반복 호출해도 워커가 프로세스에 누적되지 않는다.
    // 설정 전파 (D-174): 다른 인스턴스가 바꾼 테마·스킨·보안 규칙을 따라간다.
    // 단일 인스턴스에서도 켜 둔다 — 비용은 LISTEN 커넥션 하나와 30초마다 정수 1건 조회이고,
    // 배포가 한 대에서 두 대로 늘어나는 날 아무것도 안 해도 되는 편이 낫다.
    cluster::init(&pool).await;
    cluster::start(state.clone());
    // 만료 세션 정리 (D-017): 저장소 자체가 1시간 주기 루프를 돈다
    let session_cleanup_store = PostgresStore::new(pool.clone());
    tokio::spawn(async move {
        // 이 루프가 오류로 반환하면 만료 세션이 **영구히** 쌓인다 — 조용히 끝나지 않게
        // 로그를 남기고 1분 뒤 다시 건다 (D-150).
        loop {
            if let Err(e) = session_cleanup_store
                .clone()
                .continuously_delete_expired(tokio::time::Duration::from_secs(3600))
                .await
            {
                tracing::error!("[sessions] 만료 세션 정리 루프 중단 — 60초 후 재시작: {e}");
            }
            tokio::time::sleep(tokio::time::Duration::from_secs(60)).await;
        }
    });
    // WAF 레이트리밋/로그인 스로틀 카운터 만료 청소 (D-040): 인메모리 누수 방지
    spawn_periodic("waf-cleanup", 60, state.clone(), |s| async move {
        s.waf_rate.cleanup();
        s.login_throttle.cleanup().await;
        // 세션 없는 캡차 챌린지 (§11-1) — 발급만 하고 답하지 않은 행이 쌓이는 것을 막는다.
        crate::security::captcha::cleanup_challenges(&s.pool).await;
        Ok(())
    });
    // SNS 마케팅 발행 워커 (D-253) — 예약 도래 → 채널 전송 → 재시도(분류별 백오프).
    // 웹훅과 같은 20초: 더 느리면 "즉시 발행"이 즉시가 아니게 되고, 더 빠를 이유는 없다
    // (예약 발행의 초 단위 정확도는 비목표 — docs/SOCIAL-PUBLISHING.md §3).
    spawn_periodic("social", 20, state.clone(), |s| async move {
        crate::socialpub::worker::process_queue(&s).await
    });
    // 웹훅 전송 워커 (D-057 Phase 3a) — 대기 중인 전송을 주기 처리(HMAC·재시도).
    // 공유 클라이언트(state.http)가 리다이렉트 추종 금지라 SSRF 302 우회도 막힌다 (D-090).
    spawn_periodic("webhooks", 20, state.clone(), |s| async move {
        let client = s.http.clone();
        handlers::api::deliver_pending_webhooks(&s, &client).await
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

/// 주기 실행 백그라운드 워커 골격 — `interval.tick()`은 첫 호출이 즉시 반환되므로
/// 기동 직후 1회 실행 후 N초 주기로 돈다. 오류는 로그만 남기고 다음 틱에 재시도(워커 불사).
/// 다중 인스턴스 중복 방지(advisory lock)는 각 task 함수의 책임이다 (D-025).
///
/// **패닉도 다음 틱으로 넘긴다 (D-150)**: 예전에는 `Err`만 살아남고 패닉이면 루프째 죽어
/// — 로그 한 줄 없이 — 프로세스 수명 내내 그 워커가 정지했다. 증상은 "메일이 안 나감"인데
/// 로그에는 아무것도 없어 진단이 거의 불가능하다. 도달 가능한 패닉이 지금 없더라도,
/// 앞으로 생길 패닉 하나가 영구 장애가 되는 구조 자체를 없앤다.
///
/// **밀린 틱은 몰아치지 않는다**: `MissedTickBehavior::Delay` — 한 틱이 주기보다 오래
/// 걸렸다고 밀린 횟수만큼 연속 실행하면(기본 Burst), 느려진 원인 위에 부하를 더 얹는다.
fn spawn_periodic<F, Fut>(name: &'static str, secs: u64, state: AppState, task: F)
where
    F: Fn(AppState) -> Fut + Send + 'static,
    Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
{
    tokio::spawn(async move {
        // 기동 지터 (D-165) — 예전에는 워커 7종이 **기동 즉시 동시에** 첫 틱을 돌려,
        // 재시작 순간마다 DB 커넥션과 advisory lock 경합이 한 점에 몰렸다.
        // 주기의 절반 안에서 워커 이름으로 결정적 오프셋을 준다: 무작위가 아니라
        // 결정적이라 같은 배포에서 같은 배치가 되고, 재현·설명이 가능하다.
        let jitter = startup_jitter(name, secs);
        if !jitter.is_zero() {
            tokio::time::sleep(jitter).await;
        }
        tracing::info!(
            target: "ondol_core::worker",
            "[{name}] 워커 시작 — 주기 {secs}초, 기동 지연 {}ms",
            jitter.as_millis()
        );
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(secs));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            run_tick(name, task(state.clone())).await;
        }
    });
}

/// 워커 기동 지터 — 이름 해시로 `[0, 주기/2)` 안의 결정적 오프셋 (D-165).
///
/// 1초 주기 워커(예매 입장)까지 지연시키면 체감 반응이 나빠지므로 **2초 미만 주기는 지연 없음**.
fn startup_jitter(name: &str, secs: u64) -> std::time::Duration {
    if secs < 2 {
        return std::time::Duration::ZERO;
    }
    let h = name.bytes().fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(b as u64));
    let span_ms = secs.saturating_mul(500).max(1); // 주기의 절반(ms)
    std::time::Duration::from_millis(h % span_ms)
}

/// 워커 한 틱 실행 — 실패를 **루프 밖으로 새지 않게** 흡수하고 로그로 드러낸다 (D-150).
///
/// 틱을 별도 태스크로 띄우는 이유는 격리다: 패닉이 여기서 멈추고 루프는 다음 틱을 계속한다.
/// (`catch_unwind` 대신 `tokio::spawn` — 새 의존성 없이 같은 격리를 얻는다.)
async fn run_tick<Fut>(name: &str, fut: Fut) -> TickOutcome
where
    Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
{
    match tokio::spawn(fut).await {
        Ok(Ok(())) => TickOutcome::Ok,
        Ok(Err(e)) => {
            tracing::error!("[{name}] 워커 오류: {e}");
            TickOutcome::Failed
        }
        Err(join) if join.is_panic() => {
            tracing::error!("[{name}] 워커 패닉 — 다음 틱에 계속: {join}");
            TickOutcome::Panicked
        }
        Err(join) => {
            tracing::warn!("[{name}] 워커 태스크 취소: {join}");
            TickOutcome::Cancelled
        }
    }
}

/// 한 틱의 결말 — 로그 외에 테스트가 관찰할 수 있는 표면.
#[derive(Debug, PartialEq, Eq)]
enum TickOutcome {
    Ok,
    Failed,
    Panicked,
    Cancelled,
}

#[cfg(test)]
mod worker_tick_tests {
    use super::startup_jitter;

    /// 워커 7종이 기동 즉시 동시에 첫 틱을 돌던 문제 (D-165).
    #[test]
    fn startup_jitter_spreads_workers_within_half_a_period() {
        // 같은 이름 → 항상 같은 값(결정적) — 재현·설명이 가능해야 한다.
        assert_eq!(startup_jitter("mail-queue", 60), startup_jitter("mail-queue", 60));
        // 주기의 절반을 넘지 않는다 — 첫 틱이 한 주기를 통째로 밀리면 안 된다.
        for name in ["mail-queue", "file-jobs", "book", "maintenance", "session-cleanup"] {
            let d = startup_jitter(name, 60);
            assert!(d.as_millis() < 30_000, "{name}: {d:?} 가 주기 절반을 넘었다");
        }
        // 서로 다른 워커가 한 점에 몰리지 않는다
        let a = startup_jitter("mail-queue", 60);
        let b = startup_jitter("file-jobs", 60);
        assert_ne!(a, b, "이름이 다르면 오프셋도 달라야 흩어진다");
        // 1초 주기(예매 입장)는 지연 없음 — 체감 반응이 우선이다
        assert!(startup_jitter("reserve-admit", 1).is_zero());
    }

    use super::*;

    #[tokio::test]
    async fn panic_is_contained_and_loop_can_continue() {
        // 예전에는 패닉이 루프째 죽여 — 로그 한 줄 없이 — 그 워커가 영구 정지했다.
        assert_eq!(
            run_tick("t", async { panic!("워커 안에서 터짐") }).await,
            TickOutcome::Panicked
        );
        // 패닉 이후에도 다음 틱은 정상 실행된다(호출부가 살아 있다는 뜻).
        assert_eq!(run_tick("t", async { Ok(()) }).await, TickOutcome::Ok);
    }

    #[tokio::test]
    async fn error_is_reported_but_not_fatal() {
        assert_eq!(
            run_tick("t", async { Err(anyhow::anyhow!("일시 오류")) }).await,
            TickOutcome::Failed
        );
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
            .filename_prefix("ondol")
            .filename_suffix("log")
            .max_log_files(3)
            .build(&dir)
            .expect("build appender");
        let (nb, guard) = tracing_appender::non_blocking(appender);
        // 전역 오염 없이 이 블록에서만 적용.
        let sub = tracing_subscriber::fmt().with_writer(nb).with_ansi(false).finish();
        tracing::subscriber::with_default(sub, || {
            tracing::info!(target: "ondol_core::test", "rolling-file-marker-XYZ");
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
