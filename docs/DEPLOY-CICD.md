# CI/CD 배포 — GitHub Actions + Docker/GHCR (D-077)

> 이 문서는 **GitHub Actions로 이미지를 빌드해 GHCR에 올리고, SSH로 운영서버가 pull+재기동**하는
> 자동 배포 경로다. 바이너리 + systemd(네이티브) 수동 배포는 [DEPLOY.md](DEPLOY.md) 참고 — 둘은 별개 방식이다.
> nginx/TLS/백업 상세는 [DEPLOY.md](DEPLOY.md)의 해당 절을 그대로 쓴다.

파이프라인:

```
[push main] → CI(cargo test, PG 서비스) 통과
           → Deploy: docker build → GHCR push ─(SSH)→ 서버: docker compose pull && up -d
                                                       nginx(호스트) → 127.0.0.1:3000 (앱 컨테이너)
```

- **스키마**: 마이그레이션이 바이너리에 내장돼 기동 시 자동 적용(D-073) → 배포=이미지 교체+재기동.
- **시크릿**: 서버 `/opt/rboard/.env` 에만 존재(깃·이미지에 없음).
- **영속**: `uploads/`·`logs/`·DB 볼륨은 컨테이너 교체에도 유지.

관련 파일(리포에 포함): `Dockerfile`, `.dockerignore`, `docker-compose.prod.yml`,
`.github/workflows/ci.yml`, `.github/workflows/deploy.yml`.

---

## 1. GitHub 저장소 + 시크릿

```bash
# GitHub에서 비공개 repo 생성(예: tenbilsoft/cms) 후
git remote add github git@github.com:tenbilsoft/cms.git   # 기존 자체 git과 병행
git push github main
```

Settings ▸ Secrets and variables ▸ Actions:

| 시크릿 | 값 |
|--------|-----|
| `DEPLOY_HOST` | 운영서버 IP/호스트 |
| `DEPLOY_USER` | 배포용 SSH 계정(docker 실행 권한) |
| `DEPLOY_SSH_KEY` | 그 계정의 **개인키**(공개키는 서버 `authorized_keys`에) |

`GITHUB_TOKEN`은 자동 제공 — 이미지 push(빌드 잡) 및 서버의 GHCR pull 로그인(배포 잡)에 쓰여 **별도 PAT 불필요**.

> `deploy.yml`은 `ghcr.io/<owner>/<repo>`(소문자)로 push한다. `docker-compose.prod.yml`의
> `APP_IMAGE` 기본값을 실제 owner/repo로 맞출 것.

---

## 2. 서버 준비 (1회)

```bash
curl -fsSL https://get.docker.com | sh
sudo usermod -aG docker $USER      # 재로그인
sudo mkdir -p /opt/rboard/uploads /opt/rboard/logs
sudo chown -R $USER:$USER /opt/rboard
```

`/opt/rboard/`에 리포의 **`docker-compose.prod.yml`** 복사 + **`.env`** 작성:

```bash
APP_SECRET=<openssl rand -hex 32>
POSTGRES_PASSWORD=<강력한 DB 비밀번호>
APP_IMAGE=ghcr.io/tenbilsoft/cms:latest
SITE_URL=https://board.example.com
SESSION_SECURE=1
# nginx=호스트, 앱=컨테이너 → 컨테이너가 보는 접속IP는 도커 게이트웨이.
# 실 클라 IP를 XFF로 복원하려면 도커 브리지 대역을 신뢰(WAF/통계 정확).
TRUSTED_PROXIES=172.16.0.0/12
# 선택: SMTP_*, LOG_DIR=logs, RUST_LOG=info,sqlx=warn, ADMIN_INITIAL_PASSWORD
```

> `.env`의 `DATABASE_URL`은 compose가 `postgres` 서비스로 덮어쓰므로 불필요.
> 게이트웨이를 좁히려면 기동 후 `docker network inspect rboard_default | grep Gateway`로 확인.

**nginx**는 [DEPLOY.md §5](DEPLOY.md)와 동일(HTTPS 종단 + `proxy_pass http://127.0.0.1:3000` + XFF).
단, 정적/업로드는 컨테이너 안에 있으므로 `/static`·`/uploads`를 nginx `alias`로 직접 서빙하려면
호스트에 마운트된 경로(`/opt/rboard/uploads`)와 이미지 내 `static`을 함께 고려해야 한다.
간단히 하려면 전부 앱으로 프록시(정적 오프로드 없이)해도 동작한다.

---

## 3. 첫 배포 / 이후

- `main` push → CI 통과 후 자동 빌드·배포. 수동: Actions ▸ **Deploy** ▸ Run workflow.
- 최초 빈 DB면 admin 초기 비번이 앱 로그에 1회 출력(D-027):
  ```bash
  docker compose -f docker-compose.prod.yml logs app | grep -i 비밀번호
  ```
- **롤백**: GHCR의 이전 `sha` 태그로 `APP_IMAGE`를 바꿔 `up -d`. (마이그레이션은 전진 전용)
- **백업**:
  ```bash
  docker compose -f docker-compose.prod.yml exec -T postgres pg_dump -U rboard rboard | gzip > backup_$(date +%F).sql.gz
  ```
  `uploads/`도 함께 백업.

> 개발용 `docker-compose.yml`(postgres만)과 운영 `docker-compose.prod.yml`(앱+PG)은 별개다.
