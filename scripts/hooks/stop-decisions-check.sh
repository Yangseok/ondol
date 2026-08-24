#!/bin/bash
# Stop 훅: 코드(src/, templates/, Cargo.toml)가 docs/DECISIONS.md 보다 최신이면
# 의사결정 기록 갱신을 요구한다. 문서를 갱신(또는 touch)하면 통과하므로 무한 루프 없음.
cd "$(git rev-parse --show-toplevel 2>/dev/null || pwd)" || exit 0

input=$(cat)
# 이미 이 훅 때문에 한 번 이어서 작업한 경우는 통과 (무한 루프 방지 2중 장치)
if [ "$(echo "$input" | jq -r '.stop_hook_active // false')" = "true" ]; then
  exit 0
fi

[ -f docs/DECISIONS.md ] || exit 0

# git 워킹트리 기준 감시 대상 경로에 uncommitted 변경이 전혀 없으면 즉시 스킵.
# (mtime만 보면 다른 세션의 과거 커밋 때문에 오탐 발생 — run-tests.sh와 동일한 이유)
if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  dirty=$(git status --porcelain -- crates sites templates Cargo.toml 2>/dev/null)
  [ -z "$dirty" ] && exit 0
fi

changed=$(find crates sites templates Cargo.toml -newer docs/DECISIONS.md 2>/dev/null | head -1)
if [ -n "$changed" ]; then
  jq -n '{decision:"block", reason:"코드가 docs/DECISIONS.md 보다 최신입니다. 이번 세션에 새로운 기술/아키텍처 의사결정이 있었다면 docs/DECISIONS.md 에 D-번호로 기록하고(필요시 docs/ARCHITECTURE.md 도 갱신), 새 결정이 없었다면 `touch docs/DECISIONS.md` 만 실행해 검토 완료 표시를 하세요. 그 후 작업을 마치면 됩니다."}'
  exit 0
fi
exit 0
