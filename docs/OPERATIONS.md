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

### 설정만 바꿀 때 (이미지 재빌드 불필요)
```bash
cd /work/ondol
nano .env                                         # 값 수정
docker compose -f docker-compose.prod.yml up -d   # 재적용
# nginx만 바꿨으면:  sudo nginx -t && sudo systemctl reload nginx
```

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
```
- 주기 변경: `.env`에 `WATCHTOWER_INTERVAL=60`(초) 등.
- 끄기: `docker compose -f docker-compose.prod.yml --profile autodeploy down` 후 프로필 없이 `up -d`, 또는 `docker rm -f ondol-watchtower`.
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

## 백업 (정기, 필수)

```bash
mkdir -p /work/backups
docker compose -f docker-compose.prod.yml exec -T postgres \
  pg_dump -U ondol ondol | gzip > /work/backups/ondol-$(date +%F).sql.gz
```
- `uploads/`(설정한 위치)도 함께 백업(rsync/스냅샷).
- cron으로 하루 1회 권장.

## 자주 겪는 것

- **바꿨는데 반영 안 됨**: 이미지 빌드(Actions 초록불)까지 끝났는지 확인 → 서버에서 `pull` 다시. `docker compose images`로 실제 실행 중 이미지 태그 확인.
- **권한 오류(uploads/logs)**: 호스트 디렉터리를 앱 컨테이너 uid(10001)가 쓸 수 있어야 함 → `sudo chown -R 10001:10001 <업로드·로그 경로>`.
- **방문자 IP가 전부 nginx IP로 기록**: `.env`의 `TRUSTED_PROXIES`에 nginx 호스트/도커 게이트웨이 대역 지정(WAF·통계 정확도).
