# 파생 사이트 포트폴리오 — 유형별 × (서버 렌더 + 헤드리스) (계획)

> 상태: **계획 확정 · 구현 보류**. 결정 기록은 [DECISIONS.md D-111](DECISIONS.md).
> 근거: [DERIVED-SITES.md](DERIVED-SITES.md)(D-030/031, SiteHooks), [THEME-SYSTEM.md](THEME-SYSTEM.md)(D-066, 테마 패키지·헤드리스 API), [I18N.md](I18N.md)(D-093 다국어).
> 최종 갱신 2026-07-16.

## 1. 목표 — 포트폴리오 프로젝트

이 뼈대(Ondol) 위에 **모든 사이트 유형을 각각 두 렌더링 방식(서버 렌더 + 헤드리스)으로** 제작한다.
데모 껍데기가 아니라 **실제 운영 가능한 프로덕션 수준**이며, 각 유형은 **그 분야에서 디자인이 가장 좋고
사용자가 가장 많은 사이트를 벤치마크**해 만든다.

```
유형 10종 × 렌더링 2트랙 = 산출물 20벌 (백엔드 10 크레이트가 두 얼굴을 공유)
  트랙 A · 서버 렌더 : Ondol 크레이트 + themes/<id>/ Tera 테마 (단일 바이너리·SEO·무JS 동작)
  트랙 B · 헤드리스   : 같은 크레이트의 /api + fronts/<id>/ Next.js 앱 (모던 프런트·앱형 인터랙션)
```

**핵심**: 백엔드 크레이트 하나가 **두 얼굴을 동시에** 낸다 — `render_mode=classic`으로 Tera 사이트를 서빙하면서,
`/api/*`는 항상 열려 있어(D-066) 같은 데이터를 Next.js 프런트가 소비. 즉 유형당 **백엔드 1 + 테마 1 + 프런트 1**.

**다국어는 유형이 아니라 전 유형 공통 기능**이다(D-093). 20벌 **모두** ko·en·ja 언어 전환을 기본 탑재한다 —
별도 "글로벌" 유형을 두지 않고, 각 유형의 신규 문구를 3언어로 함께 작성/추출한다(§6 프로덕션 기준, §7).

## 2. 산출물 매트릭스 (10 유형 × 2 트랙)

| # | id | 유형 | 트랙 A(서버렌더) | 트랙 B(헤드리스) | 다국어 | 백엔드 성숙도 |
|---|----|------|:---:|:---:|:---:|---|
| 1 | `community` | 커뮤니티(갤러리) | ✅ | ✅ | ko·en·ja | 즉시 |
| 2 | `forum` | 포럼(토론/Q&A) | ✅ | ✅ | ko·en·ja | 즉시 |
| 3 | `shop` | 쇼핑몰 | ✅ | ✅ | ko·en·ja | 즉시 |
| 4 | `blog` | 블로그 | ✅ | ✅ | ko·en·ja | 즉시 |
| 5 | `magazine` | 매거진 | ✅ | ✅ | ko·en·ja | 즉시 |
| 6 | `wiki` | 위키/지식베이스 | ✅ | ✅ | ko·en·ja | 즉시 |
| 7 | `jobs` | 구인구직 | ✅ | ✅ | ko·en·ja | 즉시(역할·지원 테이블) |
| 8 | `realestate` | 부동산 | ✅ | ✅ | ko·en·ja | 즉시(지도 SDK 연동) |
| 9 | `studio` | AI 집필·출판 | ✅ | ✅ | ko·en·ja | 성숙도 확인 |
| 10 | `reserve` | 예약·예매 | ✅ | ✅ | ko·en·ja | **D-104 구현 선행** |

> `community`/`forum`, `blog`/`magazine`는 코어 게시판을 공유하지만 **UX·벤치마크가 달라 별개 유형**으로 둔다.
> `jobs`·`realestate`는 게시판·회원·검색·업로드 위에 **도메인 테이블 + 필터**를 얹은 구조 — `realestate`만 **지도 SDK**(카카오/네이버/Leaflet)가 유일한 외부 의존.
> **다국어(ko·en·ja)는 별도 유형이 아니라 8종 전부의 공통 기능**이다(D-093) — "글로벌" 유형을 따로 두지 않는다.
> `reserve`는 예약 도메인(D-104)이 아직 선행 설계 단계라 **프로덕션화 전 구현이 선행**돼야 한다(§7 블로커).

## 3. 아키텍처 — 백엔드 10 크레이트가 두 트랙을 공유

정식 파생(별도 저장소·업스트림 머지)은 실서비스 승격 절차(DERIVED-SITES.md). 포트폴리오는 **이 저장소 안에** 둔다.

```
crates/ondol-core/     코어 (수정 금지)
sites/main/            레퍼런스 (기존)
sites/<id>/            [신규] 유형별 백엔드 크레이트 — 기능 활성 + 시드 데이터            (Rust) ×10
themes/<id>/           [신규] 트랙 A: 유형별 Tera 테마 (D-066 포맷, 신규 디자인)          (Tera+CSS) ×10
fronts/<id>/           [신규] 트랙 B: 유형별 Next.js 앱 (신규 디자인)                     (TS) ×10
fronts/ui/  fronts/lib/[신규] 트랙 B 공유 디자인 시스템 / API 클라이언트·타입
```

- 백엔드 크레이트는 `members`에 넣되 `default-members` 제외 → 루트 `cargo run`은 그대로 `sites/main`,
  개별 실행은 `cargo run -p <id>`. 한 번의 `cargo build`로 10벌이 코어 변경에 회귀 검증됨.
- 트랙 A는 **D-066 테마 패키지 인프라 재사용**(zip 설치·무중단 활성). 트랙 B는 pnpm+turbo, UI/타입 공유.
- 승격 시 해당 `sites/<id>` + `themes/<id>`/`fronts/<id>`만 잘라 별도 저장소로 → DERIVED-SITES.md 절차.

**루트 `Cargo.toml`**: `members`에 `sites/community … sites/reserve` 10개 추가, `default-members`는 `sites/main` 유지.

## 4. 유형별 벤치마크 · 재사용 기능 · 디자인 방향

각 유형은 **디자인 최고 + 사용자 최다** 레퍼런스를 기준으로, 트랙 A/B가 **같은 디자인 언어**를 공유한다.

| id | 재사용(코어 기능) | 벤치마크(디자인·규모) | 디자인 방향 |
|----|-------------------|----------------------|-------------|
| `community` | 게시판·프로필·포인트·알림·익명/닉·조회/추천 | 디시인사이드 · 에펨코리아 · 아카라이브 | 갤러리형 고밀도 리스트(번호·조회·추천·개념글·짤) |
| `forum` | 게시판·대댓글·검색·채택 | Discourse · Stack Overflow · 클리앙 | 스레드 리스트 + 밀도 높은 토론 뷰 |
| `shop` | 상점(옵션/배송/운송장/후기/장바구니)·PG 추상화 | Shopify · Apple · 쿠팡 | 대형 히어로 + 상품 그리드 + 빠른 결제 |
| `blog` | 블로그 인프라·요약(TL;DR)·SEO | Ghost · Medium · velog | 단일 저자, 타이포·가독성 중심 |
| `magazine` | 게시판·카테고리·피처드·SEO | NYT · The Verge · Vox | 다저자 편집형, 그리드·비주얼 헤드라인 |
| `wiki` | 위키(잠금/승인/문서트리)·검색 | Notion · Nextra · Wikipedia | 좌측 트리 + 우측 목차 + ⌘K |
| `jobs` | 게시판(공고)·회원(기업/구직 역할)·업로드(이력서)·검색·알림·결제 | 잡코리아 · 사람인 · 원티드 · 링크드인 | 필터(직무·지역·경력) + 공고 카드(로고·태그·연봉) |
| `realestate` | 게시판(매물)·회원(중개사)·사진 업로드·검색·알림 | 직방 · 다방 · 네이버부동산 · Zillow | 지도(가격 핀) + 매물 카드(거래유형·가격·면적/층) |
| `studio` | 장편 저작 스튜디오·책 리더·숏폼 | Substack · Wattpad · 리디북스 | 서재 + 몰입 리더(세리프·진행바) |
| `reserve` | 예약·예매(D-104) | 인터파크·티켓링크·Ticketmaster·SeatGeek · 하나투어·여기어때·Booking.com | ①여행(검색폼→상품) ②숙박/기간(캘린더) ③공연·경기(회차→좌석 배치도, 등급색·선점) |

- **다국어(전 유형 공통)**: 모든 유형이 헤더에 언어 전환(ko·en·ja) 스위처를 기본 노출(D-093·D-096 자동 감지). 스위처는 공유 컴포넌트로 트랙 A/B 각각 1벌.
- 트랙 A(Tera): Tailwind CLI로 정적 CSS 빌드 → `themes/<id>/assets/`. 컴포넌트는 Tera partial.
- 트랙 B(Next.js): Tailwind + shadcn/ui(Radix). `GET /api/site` 디자인 토큰 → CSS 변수.

## 5. 공통 인프라 (동시 데모)

한 서버에서 20벌을 나란히 띄운다. 백엔드는 DB/포트, 트랙 B는 프런트 포트를 분리.

| id | 백엔드 포트 | 프런트 포트(B) | 데모 DB |
|----|:---:|:---:|---|
| main | 3000 | — | ondol |
| community/forum/blog/magazine | 3001–3004 | 3101–3104 | ondol_<id> |
| wiki/shop/jobs/realestate | 3005–3008 | 3105–3108 | ondol_<id> |
| studio/reserve | 3009–3010 | 3109–3110 | ondol_<id> |

- PostgreSQL 1인스턴스, DB만 분리(스키마 기동 시 자동 부트스트랩). 시드는 멱등(IF NOT EXISTS/ON CONFLICT).
- 백엔드: `scripts/catalog.sh <id>` (DB 생성 → `.env.<id>` → `cargo run -p <id>`). `.env`에 `ACTIVE_THEME=<id>`·CORS 오리진.
- 트랙 B 프런트: `fronts/<id>/.env`에 `CMS_BASE_URL`·`PORT`.
- 포트폴리오 랜딩: 20벌 스크린샷 + 접속 링크 + "같은 백엔드, 두 렌더링" 대비 정적 페이지.
- `realestate` 지도: 트랙 A/B 공통으로 지도 SDK(카카오/네이버 JS 또는 Leaflet+OSM) — 키는 `.env`로(D-015 이식성), 지도 없이도 리스트 폴백.

## 6. "운영 가능(프로덕션)" 기준 — 유형마다 충족

데모 껍데기가 아님을 보장하는 공통 체크리스트:

- **실데이터**: 각 유형에 맞는 실질 시드(게시판·상품·문서·책·예약 슬롯)와 관리자로 CRUD 가능.
- **핵심 플로우 완결**: 회원가입·로그인(소셜 포함, D-087)·글/주문/예약 등 유형별 주 시나리오가 끝까지 동작.
- **결제**(shop/reserve/studio 유료): PG 추상화(D-092) 테스트 게이트웨이로 실제 결제 플로우 검증.
- **i18n(전 유형 공통)**: 8종 모두 ko·en·ja 문구 파리티(D-093) + 헤더 언어 스위처 기본 노출 + 첫 방문 자동 감지(D-096). 신규 문구는 3언어로 함께 작성/추출.
- **SEO/공유**: 메타·OG·구조화 데이터·sitemap(D-041/042), 트랙 B는 ISR + 발행 웹훅 revalidate.
- **보안/운영**: WAF(D-040)·캡차(D-091)·CSRF(D-016) 유지, 관리자 화면으로 운영 가능, 구조화 로깅(D-072).
- **접근성/반응형**: 모바일 대응, 기본 a11y(대비·키보드), Lighthouse 통과 목표.
- **테스트**: 유형별 핵심 플로우 E2E(D-067 Playwright) + 도메인 규칙 단위(D-035/103).

## 7. 블로커·의존성

- **reserve**: 예약 도메인(D-104)은 **선행 설계·미구현**. 실제 서비스 관습(리서치 반영)상 아래 **세 예약 형태**를 지원해야 함:
  - **① 여행형**(하나투어·여기어때·Booking.com): 탭(패키지/항공/호텔) + 검색폼(목적지·날짜·인원) → 상품 리스트(일정·가격·출발확정/잔여). 좌석 없음, 재고/출발확정 관리.
  - **② 숙박/기간형**(Airbnb·Calendly): 캘린더 단일 날짜 또는 기간(체크인~아웃) + 시간 슬롯 (숙박·상담·시술).
  - **③ 공연·경기 좌석형**(인터파크·티켓링크·Ticketmaster·SeatGeek): 관람일/회차 → **좌석 배치도**(STAGE 방향·등급별 색상 VIP/R/S·예매가능/매진/선택) → 등급별 가격 → **좌석 선점(10분 타이머)·대기열** → 결제. 표준 플로우 7단계(인터파크).
  - ③의 동시 선점 경합·대기열이 D-104의 **Redis 경합 중재**와 정확히 대응(핵심 난이도). → **확정: D-104 선행 구현 후 포함**, 착수 순서상 후순위(§8-5).
- **studio**: 스튜디오 성숙도(집필 큐·리더 D-105~109)는 상당하나 "대중 공개 리더"(D-108 2단계)가 미완 → 공개 수준 확인 필요.
- **다국어(전 유형 공통)**: i18n 문자열 추출이 점진(D-093)이라, 각 유형의 신규 문구는 ko·en·ja 3언어로 함께 작성/추출해야 함(파리티 CI 게이트가 강제). 유형별 시드 콘텐츠도 3언어 준비 여부를 결정해야 함.

## 8. 단계 (구현 착수 시) — 수직 슬라이스로

한 유형을 A·B 둘 다 프로덕션 수준으로 끝내는 **수직 슬라이스**를 반복한다(껍데기 20개 동시 X).

1. **골격**: 루트 `Cargo.toml` members 규약, `scripts/catalog.sh`, `.env.<id>.example`, `fronts/`(pnpm+turbo)+`ui`/`lib`, **공유 언어 스위처(트랙 A/B)**, 포트폴리오 랜딩 틀.
2. **파일럿 = `community`(확정)**: 백엔드 시드 → 트랙 A 테마 → 트랙 B 프런트 → 언어 스위처(ko·en·ja) → 운영 체크리스트(§6) 완주. **패턴 확립**.
3. **콘텐츠형 확장**: `forum`·`blog`·`magazine`·`wiki` — 파일럿 패턴 복제.
4. **리스팅/커머스형**: `shop`(결제) → `jobs`(역할·지원) → `realestate`(지도 SDK).
5. **후순위**: `studio`(공개 수준 확정 후) → `reserve`(**D-104 선행 구현 후** 포함).
6. **문서화**: 각 `sites/<id>/docs/SITE.md`, README "파생 사이트 목록", `ARCHITECTURE.md`(워크스페이스에 `themes/<id>`·`fronts/`), 필요 시 `LIFECYCLE.html`.

## 9. 미결 질문 (구현 착수 전)

- ✅ **파일럿 유형**: `community`로 확정.
- ✅ **reserve 처리**: D-104 선행 구현 후 포함(후순위, §8-5).

남은 결정:
1. **트랙 A 디자인 빌드**: Tailwind CLI 정적 빌드 도입 여부(빌드 스텝 추가).
2. **트랙 B 배포·인증**: Next 앱 독립 배포/정적 export 여부, 헤드리스에서 로그인까지 프런트로 낼지(공개 읽기 우선 vs 전체).
3. **결제**: 테스트 PG(예: 토스/포트원 샌드박스) 어느 것으로 shop/reserve 결제 플로우를 검증할지.

## 10. 구현 현황 체크리스트 (2026-07-17 재검증 완료)

> 아래 [x] 항목은 **코드/파일/라이브 응답으로 재검증 완료** — 다시 확인할 필요 없음.
> 검증 방법: `cargo clippy --workspace -D warnings` 통과, `cargo test --workspace` 전체 통과(Doc-tests까지 완주·실패 0),
> openapi.json/sitemap.xml 라이브 확인, 파일 존재/내용 grep 확인. 상세 기록은 D-111/D-112.

### 완료 (재검증됨)

- [x] **10 유형 × 2트랙 = 20벌** 구현·실기동 검증 (community/forum/blog/magazine/wiki/shop/jobs/realestate/reserve/studio)
- [x] 공유 `@ondol/front-lib`(토큰 캐시·board/wiki/shop/reserve/book API·타입) — 10 프런트 공유
- [x] 코어 공개 읽기 API(D-112): `/api/v1/reserve/*`·`/api/v1/books/*` + `reserve:read`/`book:read` 스코프
- [x] books API·리더 공개 조건 일치: **`status='published'`만 노출**(3 엔드포인트 필터 + 리더 D-108 2단계)
- [x] openapi.json에 신규 5 경로 + 2 스코프 + 설명 반영
- [x] sitemap: `/books` 섹션 + 발행 책 표지 URL (D-110 예약분 이행)
- [x] 통합 테스트: `api.rs::reserve_and_books_read_endpoints`(잔여/좌석/발행필터/404/스코프 403) + `books.rs::published_book_is_public_to_guests`
- [x] CI 게이트: clippy `-D warnings` 통과(books.rs `CoverProject`·studio `NodeSeed` 리팩터링), 전체 테스트 통과
- [x] `.env.<id>.example` 10종 완비 + `scripts/catalog.sh` docker(ondol-pg) createdb 폴백
- [x] `.gitignore` 정비: `fronts/` 워크스페이스 산출물·루트 `.env.<id>`(예시 제외) — 스테이징 시뮬레이션으로 산출물 0건 확인
- [x] 문서: ARCHITECTURE.md 디렉터리(sites×10·themes·fronts), README 파생 스타터 표, `sites/<id>/docs/SITE.md` ×10
- [x] 테마 문구 정책: 테마 패키지 데모 문구는 시드와 동일하게 **파생 소관(ko)** — D-093 게이트는 코어(templates/·skins/·handlers/) 범위 유지. community 불필요 title 속성 제거(realestate "지도 보기(연동 예정)"는 정책상 유지)

### 완료 (2차 처리분, 2026-07-17 검증)

- [x] **리스트 API 필드 확장 + N+1 해소**: `/api/v1/boards/{slug}/posts`에 category/likes/hit/summary 추가(코어) →
  blog·magazine·jobs·realestate 프런트의 상세 N+1 제거(summary/category 직사용), community(조회/추천/카테고리 열)·forum(▲추천/조회·✓해결됨) 강화.
  라이브 검증: 목록 API 확장 필드 응답 + blog 발췌 렌더 확인, 6프런트 빌드 통과
- [x] **포트폴리오 랜딩**: `docs/PORTFOLIO.html` — 20벌 접속 링크·유형 색·실행 방법(정적, 로컬용)
- [x] **승격 체크리스트 명문화**: DERIVED-SITES.md에 "인-레포 스타터 → 실서비스 승격"(데모 OAuth 교체 필수 포함)
- [x] **시드 언어 정책 종결**: 시드/테마 데모 문구는 **국내향 데모 = ko 유지**(테마 문구 정책과 동일 — 파생 소관).
  3언어 시드가 필요한 파생은 자체 시드로 교체

### 완료 (3차 처리분 — 디자인 라운드, 2026-07-17 검증)

- [x] **트랙 B 스택 정렬(사용자 확정)**: Tailwind 3 + shadcn 방식(cva/clsx/tailwind-merge) **`fronts/ui` 디자인 시스템 추출**
  (공유 프리셋: CSS 변수 기반 색 토큰 → 백엔드 `/api/site` 토큰이 Tailwind 유틸을 구동 · Badge/Button/Card/SiteHeader/ErrorNote)
  — 10 프런트 전부 전환·빌드 통과. Turborepo는 보류(파이프라인 수요 낮음)
- [x] **디자인 심화 1차**: 10 프런트 비주얼 격상 — 스티키 헤더(블러)·히어로(shop)·통계 배너+실시간 개념글 레일(community)·
  잔여율 바(reserve)·읽기 진행바(studio)·플레이스홀더 아트(그라디언트 커버/상품/매물)·hover 리프트/트랜지션·tabular-nums.
  라이브 스팟 검증: community/shop/reserve/studio 실데이터 렌더

### 완료 (4차 — 우선순위 1: reserve 3형태, 2026-07-17 검증) — D-113

- [x] **② 숙박/기간형(코어 신규, D-113)**: 반개구간 overlap 재고 + advisory lock 직렬화. 트랙 A stay.html(날짜 입력+60일 점유),
  트랙 B **쿼리 기반 달력 range 선택**(체크인 클릭→체크아웃 클릭→서버 flow 핸드오프). 도메인 단위 3 + 통합 1(만실/백투백/취소 재판매) 통과
- [x] **① 여행/정원형**: 기존 D-104 정원형 재사용 — 투어 시드(20석) + 트랙 B 잔여바 카드·핸드오프
- [x] **③ 공연 좌석형**: 기존 유지(등급색 좌석맵). 겸사: qty/stay 실패 리다이렉트 스왈로 수정(?err 표시)
- [x] days 공개 API(`/api/v1/reserve/events/{id}/days`) + openapi + i18n 9키×3언어

### 완료 (5차 — 우선순위 2: jobs/realestate 도메인화, 2026-07-17 검증) — D-114

- [x] **jobs**: `job_applications` 테이블 + `/jobs/{id}` 상세·**지원 플로우**(중복 방지, 라이브로 접수→dup→DB 확인) + **동작 필터 칩**(양 트랙, 활성 표시)
- [x] **realestate**: `re_geo` 좌표 테이블 + `/re/geo.json` + **Leaflet+OSM 지도**(가격 핀·클릭→상세) + 동작 거래유형 필터(지도 연동)
- [x] 코어 최소 추가: posts API `cat` 필터 + `tower_sessions` 재노출(사이트 라우트가 page_context 사용) — SiteHooks 확장 패턴 확립

### 완료 (6차 — 우선순위 3: 트랙 B i18n 실배선, 2026-07-17 검증)

- [x] **i18n 실배선(10프런트 전부)**: 쿠키(lang) 기반 — 공유 lib `pickLang`/`langRedirect`(next 무의존 Web API) +
  `fronts/ui` 기능형 스위처(활성 표시) + 앱별 `/lang/{code}` 라우트 + 앱별 사전(`lib/i18n.ts`, ko/en/ja).
  authored UI 문구 전부 사전 경유(시드 콘텐츠·카테고리 값은 데이터라 유지 — 라벨만 번역). `<html lang>` 동기.
  라이브 검증: community(3언어 렌더·303+Set-Cookie·활성 스위처)·shop(en/ja)·reserve(ja 홈·en 숙박 달력)

### 완료 (7차 — 우선순위 4: 20벌 E2E, 2026-07-17 검증 · D-115)

- [x] **E2E(Playwright) 20벌**: `scripts/portfolio-e2e.sh`(전용 `ondol_<id>_e2e` DB 재생성 + 20서버
  up/down/test) + `e2e/portfolio.config.ts` + 유형별 스펙 10벌 = **44 테스트**. 쓰기 플로우(jobs
  가입→지원→중복 차단, reserve 숙박 예약→취소·정원 신청→취소) + `?cat=` 필터 4종 + API 계약
  (데모 OAuth 3스코프·geo.json) + 트랙 B 10앱 언어 전환 계약. 원샷 `test` 모드 44/44(18s) +
  띄워 둔 스택 3연속 그린(런 간 멱등). 상세: e2e/README.md §파생 포트폴리오 스위트

### 완료 (8차 — 우선순위 5: 디자인 심화 2차, 2026-07-17 검증 · D-116, §9-1 해소)

- [x] **트랙 A Tailwind CLI 정적 빌드**(사용자 선택): themes/{package.json,tailwind.config.js,build.mjs} —
  테마별 src/input.css → 산출 assets/style.css 커밋(런타임 node 불요, zip 핫스왑 유지). preflight OFF,
  색은 코어 --c-* 변수 매핑(트랙 B preset.cjs 와 대칭 구조)
- [x] **실사진 에셋 22장**(사용자 선택): Unsplash webp ~2.9MB → themes/<id>/assets/photos/ 단일 사본을
  두 트랙 공유. 전 장 육안 검수, docs/ATTRIBUTION.md 출처 기록
- [x] **데이터 배선**: shop_products.image 시드+백필, posts.cover_image 백필(blog/magazine/realestate) +
  공개 목록 API cover_image 가산, 코어 img_src Tera 필터/클라 assetUrl (절대경로·CDN 지원)
- [x] **격상 화면(양 트랙)**: shop 히어로+사진 그리드, reserve 사진 카드+잔여바, studio 사진 표지 서가/리더,
  magazine 21:9 커버 아트, blog Medium식 썸네일, realestate 매물 사진 카드+지도

### 완료 (9차 — 결제, 2026-07-17 · D-117, §9-3 해소)

- [x] **PG 결제**(사용자 결정: 관리자 전환형 + 토스페이먼츠·포트원 + 확장 가능):
  코어 `payments.rs` 게이트웨이 포트/레지스트리 + `/admin/payments`(활성 토글·키, 비밀 키 암호화) +
  체크아웃 수단 선택 + `/shop/pay/*` 결제창·리턴(서버-서버 confirm, 금액 대조·tx_id 멱등).
  shop 스타터가 그대로 활용 가능 — 관리자에서 샌드박스 키만 입력하면 됨. 상세 docs/PAYMENTS.md
- [ ] └ 실 샌드박스 왕복 수동 검증(토스 test_sk/포트원 테스트 채널 키 입력 후) — 키 확보 시

### 완료 (10차 — reserve 마감 기능, 2026-07-17 · D-118)

- [x] **등급별 가격**: reservation_grades + 예매 시점 bookings.price 스냅샷, 좌석맵 범례·선택 합계(A)·
  등급 밴드 가격(B)·seats API grades/price 가산. 시드 VIP 18만/R 12.9만/S 8.9만
- [x] **여행형 검색**: filter_cards(목적지·출발일·인원, 숙박은 상시) 하나를 트랙 A 목록·공개 API·
  트랙 B 홈 폼 세 표면이 공유. 라이브·E2E 44·전체 테스트 그린

### 완료 (11차 — Lighthouse/a11y, 2026-07-18 · D-119)

- [x] **Lighthouse 20벌 점검·수선**: `scripts/portfolio-e2e.sh up start`(프로덕션 서빙 모드) 추가 →
  대비/파비콘/noindex/canonical/LCP 결함 수선 → **접근성 100(전부)·best-practices 100·SEO 100·
  perf 평균 93**. 파비콘(코어 SVG + 트랙 B app/icon.svg), 테마 액센트 대비 하향(양 트랙 토큰 동시),
  studio 리더 공개(noindex 제거)·정리 canonical

### 완료 (12차 — 헤드리스 미완 페이지 보강, 2026-07-21 · D-120)

- [x] **트랙 B 상세 댓글 렌더**: community·forum·blog·magazine 4벌 상세가 코어 응답의 `comments`를
  버리던 것을 개수 헤더 + 빈 상태와 함께 표시(포럼=답변). i18n 3언어 추가. 데모 댓글 시드
  (community/forum/blog, admin 작성·멱등)로 빈 화면 방지.
- [x] **고아 게시판 도달**: community(`gd`/`talk`)·forum(`ask`/`dev`) 공용 `BoardTabs` + 동적
  `/board/[slug]` 라우트로 시드된 두 번째 게시판을 열람 가능하게. forum 스레드 리스트는 `ThreadList`
  컴포넌트로 추출해 홈·게시판 공유. 코어 무수정.

### 완료 (13차 — 헤드리스 2차 보강, 2026-07-21 · D-121)

- [x] **shop 상품 후기**: 코어 `product` API에 별점 평균·후기 목록 추가(추가 전용, 웹과 동일 쿼리) +
  `fronts/lib` 타입 확장 + shop 상세 ★평균/후기 렌더. `sites/shop`가 데모 구매자 3명 + 후기 4건 멱등 시드.
- [x] **죽은 액션 → 서버 flow 핸드오프**: jobs "지원하기"→`/jobs/{id}`, shop "장바구니 담기"→`/shop/item/{id}`
  (reserve `bookingUrl` 패턴, `siteUrl()` 헬퍼). 트랙 B 읽기 전용 유지(쓰기는 서버 flow).

### 잔여 백로그 (외부 자원 대기 — 기능 백로그 전부 종결)
- [ ] PG 실 샌드박스 왕복 수동 검증 — 토스/포트원 테스트 키 확보 시 (D-117)
- [ ] PG 웹훅 보강(무인 완료 통지 — 현재는 리턴+서버 confirm으로 충족) — 실 키와 함께 (D-117)
- [ ] (선택) realestate 지도 responsive 이미지·서버 렌더 목록 이미지 최적화 — 승격 시 (D-119)
- [ ] 헤드리스 통합검색 페이지(`/api/v1/search`) — 데모 OAuth 클라이언트에 `search:read` 스코프 시드 확장 후 (D-120)
- [ ] portfolio E2E에 댓글·게시판 스위처·후기·핸드오프 단언 추가 (D-120/D-121)
- [ ] shop 후기 API 통합 테스트 + openapi.json 후기 필드 반영 (D-121, 로컬 DB 필요)
- [ ] (선택) shop 상품 옵션 표시·realestate 상세 미니맵 — enhancement (D-121)

## 11. 미흡·부족 전수 인벤토리 (2026-07-21 전수 점검)

> §10의 **기능 백로그는 종결**됐으나, "프로덕션 수준"(§6) 잣대로 20벌을 코드 근거로 전수 재점검한 결과다.
> `[x]`=이미 처리(D-120/D-121), `[ ]`=미처리(백로그). 외부 자원 대기/운영 항목은 ROADMAP
> 「잔여 백로그 (single source)」에 있으니 여기서는 **품질·완성도 갭**을 유형화한다. 근거는 실제 코드
> (fronts/*·themes/*·sites/*·코어 API) 확인.

### A. 트랙 B(헤드리스) 공통 — 10벌 전부 해당 (구조적 갭)

- [x] **동적 SEO 메타데이터** (D-125): 상세 11페이지에 `generateMetadata`(제목 + `excerpt()` 발췌 + OG),
  루트 layout은 `title.template`("%s · 유형")로 전환 — 검색결과·SNS 공유가 페이지별 식별을 갖는다.
- [x] **페이지네이션** (D-125): `@ondol/front-ui`의 `Pager`(서버 컴포넌트 안전, 번호+prev/next) +
  front-lib `page` 파라미터 관통 — community·forum·blog·magazine·jobs·shop·realestate 7벌 9페이지가
  `?page=`를 소비(필터 쿼리 보존). wiki(total 미제공)·reserve·studio(API 무페이지)는 비대상.
- [x] **404 / loading / error 바운더리** (D-125): `NotFoundState/ErrorState/LoadingState`(front-ui, 3언어 내장)를
  10벌 전부의 `not-found.tsx`·`error.tsx`·`loading.tsx`로 배선. 페이지 수준 try/catch(백엔드 포트 안내)는
  정보성이 있어 유지 — 바운더리는 마지막 안전망.
- [x] **통합검색 페이지** (D-126): 5개 사이트 시드에 `search:read` 스코프 추가(멱등 갱신) + `@ondol/front-ui`
  `SearchForm`/`SearchResults` + `/search` 페이지 5벌(community·forum·blog·magazine 게시글 / wiki 위키).
  헤더 검색 진입점 배선(community·wiki의 비동작 장식을 실제 동작으로 교체). shop은 상품검색(`getProducts?q=`)
  별도, reserve/studio/jobs/realestate는 텍스트검색 비대상.
- [x] 상세 댓글/답변 렌더(community·forum·blog·magazine), shop 상품 후기 렌더 — D-120 / D-121
- [x] 고아 게시판 `/board/[slug]` 도달, 죽은 액션(shop 장바구니·jobs 지원) 서버 flow 핸드오프 — D-120 / D-121

### B. 유형별 페이지 부족 (프로덕션 기대 대비)

- **community / forum**: 회원 프로필 페이지·통합검색 없음(글쓰기는 트랙 B 읽기전용이라 의도적 제외).
- **blog**: 카테고리/태그 아카이브·소개(About)·저자 페이지·RSS 링크 없음(단일 피드만).
- **magazine**: 섹션/카테고리 페이지·소개 없음(커버+그리드만).
- **shop**: 카테고리 필터 페이지·주문내역 없음(장바구니/주문은 서버 flow 핸드오프로 대체 — 의도).
- **wiki**: 검색·최근 변경 없음(좌측 문서 목록 사이드바는 있음 — 탐색 자체는 가능).
- **jobs**: 기업 페이지·검색·저장한 공고 없음(직무 필터 `?cat=`는 동작).
- **realestate**: 상세 미니맵·가격/면적 고급필터·관심매물 저장 없음(목록 지도+거래유형 필터는 동작).
- **reserve / studio**: 핵심 플로우(3형태 예매·서가/리더) 완결 — 추가 부족 없음.

### C. 백엔드 도메인 심화 — 게시판 MVP → 전용 도메인 (D-114에 이미 명시)

- [ ] **jobs**: 공고/기업/지원 도메인 테이블 + 직무/지역/경력 필터 + 이력서 지원 플로우 (현재 게시판 기반 + `job_applications`만).
- [ ] **realestate**: 매물 도메인 테이블 + 가격/면적/거래유형 고급 필터 (현재 게시판 기반 + `re_geo` 좌표만).

### D. 트랙 A(서버 렌더) 테마 — 기능 완전, 브랜딩 여지

- 각 테마는 **목록/섹션 템플릿 + CSS만 오버라이드**하고 상세(글·상품·책)는 **코어 템플릿 + 테마 토큰**으로 렌더.
  따라서 댓글·후기·검색·페이지네이션·RSS·sitemap은 **코어가 제공하여 트랙 A는 이미 완전**하다(트랙 B와 대비되는 지점).
- [ ] (enhancement) 상세 화면의 유형별 미세 브랜딩(예: 갤러리형 상세 전용 레이아웃), 테마 푸터의 RSS 링크 노출 — 선택.

### 우선순위 제안 (미처리 항목)

1. ~~**A-공통 4종**(SEO 메타·페이지네이션·404/에러 바운더리·검색)~~ → **완료** (D-125 3종 + D-126 검색). §11-A 종결.
2. **C 도메인 심화**(jobs/realestate)는 범위가 크고 파생 실서비스 승격 시점에 적합.
3. **B 유형별 페이지**는 유형 정체성 강화용(아카이브·프로필 등) — 선택적.
