# AI 집필·출판(리더) 스타터 (sites/studio)

- **기반 뼈대**: ondol-core v0.1.1 (인-레포 포트폴리오 스타터, D-111 — 별도 저장소 승격 시 DERIVED-SITES.md 절차)
- **역할**: SiteHooks(init_db)로 데모 시드 + 테마 활성 + 헤드리스용 고정 데모 OAuth 클라이언트(studio-headless) 멱등 생성. 코어 무수정.
- **트랙 A (서버 렌더)**: `themes/studio` — 기존 /books 리더(D-108) 세피아 리스타일 — 공개는 발행(published) 책만(2단계, D-112). 실행: `scripts/catalog.sh studio`
- **트랙 B (헤드리스)**: `fronts/studio` (Next.js, 공유 @ondol/front-lib) — `cd fronts && pnpm --filter studio-front dev`
- **뼈대와 달라진 점**: 없음(순수 확장). 데모 자격은 고정값 — 실서비스 승격 시 교체할 것.

