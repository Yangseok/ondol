#!/bin/bash
# 스튜디오 개선 루프의 기계 관문 (docs/STUDIO-LOOP.md).
# 사용법: scripts/studio-gate.sh quick|full|stage
set -euo pipefail
cd "$(dirname "$0")/.."

level="${1:-quick}"
logs=".omc/studio-loop/gate"
# 통과한 테스트가 이보다 적으면 실패 — 테스트가 지워지거나 묶음에서 빠진 것을 잡는다 (2026-12-25 기준 결과).
MIN_PASSED=1443
# 오래 걸리는 묶음. 나머지와 다른 DB 에서 동시에 돈다.
SLOW="promotion studio comments social"

guard_tests() {
  # 새로 추가된 줄에 건너뛰기·미완성 표시가 있으면 실패 — 관문을 느슨하게 만들어 통과하는 것을 막는다.
  local added
  added=$({ git diff HEAD -- crates sites e2e/tests templates
    git ls-files --others --exclude-standard -- crates sites e2e/tests templates |
      while IFS= read -r f; do git diff --no-index -- /dev/null "$f" || true; done; } |
    grep -E '^\+' | grep -E '#\[ignore|todo!\(|unimplemented!\(|test\.(skip|only)|describe\.(skip|only)' || true)
  if [ -n "$added" ]; then
    printf '건너뛴 테스트 또는 미완성 코드가 추가됐다:\n%s\n' "$added" >&2
    return 1
  fi
}

test_all() {
  local base slow=() rest=() f name fail=0 passed
  base="${TEST_DATABASE_URL:-$(sed -n 's/^TEST_DATABASE_URL=//p' .env)}"
  base="${base:-postgres://ondol:ondol@localhost:5432/ondol_test}"
  for f in crates/*/tests/*.rs sites/*/tests/*.rs; do
    [ -e "$f" ] || continue
    name=$(basename "$f" .rs)
    case " $SLOW " in
      *" $name "*) slow+=(--test "$name") ;;
      *) rest+=(--test "$name") ;;
    esac
  done
  mkdir -p "$logs"
  cargo test --workspace --locked --no-run
  # DB 접속 상한(100)을 나눠 쓰도록 묶음마다 동시 실행 수를 줄인다.
  TEST_DATABASE_URL="${base}_slow" RUST_TEST_THREADS=5 \
    cargo test --workspace --locked --no-fail-fast "${slow[@]}" >"$logs/slow.log" 2>&1 &
  local slow_pid=$!
  { TEST_DATABASE_URL="$base" RUST_TEST_THREADS=5 \
      cargo test --workspace --locked --no-fail-fast --lib --bins --examples "${rest[@]}" &&
    cargo test --workspace --locked --doc; } >"$logs/rest.log" 2>&1 || fail=1
  wait "$slow_pid" || fail=1
  passed=$(cat "$logs"/{slow,rest}.log | awk '/^test result/{n+=$4} END{print n+0}')
  echo "통과한 테스트: $passed (하한 $MIN_PASSED)"
  if [ "$fail" -ne 0 ] || [ "$passed" -lt "$MIN_PASSED" ]; then
    grep -hE '^test .*FAILED|panicked at|^error' "$logs"/{slow,rest}.log | head -60 >&2 || true
    echo "전체 테스트 실패. 기록: $logs" >&2
    return 1
  fi
}

guard_tests
case "$level" in
  quick)
    cargo clippy -p ondol-core -p studio --all-targets --locked -- -D warnings
    cargo test -p ondol-core --locked --lib --test studio --test books --test i18n --test public_contract
    cargo test -p studio --locked
    ;;
  full | stage)
    cargo clippy --workspace --all-targets --locked -- -D warnings
    test_all
    if [ "$level" = stage ]; then
      cargo llvm-cov -p ondol-core --locked --fail-under-lines 70 --summary-only
      (cd e2e && npx playwright test studio)
    fi
    ;;
  *)
    echo "사용법: $0 quick|full|stage" >&2
    exit 2
    ;;
esac
echo "관문 통과: $level"
