# 예약·예매(좌석) 스타터 (sites/reserve)

- **기반 뼈대**: ondol-core v0.1.1 (인-레포 포트폴리오 스타터, D-111 — 별도 저장소 승격 시 DERIVED-SITES.md 절차)
- **역할**: SiteHooks(init_db)로 데모 시드 + 테마 활성 + 헤드리스용 고정 데모 OAuth 클라이언트(reserve-headless) 멱등 생성. 코어 무수정.
- **트랙 A (서버 렌더)**: `themes/reserve` — 기존 /reserve 좌석/대기열 flow(D-104) CSS 리스타일. 실행: `scripts/catalog.sh reserve`
- **트랙 B (헤드리스)**: `fronts/reserve` (Next.js, 공유 @ondol/front-lib) — `cd fronts && pnpm --filter reserve-front dev`
- **뼈대와 달라진 점**: 없음(순수 확장). 데모 자격은 고정값 — 실서비스 승격 시 교체할 것.
- **트랙 B 참고**: 회차/좌석 가용성은 공개 읽기 API(D-112), 예매 트랜잭션은 서버 flow 핸드오프
