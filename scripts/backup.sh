#!/usr/bin/env bash
# Ondol 정기 백업 (프로덕션 하드닝) — DB(pg_dump) + 업로드 파일 + 보존(retention).
#
# ── 사용 예시 ──
#   ./scripts/backup.sh                       # .env(또는 ENV_FILE)를 읽어 기본 설정으로 1회 백업
#   BACKUP_DIR=/mnt/nas/ondol-backups ./scripts/backup.sh   # 저장 위치만 즉석에서 덮어쓰기
#   ENV_FILE=/opt/ondol/.env.prod ./scripts/backup.sh       # 다른 .env를 명시적으로 지정
#
#   cron 예시 (매일 03:30, /opt/ondol 에 저장소가 있다고 가정):
#     30 3 * * *  cd /opt/ondol && ./scripts/backup.sh >> /var/log/ondol-backup.log 2>&1
#
# ── env 설정 (.env에 아래 값을 두면 자동으로 읽는다 — 없으면 스크립트 상단 기본값 사용) ──
#   BACKUP_DIR    백업 저장 위치 (기본 /data/ondol/backups). DB와 다른 디스크/오프사이트 권장.
#   PG_CONTAINER  postgres 컨테이너명 (기본 ondol-pg, docker-compose.prod.yml 기준)
#   PG_USER       DB 사용자 (기본 ondol)
#   PG_DB         DB 이름 (기본 ondol)
#   UPLOADS_DIR   업로드 디렉터리 (기본 ./uploads) — compose의 UPLOADS_DIR과 일치시킬 것
#   KEEP_DAYS     보존 일수 — 이 일수를 초과한 백업 파일은 자동 삭제 (기본 14)
#   DATABASE_URL  PG_CONTAINER가 없을 때(로컬 postgres) pg_dump 폴백 접속 문자열 — .env에 이미 있음
#
# 동작: docker compose 의 ondol-pg 에서 gzip 압축 덤프 + uploads/ tar + N일 초과분 정리.
# "백업은 복원해 봐야 백업이다" — 복원은 scripts/restore.sh (docs/OPERATIONS.md 참고).
set -euo pipefail

# ── .env 로드 (있으면) — BACKUP_DIR/PG_*/KEEP_DAYS/DATABASE_URL 등을 여기서 읽는다.
#    다른 파일을 쓰려면 ENV_FILE=/path/to/.env 로 지정.
ENV_FILE="${ENV_FILE:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/.env}"
if [[ -f "$ENV_FILE" ]]; then
  set -a
  # shellcheck disable=SC1090
  source "$ENV_FILE"
  set +a
fi

# ── 설정 (환경변수 또는 위 .env로 덮어쓰기 가능) ──
BACKUP_DIR="${BACKUP_DIR:-/data/ondol/backups}"     # 백업 저장 위치(가급적 DB와 다른 디스크/오프사이트 동기 대상)
PG_CONTAINER="${PG_CONTAINER:-ondol-pg}"            # postgres 컨테이너명(compose.prod)
PG_USER="${PG_USER:-ondol}"
PG_DB="${PG_DB:-ondol}"
UPLOADS_DIR="${UPLOADS_DIR:-./uploads}"             # compose 의 UPLOADS_DIR 과 일치시킬 것
KEEP_DAYS="${KEEP_DAYS:-14}"                        # 보존 일수(초과분 삭제)

ts="$(date +%Y%m%d-%H%M%S)"
mkdir -p "$BACKUP_DIR"

echo "[backup] $ts 시작 → $BACKUP_DIR"

# ── 1) DB 덤프 (컨테이너 내부 pg_dump → 호스트로 gzip) ──
db_out="$BACKUP_DIR/ondol-db-$ts.sql.gz"
if docker exec "$PG_CONTAINER" pg_dump -U "$PG_USER" "$PG_DB" 2>/dev/null | gzip > "$db_out"; then
  echo "[backup] DB → $db_out ($(du -h "$db_out" | cut -f1))"
else
  # 컨테이너가 없으면 로컬 pg_dump 로 폴백(DATABASE_URL 필요)
  rm -f "$db_out"
  if [[ -n "${DATABASE_URL:-}" ]]; then
    pg_dump "$DATABASE_URL" | gzip > "$db_out"
    echo "[backup] DB(local) → $db_out"
  else
    echo "[backup] ✗ DB 덤프 실패 — $PG_CONTAINER 없음 & DATABASE_URL 미설정" >&2
    exit 1
  fi
fi

# ── 2) 업로드 파일 tar ──
if [[ -d "$UPLOADS_DIR" ]]; then
  up_out="$BACKUP_DIR/ondol-uploads-$ts.tar.gz"
  tar -czf "$up_out" -C "$(dirname "$UPLOADS_DIR")" "$(basename "$UPLOADS_DIR")"
  echo "[backup] uploads → $up_out ($(du -h "$up_out" | cut -f1))"
else
  echo "[backup] (uploads 디렉터리 없음: $UPLOADS_DIR — 건너뜀)"
fi

# ── 3) 보존 정리 (KEEP_DAYS 초과) ──
find "$BACKUP_DIR" -name 'ondol-*.gz' -type f -mtime "+$KEEP_DAYS" -print -delete | sed 's/^/[backup] 삭제(오래됨): /' || true

echo "[backup] 완료. 현재 보관: $(ls -1 "$BACKUP_DIR"/ondol-db-*.sql.gz 2>/dev/null | wc -l | tr -d ' ')개 덤프"
