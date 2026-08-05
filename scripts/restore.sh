#!/usr/bin/env bash
# Ondol 백업 복원 — scripts/backup.sh가 만든 백업 중 하나를 골라 복원한다.
#
# ── 사용 예시 ──
#   ./scripts/restore.sh                      # BACKUP_DIR의 백업 목록을 보여주고 고르게 함
#                                              #  → 기본은 안전 모드: "${PG_DB}_restore" 라는 별도
#                                              #    DB와 "uploads-restore-<시각>/" 디렉터리에 복원한다
#                                              #    (운영 중인 DB/uploads는 건드리지 않는다)
#   ./scripts/restore.sh --live               # 확인 후 운영 DB(PG_DB)와 UPLOADS_DIR에 직접 덮어쓴다
#                                              #  (반드시 앱을 먼저 내려야 한다 — 아래 주의 참고)
#   BACKUP_DIR=/mnt/nas/ondol-backups ./scripts/restore.sh
#   ENV_FILE=/opt/ondol/.env.prod ./scripts/restore.sh --live
#
# ── env 설정 (.env에 아래 값을 두면 자동으로 읽는다 — scripts/backup.sh와 동일한 값을 공유) ──
#   BACKUP_DIR    백업이 저장된 위치 (기본 /data/ondol/backups)
#   PG_CONTAINER  postgres 컨테이너명 (기본 ondol-pg)
#   PG_USER       DB 사용자 (기본 ondol)
#   PG_DB         DB 이름 (기본 ondol) — --live 시 이 DB가 지워지고 다시 만들어진다
#   UPLOADS_DIR   업로드 디렉터리 (기본 ./uploads) — --live 시 이 경로가 백업 내용으로 교체된다
#   DATABASE_URL  PG_CONTAINER가 없을 때(로컬 postgres) psql 폴백 접속 문자열
#
# ── 주의 ──
#   --live 는 파괴적이다: 지정한 DB를 DROP 후 새로 만들어 덤프를 주입하고, UPLOADS_DIR을 통째로
#   바꿔치기한다. 반드시 앱을 먼저 내리고(docker compose stop app) 실행할 것. 기본(비-live) 모드로
#   먼저 복원 리허설을 해보고 문제없을 때만 --live를 쓰는 걸 권장한다.
#   ("백업은 복원해 봐야 백업이다" — docs/OPERATIONS.md 「복원」 절 참고)
set -euo pipefail

# ── .env 로드 (있으면) — scripts/backup.sh와 동일 규칙 ──
ENV_FILE="${ENV_FILE:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/.env}"
if [[ -f "$ENV_FILE" ]]; then
  set -a
  # shellcheck disable=SC1090
  source "$ENV_FILE"
  set +a
fi

# ── 설정 (환경변수 또는 위 .env로 덮어쓰기 가능) ──
BACKUP_DIR="${BACKUP_DIR:-/data/ondol/backups}"
PG_CONTAINER="${PG_CONTAINER:-ondol-pg}"
PG_USER="${PG_USER:-ondol}"
PG_DB="${PG_DB:-ondol}"
UPLOADS_DIR="${UPLOADS_DIR:-./uploads}"

LIVE=0
if [[ "${1:-}" == "--live" ]]; then
  LIVE=1
fi

# ── 1) 백업 목록에서 고르기 ──
mapfile -t dumps < <(ls -1t "$BACKUP_DIR"/ondol-db-*.sql.gz 2>/dev/null || true)
if [[ ${#dumps[@]} -eq 0 ]]; then
  echo "[restore] ✗ $BACKUP_DIR 에 ondol-db-*.sql.gz 백업이 없다" >&2
  exit 1
fi

echo "[restore] $BACKUP_DIR 의 백업 목록 (최신순):"
for i in "${!dumps[@]}"; do
  f="${dumps[$i]}"
  printf '  [%d] %s (%s)\n' "$((i + 1))" "$(basename "$f")" "$(du -h "$f" | cut -f1)"
done

read -rp "복원할 번호를 선택: " choice
if ! [[ "$choice" =~ ^[0-9]+$ ]] || (( choice < 1 || choice > ${#dumps[@]} )); then
  echo "[restore] ✗ 잘못된 선택: $choice" >&2
  exit 1
fi
db_dump="${dumps[$((choice - 1))]}"

# 같은 타임스탬프의 uploads tar가 있으면 같이 복원 대상에 포함
ts="$(basename "$db_dump" | sed -E 's/^ondol-db-(.+)\.sql\.gz$/\1/')"
uploads_tar="$BACKUP_DIR/ondol-uploads-$ts.tar.gz"
[[ -f "$uploads_tar" ]] || uploads_tar=""

echo "[restore] 선택: $(basename "$db_dump")${uploads_tar:+ + $(basename "$uploads_tar")}"

# ── 2) DB 복원 ──
if [[ "$LIVE" -eq 1 ]]; then
  echo "[restore] ⚠️  --live 모드: '$PG_DB' DB를 지우고 이 덤프로 교체한다."
  read -rp "정말 진행하려면 DB 이름을 그대로 입력: " confirm
  if [[ "$confirm" != "$PG_DB" ]]; then
    echo "[restore] ✗ 확인 문자열 불일치 — 취소" >&2
    exit 1
  fi
  target_db="$PG_DB"
else
  target_db="${PG_DB}_restore"
  echo "[restore] 안전 모드: 운영 DB는 건드리지 않고 '$target_db' 로 복원한다 (검증 후 교체는 docs/OPERATIONS.md 참고)."
fi

if docker exec "$PG_CONTAINER" psql -U "$PG_USER" -c \
    "DROP DATABASE IF EXISTS $target_db; CREATE DATABASE $target_db;" postgres 2>/dev/null; then
  gunzip -c "$db_dump" | docker exec -i "$PG_CONTAINER" psql -U "$PG_USER" "$target_db"
  echo "[restore] DB → $target_db 복원 완료"
else
  if [[ -n "${DATABASE_URL:-}" ]]; then
    base_url="${DATABASE_URL%/*}"
    psql "$base_url/postgres" -c "DROP DATABASE IF EXISTS $target_db; CREATE DATABASE $target_db;"
    gunzip -c "$db_dump" | psql "$base_url/$target_db"
    echo "[restore] DB(local) → $target_db 복원 완료"
  else
    echo "[restore] ✗ DB 복원 실패 — $PG_CONTAINER 없음 & DATABASE_URL 미설정" >&2
    exit 1
  fi
fi

# ── 3) uploads 복원 ──
if [[ -n "$uploads_tar" ]]; then
  if [[ "$LIVE" -eq 1 ]]; then
    echo "[restore] uploads → $UPLOADS_DIR 로 바꿔치기"
    rm -rf "$UPLOADS_DIR"
    tar -xzf "$uploads_tar" -C "$(dirname "$UPLOADS_DIR")"
  else
    restore_dir="uploads-restore-$ts"
    tar -xzf "$uploads_tar" -C .
    mv "$(basename "$UPLOADS_DIR")" "$restore_dir" 2>/dev/null || true
    echo "[restore] uploads → ./$restore_dir 에 풀었다 (검증 후 $UPLOADS_DIR로 옮길 것)"
  fi
else
  echo "[restore] (같은 시각의 uploads 백업 없음 — DB만 복원)"
fi

if [[ "$LIVE" -eq 0 ]]; then
  echo "[restore] 완료. '$target_db' 내용을 확인(users/posts 건수 등) 후 문제없으면"
  echo "[restore]   운영 DB와 교체하거나 DATABASE_URL을 잠시 이 DB로 돌려 검증하라 (docs/OPERATIONS.md 「복원」)."
fi
