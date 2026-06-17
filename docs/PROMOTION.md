# 자동 등업(승급) 시스템 — 설계/구현 문서 (D-058)

> 조건(누적 포인트·활동량·가입기간)을 충족한 회원에게 **더 높은 rank의 시스템 그룹을
> 자동 부여**한다. 결정 배경은 [DECISIONS.md](DECISIONS.md) D-058, 권한 모델은
> [ARCHITECTURE.md](ARCHITECTURE.md) "권한 모델" 절을 함께 본다.

## 1. 핵심 아이디어

등업의 실체는 **`user_groups` 행 추가**다. rank 비교 로직(D-046)·RBAC 그룹(D-048)을
한 줄도 바꾸지 않고 그 위에 얹는다. 회원 실효 rank = 보유 그룹 rank 최댓값이므로,
더 높은 rank 그룹에 넣으면 게시판/위키 접근 등급이 자동으로 올라간다.

## 2. 데이터 모델

```
promotion_rules     "이 그룹을 받으려면 4개 조건을 모두(AND) 충족해야 한다"
  target_group_id   대상 그룹 (member_groups FK, UNIQUE — 그룹당 규칙 1개)
  min_points        누적 포인트 (users.point) 이상
  min_posts         작성 글 수 이상
  min_comments      작성 댓글 수 이상
  min_days          가입 후 경과일 이상
  is_active         규칙 사용 여부
  auto              true=자동 부여 / false=관리자 승인 큐 경유
  sort_order        표시 순서

promotion_history   승급/강등 감사 로그 (+ 통지 근거 + 중복 방지)
  user_id, group_id
  kind              'auto' | 'manual' | 'demote'
  note, created_at
```

설정 키(`site_settings`):
- `promotion_allow_demote` (기본 `0`) — 자동 강등 토글
- `promotion_bonus_point` (기본 `0`) — 등업 축하 포인트

## 3. 판정 로직 (순수 도메인 — `domain/promotion.rs`, TDD)

- `Stats { points, posts, comments, days }` — 회원의 현재 활동 집계
- `Rule { target_rank, min_*, auto }`
- `qualifies(rule, stats)` — 4조건 모두 "이상"
- `best_promotion(rules, stats, current_rank)` — 충족 + `auto` 규칙 중 `target_rank`가
  현재보다 높고 가장 높은 것(여러 단계 동시 충족 시 최고 단계로 점프)
- `demotion_target(rules, stats)` — 강등 토글 on일 때 충족 가능한 최고 rank

DB/HTTP 무의존 → 경계값을 단위 테스트로 빠르게 검증한다.

## 4. 적용 유스케이스 (`application/promote_member.rs`)

`evaluate(state, user_id)` 단일 진입점:
1. stats 집계(point / COUNT(posts) / COUNT(comments) / now-created_at)
2. 현재 rank = 보유 그룹 rank 최댓값
3. `best_promotion` → 대상 있으면 `user_groups` INSERT + `promotion_history(auto)` +
   알림 + (설정 시) 축하 포인트
4. `auto=false` 규칙 충족분은 부여 대신 승인 큐에 노출
5. 강등 토글 on이면 `demotion_target` 적용 — **단, 자동부여(kind='auto')분만 회수**
   (관리자가 수동 임명한 그룹은 보호)

**비용 가드**: 다음 단계 `min_points` 미만이면 무거운 집계 전에 조기 반환.

## 5. 트리거

| 시점 | 위치 | 잡는 조건 |
|------|------|-----------|
| 글 작성 직후 | `handlers/post.rs`(비초안·회원) | 포인트·글수 |
| 댓글 작성 직후 | `handlers/comment.rs`(회원) | 포인트·댓글수 |
| 로그인 직후 | `handlers/user.rs::login` | 가입기간 등 시간 조건 따라잡기 |
| 전체 재평가 | `/admin/promotions` 버튼 | 규칙 변경 후 소급 적용 |

트리거는 best-effort(실패해도 본 요청을 막지 않음, 로그만).

## 6. 관리 UI

- `/admin/promotions` (`Capability::Members`) — 규칙 CRUD + 승인 큐 + 전체 재평가 버튼
- 회원 상세 — "다음 등급까지" 현황 + 수동 승급/강등 버튼 + 등업 이력
- `/admin/settings` — 자동 강등 토글 + 축하 포인트

## 7. 회원 체감

- 프로필(마이페이지)에 "다음 등급까지" 진행 바(포인트/글/댓글/일수 각 충족률)
- 등업 순간 알림(D-011) + (설정 시) 축하 포인트

## 8. 강등 정책 (토글)

- 기본 off: 단조 증가(한 번 오른 등급 유지) — 사용자 반발 없음, 운영 단순
- on: 재평가 시 자동부여 그룹 중 더 이상 충족 못 하는 것 회수(`kind='demote'` + 알림).
  수동 임명 그룹은 보호.

## 9. 후속 옵션 (필요 시)

- OR 결합·게시판별 글 수 조건 (현재는 AND + 전체 글/댓글 수)
- 야간 배치 재평가 워커(`maintenance.rs`)로 시간 조건 자동 반영
- 단계별 뱃지/타이틀 표시
