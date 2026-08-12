//! Ondol 레퍼런스 사이트 (D-031) — **기능을 전부 켠 종합 데모 사이트**다 (D-238).
//!
//! 예전에는 `run(DefaultSite)` 한 줄, 즉 코어를 아무 확장 없이 그대로 띄우는 크레이트였다.
//! 지금은 파생 사이트가 실제로 하는 일 세 가지를 전부 보여 준다:
//! 게시판 추가(`init_db`), 데모 콘텐츠 적재(`demo::seed_all`), 사이트 전용 라우트(`/about`).
//!
//! # 파생을 시작한다면
//!
//! 이 크레이트를 복사한 뒤 **`demo::seed_all` 호출 한 줄을 지운다.** 그러면 빈 사이트가 된다.
//! `content/` 폴더와 `src/demo/` 도 함께 지우면 바이너리에서 사진 3MB 가 빠진다.
//! 단계별 절차는 docs/DERIVED-SITES.md 참고.
//!
//! 의존성은 반드시 `ondol_core::axum` 처럼 코어가 재노출한 것을 쓴다 —
//! 사이트가 자체로 axum 을 추가하면 버전이 갈려 타입이 안 맞을 수 있다.
//!
//! 확장 예시 — 필요한 훅만 골라 재정의한다:
//! ```ignore
//! use ondol_core::axum::{routing::get, Router};
//! use ondol_core::sea_orm::{self, ConnectionTrait};
//! use ondol_core::{anyhow, AppState, SiteHooks};
//!
//! struct MySite;
//!
//! impl SiteHooks for MySite {
//!     fn name(&self) -> &'static str { "내 서비스" }
//!
//!     // 사이트 전용 라우트 (코어와 겹치지 않는 새 경로만 — 겹치면 기동 시 패닉)
//!     fn routes(&self) -> Router<AppState> {
//!         Router::new().route("/shop", get(shop_home))
//!     }
//!
//!     // 사이트 전용 테이블 — 코어 스키마는 건드리지 말고 별도 테이블로 (멱등하게)
//!     async fn init_db(&self, db: &sea_orm::DatabaseConnection) -> anyhow::Result<()> {
//!         db.execute_unprepared("CREATE TABLE IF NOT EXISTS shop_products (...)").await?;
//!         Ok(())
//!     }
//!
//!     // 1시간 주기 사이트 작업 (다중 인스턴스에서도 1개만 실행됨)
//!     async fn hourly(&self, state: &AppState) -> anyhow::Result<()> { Ok(()) }
//! }
//!
//! async fn shop_home() -> &'static str { "shop" }
//!
//! // main 에서: ondol_core::run(MySite).await
//! ```
//! 템플릿은 .env `SITE_TEMPLATE_DIR` 로 오버라이드한다 — 바꾸고 싶은 파일만
//! 같은 상대 경로로 두면 코어 템플릿을 덮어쓴다.

use ondol_core::axum::routing::get;
use ondol_core::axum::Router;
use ondol_core::sea_orm::DatabaseConnection;
use ondol_core::{anyhow, AppState, SiteHooks};

mod about;
mod demo;

struct MainSite;

impl SiteHooks for MainSite {
    fn name(&self) -> &'static str {
        "Ondol"
    }

    /// 파생 10종 소개 (D-238) — 홈에서 분리한 쇼케이스다. 코어가 아니라 여기 있는 이유는
    /// 이 페이지의 내용이 **이 저장소의 포트폴리오**이지 뼈대의 기능이 아니기 때문이다.
    fn routes(&self) -> Router<AppState> {
        Router::new().route("/about", get(about::page))
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        demo::seed_all(db).await // ← 파생을 시작하면 이 줄을 지운다
    }
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(MainSite).await
}
