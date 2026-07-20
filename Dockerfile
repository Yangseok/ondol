# syntax=docker/dockerfile:1
# Ondol 운영 이미지 (D-077). 멀티스테이지 — 빌더/런타임 모두 bookworm(glibc 2.36)이라 호환 안전.
# 마이그레이션(migrations/*.sql)·i18n 카탈로그는 빌드 시 바이너리에 내장(include_dir),
# 템플릿/정적자원/테마/스킨은 런타임 로드라 이미지에 함께 복사한다.

# ---- 빌더 ----
FROM rust:1-bookworm AS builder
WORKDIR /build
# 1) 매니페스트만 먼저 복사 + 더미 소스로 '의존성'을 미리 컴파일해 레이어 캐시(소스만 바뀌면 재사용)
COPY Cargo.toml Cargo.lock ./
COPY crates/ondol-core/Cargo.toml crates/ondol-core/Cargo.toml
COPY sites/main/Cargo.toml sites/main/Cargo.toml
RUN mkdir -p crates/ondol-core/src sites/main/src \
 && echo "" > crates/ondol-core/src/lib.rs \
 && echo "fn main() {}" > sites/main/src/main.rs \
 && cargo build --release --locked || true
# 2) 실제 소스 복사 후 본 빌드 (default-members = sites/main → 바이너리 ondol)
# ⚠ cargo는 mtime으로 재빌드를 판단한다. 더미 빌드의 지문이 COPY된 실제 소스보다 최신이면
#   (Cargo.toml/lock 변경으로 1)층 캐시가 무효화된 빌드에서 발생) 재빌드를 건너뛰어
#   더미 바이너리가 그대로 배포된다 — v0.1.1 운영 장애의 원인. 크레이트 루트를 touch해
#   재빌드를 강제하고, 크기 검사로 더미(<1MB) 유출을 빌드 실패로 바꾼다(실물 ≈30MB).
COPY . .
RUN touch crates/ondol-core/src/lib.rs sites/main/src/main.rs \
 && cargo build --release --locked \
 && test "$(stat -c%s target/release/ondol)" -gt 10000000 \
 && cp target/release/ondol /build/ondol

# ---- 런타임 ----
FROM debian:bookworm-slim AS runtime
# curl 은 컨테이너 healthcheck(/health)용 — slim 이미지엔 wget/curl 이 없다 (프로덕션 하드닝).
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tzdata curl \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /build/ondol /app/ondol
# 런타임 로드 리소스(템플릿·정적·테마·스킨). uploads/logs는 볼륨으로 마운트.
COPY templates /app/templates
COPY static /app/static
COPY themes /app/themes
COPY skins /app/skins
RUN useradd -r -u 10001 ondol \
 && mkdir -p /app/uploads /app/logs \
 && chown -R ondol:ondol /app
USER ondol
# 컨테이너는 모든 인터페이스에서 수신(호스트에서 127.0.0.1:3000으로만 매핑 → nginx 앞단)
ENV BIND_ADDR=0.0.0.0:3000
EXPOSE 3000
CMD ["/app/ondol"]
