//! Ondol 파생 포트폴리오 — 포럼(Discourse형 모던 스레드/Q&A) 스타터 (D-111).
//!
//! community(디시형 갤러리)와 같은 뼈대·같은 패턴이지만 UX·디자인이 다르다:
//! - 트랙 A(서버 렌더): `themes/forum` 테마 + `.env` `ACTIVE_THEME` 시드
//! - 트랙 B(헤드리스): `fronts/forum`(Next.js)가 `/api/*`를 소비(고정 데모 OAuth 클라이언트)
//!
//! 코어 무수정 — SiteHooks 로만 확장(D-031). 포럼형 게시판·스레드를 멱등 시드한다.
//! 시드 골격(그룹·게시판·회원·글·댓글·테마)과 회원 프로필 JSON 은 코어 `demo` 툴킷이다(D-286) —
//! 여기는 **데이터**만 든다.

use ondol_core::axum::routing::get;
use ondol_core::axum::Router;
use ondol_core::demo::{self, BoardSpec, PostSeed};
use ondol_core::sea_orm::DatabaseConnection;
use ondol_core::{anyhow, AppState, SiteHooks};

/// 트랙 B(헤드리스)용 고정 데모 OAuth 클라이언트 (D-111, 결정 C).
/// DB를 지워도 init_db 가 매 기동 시 재생성 → 프런트 .env 자격이 계속 유효.
const DEMO_CLIENT_ID: &str = "forum-headless";
const DEMO_CLIENT_SECRET: &str = "forum-headless-demo-secret";

struct ForumSite;

impl SiteHooks for ForumSite {
    fn name(&self) -> &'static str {
        "Forum"
    }

    /// 포럼 라우트 (D-132) — 회원 프로필(작성자별 글 목록). geo.json 패턴.
    fn routes(&self) -> Router<AppState> {
        Router::new().route("/profile.json", get(demo::member_profile_json))
    }

    async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        seed_forum(db).await?;
        // 헤드리스 프런트용 고정 OAuth 클라이언트 (D-142) — 시크릿은 `HEADLESS_DEMO_SECRET` 로 재정의.
        demo::seed_headless_api_client(
            db,
            DEMO_CLIENT_ID,
            DEMO_CLIENT_SECRET,
            "Forum Headless Front",
            "포트폴리오 헤드리스 데모 클라이언트 (D-111)",
            "board:read search:read",
        )
        .await
    }
}

/// 포럼 그룹 + 게시판 + 데모 스레드를 멱등 시드한다(존재검사 가드).
async fn seed_forum(db: &DatabaseConnection) -> anyhow::Result<()> {
    let group = demo::ensure_group(db, "포럼", 3).await?;

    // 포럼 게시판 (slug 로 멱등). 코어 시드(notice/free/qna)와 겹치지 않는 slug.
    let ask = demo::ensure_board(
        db,
        group,
        &BoardSpec {
            slug: "ask",
            name: "질문·답변",
            description: "막히는 문제를 올리고 서로 답하는 Q&A 포럼입니다. 해결되면 답변을 채택하세요.",
            categories: "질문|답변|해결됨",
            write_level: 1,
        },
    )
    .await?;
    demo::ensure_board(
        db,
        group,
        &BoardSpec {
            slug: "dev",
            name: "개발 토론",
            description: "아키텍처·도구·경험을 나누는 토론 포럼입니다.",
            categories: "토론|공유|공지",
            write_level: 1,
        },
    )
    .await?;

    // 데모 스레드 — 질문·답변 게시판에 글이 없을 때만.
    if demo::board_is_empty(db, ask).await? {
        let admin = demo::admin_id(db).await?;
        // 데모 회원(작성자 다양화, D-132)
        let jiwoo = Some(demo::seed_member(db, "demo_jiwoo", "백엔드 지우").await?);
        let hana = Some(demo::seed_member(db, "demo_hana", "데브옵스 하나").await?);

        // (제목, 본문, 카테고리, 추천, 조회, 작성자) — 카테고리 '해결됨' 은 채택된 질문.
        let posts: Vec<PostSeed> = [
            (
                "SeaORM과 sqlx를 언제 각각 써야 하나요?",
                "단순 CRUD는 SeaORM, 조인/집계는 sqlx라는데 경계가 애매합니다. 실무 기준이 궁금해요.",
                "해결됨",
                24,
                892,
                jiwoo,
            ),
            (
                "Axum에서 미들웨어 순서 때문에 세션이 안 잡힙니다",
                "SessionManagerLayer를 라우터 뒤에 붙였더니 세션이 비어요. 순서 문제일까요?",
                "질문",
                8,
                341,
                jiwoo,
            ),
            (
                "배포 파이프라인(GitHub Actions→GHCR) 후기 공유합니다",
                "무중단 재시작까지 붙였더니 배포가 편해졌네요. 설정 요약 공유합니다.",
                "답변",
                15,
                455,
                hana,
            ),
            (
                "PostgreSQL 전문검색, pg_trgm이면 충분할까요?",
                "한국어 검색 품질이 걱정입니다. GIN 인덱스로 어디까지 커버되나요?",
                "질문",
                6,
                203,
                admin,
            ),
        ]
        .into_iter()
        .map(|(title, content, category, likes, hit, author)| {
            PostSeed::new(title, content, category).likes(likes).hit(hit).author(author)
        })
        .collect();
        let ids = demo::insert_posts(db, ask, &posts).await?;

        // 데모 답변(댓글) (D-120) — 헤드리스 상세(fronts/forum)의 답변 섹션 시연용.
        // 첫 질문(해결됨)에 채택 맥락의 답변을 admin 작성으로 멱등 삽입.
        if let (Some(uid), Some(&pid)) = (admin, ids.first()) {
            demo::insert_comments(
                db,
                pid,
                uid,
                &[
                    "단순 CRUD는 SeaORM, 조인/집계/검색은 sqlx로 가르면 실무에서 잘 맞습니다. 경계가 애매하면 sqlx가 안전해요.",
                    "정리 감사합니다. 이 기준으로 팀 컨벤션 잡았습니다 🙏",
                ],
            )
            .await?;
        }
    }

    // 첫 시드에서만 트랙 A 테마를 forum 으로 활성(관리자가 이후 변경 가능).
    demo::activate_theme_once(db, "forum", "seeded_forum").await?;
    Ok(())
}

#[ondol_core::tokio::main]
async fn main() -> ondol_core::anyhow::Result<()> {
    ondol_core::run(ForumSite).await
}
