# Ondol 로드맵 — 그누보드 대비 기능 격차 + 뼈대 확장

> 그누보드5와 비교해 빠진 기능 목록과 구현 우선순위(Phase 1–8), 그 위에 그누보드 범위를
> 넘어서는 뼈대 고유 확장(Phase 9+).
> 항목을 구현하면 체크(`[x]`)하고, 설계 결정은 [DECISIONS.md](DECISIONS.md)에 D-번호로 기록한다.
>
> **현황 요약 (2026-07-26 정합 점검, D-138까지 반영)**: 그누보드 대비 격차(Phase 1–8) 종결.
> 확장(Phase 9–15)도 기능 백로그 종결. **열려 있는 것은 두 갈래** —
> **Phase 16 채팅(D-137, 전량 미착수)** 과 **Phase 17 점검 후속 수선(D-138, 진행 중)**,
> 그리고 [잔여 백로그](#잔여-백로그-single-source)(외부 키 대기·운영 절차·의도적 보류).
> 워크스페이스 clippy 클린, 테스트 622 전원 통과, 코드 내 미구현 표식 0건.
>
> ⚠️ **2026-07-26 정합 점검에서 발견**: 이 문서가 "기능 백로그 전부 종결"이라고 선언하는 동안
> D-136(ML)·D-137(채팅)이 **한 번도 등장하지 않았다**(grep 0건). 세션 시작 시 ROADMAP만 읽는
> 워크플로(CLAUDE.md 규약)에서 채팅 프로젝트가 통째로 보이지 않았다 — Phase 15~17로 편입해 해소.

## Phase 1 — 보안/기반 마감 ✅ (2026-06-11 완료)

지금 코드의 기술 부채 청산. 이후 기능의 전제.

- [x] CSRF 토큰 (전체 POST 폼 보호) — D-016
- [x] 세션 PostgreSQL 저장소 (재시작해도 로그인 유지 — D-007 해소) — D-017
- [x] 자동 로그인 (로그인 유지 체크박스, 30일) — D-017
- [x] 조회수 중복 방지 (세션 기반) — D-018

## Phase 2 — 회원 레벨/권한 ✅ (2026-06-11 완료, D-019)

> **진화 (2026-06-15)**: 숫자 레벨 제도는 **통합 그룹 권한 모델**로 발전했다 — 등급 이름(D-046),
> 관리 권한 RBAC + 직무별 스코프(D-048), 게시판 다중 관리자(D-049). 레벨 숫자는 콘텐츠 접근
> 순위 엔진으로 유지되고, 관리 권한은 그룹의 capability로 분리(침범 없음). 아래 항목은 그 토대.

이후 모든 기능(비밀글, 다운로드 제한 등)의 전제 구조.

- [x] 회원 레벨 제도 (1~10, 기본 2 / 관리자 10)
- [x] 게시판별 권한 레벨: 목록/읽기/쓰기/댓글/다운로드 각각 지정
- [x] 게시판별 포인트 설정 (글/댓글/다운로드 포인트를 게시판마다)
- [x] 부관리자 (게시판별 관리자 위임 — 게시판 내 글/댓글 관리, 전역 /admin은 불가)

## Phase 3 — 체감 기능 ✅ (2026-06-11 완료, D-020)

- [x] 공지 고정글 (목록 상단 고정, 게시판 관리자만 지정)
- [x] 추천/비추천 (1인 1회, 본인 글 불가)
- [x] 비밀번호 찾기/재설정 (SMTP, 1시간 토큰, 1회용)
- [x] 페이지(컨텐츠) 관리 — `/page/{slug}`, 메뉴와 연결
- [x] 비밀글 (작성자/관리자만 열람, 검색 유출 방지)
- [x] 스크랩(토글, /scraps), 신고(관리자 신고함)
- [x] 쪽지 (받은/보낸 쪽지함, 미읽음 배지)
- [x] 프로필 이미지 (글/댓글 작성자 옆 표시)
- [x] 환경설정 화면 (사이트명/메타/푸터/테마)
- 비회원 글쓰기는 **Phase 4로 이동** (캡차와 함께 구현해야 스팸 방지 가능)

## Phase 4 — 운영/스팸 방어 ✅ (2026-06-11 완료, D-021)

- [x] 도배 방지 (글쓰기 간격 제한, 설정 가능, 관리자 면제)
- [x] 캡차 (산술식, 가입/비회원 작성 — 이미지 캡차 교체는 미해결 과제)
- [x] 비회원 글쓰기/댓글 (이름+비밀번호, 캡차 필수, 비밀번호 삭제)
- [x] 금지어 필터 (쉼표 구분 설정)
- [x] 회원 차단 / 접근 IP 차단 (프록시 뒤 XFF 처리는 미해결 과제)
- [x] 전체 게시판 통합검색 (/search, 헤더 검색창)
- [x] 방문자 통계 (일별, 대시보드)
- [x] 관리자 페이지 IP 제한 (admin_ips 설정)

## Phase 5 — 확장 ✅/보류 (2026-06-11, D-022)

- [x] 이메일 인증 가입 (설정+SMTP 필요, 24시간 토큰), 가입 약관/개인정보 동의 단계
- [x] 답변글 (스레드 정렬, ↳ 들여쓰기, 원글 작성자 알림)
- [x] 글 이동 (스레드 전체, 관리 권한자)
- [x] 포인트 차감 다운로드 (Phase 2에서 조기 구현 — D-019)
- [x] RSS (/rss/{slug}) / 사이트맵 (/sitemap.xml)
- [x] FAQ (/faq), 1:1 문의 (/inquiry, 답변 알림)
- [x] 댓글 좋아요, 비밀댓글
- [x] 인기검색어(30일 TOP10), 검색어 강조(mark), 최신글 모음(홈)

- [x] 설문조사(홈 위젯, 1인 1표), 팝업("오늘 하루 보지 않기")/배너 관리 — D-023
- [x] 임시저장(/drafts), 글 복사(첨부 포함), 일괄 삭제(/admin/posts) — D-023
- [x] 휴면회원, 탈퇴 유예 — 백그라운드 스케줄러(1시간 주기) 도입 — D-023

**보류 (사유와 함께):**
- [x] 소셜 로그인 — 카카오/네이버/구글 OAuth2 구현(D-087). 키는 .env(OAUTH_*)로 주입, 미설정 시 미노출 — 파생 사이트는 키만 넣으면 활성
- [ ] 백업/복원 — `pg_dump`/`pg_restore` 운영 절차로 대체 권장 (앱 내 구현은 비권장)

## Phase 6 — 분산 배포(다중 인스턴스) 준비 ✅ (2026-06-12 완료, D-024/D-025)

세션은 PostgreSQL 공유(D-017)라 sticky session 불필요. 업로드 파일은 **NFS 마운트로 결정**(코드 수정 없음, 운영에서 `UPLOAD_DIR`을 마운트 경로로 지정).

- [x] 스케줄러 중복 실행 방지 — `maintenance::run_locked`가 advisory lock(`pg_try_advisory_lock`, 키 727002)을 잡은 인스턴스만 실행
- [x] DB 부트스트랩 경합 방지 — `db::init`을 `pg_advisory_lock`(키 727001)으로 보호 (동시 기동 시 순차 실행)
- [x] 클라이언트 IP 복원 — .env `TRUSTED_PROXIES` 설정 + 접속 IP가 목록에 속할 때만 `X-Forwarded-For`에서 실제 IP 추출(위조 방지), 미설정 시 기존 ConnectInfo (IP 차단/관리자 IP 제한에 적용 — 방문자 통계는 세션 기반이라 무관)
- [x] 헬스체크 엔드포인트 — `GET /health` (DB ping, 실패 시 503; ip_guard 차단 검사 면제)
- [x] graceful shutdown — SIGINT/SIGTERM 시 처리 중 요청 완료 후 종료 (`with_graceful_shutdown`)
- [x] DB 풀 크기 설정화 — .env `DB_MAX_CONNECTIONS` (기본 10, 인스턴스 수 × 풀 ≤ PG max_connections 관리)
- [x] 프록시 뒤 HTTPS — .env `SESSION_SECURE=1` 시 세션 쿠키 `with_secure(true)` 적용

추후 필요 시: ~~`TRUSTED_PROXIES` CIDR 표기 지원~~ → D-027에서 구현 완료 (단일 IP/CIDR 혼용)

## Phase 7 — 상점 (영카트 대응) ✅ 운영 수준 (2026-06-12, D-032 MVP → D-033 운영화)

- [x] 상품/카테고리, 상품 이미지, 판매 상태, **상품 옵션 (옵션별 재고/추가금)**
- [x] 장바구니 (비회원 포함, **로그인 시 자동 병합**), 수량 변경/삭제
- [x] 주문 (회원, 무통장입금+**입금자명**, **배송비 정책**: 기본 배송비/무료배송 기준)
- [x] 재고 차감/복원 (옵션 인지, 동시성 안전), **사용자 주문 취소** (입금 전)
- [x] 주문 상태 관리 + **운송장(택배사/송장번호)** + **상태 변경 알림**
- [x] 구매 포인트 적립 (배송비 제외, 적립률 설정) / 취소 시 회수
- [x] **구매 후기 (별점, 구매 확정 회원만)**, 상품 검색/페이지네이션
- [x] 관리자: 상품·옵션·카테고리·주문(상태 필터) 관리, 대시보드 주문 현황

**보류**: PG(카드) 연동 — 가맹점 키 발급 후 결제수단 추상화와 함께 진행 (현재는 무통장 운영 전제)

## Phase 8 — 설계 원칙 정렬 (Spring 의미체계, D-034)

뼈대의 "왜 이렇게 짰는가"를 [DESIGN-PRINCIPLES.md](DESIGN-PRINCIPLES.md)로 명문화하고, 최대 갭(PSA·예외변환·테스트)을 점진 적용한다. 동작하는 뼈대를 한 번에 갈아엎지 않고 작은 단위로 도입하며 매 단계 `cargo check`로 검증한다.

- [x] 설계 원칙 문서화 — Spring 5대 철학 + 핵심 기둥(IoC/DI, PSA, AOP, CoC, Template Method) 매핑 (D-034)
- [x] PSA — 메일 추상화 (`Mailer` 트레이트 + SmtpMailer/LogMailer, AppState 주입) (D-034)
- [x] 예외 변환 — `AppError`에 상태코드/안전메시지/내부오류 분리 (기본 500 호환, 4xx 생성자) (D-034)
- [x] PSA — 파일 저장소 (`FileStore` 트레이트 + LocalFileStore, `AppState.files` 주입 → 추후 S3) — 업로드 호출부 8곳 이관 (D-082, D-009 추후안 실현)
- [x] 서비스/리포지토리 계층 분리 (SoC) + DDD-lite — 상점 레퍼런스(D-035) 후 **로직 컨텍스트 전체 완료**(글/댓글/회원/포인트, D-036) + 경계 확정(D-084, 단순 CRUD는 의도적 직결). 진행 기록: [DDD-MIGRATION.md](DDD-MIGRATION.md)
- [x] 자동 테스트 도입 — 단위 208(순수 함수 + 도메인/유스케이스 TDD) + 기능(통합) 199/24슬라이스(Spring식 공유 컨텍스트 `tests/common`, 실서버+DB end-to-end, 2026-07-05 기준). 작업 완료 시 `cargo test` 자동 실행(Stop 훅, 로컬은 DB 없으면 skip / **CI 에서는 패닉** — D-147) + CI clippy -D warnings 게이트(D-089)
- [x] 공개 API 폐기(deprecation) 정책 — `#[deprecated]` 표시 후 한 버전 유예, SiteHooks 추가는 기본 구현 필수 (D-081, DERIVED-SITES.md §4)

---

> **Phase 1–8 = 그누보드 대비 격차 종결.** 이후 작업(Phase 9+)은 그누보드 범위를 넘어서는
> "뼈대 고유 역량"이라 원래는 [DECISIONS.md](DECISIONS.md)로만 추적했으나, 세션 시작 시 현재
> 프론티어를 로드맵에서 바로 파악하도록 아래에 지도로 편입한다(2026-07-21 정합 점검). 상세·근거는 각 D-번호.

## Phase 9 — 콘텐츠 유형 확장 (그누보드 범위 밖) ✅

- [x] 블로그 스킨 (운영수준, 게시판 인프라 재사용) — D-037
- [x] 위키 (독립 컨텍스트, 접근제어·문서 잠금·승인 워크플로) — D-038 / D-047
- [x] 상점 운영화 심화 (옵션·배송비·운송장·후기·장바구니 병합) — D-033 (Phase 7 확장)

## Phase 10 — 프레젠테이션·디자인 시스템 ✅

- [x] 디자인 리뉴얼 (Modern Light → Editorial) + 관리자 전용 레이아웃 — D-051 / D-052 / D-063
- [x] 테마/스킨 패키지 시스템 (zip 설치·무중단 핫스왑·워드프레스식 공유·헤드리스) — D-066
- [x] 스킨 확장 + photo(폴라로이드 갤러리) 스킨 — D-097
- [x] 트리(2뎁스) 드롭다운 메뉴 · 모바일 CSS-only 햄버거 — D-050 / D-054

## Phase 11 — AI 저작 ✅

- [x] AI 글쓰기 보조 (PSA `AiWriter` 추상화, 로컬 LLM 포함) + 인라인 위젯 전 화면 — D-064
- [x] 묶음 작성기 `/admin/compose` (map-reduce·사내 글 소스·휘발성·임시저장 초안) — D-064 Step 0~3
- [x] AI 모델 설정 (프리셋+용도배정 관리자화·키 암호화·토큰 정상화) — D-071
- [x] 장편 저작 스튜디오 (목차 AI 생성 비동기·절 집필 큐·장 비평·정밀 퇴고·캐논/복선) — D-070 / D-105~D-109
- [x] 책 리더 (서재 `/books`·표지·BGM·권(部) 구분·공개 발행 리더) — D-108
- [x] AI 집필 언어 = UI 언어와 분리 (프로젝트별 출력 언어 지시) — D-094

## Phase 12 — 예약·예매 + 결제 ✅

- [x] 예약·예매 3형태 — 좌석형(대기열·좌석 선점, Redis 선택 경합중재) / 정원형 / 숙박 기간형 — D-104 / D-113
- [x] 등급별 가격(예매 시점 스냅샷) + 여행형 검색(목적지·날짜·인원) — D-118
- [x] PG 결제 — 관리자 전환형 게이트웨이(토스페이먼츠·포트원·mock), 금액/상태는 PG 서버 응답만 신뢰 — D-092 / D-117
  - [ ] 실 샌드박스 왕복 검증 + 무인 완료 웹훅 보강 — **가맹 테스트 키 확보 시**(외부 대기)

## Phase 13 — 국제화·SEO/GEO·운영 성숙 ✅

- [x] i18n 실전화 (UI 한/영/일 전환·Accept-Language 자동감지·카탈로그 파리티 CI 게이트) — D-093 / D-095 / D-096
- [x] GEO(생성형 엔진 최적화) 관리자 (AI 봇 정책→robots/llms.txt·sameAs·FAQPage·TL;DR·`/post/{id}.md`·GEO 점검기) — D-110
- [x] 구조화 로깅(tracing)·마이그레이션 러너·성능 실측(pg_trgm GIN) — D-072 / D-073 / D-074 / D-083
- [x] 리팩터링 캠페인 (갓파일 분해·규칙 단일경로·미들웨어 캐시·스왈로 정리·clippy -D 게이트) — D-080 / D-084~D-086 / D-089 / D-101 / D-102
- [x] 소셜 로그인 (카카오/네이버/구글 OAuth2, 중복계정 link-on-login + 관리자 병합) — D-087 / D-088
- [x] 캡차 프로바이더 선택제 (산술 / 이미지 / Turnstile) — D-091
- [x] 외부 연동 API — 계층형 OAuth2(클라이언트별 인증 정책) — D-057
- [x] 설치 마법사 — 최초 기동(랜덤 admin 비밀번호) 시 `/setup` 브라우저 초기 설정(사이트명·새 비밀번호, 콘솔 비밀번호로 인증) — D-124

## Phase 14 — 파생 사이트 포트폴리오 ✅

유형 10종 × 2트랙(서버 렌더 A + 헤드리스 B) = **20벌**(community·forum·blog·magazine·wiki·shop·jobs·realestate·reserve·studio), **코어 무수정** 원칙.

- [x] 20벌 구현·검증 (트랙 A 테마 패키지 + 트랙 B Next.js + 공유 `@ondol/front-lib`) — D-111 / D-112
- [x] jobs·realestate 도메인화 (지원 플로우 UNIQUE·Leaflet 지도) — D-114
- [x] 트랙 B i18n 실배선·디자인 시스템(Tailwind/shadcn)·실사진 에셋 22장 — D-112 / D-116
- [x] 20벌 E2E 오케스트레이션(`scripts/portfolio-e2e.sh`, 44 테스트) + Lighthouse (접근성 100·SEO 100·best-practices 100) — D-115 / D-119
- [x] 헤드리스(트랙 B) 미완 페이지 보강 — 상세 댓글 렌더(community/forum/blog/magazine) + 고아 게시판 `/board/[slug]` 도달(community/forum) — D-120
- [x] 헤드리스 2차 — shop 상품 후기(별점) API·렌더·시드 + 죽은 액션(shop 장바구니·jobs 지원)의 서버 flow 핸드오프 — D-121

## 실서버 배포 체크리스트

### 리버스 프록시(nginx 등) 뒤에서 실 IP 저장하기 (D-025/D-027/D-028)

실 IP의 근원은 **TCP 소켓 주소**다. 프록시가 없으면 소켓 IP가 곧 실 IP(위조 불가)지만,
프록시 뒤에서는 모든 요청의 소켓 IP가 프록시 자신이 되므로 **프록시가 부착한 `X-Forwarded-For`를
신뢰 목록 기반으로 복원**하는 것이 유일한 방법이다. 적용 대상: IP 차단, 관리자 IP 제한,
로그인 IP 기록(`users.last_login_ip`), 접속자 통계(`visitor_log.ip`).

**1) 프록시가 XFF를 달도록 설정** (nginx 예시):

```nginx
location / {
    proxy_pass http://127.0.0.1:3000;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header Host $host;
}
```

**2) 앱의 .env에 프록시 IP/대역 등록** (이걸 빼먹으면 모든 접속이 프록시 IP로 기록됨):

```bash
TRUSTED_PROXIES=127.0.0.1          # 같은 서버의 nginx면 루프백
#TRUSTED_PROXIES=10.0.0.0/24       # 별도 LB 대역이면 CIDR
SESSION_SECURE=1                   # 프록시에서 HTTPS 종단 시
```

**동작 원리(보안)**: 접속 소켓 IP가 `TRUSTED_PROXIES`에 속할 때만 XFF를 믿고,
XFF 체인은 오른쪽부터 신뢰 프록시를 걷어내고 처음 만나는 IP를 채택한다 —
클라이언트가 직접 XFF를 위조해도 소켓 IP가 신뢰 목록에 없으므로 무시된다.
**`TRUSTED_PROXIES` 미설정(기본) 시 XFF는 완전히 무시**되고 소켓 IP가 그대로 쓰인다.

## Phase 15 — ML 분류·탐지 ✅ (D-136)

콘텐츠·계정 위험을 자동 판정하고, 사람의 검토 결과를 다시 학습 라벨로 쌓는 루프.

- [x] 조정 이벤트 아카이브 + 신고 처리 라벨 보존 (Phase 0 — 라벨이 없으면 학습도 없다)
- [x] LLM 제로샷 스팸 판정 기록 (차단 없음 → 기록만) / 댓글까지 판정 대상 확대
- [x] 학습 파이프라인(Python) + 로컬 선형모델 추론(Rust) — FNV-1a 골든 파리티 테스트로 특징 동일성 강제
- [x] 판정 방식 선택제 `off | hashing | embedding | llm` (관리자 드롭다운, 캡차 선택제 D-091과 동형)
- [x] 관리자 검토 화면 `/admin/moderation` — 판정→검토→라벨 루프 완성(미검토 플래그는 라벨로 쓰지 않음)
- [x] 표 계열 실배선 — 가입 위험(어뷰저·IP 재사용) / 이상 주문(신규계정 고액 무이력)
- [x] 자동 태깅(다중 클래스) — 카테고리 미선택 시 예측 채움(수동 선택 불침범)
- [ ] GBDT 업그레이드 · 실데이터 재학습 — **라벨 축적 후** (상세: [ML-CONTENT-CLASSIFICATION.md](ML-CONTENT-CLASSIFICATION.md))

## Phase 16 — 모바일 채팅 앱 + 채팅 공개 API (D-137) — **기획 확정, 구현 미착수**

현재 API에는 채팅이 없다(세션 기반 1:1 쪽지만 존재, 공개 API 미노출). **백엔드 채팅 API 신설이 앱의 전제.**
전체 기획·마일스톤(M0~M6)은 [CHAT-APP-PLAN.md](CHAT-APP-PLAN.md) §8.

- [ ] 스키마 — `chat_conversations` / `chat_participants` / `chat_messages` (처음부터 그룹 채팅, 1:1은 참여자 2명)
- [ ] OAuth `authorization_code` + PKCE (공개 클라이언트) + refresh — 모바일 로그인
- [ ] `/api/v1/chat/*` (스코프 `message:read` / `message:write`)
- [ ] 실시간 `/api/v1/chat/ws` — `RealtimeBus` 트레이트(PSA): 기본 PG LISTEN/NOTIFY, `REDIS_URL` 시 Redis
- [ ] Expo 앱 `apps/chat/` (gluestack-ui + nativewind + gifted-chat, Zustand + React Query)
- [ ] 문서화 — `/developer/docs`(HTML) + `/api/openapi.json`을 **구현과 같은 커밋에서** 갱신 (D-137 §6 규약)

> 인프라 선행: prod compose의 Redis 서비스는 이미 opt-in 프로파일로 들어가 있다(D-104/D-137).

## Phase 17 — 14축 전수 점검 후속 수선 (D-138) — 진행 중

14개 축 병렬 점검 결과의 수선. 결론은 "문서가 부풀려진 저장소가 아니다"였고(clippy 클린,
테스트 587 전원 통과, 미구현 표식 0건, i18n 3언어 파리티 일치), 아래는 **비즈니스 로직 정확성 층**의 결함이다.

- [x] 1주차 — 결제 타임아웃 / 주문 전이 화이트리스트+적립 스냅샷 / 결제 복구 경로 / 주문 불가 품목 차단
- [x] 2주차 — 권한 경계 5곳 일괄(is_admin·member_delete·role_caps·publish_wiki·publish_board·API 댓글·테마 zip) + API 페이지 상한
- [x] 3주차 — 정원형 예약 DB 방어선 / 상태 CHECK / 목차 데이터 보호 / FK 인덱스 58개 / 감사 로그
- [ ] 4주차 — 프로세스: ROADMAP 정합 · API 계약 대조 테스트 · CI 확대(fronts·포트폴리오 E2E·Docker) · i18n 게이트 확대 · E2E 경쟁조건
- [x] 후속 — **PG 환불 경로** (취소는 환불 성공 시에만 성립, 토스·포트원 구현) — D-139
- [x] 후속 — **주문 전이 원자성** (전이+재고+포인트+스냅샷을 한 트랜잭션으로) — D-140
- [x] 후속 — **옵션 소프트삭제** (이력 있으면 비활성화, 취소 시 재고 복원 가능) — D-141
- [ ] 후속 — 부분 환불 · 예약 결제 연동

### 그 외 오픈 전 확인

- [ ] `ADMIN_INITIAL_PASSWORD` 미설정으로 기동(랜덤 생성) 또는 기동 후 즉시 admin 비밀번호 변경 — admin123 경고가 안 뜨는지 확인 (D-027)
- [ ] `DB_MAX_CONNECTIONS` ≤ PG `max_connections` 확인, `BIND_ADDR`을 프록시만 접근 가능하게(127.0.0.1) (D-025)
- [ ] SMTP 설정 (비밀번호 재설정/이메일 인증/대량 메일 큐)
- [ ] `pg_dump` 정기 백업 cron 구성 (앱 외부 운영 절차, D-022)
- [ ] 업로드 디렉터리 권한/용량 모니터링 (`UPLOAD_DIR`)

## 잔여 백로그 (single source) {#잔여-백로그-single-source}

> 아래는 **Phase 로 잡히지 않는 잔여** — 외부 자원 대기이거나 의도적 운영 절차 대체다.
> 진행 중인 작업 자체는 Phase 16(채팅)·Phase 17(점검 후속)에 있다.
> 새 잔여가 생기면 이 목록에 모은다(흩어진 백로그 방지).
>
> **이 목록이 "열려 있는 전부"라고 쓰지 말 것** — 그 표현 때문에 D-136/D-137이 문서에서 사라졌다.
> 새 결정을 추가하면 Phase 지도에도 반드시 반영한다.

**외부 자원 대기 (코드 준비 완료, 실 자격만 필요)**
- [ ] PG 실 샌드박스 왕복 검증 — 토스페이먼츠/포트원 테스트 키 확보 시 (D-117)
- [ ] PG 무인 완료 웹훅 보강 — 현재 리턴+서버 confirm으로 정합 충족, 실 키와 함께 (D-117)
- [ ] 소셜 로그인 실 키 검증 — OAUTH_* 주입 시 활성 (D-087, 미설정 시 미노출)

**의도적 보류 / 운영 절차 대체**
- [ ] 백업/복원 — 앱 내 구현 대신 `pg_dump`/`pg_restore` cron 권장 (D-022, 앱 구현 비권장)
- [ ] realestate 지도 반응형 이미지·서버 렌더 목록 이미지 최적화 — 파생 승격 시 (D-119, 데모는 수용)

**파생 포트폴리오 헤드리스(트랙 B) 후속** (D-120/D-121 + 2026-07-21 전수 점검 — 상세: [DERIVED-CATALOG.md §11](DERIVED-CATALOG.md))
- [x] **동적 SEO 메타데이터** — 상세 11페이지 `generateMetadata` + layout title 템플릿 10벌 (§11-A) — D-125
- [x] **페이지네이션** — front-ui `Pager` + `?page=` 소비 7벌 9페이지 (§11-A) — D-125
- [x] **404/loading/error 바운더리** — front-ui 공용 상태 + 10벌 배선 (§11-A) — D-125
- [x] 헤드리스 통합검색 페이지(`/api/v1/search`) — `search:read` 스코프 시드 + `/search` 페이지 5벌(community/forum/blog/magazine/wiki) — D-126
- [x] shop 후기 API 통합 테스트(`tests/api.rs`) + openapi.json 후기 필드 반영 — D-127
- [x] portfolio E2E에 댓글·게시판 스위처·후기·핸드오프 단언 추가(+검색·SEO) — D-127
- [x] jobs/realestate 도메인 심화 1차 — 구조화 테이블(job_details·re_details)+고급 필터(지역·경력/면적) — D-128 · [ ] 전면 도메인화(기업 페이지·가격대 필터)는 승격 시 (§11-C)
- [x] (선택) 유형별 페이지 보강 — realestate 미니맵(D-129)·blog/magazine/wiki(D-130)·shop 카테고리(D-131)·community/forum 프로필(D-132) 완료. §11 미처리 없음 (§11-B/D)

**프로덕션 하드닝** (2026-07-21 전수 점검·처리 — 상세·근거: [OPERATIONS.md 「프로덕션 준비 갭」](OPERATIONS.md), 결정 D-122)
- [x] 보안 응답 헤더 — 앱 미들웨어(nosniff·X-Frame-Options·Referrer-Policy 항상, HSTS는 HTTPS, CSP는 `SECURITY_CSP` 옵트인)
- [x] 앱 컨테이너 healthcheck(`/health`, curl) + `mem_limit` — compose.prod
- [x] 로그 로테이션 — 도커 `logging.max-size/max-file` (파일 로그는 이미 `LOG_KEEP`로 회전)
- [x] 백업 자동화 — `scripts/backup.sh`(DB gzip + uploads tar + 보존) + cron 안내
- [x] 의존성 CVE 스캔 — CI `audit` 잡(`rustsec/audit-check`)
- [x] `APP_SECRET` 미설정 기동 경고(HTTPS면 강한 경고) · 로그인 계정 잠금은 이미 존재(`LoginThrottle`, 갭 아님)
- [x] 메트릭 엔드포인트(`/metrics`, Prometheus, `METRICS_ENABLED` 옵트인) — D-123. 에러 알림(Sentry류)은 외부 도구로 연결
- [~] 파생 사이트(20벌) 프로덕션 배포 경로 — **의도적 미진행**(포트폴리오·비운영, 승격 절차는 DERIVED-SITES.md)
- [x] `cargo deny`(라이선스/중복 의존성·소스) — CI deny 잡 (D-127) · [ ] (선택) nginx 보안헤더 이중화

**오픈 전 운영 확인** (아래 [실서버 배포 체크리스트](#실서버-배포-체크리스트) 참조 — 코드 아닌 배포 시점 항목)
- [ ] `ADMIN_INITIAL_PASSWORD`·`DB_MAX_CONNECTIONS`·`BIND_ADDR`·SMTP·`pg_dump` cron·업로드 디렉터리 (D-025 / D-027)

## 메모

- 우선순위 근거: Phase 1은 보안 부채, Phase 2는 스키마 전제 조건이라 뒤로 미루면 재작업 비용이 커짐
- 그누보드 고유 생태계(스킨 마켓, 플러그인)는 범위 외
- Phase 9+ 편입(2026-07-21): 그누보드 격차(1–8) 이후 확장을 DECISIONS.md에서만 추적하던 것을,
  세션 시작 시 현재 프론티어를 로드맵에서 즉시 파악하도록 지도로 편입 (문서 정합 점검)
