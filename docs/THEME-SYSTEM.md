# 프레젠테이션 시스템 설계 — 테마 · 스킨 · 헤드리스 (D-066)

> 상태: **구현 완료**(P1~P4). 관리자 화면은 `/admin/appearance`(`handlers/appearance.rs`),
> 테마 10벌은 `themes/`, 스킨은 `skins/` 에 있다. 결정 근거·대안은 [DECISIONS.md D-066](DECISIONS.md) 참고.
> 최종 갱신 2026-07-26 (D-142 정합 점검 — "설계 확정, 미구현" 표기가 구현 완료 후에도 남아 있었다).
>
> 보안: 패키지는 인증·관리자 템플릿을 오버라이드할 수 없다 (D-138 `is_protected_template`).

> **새 테마를 만들기 전에 [컴포넌트 카탈로그](design-preview/components.html)를 먼저 본다** (D-234).
> 코어에 이미 있는 것을 다시 만들지 않기 위해서다 — 감사해 보니 `.empty` 하나가 **코어에 있는데도**
> 파생 테마에서 5번 다시 만들어져 있었다. 없어서가 아니라 있는 줄 몰라서였다.
> 카탈로그는 `static/style.css` 를 직접 읽어 렌더하므로 코드와 어긋날 수 없다.

## 1. 목표와 3계층 모델

워드프레스처럼 **레이아웃+디자인을 패키지로 선택·공유·설치**하고, 선택 시 **헤드리스(Next/Vue)** 도 지원한다.

```
① 테마(Theme)   사이트 크롬: base / header / footer / aside 레이아웃 + 디자인 토큰   [사이트 전역]
② 스킨(Skin)    게시판 콘텐츠: 목록 / 보기 / 쓰기 레이아웃 + 디자인                  [게시판별]
③ 렌더 모드      classic(서버 렌더, ①②적용) ↔ headless(JSON API + 외부 프론트)        [사이트/게시판별]
```

핵심 원칙:
- **폴백 우선**: 코어 기본 템플릿이 항상 존재. 테마/스킨이 일부 slot만 채워도 동작 → 점진·비파괴.
- **코드 실행 없음**: 테마는 Tera 템플릿(로직만, 임의 코드 불가) → 외부 테마 수용이 PHP보다 구조적으로 안전.
- **스켈레톤 정합(D-026)**: 파생 사이트는 코어 수정 없이 패키지 교체로 차별화.

## 2. 현재 → 목표 (격차)

| 항목 | 현재 | 목표 |
|------|------|------|
| 테마 | `static/themes/{name}.css` 색상만, 하드코딩 목록 | 레이아웃(header/footer/aside/base) + 토큰 포함 패키지, 설치형 |
| 스킨 | `board.skin ∈ {list,gallery,blog}` 하드코딩 분기 | 스킨 패키지(id 참조), 폴백 |
| 설치 | 코어 수정/재컴파일 | zip 업로드 → 핫스왑(무중단) |
| 헤드리스 | `/api/v1/*` Bearer, 공개읽기/CORS 없음 | 완전 공개 콘텐츠 API + CORS + 렌더모드 토글 + Next 스타터 |
| 템플릿 로딩 | 기동 1회 `Tera::new` | `arc-swap`로 재빌드·교체 |

## 3. 패키지 포맷

```
themes/<id>/
  theme.toml
  templates/            # 코어 동일 경로를 오버라이드 (base.html, partials/header.html, footer.html, aside.html …)
  assets/               # /themes/<id>/assets/* 로 서빙 (style.css, 이미지 등)
  preview.png
skins/<id>/
  skin.toml
  templates/            # board_list.html, post_view.html, post_form.html …
  assets/
  preview.png
```

`theme.toml` (예):
```toml
id = "editorial"
name = "Editorial"
version = "1.0.0"
author = "Yangseok"
type = "server"          # server | headless
slots = ["base", "partials/header", "partials/footer", "partials/aside"]
[tokens]                 # 디자인 토큰 → CSS 변수로 노출(헤드리스 API에서도 제공)
c-primary = "#17171c"
font-display = "Space Grotesk"
```

`skin.toml` (예):
```toml
id = "magazine"
name = "Magazine"
version = "1.0.0"
features = ["list", "gallery", "blog"]   # 지원 표시 방식
templates = ["board_list", "post_view"]  # 채우는 slot (나머지는 코어 폴백)
```

## 4. 템플릿 해석 순서 (오버라이드 체인)

기존 파생 오버레이(D-031, `site_template_dir`)를 일반화한다. 같은 템플릿 이름을 아래 우선순위로 해석:

```
활성 스킨(skins/<active>/templates)  ▶ 게시판 콘텐츠 slot
  ▶ 활성 테마(themes/<active>/templates)  ▶ 사이트 크롬 slot
    ▶ 사이트 오버레이(site_template_dir, D-031)
      ▶ 코어(templates/, 폴백)
```

Tera는 같은 이름 등록 시 나중 것이 이김 → 위 순서대로 적재. 매니페스트 `slots`/`templates`에 선언된 것만 오버라이드(예측 가능).

## 5. 핫스왑 (무중단 설치) — P2

- `AppState.tera: Arc<Tera>` → **`arc-swap::ArcSwap<Tera>`** 로 변경. 렌더는 `state.tera.load()`.
- 설치/활성 변경 시 새 `Tera`를 빌드해 `store()`로 교체(진행 중 요청은 기존 Arc로 안전 종료).
- 설치 흐름: zip 업로드 → 매니페스트 검증(필수 필드·자산 경로 `..` 금지·용량 한도) → `themes/<id>/` 적재 → DB 등록 → (활성 시) Tera 재빌드·스왑.
- 다중 인스턴스(D-025): 설치 파일은 공유 볼륨, 활성 상태는 DB. 각 인스턴스가 활성 변경을 감지(폴링/주기 재빌드)하거나 관리 신호로 재빌드. 단일 서버 운영(메모리)에선 즉시 스왑으로 충분.

## 6. 자산 서빙

- 테마/스킨 자산: `/themes/<id>/assets/*`, `/skins/<id>/assets/*` → `ServeDir`(현재 `/uploads`와 동형).
- `base.html`은 활성 테마 토큰 CSS + `assets/style.css`를 링크. 캐시 버스팅은 기존 `asset_version`(D-051) 재사용 + 패키지 version.

## 7. DB 스키마 (예정)

```sql
CREATE TABLE installed_themes (
  id TEXT PRIMARY KEY,           -- 매니페스트 id
  name TEXT NOT NULL, version TEXT NOT NULL, author TEXT,
  kind TEXT NOT NULL,            -- 'theme' | 'skin'
  type TEXT NOT NULL DEFAULT 'server',
  manifest JSONB NOT NULL,       -- 원본 매니페스트
  installed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- 활성 테마는 site_settings('active_theme'), 활성 스킨은 board.skin = 패키지 id.
-- 렌더 신호: site_settings('render_mode')=classic|headless — **프런트에 알리는 값**이며
-- 서버 렌더를 끄지 않는다(/api/site 로 전달, 헤드리스 앱이 분기). D-157에서 라벨 정정.
-- (`boards.render_mode` 컬럼은 기획에만 있고 구현되지 않았다 — 마이그레이션에 없음.)
```

## 8. 헤드리스 API — P3

기존 D-057 `/api/v1/*`(Bearer)을 **공개 콘텐츠 API**로 확장한다.

- **공개 읽기**: 공개 콘텐츠는 토큰 없이(또는 공개 키) 조회. 쓰기/비공개는 기존 OAuth2 유지.
- **CORS**: 허용 오리진 설정(`.env`/site_settings) → 브라우저 SPA/SSR가 직접 호출.
- **엔드포인트(신규/정비)**:
  - `GET /api/v1/site` — 사이트 메타 + **디자인 토큰** + 네비게이션(메뉴 트리).
  - `GET /api/v1/boards`, `/boards/{slug}/posts`, `/posts/{id}`(+댓글), `/pages/{slug}`, `/menus` (대부분 존재 → 응답 표준화/페이지네이션/필드 정비).
  - 목록은 cursor/page + `updated_at`로 ISR 친화.
- **렌더 모드 토글**: 사이트/게시판이 `headless`면 서버 라우트는 렌더 생략(API only) 또는 외부 프론트 URL로 안내.
- **재검증 훅**: 발행/수정 시 기존 **웹훅(D-057 3a)** 으로 Next `revalidateTag/Path` 엔드포인트 호출 → 정적 재생성.
- **공식 Next 스타터**(레퍼런스 헤드리스 테마): `examples/next-starter/` — 위 API 소비, 토큰→CSS 변수 매핑, ISR+웹훅 재검증 구성. 복제해 바로 시작.

## 9. 단계별 로드맵

- **P1 ✅ 구현 완료 (2026-06-22, 서버 렌더, 설치는 디렉터리+재시작)**
  - ✅ `base.html`을 `partials/{header,footer,aside}.html`로 분해(코어 폴백).
  - ✅ 템플릿 해석 체인(4장): `build_tera`가 코어▶사이트▶활성테마▶스킨(`skins/<id>/` 네임스페이스) 순서로 적재.
  - ✅ 게시판 스킨 패키지 렌더: `handlers::skin_template`이 `skins/<board.skin>/board.html` 우선, 없으면 코어 폴백. 내장 list/gallery/blog는 코어 처리 유지.
  - ✅ 매니페스트(`skin.toml`/`theme.toml`) + `installed_skins`/`installed_themes` 로더 + 관리자 선택(게시판 스킨 드롭다운·설정 테마 드롭다운, 검증 완화).
  - ✅ 예시 패키지 `skins/magazine`(테마의 레이아웃 오버라이드는 테스트 픽스처로 검증 — default 복제 같던 예시 `themes/editorial`은 제거). 테스트 하니스를 `build_tera`로 통일.
  - 잔여(→P2): 패키지 테마 자산(`/themes/<id>/assets/*`) 서빙, 핫스왑(현재 활성 변경 후 재시작 필요).
- **P2 ✅ 구현 완료 (2026-06-22, 핫스왑)**
  - ✅ `AppState.tera: Arc<ArcSwap<Tera>>` 전환 + `reload_tera`로 설치/활성 시 무중단 재빌드.
  - ✅ 관리자 `/admin/appearance`: zip 설치(매니페스트 검증·경로 탈출 차단)·테마 활성·내보내기(zip)·삭제 — 전부 재시작 없이 즉시 적용.
  - ✅ 테마/스킨 자산 `ServeDir`(`/themes/<id>/assets`·`/skins/<id>/assets`), base.html `theme_css`.
  - 의존성: `arc-swap`, `zip`.
- **P3 ✅ 핵심 완료 (2026-06-22, 헤드리스)**
  - ✅ 공개 부트스트랩 `GET /api/site`(토큰 불필요, CORS): 사이트 메타 + 네비(메뉴 트리) + 디자인 토큰 + 렌더 모드.
  - ✅ 렌더 모드(classic|headless) 관리자 설정.
  - ✅ `examples/next-starter/`(App Router): 토큰→CSS 변수, 메뉴 렌더, ISR + 온디맨드 `revalidate` 라우트.
  - 잔여: 발행 시 웹훅→Next revalidate 자동 발행 연동(현재 수신 라우트+문서, 웹훅 등록으로 수동 연결), `/api/v1/*` 콘텐츠 응답 표준화/페이지네이션 확대.
- **P4(선택)** — 원격 레지스트리/마켓, 버전·업데이트 알림, 미리보기 스크린샷 갤러리.

## 10. 라이프사이클 영향 (D-039)

P2에서 템플릿 로딩이 기동 1회 → 런타임 재빌드로 바뀌고(핫스왑), 자산 ServeDir·(필요시) 활성변경 감지 워커가 추가된다 → 구현 시 `docs/LIFECYCLE.html` 동기화.
