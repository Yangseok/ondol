# AI 집필·출판(리더) 스타터 (sites/studio)

- **기반 뼈대**: ondol-core v0.1.1 (인-레포 포트폴리오 스타터, D-111 — 별도 저장소 승격 시 DERIVED-SITES.md 절차)
- **역할**: SiteHooks(init_db)로 데모 시드 + 테마 활성 + 헤드리스용 고정 데모 OAuth 클라이언트(studio-headless) 멱등 생성. 코어 무수정. 구현은 `src/lib.rs`, `src/main.rs` 는 띄우기만 한다.
- **트랙 A (서버 렌더)**: `themes/studio` — 기존 /books 리더(D-108) 세피아 리스타일 — 공개는 발행(published) 책만(2단계, D-112). 실행: `scripts/catalog.sh studio`
- **트랙 B (헤드리스)**: `fronts/studio` (Next.js, 공유 @ondol/front-lib) — `cd fronts && pnpm --filter studio-front dev`
- **작업대**(D-330): `/desk/{id}` — 회차 상태, 하루 목표와 기록, 일정표. `src/desk.rs`(화면·저장), `src/daily.rs`(하루 기록 계산, 1분마다), `templates/desk/`, `templates/studio/site_nav.html`(메뉴), `static/`(바이너리에 들어간다), `i18n/`(`dk.` 문구 ko·en·ja).
  - 표: `studio_section_stage`, `studio_goals`, `studio_daily_log`. `init_db` 가 만든다. 되돌리기는 `DROP TABLE studio_section_stage, studio_goals, studio_daily_log`.
  - 꼭 둘 것: `SITE_TEMPLATE_DIR=sites/studio/templates`, `SITE_I18N_DIR=sites/studio/i18n`. 없으면 `/desk` 가 500 이고 메뉴에도 나오지 않는다. 하루의 경계는 `SITE_TIMEZONE`(기본 Asia/Seoul).
  - 시험: `cargo test -p studio`, `cd e2e && npx playwright test studio`(이 사이트를 띄운다. DB 를 주지 않으면 `ondol_studio`).
- **뼈대와 달라진 점**: 없음(순수 확장). 데모 자격은 고정값 — 실서비스 승격 시 교체할 것.

