# 01 · 디자인 시스템 — 파생이 각자 만든 것을 코어로

> [README](README.md) D1. 반복 패턴은 코어 `static/style.css` 로, `main` 고유 톤은 `themes/main` 으로.

## 1. 감사 — 무엇이 몇 번 다시 만들어졌나

파생 10종의 `themes/<id>/src/input.css` 를 전수 조사했다. 결과가 두 갈래로 갈린다.

### 갈래 A — 코어에 컴포넌트가 **있어서** 재정의만 한 테마 (정상)

| 테마 | 재정의한 코어 클래스 | CSS 크기 |
|---|---|---|
| `community` | `.list-table` `.notice-row` `.cat-badge` `.comment-count` | 1.8KB |
| `shop` | `.gallery` `.gallery-card` `.gallery-thumb` `.cat-tabs` `.btn-primary` | 4.2KB |
| `wiki` | `.wiki-head` `.wiki-layout` `.wiki-page-list` `.wiki-content` | 1.6KB |

**테마 시스템이 의도대로 동작한 경우다.** 코어 컴포넌트가 있으면 테마는 토큰과 몇 줄로 끝난다.

### 갈래 B — 코어에 **없어서** 새 네임스페이스를 판 테마 (문제)

| 테마 | 새로 판 접두사 | 실제로 만든 것 |
|---|---|---|
| `forum` | `.f*` | `.fbanner` `.fthreads` `.fthread` `.favatar` `.fmeta` `.fstat` `.fempty` |
| `blog` | `.blog-*` | `.blog-masthead` `.blog-list` `.blog-item` `.blog-thumb` `.blog-empty` |
| `magazine` | `.mag-*` | `.mag-masthead` `.mag-cover-art` `.mag-grid` `.mag-card` `.mag-empty` |
| `jobs` | `.job(s)-*` | `.jobs-head` `.jobs-chips` `.jobs-list` `.job-card` `.job-logo` `.jobs-empty` |
| `realestate` | `.re-*` | `.re-head` `.re-chips` `.re-grid` `.re-card` `.re-photo` `.re-empty` |
| `reserve` | `.rsv-*` | `.rsv-photo` `.rsv-card` `.rsv-flag` `.rsv-seat` |
| `studio` | `.bk-*` | `.bk-h` `.bk-shelf` `.bk-card` `.bk-cover` `.bk-cv-art` `.bk-sec` |

### 겹치는 것을 세면

| 패턴 | 다시 만든 횟수 | 어디서 |
|---|:--:|---|
| **섹션 머리말**(제목+설명 배너) | **7** | `.fbanner` `.dcgall-banner` `.blog-masthead` `.mag-masthead` `.jobs-head` `.re-head` `.bk-h` |
| **사진 카드 그리드** | **6** | `.mag-grid` `.re-grid` `.gallery` `.bk-shelf` `.rsv-card` `.blog-list` |
| **빈 상태** | **5** | `.fempty` `.blog-empty` `.mag-empty` `.jobs-empty` `.re-empty` — **코어에 `.empty` 가 이미 있는데** 아무도 안 썼다 |
| **커버/히어로 아트** | **4** | `.mag-cover-art` `.sp-hero` `.bk-cv-art` `.rsv-photo` |
| **칩/필터 줄** | **3** | `.jobs-chips` `.re-chips` `.cat-tabs` |
| **아바타+제목+메타 리스트 행** | **3** | `.fthread` `.job-card` `.blog-item` |
| **세리프 본문 스택** | **3** | `--mag-serif` `--blog-serif` `--bk-serif` — **문자열이 완전히 동일하다** |
| **가격/강조 수치** | **2** | `.shop-price` `.re-price` |

`.empty` 가 5번 다시 만들어진 것이 이 감사의 요약이다 — **코어에 있는 줄 몰라서** 다시 만들었다.
컴포넌트가 없으면 다시 만들고, 있어도 안 보이면 다시 만든다. 승격과 함께 **문서화**가 필요하다.

## 2. 승격 목록 — 코어 `static/style.css` 에 추가

기존 클래스명은 **하나도 바꾸지 않는다**(파생 10종이 그대로 떠야 한다). 추가만 한다.

### 2-1. 토큰

```css
:root {
  /* 세리프 — blog/magazine/studio 가 각자 선언하던 것과 같은 스택 */
  --font-serif: "Iowan Old Style", "Apple SD Gothic Neo", Georgia, "Nanum Myeongjo", serif;
  /* 미디어 비율 — 카드가 종류마다 다른 비율을 쓴다 */
  --ratio-wide: 21 / 9;    /* 커버 */
  --ratio-card: 16 / 10;   /* 일반 카드 */
  --ratio-book: 3 / 4;     /* 책 표지·포스터 */
  --ratio-square: 1 / 1;   /* 상품 */
  /* 섹션 리듬 */
  --section-gap: 56px;
}
```

### 2-2. 컴포넌트 9종

| 클래스 | 하는 일 | 대체하는 것 |
|---|---|---|
| `.hero` / `.hero-split` | 홈 최상단. `split` 은 좌 텍스트 / 우 아트 2단 | (신규) |
| `.cover` | 대형 커버 아트 + 커커·제목·발췌. `--ratio-wide` | `.mag-cover-art` `.bk-cv-art` `.sp-hero` |
| `.card-grid` | `repeat(auto-fill, minmax(var(--card-min, 230px), 1fr))` | `.mag-grid` `.re-grid` `.gallery` `.bk-shelf` |
| `.card` (`.card-media` `.card-body` `.card-title` `.card-excerpt` `.card-meta`) | 카드 1장. `data-ratio` 로 비율 전환 | `.mag-card` `.re-card` `.gallery-card` `.bk-card` |
| `.section-head` (`.section-title` `.section-desc` `.section-more`) | 섹션 머리말 + "더 보기" | `.fbanner` `.blog-masthead` `.mag-masthead` `.jobs-head` `.re-head` `.bk-h` |
| `.row-list` / `.row` (`.row-avatar` `.row-main` `.row-stat`) | 아바타+제목+메타+수치 리스트 | `.fthread` `.job-card` |
| `.read-list` / `.read-item` (`.read-thumb` `.read-main`) | **작은 썸네일 + 제목** 가로 리스트. 사진이 있지만 주가 아닐 때 | `.blog-item` `.blog-thumb` |
| `.chip-row` / `.chip` (`.chip.on`) | 필터·카테고리 칩 줄 | `.jobs-chips` `.re-chips` `.cat-tabs` |
| `.banner-strip` / `.banner` (`.banner-cap`) | 운영자 배너 띠. 비율이 아니라 **높이 고정** + `object-fit:cover` | 기존 `.banner-row` 의 큰 형제 (아래 참고) |

`.badge` `.price` `.empty` `.gallery` 는 **이미 코어에 있다.** 승격 대신 **문서에 노출**한다(§4).
미리보기의 갤러리 2×2 는 새 컴포넌트가 아니라 `.card-grid` + `data-ratio="square"` 조합이다.

### `.banner-row` 는 지우지 않는다

코어에 이미 `.banner-row`(`max-height:90px` 이미지 나열)가 있고 코어 `index.html` 이 홈 상단에서
쓴다. 파생 10종이 그대로 상속하므로 **건드리지 않는다.** `.banner-strip` 은 같은 `banners`
데이터를 쓰는 **다른 배치**다 — 작은 띠(상단)와 큰 띠(하단) 중 템플릿이 고른다.

운영자 업로드 이미지는 **비율을 알 수 없다.** 그래서 `aspect-ratio` 가 아니라 높이(132px)를
고정하고 `object-fit:cover` 로 채운다. 1장이면 전폭 띠, 3장이면 1/3씩 — 개수가 몇이든
의도한 모양이 나온다. 비율로 잡으면 1장일 때 화면 절반을 먹는다.

### 2-3. 폰트 굵기 700 을 추가해야 한다 (필수)

승격 컴포넌트는 **700 weight** 를 쓴다 — 로고, `.section-title`, `.row-rank`, `.price`,
`.kicker`. 그런데 코어 `base.html` 의 폰트 URL 에는 700 이 없다:

```
현재  Inter:wght@400;500;600 & Space+Grotesk:wght@400;500 & Space+Mono
필요  Inter:wght@400;500;600;700 & Space+Grotesk:wght@400;500;700 & Space+Mono:wght@400;700
```

없는 굵기는 브라우저가 **가짜 볼드로 합성**한다 — 제목의 획이 뭉개지고 자간이 틀어진다.
`templates/base.html` 의 `<link href="…css2?family=…">` 한 줄을 위처럼 고친다.
**이걸 빠뜨리면 미리보기와 실제가 즉시 달라진다.**

### 2-4. 크기 영향

```
static/style.css   671줄  →  916줄 (+245)     ← 실제 승격 결과
```

계획의 "약 1,100줄"보다 적다. 컴포넌트를 줄여서가 아니라, 미리보기의 규칙 중 **메인 고유의 톤**
(헤더 크롬·검색 아이콘·푸터·940px 분기)이 코어가 아니라 `themes/main` 으로 갔기 때문이다.
코어에는 **어느 테마에서나 같은 것**만 남겼다.

파생 테마가 승격분으로 갈아타면 각 테마 CSS 는 줄어든다 — 그건 **후속 과제**이고 이번 범위가 아니다.

## 3. `themes/main` — main 고유 톤

코어가 골격이라면 `themes/main` 은 표정이다. 다른 테마와 같은 D-066 패키지 포맷이다.

```
themes/main/
  theme.toml        id="main"  name="Ondol 메인"  type="server"
  src/input.css     소스 (Tailwind 빌드 — D-116)
  assets/style.css  빌드 산출물 (커밋)
  assets/photos/    히어로·커버 사진
  templates/
    index.html      홈 — 코어 index.html 을 통째로 교체
    partials/header.html   2뎁스 드롭다운 헤더
```

```css
:root {
  /* 파생 10종이 각자 강한 색을 쓰므로(커뮤니티 남색·매거진 적색·상점 흑색…)
     메인은 그 위의 중립 축이어야 한다 — 니어블랙 주조에 딥그린 액센트 하나. */
  --c-primary: #17171c;
  --c-accent: #0f6b52;
  --c-accent-soft: #eaf5f0;
  --card-min: 260px;
}
```

**왜 메인만 색을 안 쓰나**: 홈이 10종의 콘텐츠를 한 화면에 모은다. 메인이 자기 색을 강하게
주장하면 매거진의 적색·상점의 흑색·예약의 청색과 부딪힌다. 메인은 **액자**여야 한다.

## 4. 재발 방지 — 컴포넌트가 있는 줄 알게 한다

`.empty` 가 5번 다시 만들어진 원인은 "코어에 무엇이 있는지 볼 곳이 없어서"다.

- **[`docs/design-preview/components.html`](../design-preview/components.html)** — 승격 11종 +
  기존 `.badge` `.price` `.empty` `.pagination` 을 한 화면에 나열하고 마크업을 함께 보여준다.
  목업 사본이 아니라 **`static/style.css` 를 직접 읽는다** — 카탈로그가 코드와 어긋날 수 없다.
- `docs/THEME-SYSTEM.md` 에 "새 테마를 만들기 전에 이 카탈로그를 먼저 본다"를 한 줄 넣었다.

린트로 강제하지 않는다 — 파생이 자기 유형에만 필요한 컴포넌트를 만드는 것은 정상이고,
막으면 테마 시스템의 목적(개방-폐쇄)이 깨진다. 막을 것은 **모르고 다시 만드는 것**뿐이다.

## 5. 함정 하나 — CSS 주석 안의 `*` + `/`

미리보기를 만들다 실제로 밟았다. 파일 머리 주석에 경로를 이렇게 적었다:

```css
/* 사진은 저장소 실제 자산(themes/<별표>/assets/photos)을 참조한다.
   ========================================================== */
:root{ --c-ink:#17171c; ... }
```

경로의 별표+슬래시가 **주석을 거기서 끝냈고**, 뒤따르는 텍스트가 깨진 규칙이 되면서
파서가 복구하는 과정에서 **`:root` 블록이 통째로 사라졌다.** 결과는 조용하다 — 문법
오류도, 콘솔 경고도 없다. 그저 모든 `var()` 가 빈 값이 되어 **색·보더·라운드·그림자가
전부 초기값**으로 렌더된다. 레이아웃(리터럴 px)은 멀쩡하므로 "왜 밋밋하지" 로만 보인다.

이번 승격으로 `static/style.css` 에 한국어 주석과 경로 표기가 늘어난다. 주석에 경로를 적을
때는 `themes/<id>/…` 처럼 쓰고 별표를 쓰지 않는다. 검증은 눈이 아니라 **브라우저에 묻는다**:

```js
getComputedStyle(document.documentElement).getPropertyValue('--c-ink')  // 빈 문자열이면 사고
```

E2E 스위트(`e2e/`)에 이미 Playwright 가 있으므로, 토큰 몇 개가 비어 있지 않은지 확인하는
스모크 한 줄을 붙이면 같은 사고가 다시 조용히 지나가지 않는다.
