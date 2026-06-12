//! rBoard 레퍼런스 사이트 (D-031): 코어를 아무 확장 없이 그대로 실행한다.
//! 파생 사이트는 이 크레이트를 본보기로 SiteHooks를 구현하는 것으로 시작한다.
//! 단계별 절차는 docs/DERIVED-SITES.md 참고.
//!
//! 의존성은 반드시 `rboard_core::axum` 처럼 코어가 재노출한 것을 쓴다 —
//! 사이트가 자체로 axum 을 추가하면 버전이 갈려 타입이 안 맞을 수 있다.
//!
//! 확장 예시 — 필요한 훅만 골라 재정의한다:
//! ```ignore
//! use rboard_core::axum::{routing::get, Router};
//! use rboard_core::sea_orm::{self, ConnectionTrait};
//! use rboard_core::{anyhow, AppState, SiteHooks};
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
//! // main 에서: rboard_core::run(MySite).await
//! ```
//! 템플릿은 .env `SITE_TEMPLATE_DIR` 로 오버라이드한다 — 바꾸고 싶은 파일만
//! 같은 상대 경로로 두면 코어 템플릿을 덮어쓴다.

#[rboard_core::tokio::main]
async fn main() -> rboard_core::anyhow::Result<()> {
    rboard_core::run(rboard_core::DefaultSite).await
}
