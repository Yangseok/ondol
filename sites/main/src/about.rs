//! `/about` — 이 뼈대로 만든 파생 사이트 소개 (D-238).
//!
//! 홈에서 분리한 쇼케이스다. 홈은 "실제로 도는 사이트"의 첫 화면이어야 하고(D2),
//! "이 뼈대로 뭘 만들 수 있나"는 다른 질문이라 페이지를 나눴다.
//!
//! **내용의 정본은 `docs/DERIVED-CATALOG.md` §4 표다.** 여기 값은 그 표를 옮겨 적은 것이므로,
//! 표가 바뀌면 여기도 함께 고친다.
//!
//! 카드 문구를 i18n 카탈로그로 빼지 않은 이유: 이것은 **사람이 쓴 콘텐츠**이지 화면의
//! 이름표가 아니다(04-seed-data.md §3 의 구분과 같다). 페이지 껍데기는 전부 키를 쓴다.

use ondol_core::axum::extract::State;
use ondol_core::axum::response::Html;
use ondol_core::handlers::{page_context, render};
use ondol_core::serde::Serialize;
use ondol_core::tower_sessions::Session;
use ondol_core::{auth, AppState};

#[derive(Serialize)]
#[serde(crate = "ondol_core::serde")]
struct SiteCard {
    id: &'static str,
    icon: &'static str,
    kind: &'static str,
    summary: &'static str,
    features: &'static str,
    bench: &'static str,
    port: u16,
}

/// docs/DERIVED-CATALOG.md §4 (재사용 기능 · 벤치마크 · 디자인 방향) + §5 (포트).
const SITES: &[SiteCard] = &[
    SiteCard {
        id: "community",
        icon: "🗣",
        kind: "커뮤니티(갤러리)",
        summary: "번호·조회·추천이 한 줄에 들어가는 고밀도 리스트. 익명과 닉네임이 섞인다.",
        features: "게시판 · 프로필 · 포인트 · 알림 · 조회/추천",
        bench: "디시인사이드 · 에펨코리아 · 아카라이브",
        port: 3001,
    },
    SiteCard {
        id: "forum",
        icon: "💬",
        kind: "포럼(토론·Q&A)",
        summary: "스레드 목록과 밀도 높은 토론 뷰. 답변 채택이 있다.",
        features: "게시판 · 대댓글 · 검색 · 채택",
        bench: "Discourse · Stack Overflow · 클리앙",
        port: 3002,
    },
    SiteCard {
        id: "blog",
        icon: "✍",
        kind: "블로그",
        summary: "단일 저자, 타이포와 가독성이 전부인 화면. 요약(TL;DR)과 SEO 를 얹었다.",
        features: "블로그 인프라 · 요약 · SEO",
        bench: "Ghost · Medium · velog",
        port: 3003,
    },
    SiteCard {
        id: "magazine",
        icon: "📰",
        kind: "매거진",
        summary: "다저자 편집형. 마스트헤드 · 커버 스토리 · 카드 그리드.",
        features: "게시판 · 카테고리 · 피처드 · SEO",
        bench: "NYT · The Verge · Vox",
        port: 3004,
    },
    SiteCard {
        id: "wiki",
        icon: "📚",
        kind: "위키 · 지식베이스",
        summary: "좌측 문서 트리와 우측 목차. 문서 잠금과 편집 승인이 있다.",
        features: "위키(잠금·승인·문서트리) · 검색",
        bench: "Notion · Nextra · Wikipedia",
        port: 3005,
    },
    SiteCard {
        id: "shop",
        icon: "🛍",
        kind: "쇼핑몰",
        summary: "대형 히어로 + 상품 그리드 + 빠른 결제. PG 는 추상화돼 있어 갈아끼운다.",
        features: "옵션 · 배송 · 운송장 · 후기 · 장바구니 · PG",
        bench: "Shopify · Apple · 쿠팡",
        port: 3006,
    },
    SiteCard {
        id: "jobs",
        icon: "💼",
        kind: "구인구직",
        summary: "직무·지역·경력 필터와 공고 카드(로고·태그·연봉). 기업/구직 역할이 갈린다.",
        features: "공고 · 역할 · 이력서 업로드 · 알림 · 결제",
        bench: "잡코리아 · 사람인 · 원티드 · 링크드인",
        port: 3007,
    },
    SiteCard {
        id: "realestate",
        icon: "🏠",
        kind: "부동산",
        summary: "가격 핀 지도와 매물 카드(거래유형·가격·면적/층). 면적 밴드 필터가 있다.",
        features: "매물 · 중개사 · 사진 업로드 · 구조화 검색",
        bench: "직방 · 다방 · 네이버부동산 · Zillow",
        port: 3008,
    },
    SiteCard {
        id: "studio",
        icon: "📖",
        kind: "AI 집필 · 출판",
        summary: "목차부터 집필·퇴고·발행까지. 리더는 세리프와 진행바로 몰입을 만든다.",
        features: "장편 저작 스튜디오 · 책 리더 · 숏폼",
        bench: "Substack · Wattpad · 리디북스",
        port: 3009,
    },
    SiteCard {
        id: "reserve",
        icon: "🎫",
        kind: "예약 · 예매",
        summary: "회차 → 좌석 배치도, 등급색과 선점. 정원형·기간형(숙박)도 같은 엔진이다.",
        features: "좌석형 · 정원형 · 기간형 · 대기열 · 결제",
        bench: "인터파크 · Ticketmaster · Booking.com",
        port: 3010,
    },
];

pub async fn page(
    State(state): State<AppState>,
    session: Session,
) -> ondol_core::error::Result<Html<String>> {
    let user = auth::current_user(&state.db, &session).await?;
    let mut ctx = page_context(&state, &session, &user).await?;
    ctx.insert("sites", &SITES);
    render(&state, "about.html", &ctx)
}
