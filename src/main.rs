mod auth;
mod config;
mod db;
mod entities;
mod error;
mod handlers;
mod mail;
mod maintenance;
mod points;
mod security;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::{
    routing::{get, post},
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
    pub tera: Arc<Tera>,
    pub config: config::Config,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // .env 파일을 프로세스 환경변수로 로드 (파일이 없으면 시스템 환경변수만 사용)
    dotenvy::dotenv().ok();
    let config = config::Config::from_env();

    let db = Database::connect(&config.database_url).await?;
    let pool = db.get_postgres_connection_pool().clone();
    db::init(&db).await?;

    let tera = Arc::new(Tera::new("templates/**/*.html")?);
    let state = AppState { db, pool: pool.clone(), tera, config: config.clone() };

    // 세션을 PostgreSQL에 저장 (D-017): 서버를 재시작해도 로그인이 유지된다
    let session_store = PostgresStore::new(pool.clone());
    session_store.migrate().await?;
    let deletion_store = session_store.clone();
    tokio::task::spawn(async move {
        let _ = deletion_store
            .continuously_delete_expired(tokio::time::Duration::from_secs(3600))
            .await;
    });
    let session_layer = SessionManagerLayer::new(session_store).with_secure(false);

    // 백그라운드 유지보수 (D-023): 시작 직후 1회 + 1시간 주기 (휴면/탈퇴 유예/토큰 정리)
    let sched_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            interval.tick().await;
            if let Err(e) = maintenance::run(&sched_state).await {
                eprintln!("[maintenance] 오류: {e}");
            }
        }
    });

    let app = Router::new()
        .route("/", get(handlers::home::index))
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
        .route("/drafts", get(handlers::post::drafts_page))
        .route("/poll/{id}/vote", post(handlers::poll::vote))
        // 알림
        .route("/notifications", get(handlers::notification::list))
        .route("/notifications/{id}/go", get(handlers::notification::go))
        .route("/notifications/read-all", post(handlers::notification::read_all))
        // 게시판/게시물
        .route("/board/{slug}", get(handlers::post::list))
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
        .route("/admin", get(handlers::admin::dashboard))
        .route(
            "/admin/boards",
            get(handlers::admin::boards).post(handlers::admin::board_create),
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
        .route("/admin/groups/{id}/delete", post(handlers::admin::group_delete))
        .route(
            "/admin/menus",
            get(handlers::admin::menus_page).post(handlers::admin::menu_create),
        )
        .route("/admin/menus/{id}/delete", post(handlers::admin::menu_delete))
        .route("/admin/members", get(handlers::admin::members))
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
        .route(
            "/admin/pages",
            get(handlers::admin::pages_list).post(handlers::admin::page_create),
        )
        .route(
            "/admin/pages/{id}/edit",
            get(handlers::admin::page_edit_form).post(handlers::admin::page_edit),
        )
        .route("/admin/pages/{id}/delete", post(handlers::admin::page_delete))
        .route(
            "/admin/faqs",
            get(handlers::admin::faqs_list).post(handlers::admin::faq_create),
        )
        .route("/admin/faqs/{id}/delete", post(handlers::admin::faq_delete))
        .route(
            "/admin/polls",
            get(handlers::admin::polls_list).post(handlers::admin::poll_create),
        )
        .route("/admin/polls/{id}/toggle", post(handlers::admin::poll_toggle))
        .route("/admin/polls/{id}/delete", post(handlers::admin::poll_delete))
        .route("/admin/promo", get(handlers::admin::promo_list))
        .route("/admin/promo/popup", post(handlers::admin::popup_create))
        .route("/admin/promo/popup/{id}/toggle", post(handlers::admin::popup_toggle))
        .route("/admin/promo/popup/{id}/delete", post(handlers::admin::popup_delete))
        .route("/admin/promo/banner", post(handlers::admin::banner_create))
        .route("/admin/promo/banner/{id}/delete", post(handlers::admin::banner_delete))
        .route(
            "/admin/posts",
            get(handlers::admin::posts_manage).post(handlers::admin::posts_bulk_delete),
        )
        .route("/admin/inquiries", get(handlers::admin::inquiries_list))
        .route("/admin/inquiries/{id}/answer", post(handlers::admin::inquiry_answer))
        .route("/admin/reports", get(handlers::admin::reports_list))
        .route("/admin/reports/{id}/resolve", post(handlers::admin::report_resolve))
        .route(
            "/admin/mail",
            get(handlers::admin::mail_form).post(handlers::admin::mail_send),
        )
        .route(
            "/admin/settings",
            get(handlers::admin::settings_form).post(handlers::admin::settings_update),
        )
        .nest_service("/static", ServeDir::new("static"))
        .nest_service("/uploads", ServeDir::new(&config.upload_dir))
        // 계층 순서(바깥→안): IP가드 → 본문제한 → 세션 → CSRF (CSRF가 세션을 읽어야 하므로 세션 안쪽)
        .layer(axum::middleware::from_fn(security::csrf_protect))
        .layer(session_layer)
        .layer(DefaultBodyLimit::max(config.max_body_bytes()))
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::ip_guard))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&config.bind_addr).await?;
    println!(
        "rBoard CMS 실행 중: http://{} (관리자: admin / admin123, 업로드 한도 {}MB)",
        config.bind_addr, config.max_upload_mb
    );
    // IP 차단/통계를 위해 클라이언트 주소(ConnectInfo)를 함께 전달한다 (D-021)
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}
