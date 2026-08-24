# Ondol CMS — 작업 지침

그누보드 스타일의 Rust CMS (Axum + PostgreSQL + SeaORM/sqlx 하이브리드 + Tera).

## 프로젝트 성격 (중요 — D-026)

**이 저장소는 여러 서비스의 뼈대(베이스 스켈레톤)다.** 이 베이스 위에서 파생 서비스들을 만든다.
따라서 모든 설계·구현은 다음을 우선한다:

- **범용성**: 특정 서비스에만 필요한 하드코딩 금지 — 설정(.env, site_settings)이나 명확한 확장 지점으로
- **이식성**: 파생 프로젝트가 그대로 복제해 시작할 수 있도록, 외부 의존(키·호스트 등)은 전부 .env로
- **문서 완결성**: 파생 시점에 이 저장소의 docs/만 읽으면 구조를 파악할 수 있어야 함
- **구조 (D-031)**: `crates/ondol-core`(뼈대 라이브러리) + `sites/main`(레퍼런스 사이트).
  파생 사이트는 SiteHooks·템플릿 오버레이로만 확장하고 코어는 수정 금지 — `docs/DERIVED-SITES.md` 참고

## 세션 시작 시 필수

작업을 시작하기 전에 **반드시 아래 세 문서를 읽는다**:

1. `docs/ARCHITECTURE.md` — 현재 구조, 스택, 코딩 컨벤션
2. `docs/DECISIONS.md` — 지금까지의 기술 의사결정(D-001~)과 미해결 과제
3. `docs/ROADMAP.md` — 그누보드 대비 기능 격차와 구현 우선순위 (다음 작업이 표시됨, 완료 시 체크)

기존 결정과 충돌하는 변경을 하기 전에는 반드시 해당 결정(D-번호)을 확인하고,
번복이 필요하면 사용자와 합의 후 DECISIONS.md에 번복 기록을 남긴다.

## 에이전트 하네스 호환 (D-264)

이 저장소는 Claude Code와 Codex 모두에서 동일한 라이프사이클 훅을 사용한다.
작업 규약의 단일 진입점은 `AGENTS.md`이고, 세션 시작·의사결정 점검·자동 테스트 스크립트는
`scripts/hooks/`에서 공유한다. 도구별 설정은 `.claude/settings.json`과 `.codex/hooks.json`만
다르게 연결하며 로직을 복제하지 않는다.

## 의사결정 기록 규칙 (필수)

- 세션 중 **새로운 기술/아키텍처 결정**(라이브러리 선택, 스키마 변경, 패턴 도입, 보안 정책 등)이 내려지면
  **즉시 `docs/DECISIONS.md`에 D-번호를 증가시켜 추가**한다 (날짜/결정/이유/대안 형식).
- 구조가 바뀌면 `docs/ARCHITECTURE.md`도 함께 갱신한다.
- 코드만 바뀌고 새 결정이 없는 세션이면 `touch docs/DECISIONS.md`로 검토 완료 표시를 한다
  (Stop 훅이 코드와 문서의 수정 시각을 비교한다).

## 라이프사이클 문서 동기화 (D-039)

`docs/LIFECYCLE.html`은 시스템 라이프사이클(기동/요청처리/백그라운드/종료 + 미들웨어·보안 계층)을 시각화한 자기완결 문서다.
다음 중 하나라도 바뀌면 **같은 커밋에서 `docs/LIFECYCLE.html`을 함께 수정**하고 상단 "최종 갱신" 날짜를 갱신한다:
미들웨어 계층 구성/순서, `run()` 기동 시퀀스, `build_app()` 조립, 백그라운드 워커(주기/추가/삭제), 종료 처리, DDD 계층 흐름, 보안 계층 동작.

## 핵심 규칙 (요약 — 상세는 docs/ 참고)

- **TDD (D-035/D-036/D-103)**: 도메인 규칙(불변식·분기·계산)이 2개 이상인 기능은
  `domain/`·`application/`에 **테스트를 먼저 작성**(가짜 리포지토리, DB 무의존) 후 구현한다.
  핸들러 직결·미들웨어·워커의 로직도 순수 함수로 분리 가능하면 분리해 단위 테스트를 붙인다.
  진행 현황과 경계 기준은 `docs/DDD-MIGRATION.md` 참고
- 단순 CRUD는 SeaORM(`state.db`), 조인/집계/검색은 sqlx(`state.pool`, `$n` 바인딩) — D-003
- DB는 PostgreSQL만 사용. SQLite 문법(`?`, AUTOINCREMENT 등) 금지 — D-002
- 시간은 TIMESTAMPTZ(UTC) 저장, 템플릿에서 `timezone="Asia/Seoul"` 표시 — D-006
- 삭제 정합성은 FK ON DELETE CASCADE에 의존 — D-005
- **모든 사용자 노출 문구는 i18n 카탈로그 키로** — 한국어 하드코딩 금지 (D-093). 상세는 `docs/I18N.md`:
  - 템플릿: `{{ t(key="ns.key", lang=lang) }}` / 핸들러: `i18n::translate(&ui_lang(&state,&session).await, key)` (얼럿·플래시·에러 응답 포함)
  - 신규 문구는 `i18n/{ko,en,ja}.json` **세 파일 모두**에 추가(파리티 테스트가 강제). 보간은 `{name}` + `replace`
  - 저장 데이터(사유·알림)는 `key\u{1f}params`로 저장 → 표시 시점 `humanize`. API(api/*) 메시지는 영어 고정
  - CI 게이트 2종이 templates/·skins/·src/handlers/의 한국어 재유입을 차단 — 우회 금지, 처음부터 키로 작성

## 실행

```bash
docker compose up -d   # 개발용 PostgreSQL
cargo run              # http://127.0.0.1:3000 (admin / 초기 비밀번호는 최초 기동 콘솔 출력 — D-027)
```
