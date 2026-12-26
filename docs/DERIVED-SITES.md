# 파생 사이트 제작·운영 가이드 (D-030/D-031)

Ondol는 여러 서비스의 뼈대(베이스 스켈레톤)다. 이 문서는 뼈대 위에 새 사이트를 만들고,
뼈대 개선을 계속 받아오고, 한 서버에 여러 사이트를 배포하는 절차를 정리한다.

## 1. 새 파생 사이트 시작하기

```bash
# 1) 뼈대를 clone해 새 저장소로
git clone <NAS의 ondol 저장소> mysite && cd mysite
git remote rename origin upstream            # 뼈대 = upstream
git remote add origin <NAS의 mysite 저장소>  # 사이트 자체 저장소
git push -u origin main

# 2) 사이트 크레이트 만들기 (sites/main을 본보기로)
cp -r sites/main sites/mysite
#    sites/mysite/Cargo.toml: name = "mysite" 로 변경
#    루트 Cargo.toml: members/default-members에 "sites/mysite" 추가(또는 교체)

#    ★ 데모 콘텐츠를 지운다 (D-238) — sites/main 은 기능을 전부 켠 종합 데모다.
#      init_db() 안의 `demo::seed_all(db).await` **한 줄**을 지우면 빈 사이트가 된다.
rm -rf sites/mysite/src/demo sites/mysite/src/about.rs sites/mysite/content
#      main.rs 에서 `mod demo;` `mod about;` 과 routes()/init_db() 의 해당 줄을 지우고,
#      Cargo.toml 의 toml/include_dir/uuid/tracing 의존성도 함께 지운다(데모 전용).
#      themes/main 은 남겨도 되고(중립 톤 편집형 홈), 자기 테마를 만들 거면 지운다.

# 3) .env 구성 (사이트별 DB/포트/업로드 경로)
cp .env.example .env
#    DATABASE_URL=postgres://...:5432/mysite  ← 사이트 전용 DB
#    BIND_ADDR=127.0.0.1:3002                 ← 사이트 전용 포트
#    UPLOAD_DIR=uploads
#    SITE_TEMPLATE_DIR=site-templates         ← 템플릿을 바꿀 거라면

cargo run   # 첫 기동 시 스키마 생성 + admin 비밀번호 콘솔 출력
```

마지막으로 `docs/SITE.md`를 만들어 **기반 뼈대 버전**(예: v0.1)과 **뼈대와 달라진 점**을 기록한다.

## 2. 커스터마이징 — 수정해도 되는 곳 / 안 되는 곳

| 자유롭게 수정 | 수정 금지 (뼈대 영역) |
|---|---|
| `sites/<자기 사이트>/` (라우트·테이블·로직) | `crates/ondol-core/` |
| `site-templates/` (오버레이 — 바꿀 파일만) | `templates/` (코어 템플릿) |
| `.env`, 관리자 설정(site_settings) | `docs/`의 뼈대 결정(D-번호) |
| `static/` 추가 파일·테마 | 코어 static 파일 수정 |

- **화면 변경**: 코어 템플릿을 직접 고치지 말고, 같은 상대 경로로 `SITE_TEMPLATE_DIR`에 복사해 수정한다 (예: `site-templates/base.html`). 기동 시 코어 템플릿을 덮어쓴다.
- **기능 추가**: `SiteHooks` 구현 — `routes()`(새 경로만, 코어와 겹치면 기동 시 패닉), `init_db()`(사이트 전용 테이블, IF NOT EXISTS로 멱등하게), `hourly()`(1시간 주기 작업), `minutely()`(1분 주기의 짧은 DB 작업, D-329). 예시는 `sites/main/src/main.rs` 주석 참고.
- **데모·초기 데이터 시드**: 그룹/게시판/글/댓글/회원/테마 활성은 직접 SQL·SeaORM 을 쓰지 말고 코어 `ondol_core::demo` 툴킷(`ensure_group`·`ensure_board`·`board_is_empty`·`insert_posts`·`activate_theme_once` …, D-286)을 쓴다 — 전부 멱등이고 코어 통합 테스트가 덮는다. 본보기는 `sites/forum/src/main.rs`. 회원 프로필 JSON(`/profile.json`)도 `demo::member_profile_json` 을 `routes()` 에 마운트하면 된다.
- **의존성**: axum/sea_orm 등은 `ondol_core::axum`처럼 **코어 재노출을 사용**한다. 자체 버전을 추가하면 타입이 안 맞는다.
- **코어를 고치고 싶다면**: 그것은 뼈대가 일반화가 덜 된 신호다. 뼈대 저장소에서 설정/확장 지점으로 구현하고 태그를 발행한 뒤 머지로 받는다.

### 인-레포 스타터 → 실서비스 승격 체크리스트 (D-111)

포트폴리오 스타터(`sites/<id>` + `themes/<id>` + `fronts/<id>`)를 실서비스로 승격할 때:

1. **저장소 분리**: 위 1장 절차대로 clone → `sites/<id>`·`themes/<id>`·`fronts/<id>`만 남기고 정리
2. **데모 OAuth 자격 교체(필수)**: 시드의 고정 `<id>-headless` client_id/secret은 데모 전용 —
   시드 코드에서 제거하고 `/developer`에서 실제 클라이언트 발급, 프런트 `.env.local`로 주입
3. **시드 데이터 정리**: 데모 글/상품/좌석 시드를 제거하거나 실데이터로 교체 (시드 플래그 `seeded_*` 확인)
4. `.env` 실값: DB/포트/SITE_URL/`ADMIN_INITIAL_PASSWORD` 미설정(랜덤)/`SESSION_SECURE=1`/TRUSTED_PROXIES
5. `docs/SITE.md`에 기반 뼈대 버전 기록 (기존 규약)

## 3. 뼈대 개선 받아오기 (업스트림 머지)

```bash
git fetch upstream --tags
git merge v0.2          # 뼈대 릴리스 태그 단위로 머지
cargo build && cargo run   # 확인 후
git push origin main
```

- 보안 수정 태그는 **즉시**, 기능 태그는 분기별 정도로 머지한다.
- 위의 수정 영역 분리를 지켰다면 충돌은 거의 없다. 충돌이 났다면 대부분 코어를 직접 고쳤다는 뜻 — 그 변경을 뼈대로 옮기는 것을 검토한다.
- DB 스키마는 기동 시 자동 마이그레이션(멱등 부트스트랩)되므로 별도 마이그레이션 절차가 없다.

## 4. 뼈대 쪽 운영 규칙

- 새 결정은 DECISIONS.md에 D-번호로 (기존 규칙 그대로)
- 릴리스: `git tag v0.x && git push upstream --tags` + CHANGELOG 한 줄
- README에 **파생 사이트 목록**(사이트명 / 저장소 / 기반 버전)을 유지 — 보안 수정 시 전파 체크리스트로 사용

### 공개 API 폐기(deprecation) 정책 (D-081)

파생 사이트가 의존하는 **공개 API**(= `SiteHooks` 트레이트, `run()`/`build_app()` 진입점,
`ondol_core::` 재노출 의존성, 각 핸들러 모듈의 `routes()`, `AppState` 공개 필드)를 바꿀 때는:

1. **깨는 변경은 바로 하지 않는다** — 기존 시그니처를 유지한 채 새 항목을 추가하고,
   기존 항목에는 `#[deprecated(note = "vX.Y에서 제거 예정 — 대신 ○○ 사용")]`을 단다.
   (컴파일 경고로 파생 사이트가 머지 시점에 즉시 인지)
2. **한 버전 유예** — deprecated 표시된 릴리스(`v0.N`)의 **다음** 릴리스(`v0.N+1`)부터 제거할 수 있다.
   CHANGELOG에 "Deprecated"/"Removed" 항목으로 명시한다.
3. **기본 구현 우선** — `SiteHooks`에 메서드를 추가할 때는 반드시 기본(no-op) 구현을 제공해
   기존 파생 사이트가 수정 없이 컴파일되게 한다(지금까지의 관례를 규칙으로 승격).
4. **불가피한 즉시 파괴**(보안 수정 등)는 CHANGELOG에 **BREAKING**으로 표기하고
   README의 파생 사이트 목록을 따라 개별 통지한다.

## 5. 배포 — 한 서버에 여러 사이트

```
nginx (80/443, 도메인별 server 블록)
  ├── site-a.com → proxy_pass 127.0.0.1:3001   (systemd: ondol-site-a)
  └── site-b.com → proxy_pass 127.0.0.1:3002   (systemd: ondol-site-b)
PostgreSQL 1개 인스턴스: DB site_a / site_b 분리 (백업도 사이트 단위 pg_dump)
```

- 사이트별로: 작업 디렉터리(저장소 clone), `.env`(포트/DB/업로드), systemd 유닛 1개
- nginx에는 `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;` —
  앱 `.env`에 `TRUSTED_PROXIES=127.0.0.1`, HTTPS 종단 시 `SESSION_SECURE=1` (ROADMAP 배포 체크리스트 참고)
- 배포 절차: `git merge → cargo build --release → systemctl restart <unit>`
  (graceful shutdown이라 처리 중 요청 유실 없음, 기동 시 자동 마이그레이션)

systemd 유닛 예시 (`/etc/systemd/system/ondol-mysite.service`):

```ini
[Unit]
Description=Ondol - mysite
After=network.target postgresql.service

[Service]
WorkingDirectory=/srv/mysite
ExecStart=/srv/mysite/target/release/mysite
Restart=on-failure
# .env는 WorkingDirectory에서 자동 로드됨

[Install]
WantedBy=multi-user.target
```

## 필요한 도메인만 켜기 (D-163)

코어는 상점·저작 스튜디오·예약·위키를 다 갖고 있지만, **파생 사이트가 전부 떠안을 이유는 없다.**
`Cargo.toml` 에서 필요한 것만 고른다:

```toml
# 블로그/게시판형 — 선택 도메인 전부 끔
ondol-core = { path = "../../crates/ondol-core", default-features = false, features = ["redis"] }

# 쇼핑몰형 — 상점만
ondol-core = { path = "../../crates/ondol-core", default-features = false, features = ["redis", "shop"] }

# 기본값(전부 켬) — 아무것도 안 적으면 이것
ondol-core = { path = "../../crates/ondol-core" }
```

| feature | 켜면 딸려오는 것 |
|---|---|
| `shop` | `/shop`·`/pay` 라우트, 상점 관리 화면, 결제 게이트웨이, `shop_*` 8테이블, 로그인 시 장바구니 병합 |
| `studio` | `/studio`·`/books` 라우트, 집필 워커(10초 주기), pgvector RAG, `book_*` 13테이블 |
| `reserve` | `/reserve` 라우트, 대기열 입장 워커(1초 주기), `AppState.reserve` 스토어, 예약 3테이블 |
| `wiki` | `/wiki` 라우트, 위키 메뉴 시드, 검색 인덱스, `wiki_*` 2테이블 |

**끄면 라우트가 404가 되는 게 아니라 아예 없다** — 관리자 화면·백그라운드 작업·공격 표면이
함께 사라지고, 스키마도 안 만들어진다(전부 끔 53테이블 / 전부 켬 80테이블).

주의할 점 셋:

1. **기본값은 전부 켬**이다. 기존 파생 사이트와 배포는 아무것도 안 바꿔도 그대로 동작한다.
2. 절감은 **사이트를 단독 빌드할 때** 생긴다(`cargo build -p myblog`). cargo 는 워크스페이스
   한 번의 빌드 안에서 feature 를 합집합하므로 `cargo build --workspace` 는 전부 켠 코어를 만든다.
3. 나중에 기능을 켜면 그때 스키마가 적용된다 — 꺼진 동안 마이그레이션 이력을 남기지 않기 때문이다.
   이미 테이블이 있는 DB 에서 켜도 전부 `IF NOT EXISTS` 라 안전하다.

새 선택 도메인을 코어에 추가한다면 `crates/ondol-core/src/db.rs` 의 `required_feature()` 매니페스트에
마이그레이션 파일명을 등록해야 스키마까지 갈린다.

## 코어를 고치지 않고 늘리는 것 (D-164)

`SiteHooks` 에 확장점이 셋 있다. 전부 기본 구현이 있으므로 필요한 것만 덮어쓰면 된다.

```rust
impl SiteHooks for MySite {
    // ① 자체 결제 게이트웨이 — 코어(무통장·토스·포트원) 뒤에 붙는다
    fn payment_gateways(&self) -> Vec<Box<dyn ondol_core::payments::PaymentGateway>> {
        vec![Box::new(MyPg)]
    }

    // ② 자체 소셜 로그인 — 코어(카카오·네이버·구글) 뒤에 붙는다
    fn oauth_providers(&self) -> Vec<Box<dyn ondol_core::handlers::social::OauthProvider>> {
        vec![Box::new(MyOauth)]
    }

    // ③ 자체 관리 권한 — 표시명은 SITE_I18N_DIR 오버레이에 `cap.newsletter` 로
    fn extra_capabilities(&self) -> &'static [&'static str] {
        &["newsletter"]
    }
}
```

- **같은 `id()` 를 코어와 겹치면 사이트 것이 이긴다** — 코어 구현의 동작만 바꾸고 싶을 때 쓴다.
- 결제는 `key_fields()` 메타데이터만 채우면 관리자 설정 화면의 입력란·체크아웃 선택지·리턴
  라우트가 자동으로 따라온다. 구현체 하나면 된다.
- 소셜 로그인이 **데이터가 아니라 트레이트**인 이유는 userinfo 응답 형태가 제공자마다 다르기
  때문이다 — 파싱까지 사이트가 제공한다.
- 자체 권한은 그룹/권한 관리 화면 체크박스에 자동으로 나타나고, 사이트 라우트는
  `RequireCap` 로 가드하면 된다. 다만 **코어 관리자 네비에는 자동으로 안 나온다**
  (네비가 코어 권한 키로 분기한다) — 사이트 자기 템플릿에서 렌더할 것.

무엇이 확장 가능한지의 정본은 `crates/ondol-core/tests/public_contract.rs` 다 (D-161).
거기에 세 확장점이 **실제로 구현돼 있고**, 그 파일이 컴파일된다는 것이 곧 계약의 증명이다.

## 저작 스튜디오를 늘리는 것 (D-329)

집필 화면·바이블·독자 화면은 코어에 있다. 사이트만의 기능(일정, 목표, 예약 같은 것)은 자기 크레이트에 두고 아래 셋으로 붙인다.

```rust
use ondol_core::studio::StudioProject;

impl SiteHooks for MySite {
    fn routes(&self) -> Router<AppState> {
        // 책 번호의 이름은 {id} 여야 한다 — StudioProject 가 이 이름을 읽는다
        Router::new()
            .route("/desk/{id}", get(desk))
            .route("/desk/{id}/section/{nid}/stage", post(stage)) // nid 가 이 책의 것인지 다시 확인한다
    }

    // 1분 주기. 동시에 둘이 돌지 않지만 인스턴스가 여럿이면 1분에 여러 번 돌 수 있다. 짧은 DB 작업만
    async fn minutely(&self, state: &AppState) -> anyhow::Result<()> {
        daily::recount(&state.pool).await
    }
}

async fn stage(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject, // 스튜디오 권한 + 본인(또는 관리자)의 책
    Path((_, nid)): Path<(i64, i64)>,
    Form(f): Form<StageForm>,
) -> Result<Response> {
    // 추출기는 책까지만 확인한다 — 절은 `WHERE id = $1 AND project_id = $2` 로 다시 확인한다
}
```

- **소유 확인**: `StudioProject` 를 받는 핸들러만 만든다. 권한이 없으면 `/`, 남의 책·없는 책·`{id}` 가 없는 주소는 `/studio` 로 간다(303). `fetch` 로 부르는 길도 303 을 받으므로 화면 쪽에서 `res.redirected` 를 본다. `ProjectFull` 은 추출기가 준 것을 읽기만 한다.
- **CSRF**: 쓰기는 **POST 로만** 받고 `/api/` 아래에 두지 않는다 — 코어의 미들웨어는 POST 만 검사하고 `/api/` 는 지나친다(토큰으로 인증하는 자리라서). 본문은 JSON 이 아니라 폼(`application/x-www-form-urlencoded`)으로 보내고, 폼에 `partials/csrf.html` 을 넣거나 `fetch` 본문에 `csrf_token` 을 더한다.
- **`minutely`**: 실패하거나 패닉해도 다음 분에 다시 불린다. 40초 안에 끝나지 않으면 거기서 버려지고 오류가 기록된다(커밋하지 않은 것은 롤백된다). 받은 `state` 의 `pool`·`db` 는 훅만 쓰는 커넥션 셋짜리 풀이고, 문장 하나는 30초, 잠금 기다림은 10초에서 서버가 끊는다(D-331). 일이 둘 이상이면 `tokio::join!` 으로 나누고 각자 시간 제한을 둔다 — 하나가 멈춰도 나머지가 끝난다(`sites/studio/src/lib.rs`). 모델 호출이나 외부 전송은 넣지 않는다. 인스턴스마다 분의 시작이 달라 1분에 여러 번 돌 수 있고 중간에 죽으면 처음부터 다시 돌므로, 두 번 돌아도 결과가 같아야 하고, 한 번만 일어나야 하는 일은 상태 변경과 완료 기록을 한 트랜잭션에 넣는다. 최대 1분 남짓 늦을 수 있다.
- **메뉴**: `SITE_TEMPLATE_DIR` 에 `studio/site_nav.html` 을 두면 왼쪽 메뉴 띠의 "내 책 목록" 바로 뒤에 나온다(모든 스튜디오 화면, D-335). 띠의 다른 항목처럼 `<a>` 안에 아이콘과 글자를 넣고, 지금 화면이면 `aria-current="page"` 를 붙인다(`sites/studio/templates/studio/site_nav.html`). `project.id` 를 쓸 수 있고, `studio/base.html` 을 쓰는 화면에는 `studio_screen` 도 있다. 자기 화면은 `studio/base.html` 을 상속하고 컨텍스트에 `project` 를 넣는다. 블록은 `studio`(내용)·`studio_title`(머리줄 이름, 덮지 않으면 책 제목)·`studio_top`(머리줄 오른쪽)·`studio_list`(회차 목록 칸, 비우면 칸이 없다)다.
- **발행 화면**: `studio/site_publish.html` 은 발행 화면의 "리더 공개" 칸 끝에 나온다(D-331). `project` 를 쓸 수 있다. 공개 범위를 바꾸는 폼은 `form[action$="/publish/reader"]` 이고 칸 이름은 `public`·`upto` 다.
- **공개 범위를 바꾸는 사이트**: 책 행을 `FOR NO KEY UPDATE` 로 잠근 **다음** 절 순서를 읽고 `published_upto` 를 쓴다. 목차 편집이 순서를 바꾼 뒤 같은 행을 잠그고 범위를 다시 세기 때문이다. 절을 직접 지우거나 옮기면 `book::boundary_after` 로 범위를 맞춘다.
- **모델 호출**: `ondol_core::ai::resolve_writer_metered` 로 한다 — 부른 사람의 하루 한도를 센다. 책의 설정 자료(캐논·인물·세계관·복선·비트·관계·사건) 표는 직접 읽지 않는다. "AI에 보내지 않기"는 코어의 `PromptBible` 만 지킨다. `tests/studio.rs` 의 소스 검사가 표는 이 저장소의 `sites/` 전체에서, 모델 호출은 `sites/studio` 에서 본다.
- **원고와 공개 범위**: 원고(`book_nodes.content`·초안·버전)는 사이트가 직접 고치지 않는다 — 판 번호와 사람 글 보호를 지나치게 된다.
