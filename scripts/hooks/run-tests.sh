#!/bin/bash
# Stop 훅 (D-034 / ROADMAP Phase 8 자동 테스트, D-103 감지 확대):
# 작업을 마칠 때 cargo test 를 자동 실행한다. 실패하면 결과를 보여주고 작업을 막아
# 수동 클릭 테스트를 대체한다. 감시 대상 파일 변경이 없으면 건너뛴다(불필요한 빌드 방지).
# .rs 외에 템플릿/스킨/정적 자산/i18n JSON/마이그레이션 SQL도 감지한다 — i18n 파리티
# 테스트나 템플릿 렌더 테스트가 .rs 변경 없이도 돌아야 하기 때문(D-103).
cd "$(git rev-parse --show-toplevel 2>/dev/null || pwd)" || exit 0

input=$(cat)
# 이 훅 때문에 이어서 작업 중이면 통과 (무한 루프 방지)
if [ "$(echo "$input" | jq -r '.stop_hook_active // false')" = "true" ]; then
  exit 0
fi

# git 워킹트리 기준 감시 대상 경로에 uncommitted 변경이 전혀 없으면 즉시 스킵.
# (mtime만 보면 다른 세션의 과거 커밋 때문에 파일이 마커보다 "최신"으로 보여
#  아무것도 안 고친 세션에서도 오탐 재실행되는 문제가 있었음)
if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  dirty=$(git status --porcelain -- crates sites templates skins static 2>/dev/null)
  [ -z "$dirty" ] && exit 0
fi

marker=".hooks/.last-test-ok"
# 마지막 성공 이후 감시 대상 변경이 없으면 재실행하지 않는다
if [ -f "$marker" ]; then
  changed=$(find crates sites templates skins static \
    \( -name '*.rs' -o -name '*.json' -o -name '*.html' -o -name '*.js' \
       -o -name '*.css' -o -name '*.sql' \) \
    -newer "$marker" 2>/dev/null | head -1)
  [ -z "$changed" ] && exit 0
fi

output=$(cargo test --workspace --quiet 2>&1)
if [ $? -ne 0 ]; then
  reason=$(printf '자동 테스트(cargo test) 실패 — 작업을 마치기 전에 고쳐야 합니다:\n\n%s' "$(echo "$output" | tail -40)")
  jq -n --arg r "$reason" '{decision:"block", reason:$r}'
  exit 0
fi

touch "$marker"
exit 0
