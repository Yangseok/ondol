#!/bin/bash
# SessionStart 훅: 세션 시작 시 아키텍처/의사결정 문서를 읽도록 컨텍스트를 주입한다.
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0

decisions=$(grep '^## D-' docs/DECISIONS.md 2>/dev/null | sed 's/^## //' | paste -sd ';' - | sed 's/;/; /g')
ctx="[rBoard 세션 시작 체크리스트] 작업 전에 docs/ARCHITECTURE.md 와 docs/DECISIONS.md 를 반드시 읽으세요. 새로운 기술/아키텍처 의사결정이 내려지면 즉시 docs/DECISIONS.md 에 D-번호로 기록하고, 구조 변경 시 docs/ARCHITECTURE.md 도 갱신하세요. 기존 결정 목록: ${decisions:-없음}"

jq -n --arg c "$ctx" '{hookSpecificOutput:{hookEventName:"SessionStart",additionalContext:$c}}'
