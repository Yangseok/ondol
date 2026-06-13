#!/bin/bash
# Stop 훅 (D-034 / ROADMAP Phase 8 자동 테스트):
# 작업을 마칠 때 cargo test 를 자동 실행한다. 실패하면 결과를 보여주고 작업을 막아
# 수동 클릭 테스트를 대체한다. Rust 소스 변경이 없으면 건너뛴다(불필요한 빌드 방지).
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0

input=$(cat)
# 이 훅 때문에 이어서 작업 중이면 통과 (무한 루프 방지)
if [ "$(echo "$input" | jq -r '.stop_hook_active // false')" = "true" ]; then
  exit 0
fi

marker=".claude/.last-test-ok"
# 마지막 성공 이후 .rs 변경이 없으면 재실행하지 않는다
if [ -f "$marker" ]; then
  changed=$(find crates sites -name '*.rs' -newer "$marker" 2>/dev/null | head -1)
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
