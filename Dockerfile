# syntax=docker/dockerfile:1
# rBoard 운영 이미지 (D-077). 멀티스테이지 — 빌더/런타임 모두 bookworm(glibc 2.36)이라 호환 안전.
# 마이그레이션(migrations/*.sql)·i18n 카탈로그는 빌드 시 바이너리에 내장(include_dir),
# 템플릿/정적자원/테마/스킨은 런타임 로드라 이미지에 함께 복사한다.

# ---- 빌더 ----
FROM rust:1-bookworm AS builder
WORKDIR /build
# 1) 매니페스트만 먼저 복사 + 더미 소스로 '의존성'을 미리 컴파일해 레이어 캐시(소스만 바뀌면 재사용)
COPY Cargo.toml Cargo.lock ./
COPY crates/rboard-core/Cargo.toml crates/rboard-core/Cargo.toml
COPY sites/main/Cargo.toml sites/main/Cargo.toml
RUN mkdir -p crates/rboard-core/src sites/main/src \
 && echo "" > crates/rboard-core/src/lib.rs \
 && echo "fn main() {}" > sites/main/src/main.rs \
 && cargo build --release --locked || true
# 2) 실제 소스 복사 후 본 빌드 (default-members = sites/main → 바이너리 rboard)
COPY . .
RUN cargo build --release --locked \
 && cp target/release/rboard /build/rboard

# ---- 런타임 ----
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tzdata \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /build/rboard /app/rboard
# 런타임 로드 리소스(템플릿·정적·테마·스킨). uploads/logs는 볼륨으로 마운트.
COPY templates /app/templates
COPY static /app/static
COPY themes /app/themes
COPY skins /app/skins
RUN useradd -r -u 10001 rboard \
 && mkdir -p /app/uploads /app/logs \
 && chown -R rboard:rboard /app
USER rboard
# 컨테이너는 모든 인터페이스에서 수신(호스트에서 127.0.0.1:3000으로만 매핑 → nginx 앞단)
ENV BIND_ADDR=0.0.0.0:3000
EXPOSE 3000
CMD ["/app/rboard"]
