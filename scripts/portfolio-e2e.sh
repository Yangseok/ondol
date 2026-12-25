#!/usr/bin/env bash
# 파생 포트폴리오 20벌 E2E 오케스트레이션 (D-111 4순위 · D-067 확장).
#
#   scripts/portfolio-e2e.sh up      # 전용 DB 재생성 + 백엔드 10 + 프런트 10 기동
#   scripts/portfolio-e2e.sh test    # up → playwright(portfolio.config.ts) → down
#   scripts/portfolio-e2e.sh down    # 기동한 프로세스 정리
#   scripts/portfolio-e2e.sh status  # 포트 응답 상태 표
#
# 설계:
#  - DB는 사용자 데모 DB(ondol_<id>)를 건드리지 않도록 ondol_<id>_e2e 를 매 up마다
#    drop/create 한다 → 시드가 멱등 재생성되어 테스트가 결정적이다.
#  - 관리자 비밀번호는 ADMIN_INITIAL_PASSWORD 로 고정(admin/admin123) — 쓰기 플로우 로그인용.
#  - 백엔드 포트는 데모와 동일(3001~3010) — 프런트의 폴백 base URL이 그대로 통한다.
#    포트가 이미 점유돼 있으면 up 은 실패한다(데모 서버 먼저 내리세요).
#  - 프런트는 next dev(3101~3111) — 빌드 없이 기동, 첫 요청 컴파일은 스펙 타임아웃으로 흡수.
#
# 전제: docker compose up -d (ondol-pg), fronts/ 에 pnpm install 완료.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUN="$ROOT/e2e/.portfolio"           # pid/log 저장소 (gitignore)
IDS=(community forum blog magazine wiki shop jobs realestate reserve studio)
BE_PORT() { case "$1" in
  community) echo 3001;; forum) echo 3002;; blog) echo 3003;; magazine) echo 3004;;
  wiki) echo 3005;; shop) echo 3006;; jobs) echo 3007;; realestate) echo 3008;;
  reserve) echo 3009;; studio) echo 3010;; esac; }
FE_PORT() { case "$1" in
  community) echo 3101;; forum) echo 3102;; blog) echo 3103;; magazine) echo 3104;;
  wiki) echo 3105;; shop) echo 3106;; jobs) echo 3107;; realestate) echo 3108;;
  reserve) echo 3110;; studio) echo 3111;; esac; }

ADMIN_PW="${ADMIN_PW:-admin123}"

port_busy() { lsof -i tcp:"$1" -sTCP:LISTEN >/dev/null 2>&1; }

wait_200() { # url timeout_sec
  local url="$1" t="${2:-60}" i=0 code
  while :; do
    code="$(curl -so /dev/null --max-time 5 -w '%{http_code}' "$url" || true)"
    [[ "$code" =~ ^(200|30.)$ ]] && return 0
    i=$((i+1)); [[ $i -ge $t ]] && { echo "  ✗ 타임아웃: $url (마지막 응답 $code)" >&2; return 1; }
    sleep 1
  done
}

recreate_db() { # name
  # postgres는 항상 localhost:5432(ondol/ondol)로 열려 있다 — 로컬은 docker-compose.yml의
  # 포트 매핑("5432:5432"), CI는 GitHub Actions services: 블록의 포트 매핑이 같은 규약을 쓴다.
  # 예전에는 host를 안 주는 dropdb/createdb를 먼저 시도하고 실패하면 `docker exec ondol-pg`로
  # 내려갔는데, CI의 services 컨테이너는 이름이 없어(무작위 컨테이너명) 그 폴백도 항상 실패했다 —
  # 두 경로 다 안 되면 매일 밤 스케줄 E2E가 DB 재생성 단계에서 죽는다.
  if command -v dropdb >/dev/null 2>&1; then
    PGPASSWORD=ondol dropdb --if-exists -h localhost -p 5432 -U ondol "$1" 2>/dev/null
    PGPASSWORD=ondol createdb -h localhost -p 5432 -U ondol "$1" 2>/dev/null && {
      echo "  DB 재생성: $1"
      return
    }
  fi
  # psql 클라이언트가 없거나 TCP로 못 붙는 드문 로컬 환경을 위한 최후 수단.
  docker exec ondol-pg dropdb --if-exists -U ondol "$1"
  docker exec ondol-pg createdb -U ondol "$1"
  echo "  DB 재생성(docker): $1"
}

up() {
  local fe_mode="${1:-dev}"   # dev | start(프로덕션 빌드 서빙, Lighthouse 등) | none(백엔드만)
  mkdir -p "$RUN"
  # 포트 선점 검사(백엔드/프런트 전부)
  for id in "${IDS[@]}"; do
    for p in "$(BE_PORT "$id")" "$(FE_PORT "$id")"; do
      if port_busy "$p"; then
        echo "포트 $p 사용 중 — 데모 서버를 먼저 내리거나 'down'을 실행하세요." >&2; exit 1
      fi
    done
  done

  echo "▸ 워크스페이스 빌드"
  (cd "$ROOT" && cargo build --workspace --quiet)

  echo "▸ 전용 DB 재생성 (ondol_<id>_e2e)"
  for id in "${IDS[@]}"; do recreate_db "ondol_${id}_e2e"; done

  echo "▸ 백엔드 10 기동 (3001~3010)"
  for id in "${IDS[@]}"; do
    local_port="$(BE_PORT "$id")"
    # 자기 화면과 문구를 가진 사이트(studio 의 작업대)는 폴더를 알려야 뜬다 (D-330).
    overlay=()
    [[ -d "$ROOT/sites/$id/templates" ]] && overlay+=("SITE_TEMPLATE_DIR=$ROOT/sites/$id/templates")
    [[ -d "$ROOT/sites/$id/i18n" ]] && overlay+=("SITE_I18N_DIR=$ROOT/sites/$id/i18n")
    env -u DATABASE_URL -u BIND_ADDR \
      DATABASE_URL="postgres://ondol:ondol@localhost:5432/ondol_${id}_e2e" \
      BIND_ADDR="127.0.0.1:${local_port}" \
      SITE_URL="http://127.0.0.1:${local_port}" \
      DEFAULT_LANG=ko \
      ADMIN_INITIAL_PASSWORD="$ADMIN_PW" \
      UPLOAD_DIR="uploads/e2e-${id}" \
      SMTP_HOST=127.0.0.1 SMTP_PORT=2525 SMTP_USER=e2e SMTP_PASS=e2e SMTP_FROM=e2e@example.test \
      ${overlay[@]+"${overlay[@]}"} \
      "$ROOT/target/debug/$id" >"$RUN/$id-be.log" 2>&1 &
    echo $! > "$RUN/$id-be.pid"
  done
  for id in "${IDS[@]}"; do
    wait_200 "http://127.0.0.1:$(BE_PORT "$id")/" 90
    echo "  ✓ $id 백엔드 :$(BE_PORT "$id")"
  done

  if [[ "$fe_mode" == "none" ]]; then
    echo "▸ 준비 완료 (백엔드만 — 프런트 생략)"
    return
  fi
  echo "▸ 프런트 10 기동 (next $fe_mode 3101~3111)"
  for id in "${IDS[@]}"; do
    (cd "$ROOT/fronts/$id" && exec pnpm "$fe_mode" >"$RUN/$id-fe.log" 2>&1) &
    echo $! > "$RUN/$id-fe.pid"
  done
  for id in "${IDS[@]}"; do
    wait_200 "http://127.0.0.1:$(FE_PORT "$id")/" 180
    echo "  ✓ $id 프런트 :$(FE_PORT "$id")"
  done
  echo "▸ 준비 완료"
}

down() {
  # pid 파일 기준 정리 + next dev 는 자식(next-server)까지 패턴으로 정리
  for f in "$RUN"/*.pid; do
    [[ -f "$f" ]] || continue
    pid="$(cat "$f")"
    kill "$pid" 2>/dev/null || true
    rm -f "$f"
  done
  # next dev 의 detach 된 서버 프로세스 잔재 정리 (포트 3101~3111 한정)
  for id in "${IDS[@]}"; do
    p="$(FE_PORT "$id")"
    lsof -ti tcp:"$p" 2>/dev/null | xargs kill -9 2>/dev/null || true
    p="$(BE_PORT "$id")"
    lsof -ti tcp:"$p" 2>/dev/null | xargs kill -9 2>/dev/null || true
  done
  echo "▸ 정리 완료"
}

status() {
  printf "%-12s %-14s %-14s\n" "id" "backend" "front"
  for id in "${IDS[@]}"; do
    b="$(curl -so /dev/null --max-time 2 -w '%{http_code}' "http://127.0.0.1:$(BE_PORT "$id")/" || true)"
    f="$(curl -so /dev/null --max-time 2 -w '%{http_code}' "http://127.0.0.1:$(FE_PORT "$id")/" || true)"
    printf "%-12s :%-5s %-7s :%-5s %-7s\n" "$id" "$(BE_PORT "$id")" "${b:-down}" "$(FE_PORT "$id")" "${f:-down}"
  done
}

case "${1:-}" in
  up) up "${2:-dev}" ;;   # up [dev|start|none] — start는 사전 pnpm build 필요(Lighthouse 등)
  down) down ;;
  status) status ;;
  test)
    trap down EXIT
    up
    (cd "$ROOT/e2e" && npx playwright test -c portfolio.config.ts "${@:2}")
    ;;
  *) echo "사용법: scripts/portfolio-e2e.sh up|down|test|status" >&2; exit 1 ;;
esac
