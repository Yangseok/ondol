# 커뮤니티(디시형 갤러리) 스타터 (sites/community)

- **기반 뼈대**: ondol-core v0.1.1 (인-레포 포트폴리오 스타터, D-111 — 별도 저장소 승격 시 DERIVED-SITES.md 절차)
- **역할**: SiteHooks(init_db)로 데모 시드 + 테마 활성 + 헤드리스용 고정 데모 OAuth 클라이언트(community-headless) 멱등 생성. 코어 무수정.
- **트랙 A (서버 렌더)**: `themes/community` — 갤러리 배너·고밀도 리스트·개념글(🔥) board.html 오버라이드. 실행: `scripts/catalog.sh community`
- **트랙 B (헤드리스)**: `fronts/community` (Next.js, 공유 @ondol/front-lib) — `cd fronts && pnpm --filter community-front dev`
- **뼈대와 달라진 점**: 없음(순수 확장). 데모 자격은 고정값 — 실서비스 승격 시 교체할 것.

