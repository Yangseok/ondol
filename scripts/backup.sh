#!/usr/bin/env bash
# Ondol 정기 백업 (프로덕션 하드닝) — DB(pg_dump) + 업로드 파일 + 보존(retention).
#   scripts/backup.sh
# cron 예시 (매일 03:30):
#   30 3 * * *  cd /opt/ondol && ./scripts/backup.sh >> /var/log/ondol-backup.log 2>&1
#
# 동작: docker compose 의 ondol-pg 에서 gzip 압축 덤프 + uploads/ tar + N일 초과분 정리.
# "백업은 복원해 봐야 백업이다" — 복원 절차는 docs/OPERATIONS.md 참고.
set -euo pipefail

# ── 설정 (환경변수로 덮어쓰기 가능) ──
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
