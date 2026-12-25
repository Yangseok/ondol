# Ondol E2E 테스트 (Playwright)

실제 브라우저로 **사용자 액션(등록·작성·수정·삭제)을 끝까지 수행**하며 검증하는 end-to-end 테스트.
페이지 도달성(smoke)부터 게시글/게시판/메뉴/위키/상점/문의/신고의 전체 CRUD, AI 게이팅, 테마·스킨
핫스왑 설치, 헤드리스 API까지 덮는다.

> cargo 통합 테스트(`crates/ondol-core/tests`)가 서버 내부 로직을 검증한다면, 이 E2E는
> **실제 렌더된 화면 + 폼 제출 + JS(에디터·모달)** 까지 포함한 브라우저 관점을 검증한다.

## 사전 준비

```bash
# 1) PostgreSQL (저장소 루트에서)
docker compose up -d

# 2) E2E 의존성 + 브라우저 (e2e/ 에서)
cd e2e
npm install
npx playwright install chromium
```

서버는 **자동 기동**된다(`playwright.config.ts`의 webServer가 `cargo run` 실행, 이미 떠 있으면 재사용).
수동으로 먼저 띄워도 된다: 저장소 루트에서 `cargo run`.

## 실행

```bash
cd e2e
npm test                 # 전체 실행 (headless)
npm run test:headed      # 브라우저 보면서
npm run test:ui          # Playwright UI 모드(디버깅)
npm test -- board-post   # 특정 스펙만
npm run report           # 마지막 HTML 리포트 열기
```

기본 대상은 `http://127.0.0.1:3000`. 다른 주소면 `BASE_URL=... npm test`.
관리자 계정은 `ADMIN_USER`(기본 admin)·`ADMIN_PW`(기본 admin123) 환경변수로 바꾼다.

## 구조

```
playwright.config.ts   설정(webServer 자동기동, 순차 실행, 트레이스)
global-setup.ts        관리자 로그인 → .auth/admin.json (storageState 재사용)
fixtures.ts            ADMIN_STATE 경로
helpers.ts             login/registerUser/fillEditor/solveCaptcha/uniq
fixtures/test-skin.zip 스킨 설치 테스트용 패키지
tests/
  smoke.spec.ts            공개+관리자 GET 페이지 도달성(<400)
  auth.spec.ts             회원가입/로그인/로그아웃/실패/중복
  board-post.spec.ts       글 작성→조회→수정→댓글 작성/삭제→글 삭제
  admin-board.spec.ts      게시판 생성→공개 노출→수정→삭제
  admin-menu.spec.ts       메뉴 생성→노출→삭제
  wiki.spec.ts             위키 생성→조회→편집→히스토리
  shop.spec.ts             카테고리/상품 생성→상점 노출→장바구니→삭제
  reports-inquiries.spec.ts 문의 접수→삭제, 글 신고→삭제
  ai-gating.spec.ts        관리자 AI 모달 / 일반회원 차단
  appearance.spec.ts       스킨 zip 핫스왑 설치→적용→삭제
  headless.spec.ts         /api/site 공개 JSON
  profile.spec.ts          프로필 수정 / 비밀번호 변경+재로그인 / 회원 탈퇴 / 아바타 업로드
  post-actions.spec.ts     추천(게이팅)/스크랩/임시저장/대댓글/복사
  admin-content.spec.ts    게시판그룹·FAQ·CMS페이지 CRUD / 회원 포인트 지급
  messages.spec.ts         쪽지 전송(회원A→B)→읽음→삭제
  polls.spec.ts            설문 생성→홈에서 투표→결과→삭제
  shop-order.spec.ts       상품→장바구니→체크아웃→주문→취소→삭제
  wiki-lock-revert.spec.ts 위키 잠금/해제 + 이전 판 되돌리기
  roles.spec.ts            RBAC 권한 그룹 생성→삭제 (D-048)
  notifications.spec.ts    댓글 → 글쓴이 알림 → 목록 → 모두 읽음 (D-011)
  wiki-approval.spec.ts    승인 설정 → 비관리자 편집 대기 → 관리자 승인 (D-047)
  promotions.spec.ts       자동등업 규칙 → 재평가 → 등업 알림 (D-058)
  mail.spec.ts             메일 발송 — 다중 수신자 선택/전체 + 큐 적재 (D-027)
  bulk-delete.spec.ts      게시판·FAQ 일괄삭제(다중 선택→한 번에)
  permissions.spec.ts      쓰기 레벨 게이팅 — 공지(10) 불가 / 자유(2) 가능 (D-019)
  secret-post.spec.ts      비밀글 — 작성자·관리자만 열람, 타 회원 차단
  waf.spec.ts              차단 UA 규칙 → 해당 UA 403, 일반 UA 통과 (D-040)
  oauth.spec.ts            개발자앱 발급→client_credentials 토큰→공개 API (D-057)
  seo.spec.ts              게시글 JSON-LD + OG 메타 / sitemap·robots (D-041)
  remember-me.spec.ts      로그인 유지 → 영속 쿠키 (D-017)
  visitor-stats.spec.ts    접속자 통계 차트·분포·최근접속 (D-029)
  promo.spec.ts            팝업·배너 생성→노출→삭제 (D-023)
  email-flows.spec.ts      이메일 인증 가입 게이팅 + 비번찾기 요청 (D-022/D-017)
  email-verify-imap.spec.ts 실제 인증 메일을 IMAP으로 받아 토큰으로 가입 완료 (env 게이트)
  password-reset-imap.spec.ts 비번 재설정 메일 IMAP 수신 → 새 비번 → 새 비번 로그인 (env 게이트)
  shop-extras.spec.ts      상품옵션→옵션주문→운송장→구매후기 (D-033)
  comments-extra.spec.ts   비밀댓글 접근제어 + 댓글 좋아요
  board-features.spec.ts   공지 고정 / 카테고리 필터 / 태그 페이지
  errors.spec.ts           없는 경로 404(웹 HTML / API JSON) (D-060)
  attachment.spec.ts       첨부 업로드/다운로드 + 에디터 이미지 업로드
  read-level.spec.ts       읽기 레벨 게이팅 — 글 보기 (D-019)
  guest-cart.spec.ts       비회원 장바구니 → 로그인 병합 (D-032)
  oauth-advanced.spec.ts   쓰기 스코프 승인 + 토큰 introspect/revoke (D-057)
  order-lifecycle.spec.ts  주문 재고 차감 + 상태 전이 (D-033)
  gallery-skin.spec.ts     갤러리 스킨 렌더 (D-066)
  multi-admin.spec.ts      게시판 부관리자 권한 (D-049)
  mail-templates.spec.ts   메일 템플릿 편집 + 변수 치환(IMAP 실증) (D-068)
  order-mail.spec.ts       주문 완료 → 구매자 메일 큐 적재 (D-068)
  webhook-ssrf.spec.ts     웹훅 등록 SSRF 차단(내부 IP) + 공인 IP 등록 (D-059)
  rss-comment-report.spec.ts RSS 피드 item 노출 (D-041) + 댓글 신고→신고목록
  manual-promote.spec.ts   관리자 수동 등업(그룹 부여)→강등(그룹 제거) (D-058)
  studio.spec.ts           AI 저작 스튜디오 — 프로젝트 생성·기획·목차/발행 화면·md/인쇄 export·권한 (D-070)
```

총 126 테스트(52 스펙, IMAP 게이트 3건 포함). AI 목차 생성·집필은 LLM 의존이라 e2e가 아닌 cargo 통합테스트(`tests/studio.rs`)가 검증한다.

### 실제 메일 인증 라운드트립 (선택)

`email-verify-imap.spec.ts`는 인증 메일을 **IMAP으로 직접 받아** 토큰을 꺼내 가입을 완료한다.
실제 SMTP 발송 + IMAP 수신이 가능한 환경에서만 의미가 있어, 아래 환경변수가 모두 있을 때만 실행되고
없으면 자동 skip된다. (자격증명은 코드에 넣지 말고 환경변수로 — `.env`처럼 커밋 금지)

```bash
IMAP_HOST=mail.example.com IMAP_USER=cs IMAP_PASS='***' IMAP_MAILBOX=cs@example.com \
  npm test -- email-verify-imap
# IMAP_PORT(기본 993), IMAP_SECURE(기본 true)
```

> 전제: 실행 중인 서버가 **실제 SMTP**로 발송해야 메일이 `IMAP_MAILBOX`에 도착한다.
> (webServer 자동기동의 더미 SMTP에서는 메일이 안 가므로, 실제 SMTP가 설정된 서버를 띄워두고 실행)

> **메일 테스트**: `playwright.config.ts`의 webServer가 더미 SMTP env를 주입해 메일러를
> 활성화한다(실제 발송 없음 — 127.0.0.1:2525). 이미 떠 있는 서버를 재사용(reuseExistingServer)하는
> 경우 SMTP가 없으면 mail.spec은 자동 skip된다.

## 파생 포트폴리오 스위트 (portfolio/, D-111)

파생 사이트 20벌(백엔드 10 × 트랙 A/B)의 **유형별 핵심 플로우**를 검증하는 별도 스위트.
코어 스위트와 달리 서버 자동 기동이 없고, 오케스트레이션 스크립트가 20개 서버를 관리한다.

```bash
# 원샷: 전용 DB(ondol_<id>_e2e) 재생성 → 백엔드 10(3001~3010) + 프런트 10(next dev 3101~3111)
#       기동 → 스위트 실행 → 전부 정리
scripts/portfolio-e2e.sh test

# 개발 중: 띄워 두고 반복 실행 (스펙은 런 간 멱등하게 작성돼 있다)
scripts/portfolio-e2e.sh up            # up [dev|start|none]
cd e2e && npx playwright test -c portfolio.config.ts [--grep reserve]
scripts/portfolio-e2e.sh down

# Lighthouse/성능 측정: 프로덕션 빌드를 서빙한다 (사전 fronts pnpm build 필요)
scripts/portfolio-e2e.sh up start      # next start (3101~3111), 백엔드는 동일
```

```
portfolio.config.ts      설정(외부 오케스트레이션 전제, 파일 간 병렬 workers:4)
portfolio/_helpers.ts    포트 맵/loginContext/freshUserContext/apiToken/langSwitchTest
portfolio/<유형>.spec.ts  유형별 1파일 — 트랙 A 핵심 플로우 + 트랙 B 렌더·언어 전환 + API 계약
```

커버리지(44 테스트): 유형별 시드 콘텐츠 렌더, 카테고리/거래유형/직군 칩 필터(?cat=),
jobs 지원 플로우(가입→지원→중복 차단), reserve 3형태(숙박 예약→내 예약→취소 / 정원 신청→취소 /
좌석맵), studio 공개 서재(게스트 열람, D-108 2단계), realestate 지도 계약(geo.json)과 Leaflet
가격핀, 데모 OAuth 클라이언트 API 계약(board/reserve/book:read, D-112), 트랙 B 전 앱 언어
전환(/lang/en → 303 + 쿠키 + `<html lang>`, D-111 §6).

전제: `docker compose up -d`(ondol-pg), `fronts/`에 `pnpm install`, 포트 3001~3010·3101~3111 비어 있을 것.
관리자 비밀번호는 스크립트가 `ADMIN_INITIAL_PASSWORD`로 고정(admin/admin123, `ADMIN_PW`로 변경 가능).

## 설계 메모

- **자기정리(self-clean)**: 각 테스트는 고유 이름(`uniq()`)의 데이터를 만들고 끝에서 삭제해 dev DB 오염을 최소화한다.
- **순차 실행**(`workers:1`): 공유 dev DB라서 액션 테스트는 직렬화한다.
- **멀티 액터**: 사용자 간 상호작용(쪽지·알림·신고·승인·등업)은 각 사용자를 별도 컨텍스트로 띄워
  검증한다. 컨텍스트는 쿠키가 격리돼 세션이 서로 독립적이다(여러 사용자 동시 로그인은 정상·간섭 없음).
  관리자+회원 혼합 테스트는 `helpers.adminContext()`로 관리자를 그 테스트 안에서 새로 로그인시켜
  자체완결적으로 만든다.
- **storageState 재사용**: 관리자 단독 테스트는 global-setup에서 1회 로그인한 storageState를 재사용한다.

## 스튜디오

`npx playwright test studio` 처럼 스튜디오 스펙을 골라 돌리면 `sites/studio` 를 띄운다(D-330). 작업대(`studio-desk`)는 그 사이트에만 있어 전체 실행에서는 빠지고, CI 가 따로 돌린다. `DATABASE_URL` 을 주지 않으면 `ondol_studio_e2e` 를 쓴다 — 없으면 먼저 만든다(`docker exec ondol-pg createdb -U ondol ondol_studio_e2e`). 예약 공개는 서버의 1분 작업을 그대로 기다리므로 그 테스트 하나가 1~3분 걸린다. `E2E_SITE=main|studio` 로 직접 고를 수도 있다.
