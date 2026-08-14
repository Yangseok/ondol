# 운영·업데이트 가이드 (Ondol)

> 코드를 고친 뒤 **언제 도커 이미지를 새로 만들고, 어떻게 서버에 반영하는지**를 정리한 문서.
> 최초 배포 절차는 [DEPLOY-CICD.md](DEPLOY-CICD.md)(Docker/GHCR) · [DEPLOY.md](DEPLOY.md)(네이티브) 참고.

## 흐름 한눈에

```
코드 수정 → git push (main)
   → GitHub Actions: 이미지 빌드 → GHCR push        (자동, CI)
   → 서버: docker compose pull && up -d             (수동 / 자동 CD)
   → 스키마 변경은 기동 시 자동 마이그레이션         (D-073)
```

핵심: **프로덕션에선 코드·템플릿·정적자원이 전부 "이미지 안"에 들어 있다.**
그래서 앱을 바꾸면 새 이미지가 필요하고, 설정을 바꾸면 서버에서만 손보면 된다.

## 언제 이미지를 새로 빌드해야 하나?

| 바꾼 것 | 이미지 재빌드? | 반영 방법 |
|---|:--:|---|
| Rust 코드 (`crates/`, `sites/`) | ✅ | push → 이미지 빌드 → 서버 `pull && up -d` |
| 템플릿 (`templates/`, `themes/`, `skins/`) | ✅ | 동일 (이미지에 COPY됨) |
| 정적자원 (`static/` — CSS·JS·htmx·에디터) | ✅ | 동일 |
| 마이그레이션 (`migrations/`), i18n (`i18n/`) | ✅ | 동일 (빌드 시 바이너리에 내장) |
| `docker-compose.prod.yml` | ❌ | 서버에서 `git pull` + `up -d` |
| `.env` (시크릿·설정) | ❌ | 서버에서 값 수정 + `up -d` |
| nginx 설정 | ❌ | `sudo nginx -t && sudo systemctl reload nginx` |

한 줄 요약: **앱 소스/템플릿/자원 → 이미지 재빌드 / 설정(.env·compose·nginx) → 서버에서만.**

## 업데이트 방법

### 1) 이미지 빌드 — 자동
`main`에 push하면 GitHub Actions가 이미지를 빌드해 GHCR에 올린다:
`ghcr.io/yangseok/ondol:latest` (+ `:<커밋sha>`). Actions 탭에서 초록불 확인.
(문서만 바뀐 커밋은 스킵. 수동 실행: Actions ▸ Deploy ▸ Run workflow.)

### 2) 서버에 반영 — 수동 (현재 기본)
```bash
cd /work/ondol
git pull                                          # compose/설정 갱신분 있으면 반영
docker compose -f docker-compose.prod.yml pull    # 새 이미지 받기
docker compose -f docker-compose.prod.yml up -d   # 컨테이너 교체(스키마 자동 마이그레이션)
docker compose -f docker-compose.prod.yml logs -f app   # 필요 시 확인
```

> **선택 서비스(redis·watchtower)를 쓰는 배포라면 프로파일을 붙인 형태가 실제 명령이다** —
> 아래 [선택 서비스 프로파일](#선택-서비스-프로파일-redis--autodeploy) 참고:
> ```bash
> docker compose -f docker-compose.prod.yml --profile autodeploy --profile redis up -d
> ```

### 설정만 바꿀 때 (이미지 재빌드 불필요)
```bash
cd /work/ondol
nano .env                                         # 값 수정
docker compose -f docker-compose.prod.yml up -d   # 재적용
# nginx만 바꿨으면:  sudo nginx -t && sudo systemctl reload nginx
```

## 선택 서비스 프로파일 (redis · autodeploy)

`docker-compose.prod.yml` 에는 **기본 `up` 에 뜨지 않는** 서비스가 둘 있다(Compose profiles).
필요한 쪽만 골라 켜라고 opt-in 으로 둔 것이다.

| 프로파일 | 서비스 | 무엇에 쓰나 | 안 켜면 |
|---|---|---|---|
| `redis` | `ondol-redis` | 예약·예매 좌석 선점/재고/대기열의 **경합 중재**(D-104) | 앱이 InMemory 경로로 동작 — 단일 인스턴스 전제라면 정상 |
| `autodeploy` | `ondol-watchtower` | GHCR 새 이미지를 감지해 `ondol-app` **자동 교체**(D-077) | 배포는 수동 `pull && up -d` |

> compose 주석에는 채팅 실시간(D-137)도 Redis 소비자로 적혀 있는데, **현재 코드에서 Redis 를 쓰는 것은
> 예약·예매 하나뿐**이다(채팅은 기획 단계). 예약을 안 쓰는 사이트라면 redis 프로파일은 필요 없다.

둘 다 쓰는 서버의 **평상시 명령은 이것 하나**다 — 배포·설정 변경 모두 이 형태로 실행한다:

```bash
cd /work/ondol
docker compose -f docker-compose.prod.yml --profile autodeploy --profile redis up -d
```

### Redis 는 스위치가 둘이다 (자주 걸리는 지점)

컨테이너를 띄우는 것과 앱이 그걸 쓰는 것은 **별개 스위치**다. 둘 다 켜야 한다.

1. `.env` 에 `REDIS_ENABLED=1` → compose 가 앱 컨테이너에 `REDIS_URL=redis://redis:6379` 주입
2. `--profile redis` → `ondol-redis` 컨테이너 기동

한쪽만 켠 결과:

- **`--profile redis` 만** (`REDIS_ENABLED` 없음): redis 컨테이너는 뜨지만 앱의 `REDIS_URL` 이 비어
  InMemory 로 동작한다. **아무 오류 없이** 리소스만 쓰는 상태 — 로그를 봐도 티가 안 난다.
- **`REDIS_ENABLED=1` 만** (프로파일 없음): 앱이 존재하지 않는 `redis` 호스트에 붙으려 한다.
  접속 실패를 **기동 실패로 취급**하므로(설정해 놓고 조용히 InMemory 로 강등되면 다중 인스턴스에서
  정합성이 깨진다 — `reserve.rs from_config`) 앱이 정상 기동을 마치지 못한다.
  `docker compose logs app` 과 healthcheck 상태로 확인한다.

데이터는 `appendonly yes` 로 영속되고 볼륨 경로는 `.env` 의 `REDISDATA` 로 옮길 수 있다.
파생 사이트를 `default-features = false` 로 빌드해 `redis` feature 를 끈 경우, `REDIS_URL` 을 주면
"redis feature 없이 빌드됐다"는 명시적 오류로 기동을 멈춘다.

### 프로파일을 빠뜨렸을 때 무슨 일이 나나 (Compose v5.3 확인)

- **이미 떠 있는 프로파일 컨테이너는 죽지 않는다.** 다만 그 배포에서 **갱신 대상에서 빠진다** —
  compose 설정이 바뀌어도 옛 컨테이너가 그대로 남는다(앱만 새 설정, redis 는 옛 설정).
  겉으로는 성공한 배포로 보이므로 **가장 알아채기 어려운 상태**다.
- **`down` 도 마찬가지다.** 프로파일 없이 `down` 하면 프로파일 컨테이너가 남고, 그것이 물고 있는
  네트워크 제거도 실패한다. 완전히 내리려면 내릴 때도 같은 프로파일을 붙인다.
- 그래서 **`up`·`down`·`pull` 전부에 같은 프로파일을 붙이는 것**이 규칙이다.

플래그를 매번 붙이는 게 번거로우면 `.env` 에 고정해 둘 수 있다(compose 가 프로젝트 `.env` 에서 읽는다):

```bash
# /work/ondol/.env
COMPOSE_PROFILES=autodeploy,redis
```
이러면 `docker compose -f docker-compose.prod.yml up -d` 만 쳐도 두 프로파일이 함께 적용된다.
**서버 상태가 명령어 히스토리가 아니라 파일에 적힌다**는 점에서 이쪽이 더 안전하다 —
다른 사람이(또는 몇 달 뒤의 내가) 플래그 없이 배포해도 구성이 어긋나지 않는다.

## 자동 배포(CD)로 올리기 — 선택

push 한 번으로 서버 반영까지 자동화하는 방법. 서버 네트워크 상황에 따라 방식이 갈린다.

### 방식 A. GitHub Actions SSH 배포 (서버가 인터넷에서 SSH로 닿을 때)
- repo 시크릿: `DEPLOY_HOST`, `DEPLOY_USER`, `DEPLOY_SSH_KEY`
- repo 변수: `DEPLOY_ENABLED=true` (Settings ▸ Secrets and variables ▸ Actions ▸ Variables)
- 이후 `main` push → 빌드 → GHCR → **서버가 SSH로 pull+up 까지 자동**.

### 방식 B. Watchtower (서버가 LAN/NAT 뒤일 때 — 권장)
> 앱 서버가 LAN(예: `192.168.0.10`, NAT 뒤)이면 GitHub 클라우드 러너가 SSH로 직접 못 닿는다.
> 이땐 **서버가 새 이미지를 스스로 감지해 갱신**하는 pull 방식이 깔끔하다.

`docker-compose.prod.yml`에 **이미 watchtower가 포함**돼 있다(opt-in 프로필 `autodeploy`).
기본 `up`에선 안 뜨고, 켤 때만 `--profile autodeploy`를 붙인다:
```bash
cd /work/ondol
docker compose -f docker-compose.prod.yml --profile autodeploy up -d
# → ondol-watchtower 컨테이너가 뜨고, 이후 코드 push → 이미지 빌드되면
#    (기본 5분 주기) 서버가 ondol-app을 자동으로 최신 이미지로 교체.

# redis도 함께 쓰는 서버라면 (실제로 가장 많이 쓰는 형태)
docker compose -f docker-compose.prod.yml --profile autodeploy --profile redis up -d
```
- 주기 변경: `.env`에 `WATCHTOWER_INTERVAL=60`(초) 등.
- 끄기: `docker rm -f ondol-watchtower` + 이후 배포에서 `--profile autodeploy` 를 빼면 된다
  (`.env` 에 `COMPOSE_PROFILES` 를 뒀다면 거기서 `autodeploy` 제거).
  `down` 은 앱까지 내리는 명령이라 "watchtower만 끄기"에는 과하다. 정말 전체를 내릴 때는
  **내릴 때도 켤 때와 같은 프로파일을 붙여야** 프로파일 컨테이너가 남지 않는다.
- GHCR 이미지가 private면 watchtower 인증 설정 필요 — **Public이면 그대로 동작**.
- watchtower는 **이미지(코드)** 변경만 자동. `compose`/`.env` 변경은 여전히 수동(`git pull` + `up -d`).

### 방식 C. 수동 (방식 A/B 없이) — 가장 단순
위 "2) 서버에 반영"을 코드 바꿀 때마다 한 번 실행. 소규모엔 이걸로 충분.

## 롤백

```bash
cd /work/ondol
# 이전 커밋 sha 이미지로 되돌리기 (GHCR에 :<sha> 태그로 남아 있음)
APP_IMAGE=ghcr.io/yangseok/ondol:<이전_sha> docker compose -f docker-compose.prod.yml up -d
```
> 마이그레이션은 **전진 전용**이다. 스키마를 되돌려야 하는 변경이면, 되돌리는 마이그레이션 파일을 새로 추가하는 방식으로 처리한다.

> ⚠ **이미지를 되돌려도 DB는 안 돌아온다.** 스키마를 바꾼 배포 뒤에 `APP_IMAGE=<이전_sha>` 로
> 롤백하면 **구버전 코드 + 신버전 스키마** 조합이 된다. 구버전이 없는 컬럼을 읽거나 새 제약에
> 걸리면 롤백 직후 바로 깨진다 — "이전 이미지로 되돌리면 복구된다"는 직관이 여기서 틀린다.
>
> 그래서 스키마 변경 배포는 **되돌릴 수 없는 배포**로 취급한다:
> - 컬럼 추가·인덱스 추가처럼 **구버전이 무시해도 되는 변경**은 롤백해도 안전하다.
> - 컬럼 삭제·타입 변경·NOT NULL 추가처럼 **구버전이 깨지는 변경**은, 롤백이 필요하면
>   이미지가 아니라 **복원 절차(아래 백업/복원)** 로 되돌린다.
> - 위험한 변경은 두 배포로 나눈다: ①구·신 양쪽이 동작하는 스키마를 먼저 올리고
>   ②코드가 안정된 뒤 정리 마이그레이션을 올린다.

## 백업 (정기, 필수)

**권장: 스크립트 + cron** (`scripts/backup.sh` — DB gzip 덤프 + uploads tar + 보존 정리):

```bash
# 매일 03:30 (KEEP_DAYS·BACKUP_DIR·UPLOADS_DIR 은 환경변수로 조정)
30 3 * * *  cd /opt/ondol && KEEP_DAYS=14 BACKUP_DIR=/data/ondol/backups ./scripts/backup.sh >> /var/log/ondol-backup.log 2>&1
```

수동/1회는 아래처럼도 가능:

```bash
mkdir -p /work/backups
docker compose -f docker-compose.prod.yml exec -T postgres \
  pg_dump -U ondol ondol | gzip > /work/backups/ondol-$(date +%F).sql.gz
```
- `scripts/backup.sh`는 `uploads/`도 함께 tar 하고 `KEEP_DAYS` 초과분을 정리한다.
- **오프사이트 사본**: 서버 디스크 장애가 백업까지 지우는 걸 막으려면 다른 호스트/오브젝트 스토리지로 1벌 복사(rclone/rsync cron) — 스크립트 밖 운영자 몫.

## 복원 (백업은 복원해 봐야 백업이다)

**권장: `scripts/restore.sh`** (D-218) — `BACKUP_DIR`의 백업 목록을 보여주고 번호로 고르면
복원한다. 사용법은 스크립트 상단 주석 참고, 요약:

```bash
./scripts/restore.sh          # 안전 모드: 운영 DB를 안 건드리고 ondol_restore로 복원
./scripts/restore.sh --live   # 앱을 먼저 내린 뒤: 운영 DB/uploads를 직접 교체(타이핑 확인 필요)
```

- 안전 모드(기본)는 아래 수동 절차의 1~2단계를 대신 해준다 — 고른 덤프를 `${PG_DB}_restore`
  DB에 풀고, 같은 시각의 uploads 백업이 있으면 `uploads-restore-<타임스탬프>/`에 풀어둔다.
  3~4단계(검증·교체)는 여전히 사람이 판단한다.
- `--live`는 확인 프롬프트에 `PG_DB` 값을 그대로 입력해야 진행되는 안전장치가 있지만, 그래도
  파괴적이다 — 반드시 앱을 먼저 내리고(`docker compose stop app`) 쓴다.

수동으로 하려면(스크립트가 하는 일을 그대로 손으로):

```bash
# 1) 앱 정지 (쓰기 유입 차단)
docker compose -f docker-compose.prod.yml stop app
# 2) DB를 비우고 덤프 주입 (기존 DB를 지우므로 대상 확인!)
docker compose -f docker-compose.prod.yml exec -T postgres psql -U ondol -c \
  "DROP DATABASE IF EXISTS ondol_restore; CREATE DATABASE ondol_restore;" postgres
gunzip -c /work/backups/ondol-<날짜>.sql.gz | \
  docker compose -f docker-compose.prod.yml exec -T postgres psql -U ondol ondol_restore
# 3) 검증 후 교체: ondol_restore에 접속해 핵심 테이블(users/posts) 건수 확인 → 문제없으면
#    DATABASE_URL을 잠시 ondol_restore로 바꿔 기동하거나, 기존 DB를 rename 후 교체
# 4) uploads/ 복원 (rsync 역방향) → 앱 기동
docker compose -f docker-compose.prod.yml start app
```
- **복원 리허설을 분기 1회** — 빈 DB에 최신 덤프를 실제로 복원해 기동까지 확인한다. 복원이 안 되는 백업은 없는 것과 같다. (`scripts/restore.sh` 안전 모드로 하면 운영 DB에 영향 없이 리허설 가능)
- 마이그레이션 러너(D-073)가 기동 시 스키마 차이를 전진 적용하므로, 구버전 덤프를 신버전 앱에 물려도 된다(역방향은 불가 — 롤백 절 참고).

## 성능 점검 루틴 (주 1회 권장)

```bash
grep -h "SLOW" <로그 경로>/ondol.*.log | awk '{print $6}' | sort | uniq -c | sort -rn | head
```
- 요청 지연 계측(D-074)이 `SLOW_REQUEST_MS`(기본 500ms) 초과 요청을 WARN으로 남긴다. 특정 경로가 반복해서 잡히면 그때 인덱스/캐시를 검토한다(D-083 — 측정 우선, 캐시는 증거 있을 때).

## 자주 겪는 것

- **바꿨는데 반영 안 됨**: 이미지 빌드(Actions 초록불)까지 끝났는지 확인 → 서버에서 `pull` 다시. `docker compose images`로 실제 실행 중 이미지 태그 확인.
- **redis/watchtower가 안 떴거나 옛 설정 그대로**: 그 배포에 `--profile` 을 빠뜨린 것이다.
  `docker compose -f docker-compose.prod.yml ps -a` 로 확인하고, 프로파일을 붙여 다시 `up -d`
  (매번 붙이기 싫으면 `.env` 에 `COMPOSE_PROFILES=autodeploy,redis`).
- **예약 좌석 선점이 인스턴스마다 따로 논다**: `REDIS_ENABLED=1` 과 `--profile redis` 중 하나만 켠 상태다
  (프로파일만 켜면 redis 는 떠 있어도 앱은 InMemory 로 동작한다 — [위 절](#redis-는-스위치가-둘이다-자주-걸리는-지점)).
- **권한 오류(uploads/logs)**: 호스트 디렉터리를 앱 컨테이너 uid(10001)가 쓸 수 있어야 함 → `sudo chown -R 10001:10001 <업로드·로그 경로>`
  (경로는 `.env` 의 `UPLOADS_DIR`/`LOGS_DIR`, 미설정이면 `./uploads`·`./logs`).
  Dockerfile 의 `chown` 은 이미지 레이어에만 적용되고 바인드 마운트가 그 위를 덮으므로 **호스트에서** 해야 한다.
  기동을 죽이는 것은 `Error: Permission denied (os error 13)` 이고, `[log] 파일 로깅 초기화 실패` 는 콘솔 폴백이라 무해하다.
- **방문자 IP가 전부 nginx IP로 기록**: `.env`의 `TRUSTED_PROXIES`에 nginx 호스트/도커 게이트웨이 대역 지정(WAF·통계 정확도).

## 프로덕션 준비 갭 (운영 강화 백로그) — 2026-07-21 전수 점검

> "운영 가능(프로덕션) 수준" 잣대로 배포·보안·관측성·신뢰성을 코드/설정 근거로 전수 점검한 결과.
> **이미 갖춘 것**(아래 §참고)과 대비되는 **미비점**을 유형화한다. `[ ]`=미처리 백로그.
> 핵심 액션은 ROADMAP 「잔여 백로그 (single source)」의 "프로덕션 하드닝" 블록에도 연결.

### A. 보안 하드닝
- [x] **보안 응답 헤더** (2026-07-21 처리) — 앱 최외곽 미들웨어 `security_headers`가 모든 응답에
  `X-Content-Type-Options: nosniff`·`X-Frame-Options: SAMEORIGIN`·`Referrer-Policy`를 부착,
  `Strict-Transport-Security(HSTS)`는 `SESSION_SECURE=1`일 때, `Content-Security-Policy`는 `SECURITY_CSP`
  설정 시 그 값으로 부착(결제 PG SDK 등 사이트별 허용 출처가 달라 기본 미강제 — DEPLOY.md에 권장 CSP).
- [x] **로그인 계정 잠금** — 이미 존재(오판정 정정): `LoginThrottle`이 `ip|username` 키로 실패 누적 시
  일시 잠금(`user.rs`·`social.rs` 로그인 경로), WAF IP 레이트리밋(D-040) + bcrypt 블로킹 격리(D-062)와 다층.
- [x] **`APP_SECRET` 미설정 경고** (2026-07-21 처리) — 기동 시 미설정이면 `tracing::warn`(HTTPS 환경이면 강한 경고).
  기존 배포 호환을 위해 기동을 막지는 않음(AI/PG 키를 안 쓰면 무해). 승격 체크리스트에 "강한 무작위 APP_SECRET 설정" 포함.
- [x] **의존성 CVE 스캔** (2026-07-21 처리, 2026-07-28 표기 정정) — CI의 **`deny` 잡**(`cargo-deny`)이
  담당한다. 도입 당시엔 `audit` 잡(`rustsec/audit-check`)이었으나 D-134 에서 `cargo-deny` 로 통합했다
  (CVE·라이선스·중복 의존성·소스 출처를 한 도구로, 실제 빌드 그래프 기준이라 오탐이 없다).
  **문서만 옛 이름으로 남아 있었다** — 잡 이름이 다르면 CI 실패를 문서에서 못 찾는다.
  예외/정책은 `deny.toml`. clippy/test/커버리지 게이트와 병렬로 돈다.

### B. 관측성(Observability)
- [ ] **메트릭 엔드포인트 없음** — `/health`(D-025)만 있고 `/metrics`(Prometheus) 없음 → 수치 기반 모니터링·알림 불가,
  현재는 tracing 로그(D-072)뿐. (SLOW 요청 로그 D-074는 있음.)
- [ ] **에러 추적/알림(Sentry류) 없음** — 장애 자동 통지 경로 부재(로그 수동 확인 의존).
- [x] **로그 로테이션** (2026-07-21 처리) — 도커 컨테이너 json 로그에 `logging.max-size=10m`/`max-file=5`를
  compose.prod의 app·postgres에 지정. (앱 파일 로그 `LOG_DIR`은 원래부터 `LOG_KEEP`(기본 14)로 회전됨 — 갭 아니었음.)

### C. 신뢰성/배포
- [x] **앱 컨테이너 healthcheck** (2026-07-21 처리) — compose.prod app 에 `/health`(curl) healthcheck 추가.
  런타임 이미지(slim)에 curl 미포함이라 Dockerfile에 `curl` 설치.
- [x] **컨테이너 리소스 제한** (2026-07-21 처리) — app 에 `mem_limit: ${APP_MEM_LIMIT:-1g}` (서버 사양 맞춤 조정).
- [x] **백업 자동화** (2026-07-21 처리) — `scripts/backup.sh`(DB gzip 덤프 + uploads tar + `KEEP_DAYS` 보존) 추가.
  cron 등록은 아래 §백업 참고. (오프사이트 사본은 여전히 운영자 몫 — rsync/S3 동기 권장.)

### D. 파생 포트폴리오(20벌) 운영화
- [ ] **파생 사이트 프로덕션 배포 경로 미정의** — `sites/*`·`fronts/*`에 Dockerfile·prod compose 없음(데모는
  `scripts/catalog.sh` + `next dev`). 승격 절차는 DERIVED-SITES.md에 문서화됐으나, 각 유형의 프로덕션 빌드/배포는 미구성.
- 트랙 B(헤드리스) 자체 구조 갭(동적 SEO 메타·페이지네이션·404/에러 바운더리·검색)은 [DERIVED-CATALOG.md §11](DERIVED-CATALOG.md) 참조.

### 참고 — 이미 갖춘 것 (갭 아님)
- **CI 게이트**: clippy `-D warnings` + `cargo test` + 커버리지 70% + E2E 빌드 (D-077/D-089).
- **배포**: Dockerfile + GHCR 이미지 + SSH/Watchtower 자동배포 + `:sha` 태그 롤백 (D-077).
- **런타임**: graceful shutdown·`/health`·DB 풀 크기 설정·다중 인스턴스 advisory lock (D-025), 구조화 로깅(D-072).
- **보안 기본**: CSRF(D-016)·인프로세스 WAF(D-040)·IP/CIDR 가드·세션 보안 쿠키(`SESSION_SECURE`)·관리자 IP 제한·초기 비밀번호 랜덤화(D-027).
- **데이터**: 마이그레이션 러너(D-073)·백업/복원 절차 문서(위)·HTTPS 종단 nginx(DEPLOY.md).

### 진행 현황 (2026-07-21)
- **우선순위 1 (무인 운영 안전선) 완료**: 도커 로그 회전 · 앱 healthcheck + mem_limit · 백업 스크립트(`scripts/backup.sh`).
- **우선순위 2 (저비용 하드닝) 완료**: 보안 응답 헤더(미들웨어) · CI `cargo-deny` 공급망 게이트 · APP_SECRET 경고.
- **정정**: 로그인 계정 잠금은 원래부터 존재(`LoginThrottle`) — 갭 아님.
- **우선순위 3 진행**:
  - [x] **메트릭 엔드포인트(`/metrics`, Prometheus)** (D-123) — `METRICS_ENABLED=1` 옵트인, 요청량/지연/에러율.
    Grafana 대시보드·에러 알림(Sentry류)은 운영자가 붙이는 외부 도구.
  - **파생 포트폴리오 프로덕션 배포 — 의도적 미진행**: 데모(포트폴리오)라 실운영 대상 아님. 승격 시
    배포 절차는 DERIVED-SITES.md에 있어 "필요 시 운영 가능" 상태 → 지금 Dockerfile/compose를 만들지 않음.
  - [ ] (선택) `cargo deny`(라이선스/중복 의존성), nginx `add_header` 이중화(앱이 이미 부착).

---

## 알려진 운영 제약 (2026-07-28 정리)

14축 점검(D-138~D-166)에서 **코드가 아니라 운영 절차로 다뤄야 한다고 판단해 남긴 것들**이다.
"모르고 있는 것"이 아니라 "알고 받아들인 것"이라는 뜻이며, 각 항목에 완화 수단을 함께 적는다.

| 제약 | 실제 영향 | 지금의 완화 |
|---|---|---|
| **무중단 배포 아님** | `docker compose up -d` 가 앱을 정지 후 재기동한다. LB·블루그린 없이 nginx 가 포트 3000 하나만 본다 → 배포마다 healthcheck(`start_period: 20s`) 통과까지 **수초~수십초 요청 실패** | 저트래픽 시간대 배포 규칙. 무중단이 필요해지면 인스턴스 2대 + nginx upstream 이 최소 구성 |
| **마이그레이션 down 부재** | 위 롤백 경고 참조 — 이미지 롤백이 스키마를 되돌리지 않는다 | 위험 변경은 2단계 배포, 최후는 복원 절차 |
| **`/metrics` 지표 2개** | `http_requests_total`·`http_request_duration_seconds` 뿐이다. **DB 커넥션 풀 고갈·백그라운드 워커 정지를 `/metrics` 로 감지할 수 없다** | 워커는 D-165에서 시작 로그를 붙였다(로그로는 확인 가능). 지표 추가는 필요해질 때 |
| **uploads 디스크 감시 없음** | `MAX_UPLOAD_MB` 는 요청 1건 상한일 뿐이다. 정상 첨부는 무기한 누적되며(의도된 동작) **누적량을 감지할 수단이 없다** | cron `du` + 임계치 알림을 운영자가 붙인다 |
| **에러/장애 알림 없음** | 마이그레이션 실패로 크래시 루프에 빠져도(`restart: unless-stopped`) 사람이 로그를 볼 때까지 아무도 모른다. 디스크 항목과 겹치면 **"조용히 서서히 죽는"** 시나리오가 된다 | 알림 채널 1개 연결이 오픈 전 체크리스트에 있다(아래) |
| **액세스 로그가 없다** | 정상 요청은 `debug` 레벨로만 나가므로 권장값 `RUST_LOG=info` 에서는 **한 줄도 안 남는다**. 남는 건 `SLOW_REQUEST_MS` 초과 건뿐이다 → 장애 시 "무슨 요청이 들어왔는지" 재구성이 안 된다 | D-074의 의도적 선택(성능). 필요하면 nginx 액세스 로그를 쓰거나 `RUST_LOG=ondol_core::perf=debug` |
| **`/metrics` 는 켜면 무방비** | `METRICS_ENABLED=1` 로 켜면 **인증·IP 제한이 없고**, WAF·IP 차단·설치마법사 가드의 **면제 목록**에 들어 있어 전부 우회한다 | 기본값이 404(옵트인)이다. **켤 거면 프록시에서 모니터링 호스트만 통과시킬 것** — 앱에 강제 수단이 없다 |
| **백업 무결성 미검증** | `scripts/backup.sh` 는 `pipefail` 로 실패는 잡지만 산출물 유효성(`gzip -t`)은 안 본다. 디스크 풀·중간 킬로 **손상된 백업이 "성공"으로 기록**될 수 있다 | 분기 1회 복원 리허설이 최종 방어선이다 |

### 반대로, 확인해서 문제없던 것

점검에서 **우려가 반증된** 항목이다 — 다시 의심하느라 시간을 쓰지 않도록 적어 둔다.

- **다중 인스턴스 동시 기동 안전**: `pg_advisory_lock(727001)` 이 마이그레이션을 포함한 `db::init` 을 감싼다.
- 마이그레이션은 전부 트랜잭션 단위로 적용되고, `0000_baseline` 은 전부 `IF NOT EXISTS` 라 기존 DB 재적용이 안전하다.
- **prod 에서 DB/Redis 포트 미노출** — `docker-compose.prod.yml` 에 `ports:` 가 없다(내부 네트워크만).
  5432/6379 를 여는 것은 dev compose 뿐이다.
- 로그 이중 회전(`LOG_KEEP` + 도커 `max-size`/`max-file`), 비밀번호·토큰을 찍는 로그 코드 없음.
- 좀비 데이터 정리 4종(휴면회원·탈퇴유예·만료토큰·고아 이미지)이 hourly 워커에서 **실제로 삭제**된다.
  로그성 8테이블 보존정책은 D-157에서 추가됐다.
- `APP_SECRET` 미설정은 경고 후 암호화 기능만 무력화(기동은 된다), `ADMIN_INITIAL_PASSWORD` 미설정은
  랜덤 생성 후 콘솔 1회 출력 — **위험한 하드코딩 기본값이 없다**.
- 로그인 잠금·WAF 레이트리밋이 인메모리(단일 서버 전제)라는 점은 코드 주석과 문서에 명시돼 있다.

### 실서버 오픈 전 체크리스트

1. `.env` 에 `SESSION_SECURE=1`, 강한 `APP_SECRET`, 실제 `TRUSTED_PROXIES` — **기동 시 fail-fast 검증이
   없어 사람이 빠뜨리기 쉽다.**
2. `scripts/backup.sh` cron 등록 + **최소 1회 실제 복원 리허설** (백업은 복원해 봐야 백업이다)
3. 배포 다운타임 창 인지 + 저트래픽 시간대 배포 규칙 합의
4. 에러/장애 알림 채널 최소 1개 연결 (Sentry 또는 로그 기반 cron)
5. uploads 디스크 사용량 감시 (cron `du` + 임계치 알림)
