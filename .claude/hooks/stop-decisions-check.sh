#!/bin/bash
# Stop 훅: 코드(src/, templates/, Cargo.toml)가 docs/DECISIONS.md 보다 최신이면
# 의사결정 기록 갱신을 요구한다. 문서를 갱신(또는 touch)하면 통과하므로 무한 루프 없음.
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0

input=$(cat)
# 이미 이 훅 때문에 한 번 이어서 작업한 경우는 통과 (무한 루프 방지 2중 장치)
if [ "$(echo "$input" | jq -r '.stop_hook_active // false')" = "true" ]; then
  exit 0
fi

[ -f docs/DECISIONS.md ] || exit 0

changed=$(find crates sites templates Cargo.toml -newer docs/DECISIONS.md 2>/dev/null | head -1)
if [ -n "$changed" ]; then
  jq -n '{decision:"block", reason:"코드가 docs/DECISIONS.md 보다 최신입니다. 이번 세션에 새로운 기술/아키텍처 의사결정이 있었다면 docs/DECISIONS.md 에 D-번호로 기록하고(필요시 docs/ARCHITECTURE.md 도 갱신), 새 결정이 없었다면 `touch docs/DECISIONS.md` 만 실행해 검토 완료 표시를 하세요. 그 후 작업을 마치면 됩니다."}'
  exit 0
fi
exit 0
