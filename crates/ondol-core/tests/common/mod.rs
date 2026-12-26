//! 통합 테스트 공유 지원 (D-034 / Phase 8) — Spring의 `@SpringBootTest` 컨텍스트 +
//! `TestRestTemplate` + 테스트 픽스처에 해당한다.
//!
//! 각 기능별 테스트 파일(`tests/*.rs`)은 `mod common;`으로 이 모듈을 포함해
//! 동일한 하네스/픽스처를 공유한다. 실제 PostgreSQL + HTTP 서버를 띄워 검증하며,
//! **DB가 없으면 `spawn()`이 None을 돌려줘 각 테스트가 skip**된다(로컬 자동 실행 훅 보호).
//! 단 `TEST_DATABASE_URL`·`CI` 가 설정된 환경(=CI)에서는 **skip 대신 패닉**한다 (D-147) —
//! Rust 엔 런타임 skip 이 없어 조용히 넘어가면 통합 테스트가 통째로 거짓 초록이 되기 때문이다.
#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use ondol_core::axum::Router;
use ondol_core::config::Config;
use ondol_core::sea_orm::{ConnectOptions, Database};
use ondol_core::sqlx::PgPool;
use ondol_core::tokio::sync::OnceCell;
use ondol_core::{build_app, AppState};

/// 스키마 부트스트랩(db::init)은 프로세스당 1회만 — 병렬 테스트가 매번 호출하면
/// `ALTER TABLE ... ADD COLUMN IF NOT EXISTS`가 (no-op이라도) ACCESS EXCLUSIVE 락을 잡아
/// 다른 테스트의 DML과 데드락을 일으킨다. OnceCell로 최초 1회만 실행한다.
static SCHEMA_READY: OnceCell<bool> = OnceCell::const_new();

/// 모든 테스트가 쓰는 표준 비밀번호
pub const PW: &str = "secret123";

/// 등록된 테스트 사용자 자격
#[derive(Clone)]
pub struct User {
    pub username: String,
    pub nickname: String,
    pub client: reqwest::Client,
}

pub struct TestApp {
    pub base: String,
    /// 익명(비로그인) 기본 클라이언트
    pub client: reqwest::Client,
    pub pool: PgPool,
    /// 백그라운드 워커(file_jobs/maintenance) 구동·업로드 경로 확인용
    pub state: AppState,
}

/// 테스트 간 충돌하지 않는 고유 접미사
pub fn uniq() -> String {
    static C: AtomicU64 = AtomicU64::new(0);
    let n = C.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{t}{n}")
}

fn workspace_root() -> String {
    format!("{}/../..", env!("CARGO_MANIFEST_DIR"))
}

/// 쿠키를 보존하고 리다이렉트를 따라가지 않는 클라이언트(=하나의 브라우저 세션)
pub fn new_client() -> reqwest::Client {
    reqwest::Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("클라이언트 생성 실패")
}

/// 폼 HTML에서 CSRF 토큰 추출 — 숨은 필드(urlencoded)와 멀티파트 action 쿼리 둘 다 지원
pub fn extract_csrf(html: &str) -> String {
    if let Some(i) = html.find("name=\"csrf_token\"") {
        let rest = &html[i..];
        if let Some(v) = rest.find("value=\"") {
            let after = &rest[v + "value=\"".len()..];
            let end = after.find('"').unwrap();
            return after[..end].to_string();
        }
    }
    if let Some(i) = html.find("csrf_token=") {
        let after = &html[i + "csrf_token=".len()..];
        let end = after.find(['"', '&', '\'']).unwrap_or(after.len());
        return after[..end].to_string();
    }
    panic!("csrf 토큰을 찾을 수 없음");
}

/// 회원가입 폼의 산술 캡차("a + b")를 풀어 정답 문자열을 돌려준다
pub fn solve_captcha(html: &str) -> String {
    let anchor = html.find("자동등록").expect("캡차 라벨 없음");
    let s = &html[anchor..];
    let a = s.find("<strong>").expect("strong 없음") + "<strong>".len();
    let after = &s[a..];
    let end = after.find("</strong>").unwrap();
    let expr = &after[..end];
    let mut parts = expr.split('+');
    let x: i64 = parts.next().unwrap().trim().parse().expect("캡차 좌변");
    let y: i64 = parts.next().unwrap().trim().parse().expect("캡차 우변");
    (x + y).to_string()
}

impl TestApp {
    /// 서버를 임의 포트에 띄운다. DB 접속 불가면 None(테스트 skip).
    /// DB 없이 돌 때 **조용히 통과하면 안 되는 환경**인가 (D-147).
    ///
    /// Rust 에는 런타임 skip 이 없어, `spawn()` 이 None 을 돌려주면 각 테스트가 그냥 `return` 하고
    /// **passed 로 집계**된다. 로컬에서는 편의(DB 없이 단위 테스트만)지만 CI 에서는 재앙이다 —
    /// DB 서비스가 죽으면 통합 테스트 254개가 **아무것도 검증하지 않고 초록**이 된다.
    /// CI 는 `TEST_DATABASE_URL` 을 명시하므로, 그 변수가 있으면 skip 을 **하드 실패**로 바꾼다.
    fn db_is_required() -> bool {
        std::env::var("TEST_DATABASE_URL").is_ok() || std::env::var("CI").is_ok()
    }

    /// DB 를 쓸 수 없을 때의 처리 — 필수 환경이면 패닉, 아니면 skip(None).
    fn bail_or_skip(reason: &str) -> Option<TestApp> {
        if Self::db_is_required() {
            panic!(
                "통합 테스트에 DB 가 필요한데 사용할 수 없습니다: {reason}\n\
                 (TEST_DATABASE_URL 또는 CI 가 설정된 환경에서는 skip 하지 않고 실패시킵니다 — D-147)"
            );
        }
        eprintln!("[통합테스트 skip] {reason}");
        None
    }

    pub async fn spawn() -> Option<TestApp> {
        Self::spawn_with(Router::new()).await
    }

    /// 파생 사이트의 라우트를 얹어 띄운다 — `run()` 이 `SiteHooks::routes()` 를 넘기는 자리와 같다 (D-329).
    pub async fn spawn_with(site_routes: Router<AppState>) -> Option<TestApp> {
        Self::spawn_configured(site_routes, |_| {}).await
    }

    /// 설정을 바꿔 띄운다 — 다른 시험이 함께 보는 환경 변수를 건드리지 않는다 (D-332).
    pub async fn spawn_configured(site_routes: Router<AppState>, change: impl FnOnce(&mut Config)) -> Option<TestApp> {
        // 개발 DB와 분리된 전용 테스트 DB를 쓴다 (D-044). 없으면 자동 생성하므로
        // 별도 셋업 없이 동작한다. TEST_DATABASE_URL로 재정의 가능.
        let database_url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://ondol:ondol@localhost:5432/ondol_test".to_string());
        ensure_test_db(&database_url).await;

        let mut opts = ConnectOptions::new(&database_url);
        opts.max_connections(5).sqlx_logging(false);
        let db = match Database::connect(opts).await {
            Ok(db) => db,
            Err(e) => return Self::bail_or_skip(&format!("DB 접속 불가({database_url}): {e}")),
        };
        let pool = db.get_postgres_connection_pool().clone();

        // 스키마 부트스트랩 + 공통 설정은 프로세스당 1회만 (데드락 방지)
        let ready = SCHEMA_READY
            .get_or_init(|| {
                let db = db.clone();
                let pool = pool.clone();
                async move {
                    if let Err(e) = ondol_core::db::init(&db, "ko").await {
                        eprintln!("[통합테스트] db::init 실패: {e}");
                        return false;
                    }
                    // 도배 방지 간격은 끄고 테스트(한 세션에서 글→댓글 연속)
                    sql_set(&pool, "write_interval_sec", "0").await;
                    // 설치 마법사(D-124)는 꺼두고 테스트 — 시드가 랜덤 비밀번호로 admin을
                    // 만들며 '1'을 남기므로, 여기서 끄지 않으면 전 요청이 /setup으로 리다이렉트됨.
                    // 마법사 자체 검증은 tests/setup.rs가 인스턴스 플래그를 직접 켜서 수행한다.
                    sql_set(&pool, "setup_pending", "0").await;
                    true
                }
            })
            .await;
        if !ready {
            return Self::bail_or_skip("스키마 부트스트랩(db::init) 실패");
        }

        let root = workspace_root();
        let upload_dir = std::env::temp_dir()
            .join(format!("ondol-test-{}", uniq()))
            .to_string_lossy()
            .to_string();

        let mut config = Config {
            // Apple 자격증명은 **일부러 비운다** — 자격증명 없는 사이트가 정상 동작하는 것이
            // 뼈대의 기본값이다(D-026). 설정된 경로는 단위 테스트가 실제 키쌍으로 덮는다.
            apple: ondol_core::config::AppleCfg::default(),
            // 실서비스와 같은 의미로 읽는다 (D-164) — 결제 테스트가 spawn 전에 이 env 를 켠다.
            // 예전에는 `registry()` 가 요청마다 읽어서 아무 때나 켤 수 있었다(D-090 위반).
            pay_mock: std::env::var("PAY_MOCK").is_ok_and(|v| v == "1"),
            database_url,
            bind_addr: "127.0.0.1:0".to_string(),
            // 상한이 작은 서버를 흉내 낼 때만 spawn 전에 켠다 (D-328).
            max_upload_mb: std::env::var("TEST_MAX_UPLOAD_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(20),
            upload_dir,
            // 통합 테스트는 로컬 디스크로 돈다 — 원격 저장소 계약은 storage.rs 단위 테스트가 본다.
            storage_backend: "local".to_string(),
            s3_bucket: String::new(),
            s3_region: String::new(),
            s3_endpoint: String::new(),
            s3_access_key_id: String::new(),
            s3_secret_access_key: String::new(),
            s3_prefix: String::new(),
            upload_public_base_url: String::new(),
            site_url: "http://127.0.0.1".to_string(),
            chat_app_scheme: "ondolchat".to_string(),
            trusted_proxies: vec![],
            db_max_connections: 5,
            session_secure: false,
            security_csp: None,
            metrics_enabled: false,
            template_dir: format!("{root}/templates"),
            site_template_dir: None,
            site_i18n_dir: None,
            site_timezone: "Asia/Seoul".into(),
            static_dir: format!("{root}/static"),
            themes_dir: format!("{root}/themes"),
            skins_dir: format!("{root}/skins"),
            // 자격증명 암호화(D-071)를 켠 상태로 테스트한다 — 빈 값이면 "암호화 없이 도는"
            // 경로만 검증하게 되고, 실제 운영과 다른 길을 지키게 된다.
            app_secret: "test-app-secret".into(),
            oauth: vec![],
            default_lang: "ko".to_string(),
            ai_daily_limit: ondol_core::config::AiDailyLimit::Calls(50),
            ai_timeout_secs: 300,
            typst_bin: "typst".to_string(),
            slow_request_ms: 500,
            turnstile_site_key: String::new(),
            turnstile_secret_key: String::new(),
            // 통합 테스트는 InMemory 예약 스토어 — Redis 스토어는 tests/reservations.rs가
            // TEST_REDIS_URL 설정 시에만 별도로 검증한다 (DB skip 관례와 동일)
            redis_url: String::new(),
            reserve_hold_ttl_secs: 120,
            reserve_admit_per_sec: 50,
            reserve_admission_ttl_secs: 600,
            reserve_max_holds_per_user: 4,
            ml_model_dir: "models".to_string(),
        };
        change(&mut config);
        // run()과 동일한 템플릿 해석 체인(코어+테마+스킨 오버레이, 필터 등록)을 사용 (D-066)
        let tera = ondol_core::build_tera(&config, None).expect("템플릿 로드 실패");

        let files = Arc::new(ondol_core::storage::LocalFileStore::new(&config.upload_dir));
        let state = AppState {
            db,
            pool: pool.clone(),
            tera: Arc::new(ondol_core::arc_swap::ArcSwap::from_pointee(tera)),
            #[cfg(feature = "shop")]
            payment_gateways: Arc::new(ondol_core::payments::core_registry(&config)),
            config,
            mailer: ondol_core::mail::from_env(),
            files,
            waf_rate: Arc::new(ondol_core::security::RateLimiter::new()),
            rules_cache: Arc::new(ondol_core::security::RuleCache::new()),
            login_throttle: Arc::new(ondol_core::security::LoginThrottle::new(pool.clone())),
            http: ondol_core::shared_http_client(),
            // 진행 팬아웃도 프로세스 안 전달로 충분하다 — 테스트는 인스턴스가 하나다 (D-181).
            #[cfg(feature = "studio")]
            book_progress: Arc::new(ondol_core::cluster::Fanout::local(256)),
            #[cfg(feature = "reserve")]
            reserve: Arc::new(ondol_core::reserve::InMemoryReservationStore::new()),
            // 실시간 팬아웃은 프로세스 안 전달로 충분하다 — 테스트는 인스턴스가 하나이고,
            // PG 리스너를 띄우면 하네스마다 커넥션이 쌓인다 (D-169).
            #[cfg(feature = "chat")]
            chat_realtime: Arc::new(ondol_core::realtime::LocalBus::new()),
            // 확장 레지스트리 (D-164) — 테스트 하네스는 코어 기본만 조립한다.
            oauth_providers: Arc::new(ondol_core::handlers::social::core_providers()),
            capabilities: Arc::new(ondol_core::domain::access::all(&[])),
            setup_pending: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };

        // state는 백그라운드 워커(file_jobs/maintenance) 구동을 위해 테스트에 노출한다.
        let state_for_test = state.clone();
        let app = build_app(state, site_routes).await.expect("build_app 실패");
        let listener = ondol_core::tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("바인드 실패");
        let addr = listener.local_addr().expect("주소 조회 실패");
        ondol_core::tokio::spawn(async move {
            let _ = ondol_core::axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        Some(TestApp {
            base: format!("http://{addr}"),
            client: new_client(),
            pool,
            state: state_for_test,
        })
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    // ---- 익명(기본 클라이언트) 단축 ----
    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.client.get(self.url(path)).send().await.expect("GET 실패")
    }
    pub async fn get_text(&self, path: &str) -> String {
        self.get(path).await.text().await.expect("본문 읽기 실패")
    }

    // ---- 임의 클라이언트(세션) 기준 ----
    pub async fn cget(&self, c: &reqwest::Client, path: &str) -> reqwest::Response {
        c.get(self.url(path)).send().await.expect("GET 실패")
    }
    pub async fn cget_text(&self, c: &reqwest::Client, path: &str) -> String {
        self.cget(c, path).await.text().await.expect("본문 읽기 실패")
    }
    /// GET 페이지에서 CSRF 토큰을 얻는다(세션 발급 겸용)
    pub async fn csrf(&self, c: &reqwest::Client, path: &str) -> String {
        extract_csrf(&self.cget_text(c, path).await)
    }

    /// urlencoded POST (CSRF 자동 부착). 리다이렉트는 따라가지 않음.
    pub async fn post_form(
        &self,
        c: &reqwest::Client,
        path: &str,
        csrf_path: &str,
        fields: &[(&str, &str)],
    ) -> reqwest::Response {
        let token = self.csrf(c, csrf_path).await;
        let mut form: Vec<(&str, &str)> = vec![("csrf_token", token.as_str())];
        form.extend_from_slice(fields);
        c.post(self.url(path)).form(&form).send().await.expect("POST 실패")
    }

    // ---- 픽스처 ----

    /// HTTP 회원가입(캡차+CSRF) 후 로그인된 사용자를 돌려준다
    pub async fn register(&self) -> User {
        let c = new_client();
        let username = format!("u{}", uniq());
        let nickname = format!("n{}", uniq());
        // 캡차 형식은 전역 설정이다 — 바꾸는 테스트와 갈라 놓는다 (공유 모드라 가입끼리는 병렬).
        let _captcha_gate = lock_read(LOCK_CAPTCHA_PROVIDER).await;
        let html = self.cget_text(&c, "/register").await;
        let csrf = extract_csrf(&html);
        let captcha = solve_captcha(&html);
        let res = c
            .post(self.url("/register"))
            .form(&[
                ("csrf_token", csrf.as_str()),
                ("username", username.as_str()),
                ("password", PW),
                ("password2", PW),
                ("nickname", nickname.as_str()),
                ("email", ""),
                ("captcha", captcha.as_str()),
                ("agree_terms", "on"),
                ("agree_privacy", "on"),
            ])
            .send()
            .await
            .expect("회원가입 실패");
        assert_eq!(res.status(), 303, "회원가입 성공 시 홈으로 리다이렉트");
        User { username, nickname, client: c }
    }

    /// **주어진 클라이언트로** 가입한다 — 세션(쿠키)을 이어가야 하는 흐름용
    /// (예: 비회원 장바구니 → 로그인 병합, D-153). 아이디를 돌려준다(비밀번호는 `PW`).
    pub async fn register_on(&self, c: &reqwest::Client) -> String {
        let username = format!("u{}", uniq());
        let nickname = format!("n{}", uniq());
        // 캡차 형식은 전역 설정이다 — 바꾸는 테스트와 갈라 놓는다 (공유 모드라 가입끼리는 병렬).
        let _captcha_gate = lock_read(LOCK_CAPTCHA_PROVIDER).await;
        let html = self.cget_text(c, "/register").await;
        let csrf = extract_csrf(&html);
        let captcha = solve_captcha(&html);
        let res = c
            .post(self.url("/register"))
            .form(&[
                ("csrf_token", csrf.as_str()),
                ("username", username.as_str()),
                ("password", PW),
                ("password2", PW),
                ("nickname", nickname.as_str()),
                ("email", ""),
                ("captcha", captcha.as_str()),
                ("agree_terms", "on"),
                ("agree_privacy", "on"),
            ])
            .send()
            .await
            .expect("회원가입 실패");
        assert_eq!(res.status(), 303, "회원가입 성공 시 홈으로 리다이렉트");
        username
    }

    /// 이메일을 지정해 가입을 시도한다 (D-147 중복 검사 테스트용). 성공 여부만 돌려준다.
    pub async fn register_with_email(&self, email: &str) -> bool {
        let c = new_client();
        // 캡차 형식은 전역 설정이다 — 바꾸는 테스트와 갈라 놓는다 (공유 모드라 가입끼리는 병렬).
        let _captcha_gate = lock_read(LOCK_CAPTCHA_PROVIDER).await;
        let html = self.cget_text(&c, "/register").await;
        let csrf = extract_csrf(&html);
        let captcha = solve_captcha(&html);
        let res = c
            .post(self.url("/register"))
            .form(&[
                ("csrf_token", csrf.as_str()),
                ("username", format!("u{}", uniq()).as_str()),
                ("password", PW),
                ("password2", PW),
                ("nickname", format!("n{}", uniq()).as_str()),
                ("email", email),
                ("captcha", captcha.as_str()),
                ("agree_terms", "on"),
                ("agree_privacy", "on"),
            ])
            .send()
            .await
            .expect("가입 요청 실패");
        // 성공은 303 리다이렉트, 실패는 폼 재렌더(200)
        res.status() == 303
    }

    /// 회원가입 후 관리자(is_admin, level 10)로 승격된 사용자
    pub async fn register_admin(&self) -> User {
        let u = self.register().await;
        ondol_core::sqlx::query("UPDATE users SET is_admin = true, level = 10 WHERE username = $1")
            .bind(&u.username)
            .execute(&self.pool)
            .await
            .expect("관리자 승격 실패");
        u
    }

    /// 회원가입 후 특정 레벨로 올린 사용자(비관리자). 위키 작성/편집 레벨 테스트용.
    pub async fn register_level(&self, level: i64) -> User {
        let u = self.register().await;
        ondol_core::sqlx::query("UPDATE users SET level = $1 WHERE username = $2")
            .bind(level)
            .bind(&u.username)
            .execute(&self.pool)
            .await
            .expect("레벨 변경 실패");
        u
    }

    /// 권한 그룹을 만들어 회원에 부여 (D-048 RBAC 테스트용). 비관리자 스태프를 만든다.
    pub async fn grant_caps(&self, username: &str, caps: &[&str]) {
        let gname = format!("grp{}", uniq());
        let (gid,): (i64,) = ondol_core::sqlx::query_as(
            "INSERT INTO member_groups (name, rank) VALUES ($1, 8) RETURNING id",
        )
        .bind(&gname)
        .fetch_one(&self.pool)
        .await
        .expect("그룹 생성 실패");
        for c in caps {
            ondol_core::sqlx::query("INSERT INTO member_group_caps (group_id, capability) VALUES ($1, $2)")
                .bind(gid)
                .bind(*c)
                .execute(&self.pool)
                .await
                .expect("권한 부여 실패");
        }
        let uid = self.user_id(username).await;
        ondol_core::sqlx::query("INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2)")
            .bind(uid)
            .bind(gid)
            .execute(&self.pool)
            .await
            .expect("그룹 배정 실패");
    }

    /// 전용 게시판 생성(직접 INSERT) — 레벨을 명시. slug 반환.
    pub async fn create_board_levels(&self, write: i64, read: i64, list: i64) -> String {
        let slug = format!("b{}", uniq());
        ondol_core::sqlx::query(
            "INSERT INTO boards (slug, name, write_level, read_level, list_level, comment_level, download_level)
             VALUES ($1, $2, $3, $4, $5, $3, 1)",
        )
        .bind(&slug)
        .bind("테스트게시판")
        .bind(write)
        .bind(read)
        .bind(list)
        .execute(&self.pool)
        .await
        .expect("게시판 생성 실패");
        slug
    }

    /// 일반 게시판(회원 레벨2가 읽기/쓰기/댓글 가능)
    pub async fn create_board(&self) -> String {
        self.create_board_levels(2, 1, 1).await
    }

    /// 로그인 사용자로 글 1건 작성하고 post_id 반환
    pub async fn write_post(&self, u: &User, slug: &str, title: &str, content: &str) -> i64 {
        let csrf = self.csrf(&u.client, &format!("/board/{slug}/write")).await;
        let form = reqwest::multipart::Form::new()
            .text("title", title.to_string())
            .text("content", content.to_string())
            .text("category", "");
        let res = u
            .client
            .post(self.url(&format!("/board/{slug}/write?csrf_token={csrf}")))
            .multipart(form)
            .send()
            .await
            .expect("글쓰기 실패");
        assert_eq!(res.status(), 303, "글쓰기 성공 시 /post/{{id}}로 리다이렉트");
        let loc = location(&res);
        assert!(loc.starts_with("/post/"), "리다이렉트 위치: {loc}");
        loc.trim_start_matches("/post/").parse().expect("post_id 파싱")
    }

    pub async fn user_id(&self, username: &str) -> i64 {
        let (id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
            .bind(username)
            .fetch_one(&self.pool)
            .await
            .expect("user_id 조회 실패");
        id
    }

    /// 활성 상품 1건을 직접 생성하고 product_id 반환(상점 사용자 흐름 테스트용 픽스처)
    pub async fn create_product(&self, price: i64, stock: i64) -> i64 {
        let (id,): (i64,) = ondol_core::sqlx::query_as(
            "INSERT INTO shop_products (name, price, stock, is_active) VALUES ($1, $2, $3, true) RETURNING id",
        )
        .bind(format!("상품{}", uniq()))
        .bind(price)
        .bind(stock)
        .fetch_one(&self.pool)
        .await
        .expect("상품 생성 실패");
        id
    }

    pub async fn user_point(&self, username: &str) -> i64 {
        let (p,): (i64,) =
            ondol_core::sqlx::query_as("SELECT point FROM users WHERE username = $1")
                .bind(username)
                .fetch_one(&self.pool)
                .await
                .expect("포인트 조회 실패");
        p
    }

    pub async fn set_setting(&self, key: &str, value: &str) {
        sql_set(&self.pool, key, value).await;
        // 보안 규칙(WAF·IP)은 인프로세스 캐시(D-085)라 직접 SQL 변경 후 무효화해야 즉시 반영
        self.state.rules_cache.invalidate();
    }
}

/// 전용 테스트 DB가 없으면 생성한다 (D-044) — 개발 DB 오염 방지.
/// 관리용 `postgres` DB에 접속해 `CREATE DATABASE`를 시도하고, 이미 있으면(또는 접속 불가면) 조용히 넘어간다.
async fn ensure_test_db(url: &str) {
    use ondol_core::sqlx::Connection;
    let Some((base, db)) = url.rsplit_once('/') else { return };
    let db = db.split('?').next().unwrap_or(db);
    if db.is_empty() || db == "postgres" {
        return;
    }
    let admin_url = format!("{base}/postgres");
    if let Ok(mut conn) = ondol_core::sqlx::postgres::PgConnection::connect(&admin_url).await {
        // CREATE DATABASE에는 IF NOT EXISTS가 없으므로 중복 오류는 무시한다
        let _ = ondol_core::sqlx::query(&format!("CREATE DATABASE \"{db}\""))
            .execute(&mut conn)
            .await;
        let _ = conn.close().await;
    }
}

pub async fn sql_set(pool: &PgPool, key: &str, value: &str) {
    let _ = ondol_core::sqlx::query(
        "INSERT INTO site_settings (key, value) VALUES ($1, $2)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await;
}

/// 응답의 Location 헤더(리다이렉트 대상)
pub fn location(res: &reqwest::Response) -> String {
    res.headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string()
}

// ── 전역 상태를 만지는 테스트의 직렬화 (D-182) ────────────────────────────────
//
// 대부분의 테스트는 `uniq()` 로 이름을 갈라 병렬 안전하지만, **고정 키를 가진 전역 행**
// (활성 테마, 결제 설정, AI 용도 배정, 설치 스로틀)과 **전역 큐**(file_delete_jobs)는
// 갈 수 없다. 이런 자리는 지금까지 파일마다 제각각인 인프로세스 뮤텍스로 막았는데,
// 그건 **한 바이너리 안에서만** 통한다 — `cargo test` 두 벌(Stop 훅 + preflight)이
// 동시에 돌면 그대로 깨진다.
//
// 깨진 결과가 "이번 변경 때문인가?" 라는 오해를 반복해서 만들기 때문에, 방식을
// **DB advisory lock 하나로 통일**한다. 잠금은 풀 밖 전용 커넥션이 쥐고, 가드가 떨어지면
// 커넥션이 닫히며 자동으로 풀린다(패닉한 테스트도 새지 않는다). 커넥션이 세션이므로
// 같은 프로세스 안의 두 테스트 사이에서도 상호배제가 성립한다 — 인프로세스 뮤텍스를
// 따로 둘 필요가 없다.

/// [`lock_shared`] 가 돌려주는 가드 — 살아 있는 동안 잠금이 유지된다.
#[allow(dead_code)]
pub struct SharedLock(ondol_core::sqlx::PgConnection);

/// 테스트 전용 advisory lock 키 대역 — 운영 키(727xxx)와 겹치지 않는다.
///
/// `file_delete_jobs` 전역 큐 (D-180) — 워커가 잡을 **집어가므로**(claim) 다른 프로세스가
/// 내 잡을 가져가면, 그쪽 업로드 루트엔 파일이 없어 행만 지우고 내 파일은 남는다.
#[allow(dead_code)]
pub const LOCK_WORKER_QUEUE: i64 = 729_001;
/// 설치 마법사 스로틀(`setup|{ip}`)은 **고정 키**라 테스트끼리 서로를 잠근다 (D-179).
#[allow(dead_code)]
pub const LOCK_SETUP_THROTTLE: i64 = 729_002;
/// `ai_assignments` 는 용도(purpose)당 한 행뿐인 전역 배정이다 (D-071).
#[allow(dead_code)]
pub const LOCK_AI_ASSIGNMENTS: i64 = 729_003;
/// `site_settings` 결제 설정(`pay_*`) — 전역 토글 (D-117).
#[allow(dead_code)]
pub const LOCK_PAY_SETTINGS: i64 = 729_004;
/// `site_settings.theme` — 활성 테마는 사이트에 하나뿐 (D-066/D-144).
#[allow(dead_code)]
pub const LOCK_ACTIVE_THEME: i64 = 729_005;
/// `site_settings.captcha_provider` — 회원가입 폼의 캡차 형식을 좌우하는 전역 설정 (D-091).
///
/// 프로세스 안에서만 직렬화(tokio Mutex)하면 부족하다. cargo 는 테스트 **파일마다 별도
/// 프로세스**를 병렬로 돌리므로, captcha 테스트가 `image`/`turnstile` 로 바꿔 둔 창에
/// 다른 파일의 회원가입이 들어와 산술 캡차 파싱에 실패한다(`strong 없음`).
/// 그래서 프로바이더를 **바꾸는 쪽은 배타**로, 회원가입처럼 **읽기만 하는 쪽은 공유**로 잡는다 —
/// 가입끼리는 병렬을 유지한 채 설정 변경 구간만 갈라 낸다.
#[allow(dead_code)]
pub const LOCK_CAPTCHA_PROVIDER: i64 = 729_006;
/// `site_settings.social_require_approval` — SNS 발행 승인 게이트 전역 토글 (D-259).
/// `LOCK_PAY_SETTINGS`와 같은 이유: `create()`가 매 호출마다 이 값을 읽으므로, 값을
/// 바꾸는 테스트가 배타 잠금 없이 돌면 그 창에 끼어든 다른 파일의 포스트 생성 테스트가
/// 의도치 않게 review 로 빠질 수 있다.
#[allow(dead_code)]
pub const LOCK_SOCIAL_APPROVAL: i64 = 729_007;
/// SNS 발행 큐 — `socialpub::worker::process_queue` 를 부르는 구간 (D-258/D-263).
///
/// 워커는 `pending` 전달을 **전역에서** 집어간다(SKIP LOCKED, D-180). 그래서 자기가 만든
/// 전달을 자기 호출이 끝난 뒤 읽었는데 남이 이미 집어간 뒤일 수 있다.
///
/// 처음에는 `#[serial_test::serial(social_worker)]` 로 막았는데, 그건 **한 바이너리
/// 안에서만** 통한다(D-182). `social.rs` 와 `social_queue.rs` 두 파일이 각각 워커를 부르게
/// 되자 cargo 가 둘을 별도 프로세스로 병렬 실행하면서 그대로 깨졌다 —
/// `a_manual_kind_delivery_becomes_manual_pending_not_failed` 가 단독 실행에서는 통과하고
/// 전체 실행에서만 실패하는 형태로. 프로세스 밖까지 가려면 DB advisory lock 이어야 한다.
#[allow(dead_code)]
pub const LOCK_SOCIAL_WORKER: i64 = 729_008;

/// 잡을 **적재하기 전에** 잡아야 한다 — 적재 후에 잡으면 그 사이에 남이 집어간다.
#[allow(dead_code)]
pub async fn lock_worker_queue() -> SharedLock {
    lock_shared(LOCK_WORKER_QUEUE).await
}

/// 전역 상태를 만지는 테스트 구간을 프로세스 밖까지 직렬화한다.
///
/// **읽기 직전이 아니라 쓰기 시작 전에** 잡아야 한다 — before/after 를 비교하는 테스트는
/// 그 사이에 남이 끼어들면 그대로 깨진다.
/// 공유(읽기) 모드 잠금 — 같은 키의 공유 보유자끼리는 서로 막지 않고, 배타 보유자와만 배타적이다.
/// 전역 설정을 **읽어서 쓰는** 구간(회원가입의 캡차 풀이 등)에 쓴다.
#[allow(dead_code)]
pub async fn lock_read(key: i64) -> SharedLock {
    use ondol_core::sqlx::Connection;
    let url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ondol:ondol@localhost:5432/ondol_test".to_string());
    let mut conn = ondol_core::sqlx::PgConnection::connect(&url)
        .await
        .expect("잠금 전용 커넥션");
    ondol_core::sqlx::query("SELECT pg_advisory_lock_shared($1)")
        .bind(key)
        .execute(&mut conn)
        .await
        .expect("공유(읽기) 구간 잠금");
    SharedLock(conn)
}

#[allow(dead_code)]
pub async fn lock_shared(key: i64) -> SharedLock {
    use ondol_core::sqlx::Connection;
    let url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ondol:ondol@localhost:5432/ondol_test".to_string());
    let mut conn = ondol_core::sqlx::PgConnection::connect(&url)
        .await
        .expect("잠금 전용 커넥션");
    ondol_core::sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(key)
        .execute(&mut conn)
        .await
        .expect("공유 구간 잠금");
    SharedLock(conn)
}
