#!/usr/bin/env bash
# CI 프리플라이트 (D-135) — push 전에 GitHub Actions(.github/workflows/ci.yml)의 게이트를
# 로컬에서 그대로 재현한다. CI에서 빨간불 나기 전에 여기서 잡는 게 목적.
#
#   scripts/preflight.sh          # 빠른 게이트(clippy·test·deny) — 기본
#   scripts/preflight.sh --full   # + 커버리지 + e2e (느림, CI와 동일 범위)
#   scripts/preflight.sh --cov     # + 커버리지만
#   scripts/preflight.sh --e2e     # + e2e만
#
# 핵심: CI와 **똑같은 플래그**로 돌린다 — 특히 `--workspace`(코어만 돌리면 사이트 크레이트의
# clippy 경고를 놓친다)와 `--locked`(Cargo.lock 불일치를 잡는다). D-134가 정확히 이걸로 샜다.
#
# 전제: docker compose up -d (PostgreSQL). 커버리지/일부 테스트는 DB가 필요하다.
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

FULL=0 COV=0 E2E=0
for a in "$@"; do case "$a" in
  --full) FULL=1;; --cov) COV=1;; --e2e) E2E=1;;
  *) echo "알 수 없는 옵션: $a" >&2; exit 2;;
esac; done
[[ $FULL == 1 ]] && { COV=1; E2E=1; }

FAILED=()
step() { # 이름 명령...
  local name="$1"; shift
  echo ""
  echo "▸ $name"
  echo "  \$ $*"
  if "$@"; then
    echo "  ✓ $name"
  else
    echo "  ✗ $name — 실패"
    FAILED+=("$name")
  fi
}

# ── test 잡 ─────────────────────────────────────────────
step "clippy (test 잡)" cargo clippy --workspace --all-targets --locked -- -D warnings
step "test (test 잡)"   cargo test --workspace --locked

# ── deny 잡 ─────────────────────────────────────────────
if command -v cargo-deny >/dev/null 2>&1; then
  step "cargo-deny (deny 잡)" cargo deny check advisories licenses bans sources
else
  echo ""; echo "▸ cargo-deny 미설치 — 건너뜀 (설치: cargo install cargo-deny --locked)"
fi

# ── coverage 잡 (옵션, 느림) ────────────────────────────
if [[ $COV == 1 ]]; then
  if command -v cargo-llvm-cov >/dev/null 2>&1; then
    step "coverage (coverage 잡)" cargo llvm-cov -p ondol-core --locked --fail-under-lines 70
  else
    echo ""; echo "▸ cargo-llvm-cov 미설치 — 건너뜀 (설치: cargo install cargo-llvm-cov --locked)"
  fi
fi

# ── e2e 잡 (옵션, 느림) ─────────────────────────────────
if [[ $E2E == 1 ]]; then
  step "build (e2e 선행)" cargo build --locked
  if [[ -d e2e/node_modules ]]; then
    step "e2e playwright" bash -c "cd e2e && npx playwright test"
  else
    echo ""; echo "▸ e2e/node_modules 없음 — 건너뜀 (준비: cd e2e && npm ci && npx playwright install chromium)"
  fi
fi

echo ""
echo "════════════════════════════════════════════"
if [[ ${#FAILED[@]} -eq 0 ]]; then
  echo "✓ 프리플라이트 통과 — push 해도 CI가 통과할 가능성이 높다."
  exit 0
else
  echo "✗ 실패한 게이트: ${FAILED[*]}"
  echo "  push 전에 위 항목을 고치세요."
  exit 1
fi
