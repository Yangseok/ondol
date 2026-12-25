//! Ondol 코어 (D-026/D-031): 여러 파생 사이트가 공유하는 뼈대 라이브러리.
//! 파생 사이트(bin 크레이트)는 `SiteHooks`를 구현해 `run()`에 넘기는 것으로 시작한다.
//! 확장 방법은 docs/DERIVED-SITES.md 참고.
//!
//! 이 파일은 **컴포지션 루트**다 (D-249) — 의존성을 담는 [`AppState`], 사이트 확장점
//! [`SiteHooks`], 그리고 모듈 선언·재수출만 둔다. 조립의 각 국면은 갈라져 있다:
//!
//! | 모듈 | 맡는 일 |
//! |---|---|
//! | [`startup`] | 프로세스 기동 — `run()`, 로깅, 백그라운드 워커 스폰(워커는 전부 여기 소유) |
//! | [`app`] | 라우터·미들웨어 조립 — `build_app()`. 워커를 띄우지 않아 테스트가 그대로 쓴다 |
//! | [`templating`] | 코어 템플릿 + 사이트 오버레이 + 테마 병합, 핫스왑 |
//!
//! 기존 경로(`ondol_core::run`·`build_app`·`build_tera` …)는 여기서 재수출하므로 그대로 쓴다.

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
/// 도메인 이벤트 버스 (D-258) — `emit_event()`. `handlers/api/webhooks.rs`에서 승격했다 —
/// 웹훅은 소비자 중 하나일 뿐인데 그 파일 안에 사는 건 이미 어색했고, SNS 자동화 규칙이
/// 두 번째 소비자가 되는 시점이 D-030의 "두 번째 소비자가 경계를 증명한 뒤 추출" 원칙에
/// 정확히 들어맞았다(`docs/SOCIAL-PUBLISHING.md` §10-1).
pub(crate) mod events;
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
pub mod app;
pub use app::build_app;
pub mod startup;
pub use startup::{init_logging, run};
/// SNS 마케팅 발행 (D-253) — 채널 어댑터 + 전송 워커.
/// 이름이 `social` 이 아닌 이유: `handlers::social` 이 이미 **소셜 로그인**(D-087)이다.
/// 한 코드베이스에서 `social` 이 두 가지를 뜻하면 읽는 사람이 매번 확인해야 한다.
pub mod socialpub;
pub mod storage;
#[cfg(feature = "studio")]
pub mod studio;
pub mod templating;
pub use templating::{build_tera, reload_tera, try_build_tera};

use std::future::Future;
use std::sync::Arc;

use axum::Router;
use sea_orm::DatabaseConnection;
use sqlx::PgPool;
use tera::Tera;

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

    /// 스튜디오 절 유스케이스 조립 (D-263) — `state.sections().edit(..)` 처럼 부른다.
    #[cfg(feature = "studio")]
    pub fn sections(
        &self,
    ) -> application::studio_section::SectionService<
        infrastructure::studio_repository::SqlxSectionRepository,
    > {
        application::studio_section::SectionService::new(
            infrastructure::studio_repository::SqlxSectionRepository::new(self.pool.clone()),
        )
    }

    /// 스튜디오 초안(자동 저장) 유스케이스 조립 (D-314).
    #[cfg(feature = "studio")]
    pub fn drafts(
        &self,
    ) -> application::studio_draft::DraftService<
        infrastructure::studio_repository::SqlxSectionRepository,
    > {
        application::studio_draft::DraftService::new(
            infrastructure::studio_repository::SqlxSectionRepository::new(self.pool.clone()),
        )
    }

    /// SNS 마케팅 발행 유스케이스 조립 (D-263) — `state.social().create(..)` 처럼 부른다.
    pub fn social(
        &self,
    ) -> application::social_publish::SocialService<
        infrastructure::social_repository::SqlxSocialRepository,
    > {
        application::social_publish::SocialService::new(
            infrastructure::social_repository::SqlxSocialRepository::new(self.pool.clone()),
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

    /// 1분 주기 사이트 전용 작업 (D-329). 여러 인스턴스가 **동시에** 돌리지는 않지만, 인스턴스가 여럿이면
    /// 1분에 여러 번 불릴 수 있다 — 두 번 돌아도 결과가 같게 쓸 것. 실패하거나 패닉해도, 40초 안에
    /// 끝나지 않아 멈춰도(D-330) 다음 분에 다시 부른다. 받은 상태의 `pool`·`db` 는 훅만 쓰는 작은 풀이고
    /// 문장 하나는 30초, 잠금 기다림은 10초에서 서버가 끊는다(D-331). 도는 동안 앱의 커넥션 하나를 잠금에 쓰므로
    /// **짧은 DB 작업만** 넣는다 — 모델 호출이나 외부 전송은 넣지 않는다.
    fn minutely(&self, _state: &AppState) -> impl Future<Output = anyhow::Result<()>> + Send {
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




