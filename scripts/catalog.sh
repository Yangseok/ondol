#!/usr/bin/env bash
# 파생 포트폴리오 스타터 실행 헬퍼 (D-111).
#   scripts/catalog.sh <id>
# 하는 일: 사이트 전용 DB 생성(없으면) → 해당 .env 로드 → cargo run -p <id>
#
# 전제: docker compose up -d (개발용 PostgreSQL) 가 떠 있어야 한다.
# 각 스타터는 sites/<id>/.env.<id>.example 을 본보기로 .env.<id> 를 둔다.
set -euo pipefail

ID="${1:-}"
if [[ -z "$ID" ]]; then
  echo "사용법: scripts/catalog.sh <id>   (예: community, forum, shop, ...)" >&2
  exit 1
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ENV_FILE="$ROOT/.env.$ID"
EXAMPLE="$ROOT/sites/$ID/.env.$ID.example"

if [[ ! -d "$ROOT/sites/$ID" ]]; then
  echo "사이트 크레이트가 없습니다: sites/$ID" >&2
  exit 1
fi

# .env.<id> 가 없으면 예시에서 만든다
if [[ ! -f "$ENV_FILE" && -f "$EXAMPLE" ]]; then
  cp "$EXAMPLE" "$ENV_FILE"
  echo "생성: .env.$ID (예시에서 복사) — 필요하면 값 수정 후 다시 실행하세요."
fi

# DATABASE_URL 에서 DB 이름 뽑아 없으면 생성 (PostgreSQL, D-002)
if [[ -f "$ENV_FILE" ]]; then
  set -a; # shellcheck disable=SC1090
  source "$ENV_FILE"; set +a
fi
DB_NAME="${DATABASE_URL##*/}"; DB_NAME="${DB_NAME%%\?*}"
if [[ -n "${DB_NAME:-}" ]]; then
  # 로컬 createdb → 실패/부재 시 개발용 도커 컨테이너(ondol-pg, docker compose)로 폴백. 이미 있으면 무시(멱등)
  if command -v createdb >/dev/null 2>&1 && createdb "$DB_NAME" 2>/dev/null; then
    echo "DB 생성: $DB_NAME"
  elif docker exec ondol-pg createdb -U ondol "$DB_NAME" 2>/dev/null; then
    echo "DB 생성(docker ondol-pg): $DB_NAME"
  fi
fi

# 해당 .env 를 이 프로세스 환경으로 로드해 실행 (dotenvy 도 .env 를 읽지만 파일명이 .env.<id> 라 명시 로드)
echo "실행: cargo run -p $ID  ($DATABASE_URL)"
cd "$ROOT"
exec env $( [[ -f "$ENV_FILE" ]] && grep -v '^\s*#' "$ENV_FILE" | grep -v '^\s*$' | xargs ) cargo run -p "$ID"
