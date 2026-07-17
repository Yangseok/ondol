# 매거진(편집형) 스타터 (sites/magazine)

- **기반 뼈대**: ondol-core v0.1.1 (인-레포 포트폴리오 스타터, D-111 — 별도 저장소 승격 시 DERIVED-SITES.md 절차)
- **역할**: SiteHooks(init_db)로 데모 시드 + 테마 활성 + 헤드리스용 고정 데모 OAuth 클라이언트(magazine-headless) 멱등 생성. 코어 무수정.
- **트랙 A (서버 렌더)**: `themes/magazine` — 마스트헤드·커버 스토리·카드 그리드 board.html 오버라이드. 실행: `scripts/catalog.sh magazine`
- **트랙 B (헤드리스)**: `fronts/magazine` (Next.js, 공유 @ondol/front-lib) — `cd fronts && pnpm --filter magazine-front dev`
- **뼈대와 달라진 점**: 없음(순수 확장). 데모 자격은 고정값 — 실서비스 승격 시 교체할 것.

