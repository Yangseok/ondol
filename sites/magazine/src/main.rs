//! Ondol 파생 포트폴리오 — 매거진(다저자 편집형 그리드) 스타터 (D-111).
//! blog 와 게시판 인프라는 공유하되 마스트헤드 + 커버 스토리 + 카드 그리드로 디자인이 다르다.
//! 트랙 A: `themes/magazine` / 트랙 B: `fronts/magazine`. 코어 무수정.
//! 시드 골격(그룹·게시판·글·테마)은 코어 `demo` 툴킷이다(D-286) — 여기는 **데이터**만 든다.

use ondol_core::demo::{self, BoardSpec, PostSeed};
use ondol_core::sea_orm::DatabaseConnection;
use ondol_core::{anyhow, SiteHooks};

const DEMO_CLIENT_ID: &str = "magazine-headless";
const DEMO_CLIENT_SECRET: &str = "magazine-headless-demo-secret";

/// 시드 기사의 표지 사진 (D-116) — 제목 기준 멱등(사진 도입 전 시드된 기존 DB에도 적용).
const COVERS: &[(&str, &str)] = &[
    ("러스트로 CMS를 짓는다는 것", "/themes/magazine/assets/photos/1.webp"),
    ("디자인 토큰, 조직의 언어가 되다", "/themes/magazine/assets/photos/2.webp"),
    ("인터뷰: 뼈대를 만드는 사람들", "/themes/magazine/assets/photos/3.webp"),
];

struct MagazineSite;

impl SiteHooks for MagazineSite {
    fn name(&self) -> &'static str {
        "Magazine"
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_magazine(db).await?;
        demo::backfill_covers(db, COVERS).await?;
        // 헤드리스 프런트용 고정 OAuth 클라이언트 (D-142) — 시크릿은 `HEADLESS_DEMO_SECRET` 로 재정의.
        demo::seed_headless_api_client(
            db,
            DEMO_CLIENT_ID,
            DEMO_CLIENT_SECRET,
            "Magazine Headless Front",
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)",
            "board:read search:read",
        )
        .await
    }
}

async fn seed_magazine(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group = demo::ensure_group(db, "매거진", 3).await?;
    let board = demo::ensure_board(
        db,
        group,
        &BoardSpec {
            slug: "feature",
            name: "피처",
            description: "테크·컬처·인터뷰를 다루는 편집 매거진.",
            categories: "테크|컬처|인터뷰",
            write_level: 2,
        },
    )
    .await?;

    if demo::board_is_empty(db, board).await? {
        let admin = demo::admin_id(db).await?;
        // (제목, 요약, 본문, 카테고리, 조회) — 첫 글이 커버 스토리로 크게 노출된다.
        let posts: Vec<PostSeed> = [
            (
                "러스트로 CMS를 짓는다는 것",
                "하나의 뼈대에서 열 가지 서비스를 파생시키는 실험. 타입 시스템이 만든 대담한 리팩터링의 기록.",
                "빠르게 만드는 것과 오래 가는 것 사이에서, 우리는 후자를 택했다. 그리고 그 선택이 어떻게 매일의 개발을 바꾸는지 지켜보았다.",
                "테크",
                2140,
            ),
            (
                "디자인 토큰, 조직의 언어가 되다",
                "색 하나를 바꾸면 스무 개의 화면이 함께 숨 쉰다.",
                "토큰은 단순한 변수가 아니라 팀이 공유하는 어휘다.",
                "컬처",
                1320,
            ),
            (
                "인터뷰: 뼈대를 만드는 사람들",
                "재사용 가능한 기반을 설계하는 일의 즐거움과 부담에 대하여.",
                "\"모두를 위한 기본값을 정하는 건 늘 어렵죠.\"",
                "인터뷰",
                980,
            ),
            (
                "헤드리스와 서버 렌더, 그 사이의 균형",
                "두 렌더링을 한 백엔드로 함께 내는 아키텍처의 실제.",
                "정답은 없다. 다만 트레이드오프를 아는 팀이 더 나은 선택을 한다.",
                "테크",
                760,
            ),
            (
                "느리게 읽는 웹을 위하여",
                "타이포그래피가 콘텐츠에 돌려주는 존엄에 대하여.",
                "여백은 낭비가 아니라 배려다.",
                "컬처",
                540,
            ),
        ]
        .into_iter()
        .map(|(title, summary, content, category, hit)| {
            PostSeed::new(title, content, category).summary(summary).hit(hit).author(admin)
        })
        .collect();
        demo::insert_posts(db, board, &posts).await?;
    }

    // 첫 시드에서만 트랙 A 테마를 magazine 으로 활성(관리자가 이후 변경 가능).
    demo::activate_theme_once(db, "magazine", "seeded_magazine").await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(MagazineSite).await
}
