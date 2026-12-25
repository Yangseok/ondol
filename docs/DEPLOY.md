# Ondol 배포 가이드

> **두 가지 배포 방식이 있다:** ① 이 문서 = **바이너리 + systemd(네이티브)** 수동 배포,
> ② [DEPLOY-CICD.md](DEPLOY-CICD.md) = **GitHub Actions + Docker/GHCR 자동 배포**(D-077).
> nginx/TLS/백업/성능 절은 양쪽이 공유한다.

> 단일 서버 운영을 기본으로 한 실배포 절차. 설정 키는 [.env.example](../.env.example),
> 분산/다중 인스턴스 근거는 [DECISIONS.md](DECISIONS.md) D-024/D-025, 구조는
> [ARCHITECTURE.md](ARCHITECTURE.md) "다중 인스턴스 배포" 절을 함께 본다.
>
> **권장 구성(단일 서버):** `nginx`(HTTPS 종단 + 정적 서빙) → `ondol`(앱, localhost) → `PostgreSQL`.

## 0. 사전 준비

- Linux 서버(2 vCPU / 2–4GB부터). PostgreSQL 16. (앱·DB 한 박스로 시작 가능)
- 도메인 + TLS 인증서(Let's Encrypt 권장).
- Rust 툴체인(빌드 머신에서). 운영 머신엔 빌드 산출물만 올려도 됨.

## 1. 빌드

```bash
cargo build --release        # 산출물: target/release/ondol
```

운영 머신으로 옮길 것: `target/release/ondol`, `templates/`, `static/`, (필요 시) `site-templates/`.
`uploads/`는 런타임 생성(쓰기 가능 위치에).

## 2. PostgreSQL 준비

```sql
CREATE USER ondol WITH PASSWORD '강한_비밀번호';
CREATE DATABASE ondol OWNER ondol;
```

- 스키마는 앱이 **최초 기동 시 자동 생성**(`db::init`, advisory lock으로 다중 인스턴스에서도 안전).
- `max_connections`는 **(인스턴스 수 × `DB_MAX_CONNECTIONS`) + 여유** 이상으로. 단일 인스턴스 기본(10)이면 PG 기본값으로 충분.
- 운영 튜닝 예: `shared_buffers`(RAM 25%), `effective_cache_size`(RAM 50~75%).

## 3. 환경 설정(`.env`)

운영 머신의 앱 작업 디렉터리에 `.env`를 둔다. 핵심 키:

| 키 | 운영 권장값 | 설명 |
|----|-------------|------|
| `DATABASE_URL` | `postgres://ondol:비번@localhost:5432/ondol` | DB 접속 |
| `BIND_ADDR` | `127.0.0.1:3000` | **localhost만** — 외부는 nginx 통해서만 |
| `SITE_URL` | `https://board.example.com` | 메일 링크·절대 URL 생성 기준 |
| `SESSION_SECURE` | `1` | HTTPS 종단 시 쿠키 Secure 부여 |
| `TRUSTED_PROXIES` | `127.0.0.1` | nginx의 `X-Forwarded-For`를 신뢰해 실제 클라 IP 복원(WAF·통계 정확). **미설정 시 모든 IP가 nginx로 보임** |
| `DB_MAX_CONNECTIONS` | `10`(→ 부하 시 25~50) | 풀 크기. 처리량 1차 상한 |
| `MAX_UPLOAD_MB` | `20` | nginx `client_max_body_size`와 맞출 것 |
| `UPLOAD_DIR` | `/srv/ondol/uploads` | 업로드 저장 위치(쓰기 가능) |
| `STATIC_DIR` | `/srv/ondol/static` | 정적 자산(보통 기본값) |
| `ADMIN_INITIAL_PASSWORD` | (미설정 권장) | 빈 DB 최초 기동 시 admin 초기 비번. 미설정이면 랜덤 생성→콘솔 1회 출력 |
| `SMTP_*` | 선택 | 미설정 시 메일(가입 인증·비번 재설정) 비활성 |

> 최초 기동 콘솔에 출력되는 admin 초기 비밀번호를 반드시 받아 적고, 로그인 후 바꾼다.

## 4. 서비스 실행(systemd)

`/etc/systemd/system/ondol.service`:

```ini
[Unit]
Description=Ondol
After=network.target postgresql.service

[Service]
Type=simple
User=ondol
WorkingDirectory=/srv/ondol
EnvironmentFile=/srv/ondol/.env
ExecStart=/srv/ondol/ondol
Restart=on-failure
RestartSec=2
# SIGTERM 시 처리 중 요청을 마치고 종료(graceful shutdown, D-025)
KillSignal=SIGTERM
TimeoutStopSec=30

[Install]
WantedBy=multi-user.target
```

```bash
systemctl enable --now ondol
systemctl status ondol
journalctl -u ondol -f      # 로그(최초 기동 admin 비번 포함)
```

- **헬스체크**: `GET /health` — DB ping 포함, `ip_guard` 면제. LB/모니터링에서 사용.
- **무중단 종료**: SIGTERM/Ctrl+C 시 진행 중 요청을 마치고 종료(롤링 배포 시 요청 유실 방지, D-025).

## 5. nginx — HTTPS 종단 + 정적 오프로드

정적/업로드 파일은 **nginx가 디스크에서 직접** 응답하고(앱·DB 자원 절약), 나머지만 앱으로 프록시한다. 앱 코드 변경 없음 — nginx가 먼저 가로채므로 Axum의 `ServeDir` 라우트엔 도달하지 않는다(개발 시엔 nginx 없이 앱이 직접 서빙).

```nginx
server {
    listen 443 ssl http2;
    server_name board.example.com;

    ssl_certificate     /etc/letsencrypt/live/board.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/board.example.com/privkey.pem;

    client_max_body_size 20m;            # MAX_UPLOAD_MB 이상

    # 정적 자산 — nginx가 직접 서빙(앱 안 거침)
    location /static/  { alias /srv/ondol/static/;  expires 30d; access_log off; }
    location /uploads/ { alias /srv/ondol/uploads/; expires 7d; }

    # 나머지(동적) — 앱으로 프록시
    location / {
        proxy_pass http://127.0.0.1:3000;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For   $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
    }
}
# http→https 리다이렉트
server { listen 80; server_name board.example.com; return 301 https://$host$request_uri; }
```

**보안 헤더**: 앱이 `nosniff`·`X-Frame-Options: SAMEORIGIN`·`Referrer-Policy`를 항상, `HSTS`를 `SESSION_SECURE=1`일 때 자동 부착한다(정적 파일은 nginx가 직접 서빙하므로 아래처럼 nginx에서도 동일하게 부착 권장). **CSP**는 사이트별 허용 출처가 달라 앱은 `SECURITY_CSP` 설정 시에만 부착한다 — 결제(토스/포트원) 등 외부 SDK를 쓰면 그 출처를 `script-src`에 포함해야 한다.

```nginx
# 위 location /static /uploads 블록과 server 블록 안에 추가(권장)
add_header X-Content-Type-Options nosniff always;
add_header X-Frame-Options SAMEORIGIN always;
add_header Referrer-Policy strict-origin-when-cross-origin always;
add_header Strict-Transport-Security "max-age=31536000; includeSubDomains" always;   # HTTPS 확정 시
# CSP는 앱 SECURITY_CSP 로 관리하거나 여기서. 시작점(결제 미사용 기준):
# add_header Content-Security-Policy "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; frame-ancestors 'self'" always;
```

- `alias` 경로는 `UPLOAD_DIR`/`STATIC_DIR`의 **실제 경로**와 일치해야 하며 nginx 사용자가 읽을 수 있어야 한다.
- **업로드 자체는 여전히 앱**이 처리한다(파일 쓰기). nginx는 만들어진 파일의 GET만 서빙 → nginx와 앱이 같은 머신/마운트의 `uploads/`를 본다.
- `TRUSTED_PROXIES=127.0.0.1`이 없으면 WAF·접속통계가 클라 IP를 전부 127.0.0.1로 본다.

## 6. 백업

- **DB**: `pg_dump -U ondol ondol | gzip > ondol-$(date +%F).sql.gz` (cron 일 1회 권장).
- **업로드**: `uploads/` 디렉터리 동기화(rsync/스냅샷). DB와 함께 보관.

## 7. 용량 / 성능 레버

병목은 앱(Rust)이 아니라 **PostgreSQL(풀 크기 × 요청당 쿼리)** + 인증 시 **bcrypt**다. 효과 큰 순:

1. **정적/업로드 nginx·CDN 오프로드**(§5) — 정적 요청이 앱·DB 풀을 안 쓰게 됨. 이미지 많으면 앞단에 CDN(`/static`·`/uploads`만 캐시; `expires` 헤더를 CDN이 사용).
2. **`DB_MAX_CONNECTIONS` 상향**(10→25~50) + PostgreSQL 튜닝/인덱스.
3. ~~bcrypt를 `spawn_blocking`으로~~ — **적용됨(D-062)**: 비밀번호 해시/검증을 블로킹 풀로 격리해 인증 스파이크에도 읽기 응답성 유지.
4. **수평 확장**(아래 §8) — 세션이 PG 공유라 앱 인스턴스를 늘리고 nginx 라운드로빈.

> 자릿수 감각: 소형 VPS 1대로 수백~1,500 동시 접속(등록 수천~2만) 규모는 무난. 정적 오프로드+DB 튜닝으로 중형 1대 수천~1만 동시.

## 8. 다중 인스턴스(선택, Phase 6 — D-024/D-025)

단일 서버로 충분하면 불필요. 더 키울 때:

- **세션**: 이미 PostgreSQL 공유(D-017) → sticky session 불필요, nginx `upstream` 라운드로빈 가능.
- **업로드**: **오브젝트 스토리지 권장**(D-173) — `STORAGE_BACKEND=s3` + `S3_*`,
  빌드는 `--features ondol-core/objectstore`. AWS S3·Cloudflare R2·MinIO·Wasabi·Ceph 등
  S3 호환이면 `S3_ENDPOINT`만 바꿔 갈아탄다(특정 클라우드에 묶이지 않는다).
  CDN·공개 버킷이면 `UPLOAD_PUBLIC_BASE_URL`을 채워 `/uploads`가 302로 넘기게 한다 —
  비우면 앱이 읽어 스트리밍한다(비공개 버킷의 기본 동작).
  대안으로 인스턴스들이 **NFS 등 공유 스토리지**의 같은 `UPLOAD_DIR`를 마운트해도 된다.
  > `STORAGE_BACKEND=s3`인데 feature 없이 빌드했으면 **기동이 실패한다**. 조용히 로컬로
  > 강등되면 다중 인스턴스에서 방금 올린 파일이 다음 요청에 사라지고, 발견이 늦을수록 많이 잃는다.
- **백그라운드 작업 중복 방지**: 유지보수·집필·입장 워커는 **advisory lock**으로 1개 인스턴스만 실행
  (`db::init`=727001, 유지보수=727002, 집필=727005, 입장=727006, 사이트의 분 단위 작업=727009). 코드가 이미 처리.
- **잡 큐는 인스턴스 수만큼 빨라진다** (D-180): 메일·파일 삭제 큐는 잠그지 않고 `SKIP LOCKED` 로
  나눠 집는다 — 메일이 밀리면 **인스턴스를 늘리는 것이 해법이 된다**(예전에는 늘려도 60초에 20건 고정).
- **설정 전파**: 테마/스킨 변경·보안 규칙이 전 인스턴스에 자동 반영된다(D-174, 코드가 이미 처리).
  즉시 반영은 PG `NOTIFY`, 알림을 놓쳐도 **30초 안에** 백스톱이 따라잡는다. 설정 불필요.
- **클라 IP**: 각 인스턴스 `.env`에 LB IP를 `TRUSTED_PROXIES`로.
- **주의**: 레이트리밋·로그인 잠금은 인메모리(인스턴스별 독립) — 단일 서버 전제. 다중 시 보수적으로 동작(보안상 무방), 정밀 공유가 필요하면 공유 저장소로 교체.

## 9. 배포 체크리스트

- [ ] `cargo build --release` 산출물 + `templates/`·`static/` 반영
- [ ] PostgreSQL DB/계정 생성, `max_connections` 확인
- [ ] `.env`: `BIND_ADDR=127.0.0.1`, `SESSION_SECURE=1`, `TRUSTED_PROXIES`, `SITE_URL`(https)
- [ ] systemd 등록 → 최초 기동 콘솔의 admin 초기 비번 확보 → 로그인 후 변경
- [ ] nginx: TLS + `/static`·`/uploads` alias + 프록시 + `client_max_body_size`
- [ ] `/health` 200 확인, 외부에서 앱 포트(3000) 직접 접근 차단
- [ ] DB·uploads 백업 cron
