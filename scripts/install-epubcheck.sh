#!/usr/bin/env bash
# epubcheck 를 정해 둔 판으로 설치한다 (D-328) — 우분투 패키지(4.2.6)는 개발 기기(5.4.0)보다 옛 판이라 결과가 다를 수 있다.
# 쓰는 곳: CI. 자바와 unzip 이 있어야 한다.  사용법: scripts/install-epubcheck.sh [설치할 폴더, 기본 /usr/local]
set -euo pipefail
VERSION=5.4.0
SHA256=33350c61038e71dfb3d45a76aed04bf5481e6d5500cb780f6e98db8bbd15a28c
PREFIX="${1:-/usr/local}"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
curl --fail --silent --show-error --location --retry 3 --max-time 120 \
  -o "$tmp/epubcheck.zip" "https://github.com/w3c/epubcheck/releases/download/v$VERSION/epubcheck-$VERSION.zip"
echo "$SHA256  $tmp/epubcheck.zip" | shasum -a 256 -c -
mkdir -p "$PREFIX/lib" "$PREFIX/bin"
unzip -qo "$tmp/epubcheck.zip" -d "$PREFIX/lib"
printf '#!/bin/sh\nexec java -jar "%s" "$@"\n' "$PREFIX/lib/epubcheck-$VERSION/epubcheck.jar" > "$PREFIX/bin/epubcheck"
chmod +x "$PREFIX/bin/epubcheck"
"$PREFIX/bin/epubcheck" --version
