#!/usr/bin/env bash
# 부하 테스트 스크립트 (D-074, "측정 우선").
# 대표 공개 엔드포인트에 부하를 걸어 처리량/지연 분포를 측정한다.
# 캐시 등 최적화는 이 결과로 병목을 확인한 뒤 적용한다(측정 없는 최적화 금지).
#
# 사전 준비:
#   - 서버 기동: cargo run  (기본 http://127.0.0.1:3000)
#   - oha 설치:  cargo install oha   (또는 brew install oha)
#   - 느린 요청 로그 보기:  RUST_LOG=info,rboard_core::perf=warn cargo run
#     (임계값 조정: SLOW_REQUEST_MS=200)
#
# 사용:
#   scripts/loadtest.sh                 # 기본 대상/부하
#   BASE=http://127.0.0.1:3000 N=2000 C=50 scripts/loadtest.sh
set -euo pipefail

BASE="${BASE:-http://127.0.0.1:3000}"
N="${N:-1000}"     # 총 요청 수
C="${C:-50}"       # 동시성

if ! command -v oha >/dev/null 2>&1; then
  echo "oha 가 없습니다. 설치: cargo install oha  (또는 brew install oha)" >&2
  exit 1
fi

# 측정 대상 — 렌더/DB 조합이 다른 대표 페이지들. 필요 시 추가하세요.
PATHS=(
  "/"                      # 홈(메뉴+설정+최근글)
  "/board/notice"          # 게시판 목록(페이지네이션)
  "/search?q=test"         # 통합 검색
  "/sitemap.xml"           # SEO 집계
)

for p in "${PATHS[@]}"; do
  echo "══════════════════════════════════════════════"
  echo "▶ ${BASE}${p}   (n=${N}, c=${C})"
  echo "══════════════════════════════════════════════"
  oha -n "$N" -c "$C" --no-tui "${BASE}${p}" || echo "(요청 실패 — 경로/서버 확인)"
  echo
done
