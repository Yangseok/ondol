# GEO(생성형 엔진 최적화) 관리자 기능 설계 (D-110)

> 뼈대(D-026) 위의 모든 파생 서비스가 **생성형 AI(ChatGPT·Perplexity·Google AI Overviews·
> Claude 등)에게 어떻게 읽히고 인용될지**를 관리자가 직접 통제하게 하는 실행 문서다.
> SEO(D-041/D-042)가 "검색엔진이 색인·랭킹하게" 하는 것이라면, GEO는 **"AI가 내 콘텐츠를
> 근거로 인용·추천하게 (또는 학습에 쓰지 못하게)"** 하는 것이다. 구현은 P1 → P2 → P3
> 단계로 나누며, P1만으로도 관리자 기능으로 완결성이 있다.
>
> **상태 (2026-07-15)**: **P1~P3 전 단계 구현 완료**. 구현 상세와 설계 대비 의식적
> 변경 2건(점검기 동기 처리, `.md` 평문 추출)은 DECISIONS.md D-110 참고.

## 1. 문제 정의 — GEO는 SEO와 무엇이 다른가

| 레버 | SEO (D-041/D-042, 구현됨) | GEO (이 문서) |
|---|---|---|
| 크롤러 접근 | robots.txt — `User-agent: *` 단일 정책(하드코딩) | **AI 봇별 정책** — 학습봇과 검색/인용봇을 구분해 허용/차단 |
| 사이트 안내 | sitemap.xml (URL 나열) | **llms.txt** — LLM용 마크다운 사이트 안내서(신흥 표준) |
| 기계 소비 | HTML + JSON-LD | **클린 마크다운 본문** — AI 에이전트가 파싱하기 좋은 형태 |
| 콘텐츠 신호 | Article/Product/WebSite JSON-LD | 요약(TL;DR)·Q&A 구조(`FAQPage`)·저자 신뢰(E-E-A-T, `sameAs`) |
| 측정 | 접속자 통계(D-029, UA 기록) | **AI 봇 크롤링 + AI 서비스發 유입(referrer)** 분리 집계 |

핵심 관점: AI 봇은 목적이 셋으로 갈리고, 운영자는 목적별로 다른 정책을 원한다.

- **학습(training)**: 모델 학습용 수집 — GPTBot, ClaudeBot, Google-Extended, CCBot,
  Applebot-Extended, Bytespider, meta-externalagent … "내 콘텐츠가 모델에 흡수되는 것"이
  싫으면 차단. 트래픽 유입 효과는 없다.
- **검색/인용(search)**: AI 검색의 색인·인용 — OAI-SearchBot, Claude-SearchBot,
  PerplexityBot … 허용하면 AI 답변에 **출처 링크로 노출**된다(= GEO의 유입 경로).
- **사용자 대행(user)**: 사용자가 "이 페이지 읽어줘"라고 시킬 때의 실시간 fetch —
  ChatGPT-User, Claude-User, Perplexity-User, meta-externalfetcher … 사실상 방문자의
  브라우저에 준한다.

전형적 운영 정책은 "학습 차단 + 검색/인용·대행 허용"이지만, 뼈대의 기본값은 **전부
허용(중립)**으로 두고 파생/운영에서 선택한다 (D-026 — 뼈대는 특정 정책을 강요하지 않는다).

## 2. 현행 자산과 격차

재사용할 자산 (전부 구현돼 있음):

- **robots.txt가 이미 핸들러** (`handlers/feed.rs::robots`) — DB 정책 기반 생성으로 전환 용이
- **JSON-LD 인프라** (`seo::ld_json` + base.html 중앙화, D-041/D-042) — 스키마 추가는 컨텍스트 주입만
- **site_settings** 키-값 저장 + `/admin/settings` 편집 패턴 (D-041 검색엔진 인증 메타와 동형)
- **AI 프리셋·용도배정** (D-071) — "요약 생성"·"GEO 점검" 같은 새 용도(purpose)를 얹는 구조가 이미 있음
- **WAF** (D-040, UA 규칙) — robots.txt는 신사협정이므로 강제 차단은 WAF에 연동
- **접속자 통계** (D-029, UA·referrer 기록) — AI 봇/AI 유입 분류만 얹으면 대시보드가 됨
- **헤드리스 API** (D-066 P4) — 마크다운 본문 제공의 기반

격차: AI 봇을 구분하는 정책 계층·llms.txt·측정 분류가 전무. robots.txt는 코드 수정 없이는
바꿀 수 없다(파생 사이트마다 코어 수정 필요 — D-026 위반 상태).

## 3. 설계 원칙

1. **카탈로그는 코드, 정책은 DB.** 알려진 AI 봇 목록(이름·소속·분류·설명 키)은 코드 상수
   (`domain/geo.rs`)로 — 파생 사이트가 그대로 물려받고, 새 봇 등장 시 코어 업데이트로 전파.
   봇별 허용/차단 선택만 `site_settings`(JSON 1키)에 저장한다.
2. **도메인 규칙은 순수 함수로** (D-036/D-103, TDD 먼저):
   `정책 → robots.txt 렌더`, `UA → AI 봇 분류`, `referrer → AI 서비스 판별`,
   `사이트 구조 → llms.txt 조립`. 전부 DB 무의존이라 단위 테스트가 저렴하다.
3. **robots.txt는 표명, WAF는 강제.** 차단 선택은 robots.txt에 표명하는 것이 기본이고,
   "강제 차단" 옵션을 켜면 해당 UA를 WAF 규칙으로도 밀어 넣는다(무시하는 봇 대응).
   이중 구조는 CSRF의 세션+미들웨어(D-016), 예약의 Redis+PG 유니크(D-104)와 같은 정신.
4. **모든 관리자 문구는 i18n 키** (D-093) — 봇 설명문 포함, ko/en/ja 3파일 동시 추가.
5. **단계 도입**: P1(접근 정책·llms.txt) → P2(콘텐츠 신호) → P3(측정·AI 점검).
   각 단계가 독립 커밋/결정으로 완결된다.

## 4. 도메인 모델 (`domain/geo.rs` — 순수, TDD)

```
BotCategory   Training | Search | UserAgent   — 봇의 목적 분류
KnownBot      { name: "GPTBot", operator: "OpenAI", category, desc_key }  — 코드 상수 카탈로그
BotPolicy     { blocked: BTreeSet<String> }   — 차단할 봇 이름 집합 (기본 공집합 = 전부 허용)
```

**카탈로그 초기 수록** (운영사 공식 문서 기준, 추가는 상수 배열에 원소 추가):

| 분류 | 봇 (운영사) |
|---|---|
| 학습 | GPTBot(OpenAI), ClaudeBot(Anthropic), Google-Extended(Google), CCBot(Common Crawl), Applebot-Extended(Apple), Bytespider(ByteDance), meta-externalagent(Meta), Amazonbot(Amazon) |
| 검색/인용 | OAI-SearchBot(OpenAI), Claude-SearchBot(Anthropic), PerplexityBot(Perplexity), DuckAssistBot(DuckDuckGo) |
| 사용자 대행 | ChatGPT-User(OpenAI), Claude-User(Anthropic), Perplexity-User(Perplexity), meta-externalfetcher(Meta), MistralAI-User(Mistral) |

**불변식/규칙** (단위 테스트 먼저 작성할 목록):

- `render_robots(policy, disallow_paths, site_url)` — 차단 봇마다
  `User-agent: {bot}\nDisallow: /` 블록, 이어서 `User-agent: *` + 기존 사적 경로
  Disallow(현행 `feed.rs` 목록을 상수로 승격) + `Sitemap:` 줄. 정책이 비면 현행 출력과
  **바이트 동일**(회귀 없음 보장). 봇 이름은 카탈로그에 있는 것만 수용(임의 문자열 주입 차단).
- `classify_ai_agent(ua: &str) -> Option<&KnownBot>` — UA 부분 문자열 매칭(대소문자 무시).
  일반 브라우저 UA는 None. Google-Extended는 **UA가 아니라 robots 토큰**이므로 분류 대상 제외
  (카탈로그에 `ua_match: Option<&str>`로 구분).
- `ai_referrer(referrer: &str) -> Option<AiService>` — chatgpt.com, perplexity.ai,
  gemini.google.com, claude.ai, copilot.microsoft.com 등 호스트 매칭 (P3에서 사용).
- `compose_llms_txt(site, sections, intro_md, extra_md)` — `# 사이트명` + `> 설명` +
  섹션(공개 게시판·페이지·위키·상점 등) 링크 목록 + 관리자 추가 마크다운. H1은 정확히 1개.

## 5. 데이터 모델 — 신규 테이블 없음

`site_settings`(기존 키-값)만 사용한다. 봇 카탈로그가 코드 상수이므로 테이블이 과하다.

| 키 | 값 | 단계 |
|---|---|---|
| `geo_bot_blocked` | 차단 봇 이름 JSON 배열 `["GPTBot","CCBot"]` (기본 `[]`) | P1 |
| `geo_bot_enforce` | `"1"`이면 차단 봇 UA를 WAF 규칙으로도 강제 (기본 꺼짐) | P1 |
| `geo_llms_enabled` | `"1"`이면 `/llms.txt` 제공 (기본 켜짐) | P1 |
| `geo_llms_intro` | llms.txt 머리말 마크다운 (비면 사이트 설명 사용) | P1 |
| `geo_llms_extra` | llms.txt 하단 추가 섹션 마크다운 | P1 |
| `geo_org_sameas` | 조직 프로필 URL JSON 배열 → 홈 Organization `sameAs` | P2 |

## 6. 라우트·화면

### 공개 라우트 (feed.rs 옆, 동형 패턴)

- `GET /llms.txt` — `compose_llms_txt` 결과 (`text/markdown; charset=utf-8`).
  섹션 소스는 sitemap과 동일한 공개성 기준(list_level ≤ 1 게시판, 공개 페이지, 위키·상점·FAQ·예약 인덱스).
- `GET /robots.txt` — 기존 라우트가 `geo_bot_blocked`를 읽어 `render_robots`로 생성.
  site_settings 1회 조회 추가(요청당 SELECT 1 — 측정 우선 원칙 D-074, 문제 시 캐시).

### 관리자 `/admin/geo` (독립 페이지 — 봇 테이블 + 미리보기 + 편집기라 설정 섹션엔 과밀)

```
┌ AI 크롤러 정책 ─────────────────────────────────────┐
│ [분류 일괄] 학습봇 전체 차단 □   검색/인용봇 전체 차단 □   │
│ ┌─────────┬────────┬──────────────┬──────┐          │
│ │ 봇       │ 운영사  │ 목적(설명)     │ 차단  │          │
│ │ GPTBot  │ OpenAI │ 모델 학습 수집  │ [✓]  │ …        │
│ └─────────┴────────┴──────────────┴──────┘          │
│ □ 강제 차단(WAF 연동) — robots.txt 무시 봇에 403        │
│ ▸ robots.txt 미리보기 (저장 전 실시간, render_robots 재사용) │
├ llms.txt ──────────────────────────────────────────┤
│ □ 제공  머리말(markdown) [textarea]                    │
│         추가 섹션(markdown) [textarea]                 │
│ ▸ llms.txt 미리보기                                    │
└────────────────────────────────────────────────────┘
```

- `GET /admin/geo` (RequireCap: 설정 관리 — D-048 스코프는 기존 설정과 동일 계열)
- `POST /admin/geo/bots` / `POST /admin/geo/llms` — 저장 후 리다이렉트(+플래시, i18n)
- 분류 일괄 토글은 JS 없이도 동작하는 폼(개별 체크박스 묶음) — 관리자 UI 관례(D-053) 준수

## 7. 단계별 범위

### P1 — AI 크롤러 정책 + llms.txt (구현 완료 2026-07-15)

1. ✅ `domain/geo.rs`: 카탈로그 상수 + `BotPolicy` + `render_robots` + `enforced_ua_blocks`
   + `compose_llms_txt` (테스트 먼저 — §4 불변식, 단위 7). `classify_ai_agent`/`ai_referrer`는
   소비자(P3 측정)가 생길 때 추가 — YAGNI로 P1에선 제외.
2. ✅ `feed.rs::robots` 정책 반영 전환 + `/llms.txt` 라우트 + WAF `is_exempt`에 `/llms.txt`.
3. ✅ `/admin/geo` 화면(`handlers/admin/geo.rs` + `templates/admin/geo.html`)·저장 핸들러
   (`axum_extra::Form`으로 다중 체크박스) + i18n 24키×3언어 + 설정 카테고리 nav 링크.
4. ✅ WAF 연동: `security/rules.rs`가 `geo_bot_enforce=1`일 때 `enforced_ua_blocks`를
   WAF `ua_block`에 합류 (규칙 캐시(D-085) 무효화 경로 재사용).
5. ✅ 문서: DECISIONS.md D-110·ARCHITECTURE.md(모듈 표·트리·feed) 갱신.

### P2 — 콘텐츠 신호 (구현 완료 2026-07-15)

- ✅ 홈 Organization JSON-LD에 `sameAs`(`geo_org_sameas`) 주입 — `/admin/geo` 줄 단위
  입력, http(s)만 수용. E-E-A-T 신호 중 최저비용.
- ✅ FAQ 목록에 `FAQPage` JSON-LD — 답변은 태그 제거 평문. Q&A 구조는 AI 인용률에
  가장 효과가 큰 형식.
- ✅ 게시물 **요약(TL;DR)**: D-037 블로그 스킨 전용이던 `posts.summary`를 전 게시판
  공통으로 노출(신규 컬럼 불필요) — 상세 상단 `.post-summary` 박스, `og:description`/
  JSON-LD `description`은 기존 배선 재사용. AI 채움은 기존 ai-bar의 `data-ai-summary`
  타깃 연결(D-064 위젯이 이미 지원 — 별도 용도 배정 불필요했음).
- ✅ 공개 글 클린 마크다운 `GET /post/{id}.md`: 익명 공개 기준(read_level ≤ 1,
  비밀·임시저장 제외)만 404 은닉으로 제공. HTML→MD 의존성 대신 블록 경계 보존
  평문 추출(`seo::html_to_plain`). axum 라우터가 `{id}.md` 접미를 거부해
  `/post/{id}` 문자열 디스패처(`view_dispatch`)로 분기.

### P3 — 측정 + GEO 점검기 (구현 완료 2026-07-15)

- ✅ 접속자 통계(D-029) 확장: `classify_ai_agent`로 AI 봇 크롤링 추이, `ai_referrer`
  (호스트 접미 일치 — 경로 문자열 오탐 방지)로 AI 서비스發 유입 추이를 "AI 크롤러·유입"
  차트 탭 + 30일 합계 표 2종으로. **정책 변경 → 인용 유입 변화**의 피드백 루프 완성.
- ✅ GEO 점검기: `/admin/geo`에서 글 번호로 감사 — 체크리스트 6항목(질문-답변 구조·
  요약·소제목·수치/출처·최신성·자기완결성) ✅/⚠️ 판정 + 우선순위 개선안 3, UI 언어로
  응답. admin_assist 프리셋(D-071)·일일 쿼터 재사용. **잡 큐(D-109) 대신 동기 호출** —
  단일 페이지 감사는 /ai/assist와 동급 길이이고 잡 큐는 책 전용 인프라라 범용화가 과설계.

## 8. 검증 계획

- **단위 (테스트 먼저, D-103)**: `render_robots`(빈 정책=현행 동일 / 차단 블록 생성 /
  카탈로그 외 이름 거부), `classify_ai_agent`(각 분류 대표 UA + 브라우저 UA None +
  대소문자), `ai_referrer`, `compose_llms_txt`(H1 1개·링크 목록·intro/extra 반영).
- **통합**: `/admin/geo` 비관리자 차단, 봇 차단 저장 → robots.txt에 블록 반영,
  `geo_llms_enabled` 토글 → `/llms.txt` 200/404, 강제 차단 켬 → 차단 UA 요청 403(WAF).
- **E2E (선택)**: admin 로그인 → GPTBot 차단 체크 → robots.txt 텍스트 확인 시나리오 1건.

## 9. 미결(구현 시 결정)

- robots.txt의 site_settings 조회를 요청마다 할지, WAF 규칙 캐시(D-085)처럼 캐시할지 —
  **측정 후 결정** (D-074). robots.txt 트래픽은 미미해 우선 직조회.
- 책 리더(D-108) 2단계 대중 공개 시: 공개 책을 sitemap·llms.txt에 포함 + `Article`
  JSON-LD — BOOK-READER.md의 공개 단계 설계에 위임.
- llms-full.txt(전체 본문 병합)는 표준 정착 추이를 보고 후속 검토 — 초기 범위 제외.
