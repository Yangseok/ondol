//! Ondol 코어 (D-026/D-031): 여러 파생 사이트가 공유하는 뼈대 라이브러리.
//! 파생 사이트(bin 크레이트)는 `SiteHooks`를 구현해 `run()`에 넘기는 것으로 시작한다.
//! 확장 방법은 docs/DERIVED-SITES.md 참고.

// OpenAPI 명세(`handlers/api/public/openapi.rs`)는 전 엔드포인트를 **하나의 `json!`** 로 쓴다.
// 채팅 10경로가 늘면서 기본 한도(128)에 걸렸다 — 스펙이 커지는 것은 정상이므로 한도를 올린다.
#![recursion_limit = "512"]

// 파생 사이트가 코어와 동일한 버전의 의존성을 쓰도록 재노출 (D-031).
// 사이트 크레이트는 `ondol_core::axum::...`처럼 사용 — 버전 불일치(타입 충돌)를 원천 차단한다.
pub use anyhow;
pub use axum;
pub use bcrypt;
pub use chrono;
// 사이트 시간대 계산용 (D-146) — 파생 사이트가 코어와 같은 버전을 쓰도록 재노출.
pub use chrono_tz;
pub use sea_orm;
pub use serde;
pub use serde_json;
pub use arc_swap;
/// 아웃바운드 HTTP 클라이언트 (D-164 재노출) — `PaymentGateway::confirm` 시그니처에 나오므로
/// 파생 사이트가 자기 PG 를 구현하려면 이 타입을 이름 지을 수 있어야 한다.
pub use reqwest;
pub use sqlx;
pub use tera;
pub use tokio;
// 파생 사이트가 SiteHooks 라우트에서 세션(page_context)을 쓰기 위한 재노출 (D-114)
pub use tower_sessions;
pub use zip;

pub mod application;
pub(crate) mod audit;
pub mod auth;
pub mod ai;
/// 인스턴스 간 전파 — 설정 버전(D-174, 내부 기전)과 [`cluster::Fanout`](D-181).
/// 설정 전파는 공개하지 않지만, `Fanout` 은 `AppState` 에 실려 파생 도메인도 쓰므로 공개한다.
pub mod cluster;
/// 채팅 메시지 보존 워커 (§11-6, D-205). `maintenance`/`file_jobs`처럼 통합 테스트가
/// `run()`을 직접 부를 수 있어야 하므로 공개한다.
#[cfg(feature = "chat")]
pub mod chat_retention;
/// 채팅 푸시 발송 워커 (§5-E, D-137, M5). `chat_retention`과 같은 이유로 공개한다 —
/// 통합 테스트가 `enqueue`/`deliver_pending`을 직접 부른다.
#[cfg(feature = "chat")]
pub mod chat_push;
pub mod config;
pub(crate) mod crypto;
pub mod db;
pub mod demo;
pub mod domain;
pub mod entities;
pub mod error;
pub mod handlers;
pub mod i18n;
pub(crate) mod infrastructure;
pub mod mail;
pub(crate) mod media;
pub(crate) mod observability;
#[cfg(feature = "studio")]
pub mod book;
pub mod file_jobs;
pub mod maintenance;
pub(crate) mod moderation;
/// PG 결제 게이트웨이 (D-092/D-117). **공개 확장점** — `SiteHooks::payment_gateways()` 가
/// 여기 트레이트를 돌려주므로 파생 사이트가 타입을 볼 수 있어야 한다 (D-164).
#[cfg(feature = "shop")]
pub mod payments;
pub(crate) mod permissions;
pub(crate) mod points;
pub mod pwhash;
/// 채팅 실시간 팬아웃 (D-169) — `AppState.chat_realtime` 의 타입이 여기 있으므로 공개다
/// (`reserve::ReservationStore` 와 같은 수준: 타입은 보이지만 주입은 `run()` 이 한다).
#[cfg(feature = "chat")]
pub mod realtime;
#[cfg(feature = "reserve")]
pub mod reserve;
pub mod security;
pub(crate) mod seo;
pub mod storage;

use std::future::Future;
use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::{
    routing::{any, get},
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
    /// 업로드 파일 저장소 추상화 (PSA, D-082) — 현재 로컬 디스크(UPLOAD_DIR), 추후 S3 등.
    /// 핸들러는 `state.files`로만 업로드 파일을 저장/삭제/읽기한다.
    pub files: Arc<dyn storage::FileStore>,
    /// WAF 레이트리밋 IP별 카운터 (D-040) — 인메모리, 단일 서버 전제.
    pub waf_rate: Arc<security::RateLimiter>,
    /// 보안 규칙(WAF·IP 차단/허용) 인프로세스 캐시 (D-085) — 관리자 저장 시 invalidate + TTL 60초.
    pub rules_cache: Arc<security::RuleCache>,
    /// 로그인 무차별 대입 완화 (D-059) — (IP,아이디)별 실패 카운터.
    /// **PG 공유**라 다중 인스턴스에서도 임계가 N 배로 늘어나지 않는다 (D-179).
    pub login_throttle: Arc<security::LoginThrottle>,
    /// 공유 아웃바운드 HTTP 클라이언트 (DI, D-090) — 소셜 로그인·AI·웹훅·테마 설치가 공용.
    /// 커넥션 풀 재사용을 위해 호출 지점에서 새 Client를 만들지 말 것. **리다이렉트 추종 금지**가
    /// 기본(SSRF 방어 — 웹훅/테마 설치 요구)이며, 타임아웃은 요청별 `.timeout()`으로 지정한다.
    /// 리다이렉트 추종이 꼭 필요한 새 용도는 별도 클라이언트를 만든다.
    pub http: reqwest::Client,
    /// **폐기 예정** (D-149) — AI 일일 예산은 `ai_usage_daily` DB 카운터로 옮겼다.
    /// 인메모리 카운터는 워커 재기동으로 리셋되고 다중 인스턴스에서 각자 세어 비용 방어가 안 됐다.
    /// 파생 사이트 호환을 위해 한 버전 유지한다(공개 필드 폐기 유예 — D-081). 신규 코드는
    /// [`crate::ai::consume_quota`]/[`crate::ai::metered`]를 쓴다.
    #[allow(deprecated)]
    pub ai_quota: Arc<handlers::ai::AiQuota>,
    /// 저작 스튜디오 집필 진행 팬아웃 (D-070) — 워커가 절 상태 변화를 발신하면
    /// outline 화면의 WebSocket이 받아 실시간 표시. **인스턴스 경계를 넘는다** (D-181):
    /// 집필하는 인스턴스와 화면이 붙은 인스턴스가 달라도 진행이 실시간으로 온다.
    #[cfg(feature = "studio")]
    pub book_progress: Arc<cluster::Fanout<book::ProgressEvent>>,
    /// 예약·예매 경합 중재 스토어 (PSA, D-104) — REDIS_URL 설정 시 Redis, 아니면 InMemory.
    /// 핸들러는 `state.reserve`로만 대기열/선점/재고를 다룬다. 확정 원장은 PG(bookings).
    #[cfg(feature = "reserve")]
    pub reserve: Arc<dyn reserve::ReservationStore>,
    /// 채팅 실시간 팬아웃 (PSA, D-169) — REDIS_URL 설정 시 Redis pub/sub, 아니면 PG LISTEN/NOTIFY.
    /// WS 루프와 REST 핸들러는 이 포트로만 이벤트를 주고받는다(구현 교체 시 코드 불변).
    #[cfg(feature = "chat")]
    pub chat_realtime: Arc<dyn realtime::RealtimeBus>,
    /// 결제 게이트웨이 레지스트리 (D-164) — 코어 기본 + 사이트 추가분, 기동 시 1회 조립.
    /// 요청 경로는 이 목록만 본다(예전엔 `registry()` 가 매 요청 env 를 읽었다 — D-090 회귀).
    #[cfg(feature = "shop")]
    pub payment_gateways: Arc<Vec<Box<dyn payments::PaymentGateway>>>,
    /// 소셜 로그인 제공자 레지스트리 (D-164) — 코어 기본 + 사이트 추가분.
    pub oauth_providers: Arc<Vec<Box<dyn handlers::social::OauthProvider>>>,
    /// 관리 권한 전체 목록 (D-164) — 코어 19종 + 사이트 선언분. 파싱·체크박스의 기준.
    pub capabilities: Arc<Vec<domain::access::Capability>>,
    /// 설치 마법사 대기 플래그 (D-124) — 최초 기동(admin 비밀번호 랜덤 생성)에서만 true.
    /// `build_app`이 site_settings.setup_pending에서 1회 로드하고, 마법사 완료 시 false로
    /// 전환한다(요청 경로에서 DB 재조회 없음 — setup_guard가 이 원자만 본다).
    pub setup_pending: Arc<std::sync::atomic::AtomicBool>,
}

impl AppState {
    /// 계정 병합 유스케이스 조립 (D-159).
    pub fn merges(
        &self,
    ) -> application::merge_member::MergeService<
        infrastructure::merge_repository::SqlxMergeRepository,
    > {
        application::merge_member::MergeService::new(
            infrastructure::merge_repository::SqlxMergeRepository::new(self.pool.clone()),
        )
    }

    /// 자동 등업 유스케이스 조립 (D-159) — sqlx 풀과 SeaORM 커넥션을 어댑터에 넘긴다.
    pub fn promotions(
        &self,
    ) -> application::promote_member::PromotionService<
        infrastructure::promotion_repository::SqlxPromotionRepository,
    > {
        application::promote_member::PromotionService::new(
            infrastructure::promotion_repository::SqlxPromotionRepository::new(
                self.pool.clone(),
                self.db.clone(),
            ),
        )
    }

    /// 채팅 유스케이스 조립 (D-169) — `state.chats().send(..)` 처럼 부른다.
    /// 어댑터 생성 비용은 풀 핸들 clone 하나라 요청마다 만들어도 무해하다(예약·상점과 동일).
    #[cfg(feature = "chat")]
    pub fn chats(
        &self,
    ) -> application::chat::ChatService<infrastructure::chat_repository::SqlxChatRepository> {
        application::chat::ChatService::new(
            infrastructure::chat_repository::SqlxChatRepository::new(self.pool.clone()),
        )
    }

    #[cfg(feature = "reserve")]
    /// 예약·예매 유스케이스 조립 (D-159) — 컴포지션 루트가 sqlx 어댑터를 주입한다.
    ///
    /// 핸들러가 `state.bookings().slot(id)` 처럼 부른다. 유스케이스는 `AppState`도 sqlx도
    /// 모르고, 여기가 그 둘을 잇는 **유일한 지점**이다. 어댑터 생성 비용은 풀 핸들 clone
    /// (Arc) 하나라 요청마다 만들어도 무해하다 — 상점(`SqlxShopRepository`)과 같은 방식.
    pub fn bookings(
        &self,
    ) -> application::reserve_booking::BookingService<
        infrastructure::booking_repository::SqlxBookingRepository,
    > {
        application::reserve_booking::BookingService::new(
            infrastructure::booking_repository::SqlxBookingRepository::new(self.pool.clone()),
            self.reserve.clone(),
            application::reserve_booking::BookingPolicy {
                hold_ttl_secs: self.config.reserve_hold_ttl_secs,
                max_holds_per_user: self.config.reserve_max_holds_per_user,
                timezone: self.config.timezone(),
            },
        )
    }
}

/// 공유 아웃바운드 HTTP 클라이언트의 기본 응답 타임아웃 (D-138).
/// 요청별 `.timeout()`이 있으면 그쪽이 우선한다(AI 300초 등) — 이 값은 **바닥(floor)**이라,
/// 개별 지정을 빠뜨린 호출이 무한 대기하는 것을 막는다.
/// 1st-party 모바일 앱의 클라이언트 id (§11-1) — **공개값**이다.
///
/// 앱(`apps/chat/src/config.ts`)의 `EXPO_PUBLIC_CLIENT_ID` 기본값과 같아야 한다.
/// 여기 상수로 두는 이유: 시드(`db::seed`)와 앱이 같은 문자열을 써야 하고, 문자열이 어긋나면
/// 로그인이 `client_not_first_party` 로 막히는데 그 증상만으로는 원인을 찾기 어렵다.
///
/// 시크릿이 아니라 `first_party` 플래그가 신뢰를 판정한다 — 앱 번들은 뜯어볼 수 있으므로
/// 이 값을 숨겨서 얻는 것은 없다.
pub const APP_CLIENT_ID: &str = "ondol-chat-app";

pub const HTTP_DEFAULT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// 연결(TCP+TLS) 단계 타임아웃 — 응답 타임아웃과 별개로, 붙지 않는 상대를 빨리 포기한다.
pub const HTTP_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// 공유 아웃바운드 HTTP 클라이언트 조립 (D-090) — `AppState.http`용. 테스트 하네스도 동일 조립.
/// 리다이렉트 추종 금지(SSRF 방어 기본값).
///
/// 타임아웃은 **기본값을 깔고 요청별 `.timeout()`으로 덮어쓴다** (D-138).
/// 기본값이 없던 시절 결제 승인(`payments.rs`)만 개별 지정을 빠뜨려, PG사 지연 시
/// 사용자 요청 태스크가 무한 누적될 수 있었다 — 개별 지정을 강제하는 대신 바닥을 깔아
/// 새 호출부가 같은 실수를 반복해도 안전하도록 한다.
pub fn shared_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(HTTP_DEFAULT_TIMEOUT)
        .connect_timeout(HTTP_CONNECT_TIMEOUT)
        .build()
        // 컴포지션 루트(기동)에서만 호출된다. 폴백하던 `Client::default()`는 리다이렉트 추종 금지와
        // 타임아웃을 **둘 다 잃어** SSRF 방어가 조용히 사라지므로, 조립 실패는 기동 실패로 다룬다.
        .expect("shared HTTP client build failed")
}

/// 파생 사이트 확장 지점 (D-031). 모든 메서드에 기본 구현(no-op)이 있으므로
/// 필요한 것만 골라 재정의한다. 코어 파일을 수정하지 않는 것이 원칙 — 코어 수정이
/// 필요해 보이면 뼈대(업스트림)에 일반화해 반영한 뒤 머지로 받는다 (D-030).
pub trait SiteHooks: Send + Sync + Sized + 'static {
    /// 기동 배너 등에 쓰는 사이트 이름
    fn name(&self) -> &'static str {
        "Ondol"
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

    /// 사이트가 추가하는 결제 게이트웨이 (D-164) — 코어 목록 뒤에 이어 붙는다.
    ///
    /// 코어는 무통장·토스·포트원을 안다. 다른 PG(해외 결제, 자체 정산 등)를 쓰려면
    /// [`crate::payments::PaymentGateway`] 를 구현해 여기서 돌려주면 된다 — **코어 수정 불요**.
    /// 관리자 설정 화면의 키 입력란·체크아웃 선택지·리턴 라우트는 `key_fields()` 에서
    /// 자동 유도되므로 구현체 하나면 나머지가 따라온다.
    ///
    /// 같은 `id()` 를 코어와 겹치게 돌려주면 **사이트 것이 이긴다**(덮어쓰기) — 코어 구현의
    /// 동작만 바꾸고 싶을 때 쓰라는 뜻이다.
    #[cfg(feature = "shop")]
    fn payment_gateways(&self) -> Vec<Box<dyn payments::PaymentGateway>> {
        Vec::new()
    }

    /// 사이트가 추가하는 소셜 로그인 제공자 (D-164) — 코어 목록 뒤에 이어 붙는다.
    ///
    /// 코어는 카카오·네이버·구글을 안다. 제공자마다 **userinfo 응답 형태가 달라**
    /// 메타데이터만으로는 부족하므로, [`crate::handlers::social::OauthProvider`] 트레이트로
    /// 파싱까지 함께 제공한다. 같은 `id()` 는 사이트 것이 이긴다.
    fn oauth_providers(&self) -> Vec<Box<dyn handlers::social::OauthProvider>> {
        Vec::new()
    }

    /// 사이트가 정의하는 관리 권한 키 (D-164) — 코어 19종 뒤에 붙는다.
    ///
    /// 표시명은 i18n 오버레이(D-146)에 `cap.<키>` 로 넣는다. 그룹/권한 관리 화면의
    /// 체크박스 목록에 자동으로 나타나고, 사이트 라우트는 `RequireCap` 로 가드하면 된다.
    /// 코어는 이 키를 **문자열로만** 알고 의미는 사이트가 갖는다.
    fn extra_capabilities(&self) -> &'static [&'static str] {
        &[]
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
    // {{ p.image | img_src }} → 이미지 src 해석 (D-116): 절대경로('/')·완전한 URL은 그대로
    // (테마 자산·외부 CDN), 그 외에는 업로드 파일로 보고 /uploads/ 를 붙인다.
    tera.register_filter(
        "img_src",
        |v: &tera::Value, _: &std::collections::HashMap<String, tera::Value>| {
            let s = v.as_str().unwrap_or("");
            Ok(tera::Value::String(
                if s.starts_with('/') || s.starts_with("http://") || s.starts_with("https://") {
                    s.to_string()
                } else {
                    format!("/uploads/{s}")
                },
            ))
        },
    );
    // {{ p.price | num }} → "45,000". 가격·수치의 천 단위 구분 (D-235).
    // 언어마다 구분 기호가 다르지만(de 는 마침표) 사이트가 쓰는 세 언어(ko/en/ja)는 모두
    // 쉼표라 여기서는 나누지 않는다 — 필요해지면 그때 lang 인자를 받는다.
    tera.register_filter(
        "num",
        |v: &tera::Value, _: &std::collections::HashMap<String, tera::Value>| {
            let Some(n) = v.as_i64() else { return Ok(v.clone()) };
            let (sign, digits) = if n < 0 { ("-", (-n).to_string()) } else { ("", n.to_string()) };
            let grouped: String = digits
                .as_bytes()
                .rchunks(3)
                .rev()
                .map(|c| std::str::from_utf8(c).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(",");
            Ok(tera::Value::String(format!("{sign}{grouped}")))
        },
    );
    // {{ p.created_at | ago(lang=lang) }} → "2일 전" 같은 상대 시각 (D-235).
    // 편집형 화면은 "2026-08-11" 보다 "2일 전"이 읽기 쉽다. 문구는 카탈로그 키(time.*)라
    // 언어를 따라간다 — 여기서 한국어를 만들지 않는다(D-093).
    tera.register_filter(
        "ago",
        |v: &tera::Value, args: &std::collections::HashMap<String, tera::Value>| {
            let lang = args.get("lang").and_then(|v| v.as_str()).unwrap_or(i18n::DEFAULT_LANG);
            let raw = v.as_str().unwrap_or("");
            let Ok(t) = chrono::DateTime::parse_from_rfc3339(raw) else {
                return Ok(tera::Value::String(raw.to_string()));
            };
            let secs = (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds().max(0);
            // 경계는 사람이 말하는 단위로 끊는다 — 90분을 "1시간 전"이라 하지 "90분 전"이라 하지 않는다.
            let (key, n) = match secs {
                s if s < 60 => ("time.now", 0),
                s if s < 3600 => ("time.min", s / 60),
                s if s < 86_400 => ("time.hour", s / 3600),
                s if s < 604_800 => ("time.day", s / 86_400),
                s if s < 2_592_000 => ("time.week", s / 604_800),
                s if s < 31_536_000 => ("time.month", s / 2_592_000),
                s => ("time.year", s / 31_536_000),
            };
            Ok(tera::Value::String(i18n::translate(lang, key).replace("{n}", &n.to_string())))
        },
    );
    // {{ t(key="nav.home", lang=lang) }} → i18n 번역 (D-075). lang 생략 시 기본(ko).
    tera.register_function("t", |args: &std::collections::HashMap<String, tera::Value>| {
        let key = args.get("key").and_then(|v| v.as_str()).unwrap_or("");
        let lang = args.get("lang").and_then(|v| v.as_str()).unwrap_or(i18n::DEFAULT_LANG);
        Ok(tera::Value::String(i18n::translate(lang, key)))
    });
    // 저장된 사유·알림(key\u{1f}params 인코딩)을 표시 언어로 변환 (D-093 후속).
    tera.register_function("humanize", |args: &std::collections::HashMap<String, tera::Value>| {
        let raw = args.get("raw").and_then(|v| v.as_str()).unwrap_or("");
        let lang = args.get("lang").and_then(|v| v.as_str()).unwrap_or(i18n::DEFAULT_LANG);
        Ok(tera::Value::String(i18n::humanize(lang, raw)))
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
        tracing::info!("사이트 템플릿 오버레이: {site_dir} ({count}개)");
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
                tracing::info!("테마 '{theme}' 템플릿 오버라이드: {count}개");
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

/// 특정 테마로 템플릿을 **조립만 해본다** (D-144) — 활성화 전 검증용.
///
/// `reload_tera` 는 DB 에 저장된 테마를 읽으므로 "저장 → 리로드" 순서가 되는데,
/// 그러면 리로드가 실패해도 설정은 이미 바뀌어 있다. 살아있는 프로세스는 ArcSwap 덕에
/// 무증상으로 계속 돌다가 **다음 재시작 때 기동 자체가 실패**한다(장애가 배포까지 잠복).
/// 그래서 저장 전에 이 함수로 조립 가능 여부를 먼저 확인한다.
pub fn try_build_tera(config: &config::Config, theme: Option<&str>) -> anyhow::Result<()> {
    build_tera(config, theme).map(|_| ())
}

/// 활성 테마를 DB에서 다시 읽어 Tera를 재빌드하고 무중단 교체한다 (D-066 P2 핫스왑).
/// 테마/스킨 설치·활성 변경 후 호출하면 재시작 없이 새 템플릿이 적용된다.
///
/// **다른 인스턴스에도 알린다** (D-174): 예전에는 이 요청을 받은 인스턴스만 교체돼, 다중 인스턴스
/// 배포에서 새로고침할 때마다 화면이 달라졌다. 알림을 호출부가 아니라 여기 넣은 이유는 D-144 의
/// 교훈이다 — 무효화 지점이 흩어지면 언젠가 하나가 빠진다. 여기 두면 **지금 있는 4곳과 앞으로
/// 생길 모든 호출부**가 자동으로 전파된다.
pub async fn reload_tera(state: &AppState) -> anyhow::Result<()> {
    reload_tera_local(state).await?;
    cluster::bump_config_version(&state.pool).await;
    Ok(())
}

/// 이 프로세스에만 반영한다 — 알림을 **받아서** 적용하는 쪽이 쓴다.
///
/// [`reload_tera`] 를 부르면 알림이 다시 나가 인스턴스끼리 신호를 주고받는 무한 루프가 된다.
pub(crate) async fn reload_tera_local(state: &AppState) -> anyhow::Result<()> {
    let active_theme: Option<String> =
        sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'theme'")
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let tera = build_tera(&state.config, active_theme.as_deref())?;
    state.tera.store(std::sync::Arc::new(tera));
    // 스킨 매니페스트 캐시도 함께 비운다 (D-144) — 템플릿만 갱신되고 feature 플래그가
    // 예전 값으로 남으면 화면 일부가 어긋난 채 동작한다.
    handlers::invalidate_skin_features();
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
        #[allow(deprecated)]
        ai_quota: Arc::new(handlers::ai::AiQuota::new()),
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

/// 요청 지연 계측 미들웨어 (D-074, "측정 우선"). method/path/status/elapsed를 tracing으로 남긴다.
/// 평소엔 DEBUG(target `ondol_core::perf` — 꺼두면 사실상 비용 0), **느린 요청은 WARN으로 승격**해
/// 병목 엔드포인트를 눈에 띄게 한다. 캐시 등 최적화는 이 계측으로 핫 경로를 확인한 뒤 적용한다.
/// 임계값(ms)은 `Config.slow_request_ms`(SLOW_REQUEST_MS)를 `build_app()`이 캡처해 넘긴다 (IoC, D-090).
async fn request_timing(
    slow_ms: u128,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let start = std::time::Instant::now();
    let resp = next.run(req).await;
    let elapsed = start.elapsed();
    let ms = elapsed.as_millis();
    let status = resp.status().as_u16();
    // Prometheus 지표 (D-123) — recorder 미설치면 no-op. path는 내부에서 정규화(카디널리티 제한).
    observability::record_request(method.as_str(), &path, status, elapsed.as_secs_f64());
    if ms >= slow_ms {
        tracing::warn!(target: "ondol_core::perf", "SLOW {method} {path} → {status} {ms}ms");
    } else {
        tracing::debug!(target: "ondol_core::perf", "{method} {path} → {status} {ms}ms");
    }
    resp
}

/// HTTP 앱(라우터 + 미들웨어 계층)을 조립한다 — `run()`과 통합 테스트가 공유한다 (DRY, D-034).
/// **라우터 조립만** 담당하고 백그라운드 워커는 일절 spawn하지 않는다 (D-100) —
/// 테스트가 매번 호출해도 부작용이 없다. 워커(세션 정리/WAF 청소/웹훅 포함)는 전부 `run()`의 책임.
/// 세션 테이블 마이그레이션만 예외적으로 수행한다(세션 레이어 조립에 필요).
pub async fn build_app(state: AppState, site_routes: Router<AppState>) -> anyhow::Result<Router> {
    // 세션을 PostgreSQL에 저장 (D-017): 서버를 재시작해도 로그인이 유지된다
    let session_store = PostgresStore::new(state.pool.clone());
    session_store.migrate().await?;
    // SESSION_SECURE=1 (프록시 HTTPS 종단) 시 쿠키에 Secure 속성 부여 (D-025)
    let session_layer =
        SessionManagerLayer::new(session_store).with_secure(state.config.session_secure);

    // 설치 마법사 대기 여부 (D-124) — 시드가 남긴 플래그를 기동 시 1회만 읽어 인메모리로.
    // run()과 통합 테스트가 build_app을 공유하므로 로드 지점도 여기 한 곳이다.
    let pending: Option<String> =
        sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'setup_pending'")
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    state
        .setup_pending
        .store(pending.as_deref() == Some("1"), std::sync::atomic::Ordering::Relaxed);

    // 외부 연동 API 라우트(D-057/D-066 P3)는 handlers/api/mod.rs에 정의돼 있다 (라우트 분산).
    let app = core_router()
        // 헤드리스 공개 API — 토큰 없이 읽기, CORS 허용
        .merge(handlers::api::public_routes())
        // 사이트 전용 라우트 (D-031) — 코어와 경로가 겹치면 기동 시 패닉하므로 즉시 발견됨
        .merge(site_routes)
        // OAuth2 토큰 발급/철회/검사(토큰 미들웨어 밖) + Bearer 토큰 API(/api/v1/*)
        .merge(handlers::api::oauth_endpoints())
        .merge(handlers::api::v1_routes(state.clone()))
        // 정적 자산 캐시 (D-165) — URL 에 `?v=` 캐시버스팅(D-051)이 붙어 있는데
        // `Cache-Control` 이 없어 **브라우저가 매번 재검증**했다. 버전이 바뀌면 URL 이 바뀌므로
        // 길게 캐시해도 안전하다 — 캐시버스팅을 해 놓고 캐시를 안 시키면 반쪽이다.
        .nest_service(
            "/static",
            axum::routing::any_service(ServeDir::new(&state.config.static_dir))
                .layer(axum::middleware::from_fn(static_cache_headers)),
        )
        // 업로드 파일이 없을 때(관리자가 삭제한 에디터 이미지 등): 이미지 요청이면
        // '삭제된 이미지입니다' 플레이스홀더 SVG를 200으로 돌려준다(본문 URL 미수정·엑박 방지, D-069).
        // fallback(not_found_service 아님)을 써야 플레이스홀더의 200을 보존한다
        // (not_found_service는 응답 코드를 404로 덮어씀 — 그러면 이미지가 안 뜬다).
        // 업로드 파일 서빙에 `Content-Disposition` 을 붙인다 (D-142) — Stored XSS 2차 방어.
        // 업로드 시 실행 가능 확장자를 거부하지만(`media::is_dangerous_upload_ext`), 그 목록을
        // 우회하는 유형이 나와도 **브라우저가 문서로 렌더하지 않도록** 다운로드로 강제한다.
        // 인라인 표시가 필요한 이미지/동영상만 예외로 둔다(본문 삽입·썸네일이 깨지면 안 된다).
        // 원격 저장소(D-173)면 로컬 디스크에 파일이 없다 — ServeDir 대신 리다이렉트/스트리밍으로 간다.
        // 요청마다 분기하지 않고 **조립 시 한 번** 정하는 이유: 저장 백엔드는 배포의 모양이지
        // 요청의 성질이 아니다.
        .merge(uploads_router(&state))
        // 테마/스킨 패키지 자산 (D-066): **`/<id>/assets/**` 만** 공개한다 (D-144).
        // 예전에는 패키지 루트를 통째로 서빙해 `theme.toml`·`templates/`·`src/`·(개발용) `node_modules/`
        // 까지 받아갈 수 있었다. 내부 구조와 빌드 설정이 드러날 이유가 없다.
        .nest_service(
            "/themes",
            axum::routing::any_service(ServeDir::new(&state.config.themes_dir))
                .layer(axum::middleware::from_fn(static_cache_headers))
                .layer(axum::middleware::from_fn(assets_only)),
        )
        .nest_service(
            "/skins",
            axum::routing::any_service(ServeDir::new(&state.config.skins_dir))
                .layer(axum::middleware::from_fn(static_cache_headers))
                .layer(axum::middleware::from_fn(assets_only)),
        )
        // 매칭되는 라우트가 없으면 404 (웹=HTML 페이지 / API=JSON)
        .fallback(handlers::not_found)
        // 에러 응답(4xx/5xx)을 친절한 HTML 페이지로 변환(웹 한정) — 라우터/fallback 바로 바깥(최내곽 레이어)
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::error_page))
        // 설치 마법사 (D-124) — 대기 중이면 전 요청을 /setup으로 유도 (인메모리 플래그, 평상시 0비용)
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::setup::setup_guard))
        // 요청 지연 계측(D-074) — error_page 바로 바깥에서 라우팅+핸들러 시간을 측정.
        // 임계값은 Config에서 캡처(요청 경로 env 읽기 금지, D-090)
        .layer(axum::middleware::from_fn({
            let slow_ms = state.config.slow_request_ms;
            move |req, next| request_timing(slow_ms, req, next)
        }))
        // 계층 순서(바깥→안): WAF → IP가드 → 본문제한 → 세션 → 언어감지 → 방문자기록 → CSRF → 경로기억
        // (세션이 필요한 층은 세션 안쪽)
        // 현재 경로 기억 (D-236) — 헤더의 "지금 여기" 표시 전용. page_context 는 요청을 받지 않는데
        // 110곳의 호출 시그니처를 바꾸는 대신 태스크 로컬로 실어 준다.
        .layer(axum::middleware::from_fn(handlers::track_request_path))
        .layer(axum::middleware::from_fn(security::csrf_protect))
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::visitor_track))
        // 첫 방문 Accept-Language 감지 → 세션에 언어 고정 (D-096). 세션 바로 안쪽(세션 필요).
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::detect_lang))
        .layer(session_layer)
        // 업로드 총 용량 초과를 우아하게(남은 본문 드레인 후 친절한 413) — 연결 리셋 방지 (D-098).
        // DefaultBodyLimit 바로 안쪽에 두어, 한도의 2배까지 삼킬 수 있게 한다(swallow 창).
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::upload_limit_guard))
        // 하드 상한 = 허용 한도의 2배(드레인 창). 실제 허용치는 여전히 MAX_UPLOAD_MB(가드가 그 이상 거부).
        .layer(DefaultBodyLimit::max(state.config.max_body_bytes() * 2))
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::ip_guard))
        // 봇/스캐너 차단 (D-040, 모델 B) — nginx 뒤, 모든 요청의 첫 관문
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::waf_guard))
        // 최외곽: 보안 응답 헤더 — WAF 차단·정적·에러 포함 모든 응답에 부착 (프로덕션 하드닝)
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::security_headers))
        .with_state(state);
    Ok(app)
}

/// 테마/스킨 패키지에서 **`/<id>/assets/**` 만** 통과시킨다 (D-144).
///
/// 패키지에는 자산 외에 `theme.toml`(매니페스트)·`templates/`(오버라이드 템플릿)·`src/`(빌드 소스)가
/// 함께 들어 있고, 개발 환경에서는 `node_modules/` 까지 있을 수 있다. 자산 서빙에 필요한 것은
/// `assets/` 하나뿐이므로 나머지는 404 로 막는다(정보 노출 축소).
async fn assets_only(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    // nest_service 안에서는 path 가 `/<id>/...` 형태다
    let path = request.uri().path().trim_start_matches('/').to_string();
    let mut seg = path.splitn(3, '/');
    let (_id, kind) = (seg.next().unwrap_or(""), seg.next().unwrap_or(""));
    if kind != "assets" {
        return (axum::http::StatusCode::NOT_FOUND, "Not found").into_response();
    }
    next.run(request).await
}

/// `/uploads` 서빙 라우터 — 저장 백엔드에 따라 두 모양 중 하나다 (D-173).
///
/// - **로컬**: `ServeDir` 가 디스크에서 직접 서빙(기존 동작 그대로).
/// - **원격**: 공개 base URL 이 설정돼 있으면 그 주소로 302, 아니면 앱이 읽어 스트리밍한다.
///
/// 어느 쪽이든 `uploads_disposition`(D-142)과 없는 파일의 플레이스홀더(D-069)는 같이 간다 —
/// 저장소를 바꿨다고 XSS 방어나 '삭제된 이미지' 안내가 사라지면 안 된다.
fn uploads_router(state: &AppState) -> Router<AppState> {
    let remote = !matches!(state.config.storage_backend.as_str(), "local" | "");
    let router = if remote {
        Router::new().route("/uploads/{*rel}", any(uploads_remote))
    } else {
        Router::new().nest_service(
            "/uploads",
            axum::routing::any_service(
                ServeDir::new(&state.config.upload_dir).fallback(any(uploads_placeholder)),
            ),
        )
    };
    router.layer(axum::middleware::from_fn(uploads_disposition))
}

/// 원격 저장소의 업로드 파일 서빙 (D-173).
///
/// 공개 주소가 있으면 리다이렉트해 **앱 대역폭을 아끼고**, 없으면(비공개 버킷) 앱이 읽어 내보낸다 —
/// 느릴 뿐 틀리지 않는 기본값이다. 프리사인 URL 을 만들지 않는 이유: `/uploads` 는 원래 인증 없는
/// 공개 정적 경로라 서명이 보태는 보호가 없고, 만료 관리라는 운영 부담만 는다.
async fn uploads_remote(
    axum::extract::State(state): axum::extract::State<AppState>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
    axum::extract::Path(rel): axum::extract::Path<String>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if let Some(url) = state.files.public_url(&rel) {
        return axum::response::Redirect::temporary(&url).into_response();
    }
    match state.files.read(&rel).await {
        Ok(bytes) => (
            [(axum::http::header::CONTENT_TYPE, media::content_type_for(&rel))],
            bytes,
        )
            .into_response(),
        // 없는 파일은 로컬과 **같은 안내**로 떨어진다(삭제된 이미지 플레이스홀더 / 그 외 404).
        Err(_) => uploads_placeholder(uri, headers).await,
    }
}

/// 업로드 응답에 `Content-Disposition` 을 부여한다 (D-142).
///
/// 인라인이어야 하는 미디어(이미지·동영상·오디오)만 `inline`, 나머지는 **`attachment`** —
/// 브라우저가 우리 출처의 문서로 렌더하지 못하게 한다. 업로드 차단(1차)과 두 겹이다.
async fn uploads_disposition(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = request.uri().path().to_ascii_lowercase();
    let inline = [
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".avif", ".ico",
        ".mp4", ".webm", ".ogg", ".mp3", ".wav", ".m4a", ".pdf",
    ]
    .iter()
    .any(|ext| path.ends_with(ext));
    let mut res = next.run(request).await;
    // 이미 지정한 응답(플레이스홀더 등)은 존중한다
    if !res.headers().contains_key(axum::http::header::CONTENT_DISPOSITION) {
        let v = if inline {
            axum::http::HeaderValue::from_static("inline")
        } else {
            axum::http::HeaderValue::from_static("attachment")
        };
        res.headers_mut().insert(axum::http::header::CONTENT_DISPOSITION, v);
    }
    res
}

/// 정적 자산에 `Cache-Control` 을 붙인다 (D-165).
///
/// CSS/JS 는 `?v={asset_version}`(프로세스 기동 시각, D-051)으로 캐시버스팅되므로,
/// 내용이 바뀌면 URL 이 바뀐다 → 길게 캐시해도 낡은 자산을 보지 않는다.
/// 성공 응답에만 붙인다 — 404/5xx 를 캐시시키면 배포 직후 오류가 오래 남는다.
async fn static_cache_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut res = next.run(request).await;
    if res.status().is_success() {
        res.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("public, max-age=31536000"),
        );
    }
    res
}

/// `/uploads`의 ServeDir가 파일을 못 찾았을 때의 폴백 (D-069).
/// 이미지 확장자 요청이면 '삭제된 이미지입니다' 플레이스홀더 SVG를 200으로,
/// 그 외(첨부 등)는 평범한 404를 돌려준다. 본문에 박힌 이미지 URL을 고치지 않고도
/// 관리자가 지운 에디터 이미지가 엑박 대신 안내 박스로 보이게 한다.
async fn uploads_placeholder(
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    // 삭제된 이미지가 있는 글은 **모든 방문자**가 본다 — 안내 문구를 표시 언어로 (D-138).
    // 정적 경로라 세션이 없으므로 Accept-Language 를 본다.
    let lang = i18n::lang_from_headers(&headers, i18n::DEFAULT_LANG);
    let path = uri.path().to_ascii_lowercase();
    let is_image = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".svg", ".avif"]
        .iter()
        .any(|ext| path.ends_with(ext));
    if !is_image {
        return (axum::http::StatusCode::NOT_FOUND, i18n::translate(&lang, "err.not_found")).into_response();
    }
    // XML 이스케이프 — 카탈로그 문구는 평문이지만 번역이 추가될 때를 대비한 방어
    let msg = i18n::translate(&lang, "err.image_deleted")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180" viewBox="0 0 320 180">
<rect width="320" height="180" fill="#f1f3f5" stroke="#ced4da" stroke-width="1"/>
<text x="160" y="90" fill="#868e96" font-size="16" text-anchor="middle" dominant-baseline="middle" font-family="-apple-system,sans-serif">🚫 {msg}</text>
</svg>"##);
    (
        [
            (axum::http::header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        svg,
    )
        .into_response()
}

/// 뼈대가 제공하는 전체 라우트 — 각 핸들러 모듈의 `routes()`를 merge한다 (라우트 분산).
/// 라우트 정의는 핸들러와 같은 파일에 있어 응집도가 높고, 파생 사이트가 참조하기도 쉽다.
/// 경로가 겹치면 axum이 기동/테스트 시 패닉하므로 중복은 즉시 드러난다.
fn core_router() -> Router<AppState> {
    // 선택 도메인(D-163)은 체이닝 중간에 `#[cfg]` 를 붙일 수 없어 뒤에서 조건부로 얹는다.
    // 켜진 것만 마운트되므로, 꺼진 도메인은 **라우트 자체가 존재하지 않는다**
    // (404 를 내는 게 아니라 없다 — 관리자 화면·공격 표면도 함께 사라진다).
    let r = Router::new()
        .route("/", get(handlers::home::index))
        // LB 헬스체크 (D-025) — ip_guard에서 차단 검사 없이 통과
        .route("/health", get(handlers::health))
        .route("/metrics", get(handlers::metrics))
        .merge(handlers::setup::routes())
        .merge(handlers::user::routes())
        .merge(handlers::message::routes())
        .merge(handlers::post::routes())
        .merge(handlers::comment::routes())
        .merge(handlers::page::routes())
        .merge(handlers::search::routes())
        .merge(handlers::faq::routes())
        .merge(handlers::inquiry::routes())
        .merge(handlers::feed::routes())
        .merge(handlers::poll::routes())
        .merge(handlers::upload::routes())
        .merge(handlers::notification::routes())
        .merge(handlers::social::routes())
        .merge(handlers::ai::routes())
        .merge(handlers::appearance::routes())
        .merge(handlers::files::routes())
        .merge(handlers::admin::routes())
        // 외부 연동 API의 웹 화면(개발자 콘솔·관리자 오버사이트·OAuth 동의) — D-057
        .merge(handlers::api::web_routes());

    #[cfg(feature = "wiki")]
    let r = r.merge(handlers::wiki::routes());
    #[cfg(feature = "studio")]
    let r = r.merge(handlers::books::routes()).merge(handlers::studio::routes());
    #[cfg(feature = "reserve")]
    let r = r.merge(handlers::reserve::routes());
    #[cfg(feature = "shop")]
    let r = r.merge(handlers::shop::routes()).merge(handlers::pay::routes());
    #[cfg(feature = "chat")]
    let r = r.merge(handlers::admin::chat_routes()).merge(handlers::chat_invite::routes());
    r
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
