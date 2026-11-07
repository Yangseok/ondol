//! Ondol 파생 포트폴리오 — 커뮤니티(디시인사이드형 갤러리) 스타터 (D-111).
//!
//! 한 백엔드가 두 얼굴을 낸다:
//! - 트랙 A(서버 렌더): `themes/community` Tera 테마 + `.env` `ACTIVE_THEME=community`
//! - 트랙 B(헤드리스): 같은 백엔드의 `/api/*`를 `fronts/community`(Next.js)가 소비
//!
//! 코어(`crates/ondol-core`)는 수정하지 않는다 — SiteHooks로만 확장(D-031).
//! 여기서는 갤러리형 게시판·데모 글을 **멱등**하게 시드한다(코어 db::init 직후 실행).
//! 시드 골격(그룹·게시판·회원·글·댓글·테마)과 회원 프로필 JSON 은 코어 `demo` 툴킷이다(D-286) —
//! 여기는 **데이터**만 든다.

use ondol_core::axum::routing::get;
use ondol_core::axum::Router;
use ondol_core::demo::{self, BoardSpec, PostSeed};
use ondol_core::sea_orm::DatabaseConnection;
use ondol_core::{anyhow, AppState, SiteHooks};

/// 트랙 B(헤드리스, fronts/community)가 코어 `/api/v1/*`(Bearer 필수)를 읽기 위한
/// **고정 데모 OAuth 클라이언트** (D-111, 사용자 결정 C). 값이 고정이라 DB를 지워도
/// init_db 가 매 기동 시 존재 검사 후 재생성 → 프런트의 .env 자격이 계속 유효하다.
/// 데모/포트폴리오 전용 자격이며, 실제 서비스로 승격 시 교체한다.
const DEMO_CLIENT_ID: &str = "community-headless";
const DEMO_CLIENT_SECRET: &str = "community-headless-demo-secret";

struct CommunitySite;

impl SiteHooks for CommunitySite {
    fn name(&self) -> &'static str {
        "Community"
    }

    /// 커뮤니티 라우트 (D-132) — 회원 프로필(작성자별 글 목록). geo.json 패턴.
    fn routes(&self) -> Router<AppState> {
        Router::new().route("/profile.json", get(demo::member_profile_json))
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_gallery(db).await?;
        // 헤드리스 프런트용 고정 OAuth 클라이언트 (D-142) — 시크릿은 `HEADLESS_DEMO_SECRET` 로 재정의.
        demo::seed_headless_api_client(
            db,
            DEMO_CLIENT_ID,
            DEMO_CLIENT_SECRET,
            "Community Headless Front",
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)",
            "board:read search:read",
        )
        .await
    }
}

/// 갤러리 그룹 + 게시판 + 데모 글을 한 번만 시드한다.
/// 각 단계가 개별 가드(존재 검사)를 가져 부분 실패 후 재기동에도 중복이 쌓이지 않는다(D-005 정신).
async fn seed_gallery(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group = demo::ensure_group(db, "갤러리", 3).await?;

    // 갤러리 게시판들 (slug로 멱등). 커뮤니티라 쓰기/읽기 레벨을 낮게(개방).
    // 코어 시드(notice/free/qna)와 겹치지 않는 slug.
    let design = demo::ensure_board(
        db,
        group,
        &BoardSpec {
            slug: "gd",
            name: "디자인 갤러리",
            description: "작업물·레퍼런스·질문을 나누는 디자인 갤러리입니다.",
            categories: "자랑|정보|질문",
            write_level: 1,
        },
    )
    .await?;
    demo::ensure_board(
        db,
        group,
        &BoardSpec {
            slug: "talk",
            name: "자유 갤러리",
            description: "일상·잡담 자유롭게. 갤러리 이용 규칙을 지켜주세요.",
            categories: "잡담|일상|이슈",
            write_level: 1,
        },
    )
    .await?;

    // 데모 글 — 디자인 갤러리에 글이 하나도 없을 때만.
    if demo::board_is_empty(db, design).await? {
        let admin = demo::admin_id(db).await?;
        // 데모 회원(작성자 다양화, D-132) — 프로필 페이지가 여러 작성자를 보이도록.
        let soyeon = Some(demo::seed_member(db, "demo_soyeon", "디자이너 소연").await?);
        let minjun = Some(demo::seed_member(db, "demo_minjun", "개발자 민준").await?);

        // (제목, 본문, 카테고리, 추천, 조회, 작성자) — 추천 10↑은 갤러리에서 개념글(🔥)로 강조.
        let posts: Vec<PostSeed> = [
            ("오늘 작업물 투척한다", "이번에 만든 랜딩 페이지 시안입니다. 피드백 환영 🙏", "자랑", 58, 1204, soyeon),
            ("이 폰트 조합 어떰..?", "제목은 산세리프, 본문은 세리프로 갔는데 너무 튀나요?", "질문", 34, 892, soyeon),
            (
                "헤드리스 vs 서버렌더 뭐가 맞음",
                "SEO 중요하면 서버렌더, 앱처럼 굴릴 거면 헤드리스라는데 갤러리 여러분 생각은?",
                "정보",
                6,
                341,
                minjun,
            ),
            ("방금 만든 배너 짤 투척.jpg", "요청받은 이벤트 배너. 색 대비 이 정도면 접근성 통과하려나?", "자랑", 12, 455, admin),
        ]
        .into_iter()
        .map(|(title, content, category, likes, hit, author)| {
            PostSeed::new(title, content, category).likes(likes).hit(hit).author(author)
        })
        .collect();
        let ids = demo::insert_posts(db, design, &posts).await?;

        // 데모 댓글 (D-120) — 헤드리스 상세(fronts/community)의 댓글 섹션 시연용.
        // 첫 시드에서만(posts 시드와 동일 가드) admin 작성으로 멱등 삽입.
        if let (Some(uid), Some(&pid)) = (admin, ids.first()) {
            demo::insert_comments(
                db,
                pid,
                uid,
                &[
                    "시안 깔끔하네요! 여백을 조금만 더 주면 완벽할 듯요.",
                    "헤드리스라 반응이 빠르네요 👍 댓글도 잘 붙습니다.",
                ],
            )
            .await?;
        }
    }

    // 첫 시드에서만: 트랙 A 테마를 커뮤니티로 활성화(site_settings.key='theme').
    // 관리자가 이후 /admin/appearance 에서 바꿀 수 있으므로 플래그가 있으면 건드리지 않는다.
    demo::activate_theme_once(db, "community", "seeded_community").await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(CommunitySite).await
}
