<div align="center">

# 🔥 Ondol

**Rust로 만든 따뜻한 올인원 CMS** — 게시판·상점·위키·블로그, 그리고 AI 저작 스튜디오까지 한 지붕 아래.

[English](README.md) · [日本語](README.ja.md) · [한국어](README.ko.md)

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)
![PostgreSQL](https://img.shields.io/badge/PostgreSQL-16-336791?logo=postgresql&logoColor=white)

</div>

> **온돌(Ondol)** — 집을 데우는 한국 전통 난방처럼, *커뮤니티가 모여 사는 따뜻한 한 공간*을 지향합니다.
> 그누보드에서 영감을 받아 Rust로 새로 지었습니다.

Rust의 "CMS"는 대부분 단일 목적(정적 사이트 생성기·포럼·블로그)입니다.
**Ondol은 비어 있던 자리를 채웁니다 — 단일 바이너리로 도는, 워드프레스/그누보드급 동적 CMS.**
메모리 안전하고, 빠르고, 셀프호스팅이 쉽습니다.

---

## 스크린샷


| 게시판 | 관리자 대시보드 | AI 저작 스튜디오 |
|:---:|:---:|:---:|
| ![Board](docs/screenshots/board.png) | ![Admin](docs/screenshots/admin.png) | ![AI Studio](docs/screenshots/ai-studio.png) |

---

## 기능

- 📋 **게시판** — 카테고리, 대댓글, 게시판별 권한 레벨, 포인트, 비밀글, 공지, 태그, 첨부, 통합검색
- 👥 **회원 & RBAC** — 레벨 제도, 역할 그룹, 자동 등업, 휴면/탈퇴 유예, 게시판 다중 관리자
- 🛒 **상점** — 상품·옵션, 장바구니, 주문, 재고, 배송비, 운송장, 후기, 포인트 (영카트 대응)
- 📚 **위키 & 블로그** — 버전 관리·접근제어 위키, 게시판 엔진을 재사용한 블로그 스킨
- 🤖 **AI 저작 스튜디오** — 장편 자동 집필(목차→집필→검토→발행) + 관리자 글쓰기 보조. **로컬 Ollama/클라우드** 추상화, **API 키 암호화 저장**
- 🛡️ **보안** — CSRF, 인프로세스 WAF(봇·스캐너 차단), RBAC, OAuth2(PKCE·리프레시·웹훅·OpenAPI), SSRF 차단, AES-256-GCM 시크릿 암호화, bcrypt 블로킹풀 격리
- 🔎 **SEO** — OpenGraph/Twitter, JSON-LD(Article/Product/Breadcrumb), sitemap·robots, 사적 페이지 noindex
- ⚡ **현대적 SSR** — Tera 서버렌더 + **htmx 아일랜드**(목록 검색/페이지·댓글이 전체 새로고침 없이 갱신)
- 🧩 **파생 사이트용 뼈대** — `SiteHooks` + 템플릿 오버레이로 코어를 건드리지 않고 새 서비스 확장
- 🧰 **운영 준비** — 버전드 스키마 마이그레이션(기동 시 자동 적용), 구조화 로깅(`tracing`), i18n 골격, 설문·FAQ·1:1문의·쪽지·알림·메일 템플릿·접속 통계

## 기술 스택

| 영역 | 선택 |
|------|------|
| 언어/런타임 | Rust + Tokio |
| 웹 프레임워크 | Axum 0.8 |
| 데이터 접근 | SeaORM(단순) + sqlx(조인/집계) |
| 데이터베이스 | PostgreSQL 16 (+ pgvector, 선택) |
| 템플릿 | Tera (SSR) + htmx |
| 세션 | tower-sessions (PostgreSQL 저장) |

## 빠른 시작

```bash
# 1. 설정
cp .env.example .env          # DB·포트·업로드 용량·SMTP·APP_SECRET 등 수정

# 2. 개발용 DB (PostgreSQL 16)
docker compose up -d

# 3. 실행
cargo run                     # http://127.0.0.1:3000
```

관리자 계정은 `admin`이며, 초기 비밀번호는 최초 기동 시 콘솔에 **1회** 출력됩니다
(`.env`의 `ADMIN_INITIAL_PASSWORD`로 지정 가능). 새로 설치한 경우 브라우저 첫 접속 시
**설치 마법사**(`/setup`)가 열립니다 — 콘솔 비밀번호로 인증한 뒤 사이트명과 관리자 새 비밀번호를
정하면 됩니다. 스키마는 기동 시 자동 생성·마이그레이션됩니다.

## 문서

- [아키텍처](docs/ARCHITECTURE.md) · [의사결정(ADR)](docs/DECISIONS.md) · [로드맵](docs/ROADMAP.md)
- 배포: [CI/CD (Docker + GHCR)](docs/DEPLOY-CICD.md) · [네이티브 (systemd)](docs/DEPLOY.md) · [운영·업데이트](docs/OPERATIONS.md)
- [파생 사이트](docs/DERIVED-SITES.md) · [테마 시스템](docs/THEME-SYSTEM.md)

## 파생 사이트 (포트폴리오 스타터, D-111)

저장소 안에 10종의 스타터가 있고, 각각 **트랙 A(서버 렌더 Tera 테마) + 트랙 B(헤드리스 Next.js)** 두 벌로
하나의 백엔드 위에서 동작합니다 — 10유형 × 2트랙 = 20벌.
상세: [docs/DERIVED-CATALOG.md](docs/DERIVED-CATALOG.md) · 사이트별 메모는 `sites/<id>/docs/SITE.md`.

### 포트 · 접속 URL

| id | 유형 · 벤치마크 | 트랙 A (서버 렌더) | 트랙 B (헤드리스) |
|---|---|---|---|
| `community` | 갤러리 커뮤니티 · 디시인사이드 | http://127.0.0.1:3001/board/gd | http://127.0.0.1:3101 |
| `forum` | 토론 Q&A · Discourse | http://127.0.0.1:3002/board/ask | http://127.0.0.1:3102 |
| `blog` | 에디토리얼 블로그 · Ghost/Medium | http://127.0.0.1:3003/board/log | http://127.0.0.1:3103 |
| `magazine` | 다저자 매거진 · NYT/Verge | http://127.0.0.1:3004/board/feature | http://127.0.0.1:3104 |
| `wiki` | 문서·위키 · Notion/Nextra | http://127.0.0.1:3005/wiki | http://127.0.0.1:3105 |
| `shop` | 쇼핑몰 · Shopify/Apple | http://127.0.0.1:3006/shop | http://127.0.0.1:3106 |
| `jobs` | 구인구직 · 잡코리아/원티드 | http://127.0.0.1:3007/board/jobs | http://127.0.0.1:3107 |
| `realestate` | 부동산 매물 · 직방/다방 | http://127.0.0.1:3008/board/listings | http://127.0.0.1:3108 |
| `reserve` | 예약·예매 · 인터파크/에어비앤비 | http://127.0.0.1:3009/reserve | http://127.0.0.1:3110 |
| `studio` | 집필·리더 · Substack/리디 | http://127.0.0.1:3010/books | http://127.0.0.1:3111 |

백엔드는 3001–3010, 프런트는 3101–3111 포트를 씁니다(`reserve` 프런트만 3110). 위 트랙 A URL은
콘텐츠 화면을 가리키며, 트랙 B 홈은 `/`입니다. 모든 사이트 헤더에 KO/EN/JA 언어 전환기가 있습니다.

### 개별 실행

트랙 B 프런트는 자기 트랙 A 백엔드에 붙으므로, 백엔드를 먼저 띄웁니다.

```bash
# 트랙 A (서버 렌더) — 백엔드 3001–3010, DB ondol_<id> (자동 생성)
scripts/catalog.sh reserve
#   최초 기동 시 admin 임시 비밀번호를 콘솔에 1회 출력합니다 (D-027):
#     "최초 관리자 계정 생성: admin / <랜덤>" — 이 값으로 로그인하거나, 미리 지정:
#     ADMIN_INITIAL_PASSWORD=admin123 scripts/catalog.sh reserve

# 트랙 B (헤드리스) — Next.js dev 서버 3101–3111 (위 백엔드가 떠 있어야 함)
cd fronts && pnpm install          # 최초 1회
pnpm --filter reserve-front dev    # 또는: cd fronts/reserve && pnpm dev
```

### 20벌 한 번에 실행

`scripts/portfolio-e2e.sh`가 백엔드·프런트 전부를 함께 오케스트레이션합니다. 일회용
`ondol_<id>_e2e` DB를 쓰므로(데모 DB `ondol_<id>`는 건드리지 않음) 관리자 로그인은 **admin / admin123** 고정입니다.

```bash
scripts/portfolio-e2e.sh up       # 빌드 + DB 재생성 + 20서버 기동 (~1–2분)
scripts/portfolio-e2e.sh status   # 200 이면 준비 완료
scripts/portfolio-e2e.sh down     # 전부 정리

scripts/portfolio-e2e.sh up start # dev 대신 프로덕션 빌드 서빙 (사전 cd fronts && <id> build 필요)
```

두 경로 모두 전제: `docker compose up -d`(PostgreSQL + Redis), 트랙 B는 `fronts/`에서 `pnpm install`.
20벌 링크를 모은 한 페이지 색인은 `docs/PORTFOLIO.html`에 있습니다.

> **결제 (shop):** 무통장 입금은 기본 동작하고, 카드 PG(토스페이먼츠·포트원)는 샌드박스 키를 넣은 뒤
> **/admin/payments**에서 게이트웨이별로 활성화합니다 — [docs/PAYMENTS.md](docs/PAYMENTS.md) 참고.

## 기여

이슈·PR 환영합니다. 제출 전 테스트를 돌려주세요:

```bash
docker compose up -d
cargo test --workspace
```

## 라이선스

[MIT](LICENSE) © Yangseok

**번들 서드파티:** [htmx](https://htmx.org/) (0BSD) · [TOAST UI Editor](https://ui.toast.com/tui-editor) (MIT)
