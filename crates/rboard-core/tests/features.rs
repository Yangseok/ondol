//! 기능(통합) 테스트 — D-034 / ROADMAP Phase 8.
//!
//! 실제 PostgreSQL + HTTP 서버를 띄워 사용자 흐름(회원가입·로그인·글쓰기·댓글·권한·포인트)을
//! end-to-end로 검증한다. 매번 손으로 클릭하지 않아도 기능 회귀를 잡는 것이 목적이다.
//!
//! **DB가 없으면 각 테스트는 조용히 건너뛴다** — 자동 실행 훅(cargo test)이 DB 미가동 시
//! 실패하지 않도록. 개발 DB는 `docker compose up -d`. 접속 정보는 `DATABASE_URL`(또는
//! `TEST_DATABASE_URL`)에서 읽고, 없으면 개발 기본값을 쓴다.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rboard_core::axum::Router;
use rboard_core::config::Config;
use rboard_core::sea_orm::{ConnectOptions, Database};
use rboard_core::{build_app, AppState};

struct TestApp {
    base: String,
    client: reqwest::Client,
    pool: rboard_core::sqlx::PgPool,
}

impl TestApp {
    async fn get(&self, path: &str) -> reqwest::Response {
        self.client
            .get(format!("{}{}", self.base, path))
            .send()
            .await
            .expect("GET 실패")
    }

    async fn get_text(&self, path: &str) -> String {
        self.get(path).await.text().await.expect("본문 읽기 실패")
    }
}

/// 테스트 간 충돌하지 않는 고유 문자열 (사용자명/슬러그 등에 사용)
fn unique() -> String {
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

/// 폼 HTML에서 CSRF 토큰을 뽑는다. 두 가지 형태를 모두 지원한다:
/// - 숨은 필드(urlencoded 폼): `name="csrf_token" value=".."`
/// - action 쿼리스트링(멀티파트 폼): `...?csrf_token=..`
fn extract_csrf(html: &str) -> String {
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

/// 회원가입 폼의 산술 캡차("a + b")를 풀어 정답 문자열을 돌려준다.
fn solve_captcha(html: &str) -> String {
    let anchor = html.find("자동등록").expect("캡차 라벨 없음");
    let s = &html[anchor..];
    let a = s.find("<strong>").expect("strong 없음") + "<strong>".len();
    let after = &s[a..];
    let end = after.find("</strong>").unwrap();
    let expr = &after[..end]; // 예: "3 + 5"
    let mut parts = expr.split('+');
    let x: i64 = parts.next().unwrap().trim().parse().expect("캡차 좌변");
    let y: i64 = parts.next().unwrap().trim().parse().expect("캡차 우변");
    (x + y).to_string()
}

/// 실제 서버를 임의 포트에 띄우고 쿠키 보존 클라이언트를 돌려준다.
/// DB 접속이 안 되면 None — 호출부는 조용히 테스트를 건너뛴다.
async fn spawn_app() -> Option<TestApp> {
    let database_url = std::env::var("TEST_DATABASE_URL")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .unwrap_or_else(|_| "postgres://rboard:rboard@localhost:5432/rboard".to_string());

    let mut opts = ConnectOptions::new(&database_url);
    opts.max_connections(5).sqlx_logging(false);
    let db = match Database::connect(opts).await {
        Ok(db) => db,
        Err(e) => {
            eprintln!("[기능테스트 건너뜀] DB 접속 불가({database_url}): {e}");
            return None;
        }
    };
    if let Err(e) = rboard_core::db::init(&db).await {
        eprintln!("[기능테스트 건너뜀] db::init 실패: {e}");
        return None;
    }
    let pool = db.get_postgres_connection_pool().clone();

    // 도배 방지 간격을 끄면 한 세션에서 글→댓글을 바로 이어 검증할 수 있다
    let _ = rboard_core::sqlx::query(
        "INSERT INTO site_settings (key, value) VALUES ('write_interval_sec', '0')
         ON CONFLICT (key) DO UPDATE SET value = '0'",
    )
    .execute(&pool)
    .await;

    let root = workspace_root();
    let tera = rboard_core::tera::Tera::new(&format!("{root}/templates/**/*.html"))
        .expect("템플릿 로드 실패");
    let upload_dir = std::env::temp_dir()
        .join(format!("rboard-test-{}", unique()))
        .to_string_lossy()
        .to_string();

    let config = Config {
        database_url,
        bind_addr: "127.0.0.1:0".to_string(),
        max_upload_mb: 20,
        upload_dir,
        site_url: "http://127.0.0.1".to_string(),
        trusted_proxies: vec![],
        db_max_connections: 5,
        session_secure: false,
        template_dir: format!("{root}/templates"),
        site_template_dir: None,
        static_dir: format!("{root}/static"),
    };

    let state = AppState {
        db,
        pool: pool.clone(),
        tera: Arc::new(tera),
        config,
        mailer: rboard_core::mail::from_env(),
    };

    let app = build_app(state, Router::new()).await.expect("build_app 실패");
    let listener = rboard_core::tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("포트 바인드 실패");
    let addr = listener.local_addr().expect("주소 조회 실패");
    rboard_core::tokio::spawn(async move {
        let _ = rboard_core::axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let client = reqwest::Client::builder()
        .cookie_store(true) // 세션 쿠키 보존 (로그인 유지)
        .redirect(reqwest::redirect::Policy::none()) // PRG 리다이렉트를 직접 검증
        .build()
        .expect("클라이언트 생성 실패");

    Some(TestApp { base: format!("http://{addr}"), client, pool })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn health_endpoint_reports_ok() {
    let Some(app) = spawn_app().await else { return };
    let res = app.get("/health").await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("ok"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anonymous_is_redirected_from_admin() {
    let Some(app) = spawn_app().await else { return };
    // 비로그인 사용자가 /admin에 접근하면 홈으로 리다이렉트된다 (권한 게이트)
    let res = app.get("/admin").await;
    assert_eq!(res.status(), 303);
    assert_eq!(res.headers().get("location").unwrap(), "/");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn register_write_post_comment_and_accrue_points() {
    let Some(app) = spawn_app().await else { return };

    // 전용 게시판 생성 (write_level 기본 2 → 일반 회원이 글/댓글 작성 가능)
    let slug = format!("t{}", unique());
    rboard_core::sqlx::query("INSERT INTO boards (slug, name) VALUES ($1, $2)")
        .bind(&slug)
        .bind("기능테스트게시판")
        .execute(&app.pool)
        .await
        .expect("게시판 생성 실패");

    // 1) 회원가입 (CSRF + 산술 캡차 풀이) — 성공 시 즉시 로그인되어 홈으로 303
    let username = format!("u{}", unique());
    let nickname = format!("n{}", unique());
    let reg_html = app.get_text("/register").await;
    let csrf = extract_csrf(&reg_html);
    let captcha = solve_captcha(&reg_html);

    let res = app
        .client
        .post(format!("{}/register", app.base))
        .form(&[
            ("csrf_token", csrf.as_str()),
            ("username", username.as_str()),
            ("password", "secret123"),
            ("password2", "secret123"),
            ("nickname", nickname.as_str()),
            ("email", ""),
            ("captcha", captcha.as_str()),
            ("agree_terms", "on"),
            ("agree_privacy", "on"),
        ])
        .send()
        .await
        .expect("회원가입 요청 실패");
    assert_eq!(res.status(), 303, "회원가입 성공 시 홈으로 리다이렉트되어야 함");
    assert_eq!(res.headers().get("location").unwrap(), "/");

    // 2) 로그인 상태에서 글쓰기 (멀티파트, CSRF는 쿼리스트링)
    let write_html = app.get_text(&format!("/board/{slug}/write")).await;
    let csrf = extract_csrf(&write_html);
    let title = format!("제목{}", unique());
    let body_text = "본문 내용입니다";
    let form = reqwest::multipart::Form::new()
        .text("title", title.clone())
        .text("content", body_text.to_string())
        .text("category", "");
    let res = app
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .expect("글쓰기 요청 실패");
    assert_eq!(res.status(), 303, "글쓰기 성공 시 /post/{{id}}로 리다이렉트되어야 함");
    let location = res
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(location.starts_with("/post/"), "리다이렉트 위치: {location}");

    // 3) 작성한 글이 제목/본문과 함께 보인다
    let post_html = app.get_text(&location).await;
    assert!(post_html.contains(&title), "글 페이지에 제목이 보여야 함");
    assert!(post_html.contains(body_text), "글 페이지에 본문이 보여야 함");
    let post_id: i64 = location.trim_start_matches("/post/").parse().unwrap();

    // 4) 댓글 작성 후 노출 확인
    let csrf = extract_csrf(&post_html);
    let comment_text = format!("댓글{}", unique());
    let res = app
        .client
        .post(format!("{}/post/{post_id}/comment", app.base))
        .form(&[("csrf_token", csrf.as_str()), ("content", comment_text.as_str())])
        .send()
        .await
        .expect("댓글 요청 실패");
    assert_eq!(res.status(), 303);
    let post_html = app.get_text(&format!("/post/{post_id}")).await;
    assert!(post_html.contains(&comment_text), "작성한 댓글이 보여야 함");

    // 5) 포인트 적립: 가입 1000 + 글 10 + 댓글 5 = 1015 (D-012)
    let (point,): (i64,) =
        rboard_core::sqlx::query_as("SELECT point FROM users WHERE username = $1")
            .bind(&username)
            .fetch_one(&app.pool)
            .await
            .expect("포인트 조회 실패");
    assert_eq!(point, 1015, "가입 1000 + 글 10 + 댓글 5");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_password_login_is_rejected() {
    let Some(app) = spawn_app().await else { return };

    // 회원가입으로 계정을 만든 뒤(같은 클라이언트), 새 클라이언트로 틀린 비밀번호 로그인 시도
    let username = format!("u{}", unique());
    let reg_html = app.get_text("/register").await;
    let csrf = extract_csrf(&reg_html);
    let captcha = solve_captcha(&reg_html);
    let res = app
        .client
        .post(format!("{}/register", app.base))
        .form(&[
            ("csrf_token", csrf.as_str()),
            ("username", username.as_str()),
            ("password", "secret123"),
            ("password2", "secret123"),
            ("nickname", &format!("n{}", unique())),
            ("email", ""),
            ("captcha", captcha.as_str()),
            ("agree_terms", "on"),
            ("agree_privacy", "on"),
        ])
        .send()
        .await
        .expect("회원가입 요청 실패");
    assert_eq!(res.status(), 303);

    // 별도 세션(쿠키 jar)으로 틀린 비밀번호 로그인 → 로그인 페이지 유지(200), 홈 리다이렉트 아님
    let fresh = reqwest::Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let login_html = fresh
        .get(format!("{}/login", app.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let csrf = extract_csrf(&login_html);
    let res = fresh
        .post(format!("{}/login", app.base))
        .form(&[
            ("csrf_token", csrf.as_str()),
            ("username", username.as_str()),
            ("password", "WRONG-password"),
        ])
        .send()
        .await
        .expect("로그인 요청 실패");
    assert_eq!(res.status(), 200, "틀린 비밀번호는 로그인 폼을 다시 보여줘야 함(리다이렉트 아님)");
}
