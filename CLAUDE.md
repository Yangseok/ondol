# rBoard CMS — 작업 지침

그누보드 스타일의 Rust CMS (Axum + PostgreSQL + SeaORM/sqlx 하이브리드 + Tera).

## 세션 시작 시 필수

작업을 시작하기 전에 **반드시 아래 두 문서를 읽는다**:

1. `docs/ARCHITECTURE.md` — 현재 구조, 스택, 코딩 컨벤션
2. `docs/DECISIONS.md` — 지금까지의 기술 의사결정(D-001~)과 미해결 과제
3. `docs/ROADMAP.md` — 그누보드 대비 기능 격차와 구현 우선순위 (다음 작업이 표시됨, 완료 시 체크)

기존 결정과 충돌하는 변경을 하기 전에는 반드시 해당 결정(D-번호)을 확인하고,
번복이 필요하면 사용자와 합의 후 DECISIONS.md에 번복 기록을 남긴다.

## 의사결정 기록 규칙 (필수)

- 세션 중 **새로운 기술/아키텍처 결정**(라이브러리 선택, 스키마 변경, 패턴 도입, 보안 정책 등)이 내려지면
  **즉시 `docs/DECISIONS.md`에 D-번호를 증가시켜 추가**한다 (날짜/결정/이유/대안 형식).
- 구조가 바뀌면 `docs/ARCHITECTURE.md`도 함께 갱신한다.
- 코드만 바뀌고 새 결정이 없는 세션이면 `touch docs/DECISIONS.md`로 검토 완료 표시를 한다
  (Stop 훅이 코드와 문서의 수정 시각을 비교한다).

## 핵심 규칙 (요약 — 상세는 docs/ 참고)

- 단순 CRUD는 SeaORM(`state.db`), 조인/집계/검색은 sqlx(`state.pool`, `$n` 바인딩) — D-003
- DB는 PostgreSQL만 사용. SQLite 문법(`?`, AUTOINCREMENT 등) 금지 — D-002
- 시간은 TIMESTAMPTZ(UTC) 저장, 템플릿에서 `timezone="Asia/Seoul"` 표시 — D-006
- 삭제 정합성은 FK ON DELETE CASCADE에 의존 — D-005

## 실행

```bash
docker compose up -d   # 개발용 PostgreSQL
cargo run              # http://127.0.0.1:3000 (admin/admin123)
```
