# Tailwind CSS + shadcn/ui 확대 적용 — 검토 문서

> 상태: **제안(미착수)**. 착수하려면 결정이 필요한 항목이 §7에 있다.
> 선행 결정: D-111(두 트랙 포트폴리오) · D-116(트랙 A Tailwind 정적 빌드) ·
> D-066(CSS 로딩 순서) · D-051/D-063(코어 디자인 시스템) · D-026(뼈대 이식성)

## 0. 먼저 — 이 저장소는 이미 Tailwind와 shadcn을 쓰고 있다

검토를 시작할 때 "CSS 라이브러리를 안 쓴다"고 판단했는데 **틀렸다.** 실제 현황은 이렇다.

| 영역 | 스타일 방식 | 근거 |
|---|---|---|
| **트랙 B — 헤드리스 프런트** (`fronts/`) | **Tailwind + shadcn 스타일 컴포넌트** (CVA + clsx + tailwind-merge, React) | `fronts/ui/package.json` 설명이 "Tailwind 프리셋 + shadcn 스타일 컴포넌트"라고 명시 (D-111) |
| **트랙 A — 테마** (`themes/*/`) | **Tailwind CLI 정적 빌드**, preflight OFF, 색은 코어 `--c-*` 변수로 매핑, 산출 CSS 커밋 | `themes/tailwind.config.js`, `themes/build.mjs` (D-116) |
| **모바일** (`apps/chat`) | NativeWind(= Tailwind) | `apps/chat/nativewind-env.d.ts` |
| **코어 서버 렌더** (`static/style.css` + `templates/`) | **손으로 쓴 토큰 CSS** — Tailwind 밖 | 1,048줄 + 템플릿 142개 |

즉 이 문서의 주제는 "Tailwind를 도입할까"가 아니라 **"이미 쓰는 Tailwind를 마지막 남은 영역
(코어 서버 렌더 = 관리자 화면 전부)까지 넓힐까"**다. 그리고 shadcn은 §3의 제약 때문에
그대로 가져올 수 없다.

`fronts/ui/components`에 이미 있는 shadcn 스타일 컴포넌트: `badge` `button` `card`
`pager` `search-box` `site-header` `boundary` `error-note` (8개).

## 1. 왜 지금 이 이야기가 나왔나 — 실제로 터진 결함

D-261에서 SNS 마케팅 화면 넷의 스타일 누락을 고치며 드러난 것들이다. 셋 다
**손으로 쓴 CSS라서** 생긴 결함이다.

1. **`.form` 선택자가 input 타입을 열거**하고 있어 `date`·`time`이 스타일 없이 나왔다.
   D-253이 `url`·`datetime-local`로 같은 결함을 이미 겪고 주석까지 남겼는데 D-259·D-260이
   두 번 더 밟았다. (Tailwind였다면 애초에 타입별 선택자라는 개념이 없다.)
2. **`.studio-cols`가 스튜디오 인라인 CSS 전용**인데 관리자 템플릿이 갖다 써서 2단 배치가
   조용히 무효였다. **없는 클래스는 조용히 무시된다** — 이게 손으로 쓴 CSS의 근본 실패
   모드다. (Tailwind는 존재하지 않는 유틸리티를 쓰면 빌드 산출에 안 들어가지만, 적어도
   클래스 이름이 곧 스타일이라 "어디 정의됐나"를 찾을 필요가 없다.)
3. **체크박스·라디오에 디자인 토큰이 아예 없었다** — 컴포넌트 커버리지 구멍.

**요점**: 코어 CSS 1,048줄에 컴포넌트가 몇 개나 있고 어디까지 커버되는지 아무도 모른다.
그래서 새 화면을 만들 때마다 커버 안 된 자리를 발견하고, 발견 못 하면 위 셋처럼 샌다.

## 2. 진짜 격차 — 무엇이 남아 있나

```
이미 Tailwind ─── fronts/*        (트랙 B, shadcn 컴포넌트 보유)
              └── themes/*        (트랙 A 테마 레이어 — 색·타이포·크롬만)
              └── apps/chat       (NativeWind)

Tailwind 밖 ───── static/style.css (1,048줄)  ← 구조·컴포넌트 전부
              └── templates/ 142개            ← /admin 포함 전 화면
              └── skins/                      ← 게시판 스킨
```

**테마는 이미 Tailwind인데 코어가 아니라서** 지금 구조는 "손으로 쓴 코어 위에 Tailwind
테마를 얹는" 형태다(D-066 로딩 순서, 그래서 테마는 preflight OFF). 코어까지 Tailwind로
가면 이 층위 관계를 다시 정해야 한다 — §6 위험의 핵심.

## 3. shadcn/ui의 근본 제약 — 그대로는 못 가져온다

shadcn/ui는 **React 컴포넌트(.tsx) 복사 배포** 방식이다. Radix UI 프리미티브 위에 Tailwind
유틸리티와 CVA로 변형을 정의한다. 관리자 화면은 **Tera 서버 렌더 HTML**이라 `.tsx`를 넣을
자리가 없다. 선택지는 셋이다.

| 안 | 내용 | 평가 |
|---|---|---|
| **A. 스타일 레시피 이식** | shadcn의 Tailwind 클래스 조합을 읽어 **Tera partial + 코어 컴포넌트 클래스**로 옮긴다. `fronts/ui/components/button.tsx`의 CVA variant를 그대로 대응시킨다 | **권장.** 두 트랙의 표정이 실제로 같아진다. Radix가 주는 접근성 동작(포커스 트랩·키보드)은 못 얻으므로 필요한 것만 손으로 |
| **B. 순수 HTML/CSS shadcn 포트 도입** | Basecoat 같은 서드파티 포트를 의존성으로 추가 | 외부 의존이 하나 늘고, 그쪽 토큰 체계(`--background`·`--foreground`)와 우리 `--c-*`가 충돌한다. D-026(이식성) 관점에서 부담 |
| **C. 관리자를 트랙 B(React)로 재작성** | shadcn을 그대로 씀 | **범위 폭발.** 관리자 화면 수십 개 + 권한 가드(D-080)·i18n(D-093)·CSRF(D-016)를 전부 다시. 이 문서 범위 밖 |

**A안 전제**: shadcn은 "라이브러리를 설치"하는 게 아니라 "코드를 복사해 내 것으로 만드는"
방식이므로, 우리가 Tera로 옮겨 쓰는 것은 shadcn의 사용법에 어긋나지 않는다.

## 4. 무엇을 어디에 고쳐야 하나 — 파일 단위

### 4-1. 빌드 (신규)

| 파일 | 할 일 |
|---|---|
| `static/package.json` (신규) 또는 `themes/package.json` 확장 | 코어 CSS도 Tailwind CLI로 빌드. **테마 빌드와 같은 방식**(D-116)이라 새 도구가 늘지 않는다 |
| `static/tailwind.config.js` (신규) | `content`에 `templates/**/*.html` + `skins/**/*.html` + `crates/ondol-core/src/**/*.rs`(핸들러가 만드는 클래스 문자열). **preflight는 ON** — 코어는 리셋을 깔아야 하는 층이다(테마와 반대) |
| `static/src/input.css` (신규) | `@tailwind base/components/utilities` + 기존 `:root` 토큰(`--c-*`) 유지 + `@layer components`에 승격 컴포넌트 |
| `static/style.css` | **빌드 산출물로 전환.** 지금은 손으로 쓴 원본 — 커밋 관례는 테마와 동일하게 "산출 CSS도 커밋"(D-116) |
| `.github/workflows/ci.yml` | CSS 빌드 산출물이 최신인지 검사(빌드 후 `git diff --exit-code`) — 안 하면 소스만 고치고 산출물을 안 올리는 사고가 난다 |

### 4-2. 코어 CSS → Tailwind 이행 (1,048줄)

`static/style.css`를 성격별로 나눈다.

| 현재 내용 | 이행 방식 |
|---|---|
| `:root` 토큰 (`--c-*`, `--radius-*`, `--ring-*`) | **그대로 둔다.** 이미 테마·트랙 B 프리셋이 이 변수를 참조한다 — 바꾸면 셋 다 깨진다 |
| 컴포넌트 클래스 (`.btn` `.card` `.list-table` `.form` `.badge` …) | `@layer components`로 옮기고 내부를 `@apply`로 재작성. **클래스 이름은 유지** — 142개 템플릿을 동시에 못 고친다 |
| 레이아웃/유틸 (`.form-cols` `.form-checks` `.admin-search` …) | Tailwind 유틸리티로 대체 가능 → 템플릿에서 직접 유틸 사용으로 점진 교체 |
| 화면 전용 스타일 (`.social-cal` `.geo-cat` `.wiki-*` …) | `@layer components` 유지. 이런 건 유틸로 펴면 오히려 나빠진다 |

### 4-3. shadcn 대응 컴포넌트 (A안)

`fronts/ui/components/*.tsx`와 **1:1로 짝을 맞춘다.** 이미 있는 8개부터.

| 트랙 B (기존) | 트랙 A에서 만들 것 | 현재 코어 상태 |
|---|---|---|
| `button.tsx` | `.btn` 변형 정리(default/secondary/danger/ghost/sm) | `.btn`·`.btn-primary`·`.btn-danger`·`.btn-sm` 있음 — variant 이름만 정렬 |
| `card.tsx` | `.card` | 있음 |
| `badge.tsx` | `.badge` | 있음 |
| `pager.tsx` | 페이지네이션 partial | `pager::search_page`(D-043)가 서버측, 마크업은 템플릿마다 |
| `search-box.tsx` | `.admin-search` | 있음 |
| `error-note.tsx` | `.error`·`.success` | 있음 |
| — | **`checkbox`·`radio`** | **없음** ← D-261에서 드러난 구멍 |
| — | **`input`·`select`·`textarea`** | `.form` 안에 타입 열거로 존재 — §1-1 결함의 근원 |
| — | **`table`** | `.list-table` 있음 |
| — | **`switch`·`dialog`·`tooltip`** | 없음(현재 `<details>`·`confirm()`으로 대체 중) |

**착수 순서 권고**: 없는 것(checkbox·radio·input) → 있지만 이름이 어긋난 것(button variant)
→ 나머지. D-261이 실제로 막힌 자리가 첫 번째다.

### 4-4. 템플릿 142개

한 번에 못 고친다. **클래스 이름을 유지**하는 4-2 전략 덕에 템플릿 변경 없이 1단계가 끝난다.
이후 화면 단위로 교체하되, 새로 만드는 화면은 처음부터 Tailwind 유틸리티로 쓴다.

## 5. 단계별 계획

| 단계 | 내용 | 산출 | 되돌릴 수 있나 |
|---|---|---|---|
| **1** | 코어 Tailwind 빌드 파이프라인만 세운다. `input.css`가 기존 `style.css`를 그대로 `@import`해 **산출물이 현재와 동일**하도록 | 빌드 있음, 화면 변화 0 | 예 — 빌드만 버리면 됨 |
| **2** | 컴포넌트를 `@layer components` + `@apply`로 이행. 클래스 이름 유지 | 화면 변화 0(회귀 확인용) | 예 |
| **3** | 없는 컴포넌트 추가(checkbox·radio·input·switch) — shadcn 레시피 이식 | **D-261이 막힌 자리 해소** | 예 |
| **4** | 화면 단위로 유틸리티 직접 사용 전환 | 점진 | 화면별로 |

**1·2단계가 화면을 안 바꾸는 것이 핵심이다.** 디자인 변경과 인프라 변경을 같은 커밋에
섞으면 회귀가 났을 때 원인을 못 가른다.

## 6. 위험

1. **D-026 이식성 — 파생 사이트에 Node 빌드가 강제된다.** 지금도 테마 빌드에 Node가 필요
   하지만 **산출 CSS를 커밋**해서 파생 사이트는 Node 없이도 돈다(D-116). 코어도 같은 규칙을
   반드시 지켜야 한다 — 안 지키면 "cargo run만 하면 뜬다"는 뼈대의 약속이 깨진다.
2. **preflight 충돌.** 테마는 preflight OFF를 전제로 만들어졌다(D-116 주석). 코어에
   preflight를 켜면 테마가 얹히는 순서(D-066)에서 어떤 리셋이 이기는지 다시 검증해야 한다.
   **테마 12개 전부 눈으로 확인**이 필요하다.
3. **`@apply` 남용.** 컴포넌트를 전부 `@apply`로 옮기면 Tailwind를 쓰는 의미가 절반 사라진다
   (클래스 이름 간접층이 그대로 남는다). 4단계까지 가야 실익이 나온다 — 2단계에서 멈추면
   **빌드만 복잡해지고 얻는 게 없다.** 착수 전에 4단계까지 갈 의지를 확인해야 한다.
4. **정적 게이트와의 관계.** D-251(`| safe` 이스케이프)·D-253(i18n 키)·D-261(스튜디오 클래스
   누출) 게이트는 템플릿 텍스트를 스캔한다. 유틸리티 클래스가 길어져도 영향은 없지만,
   D-261 게이트는 **Tailwind 도입 후에도 유효한지** 재확인이 필요하다.
5. **CSS 산출물 크기.** 현재 코어 1,048줄. content 스캔에 `.rs`를 넣으면(핸들러가 클래스
   문자열을 만드는 자리) 스캔 비용이 늘고, 빠뜨리면 프로덕션에서만 스타일이 사라진다.

## 7. 착수 전 결정이 필요한 것

1. **4단계까지 갈 것인가** — 2단계에서 멈출 거면 §6-3 때문에 **착수하지 않는 편이 낫다.**
2. **shadcn은 A안(스타일 이식)으로 확정하는가** — B안(외부 포트)이면 토큰 체계 충돌 검토가
   따로 필요하다.
3. **관리자 화면의 접근성 동작**(포커스 트랩·키보드 내비)을 어디까지 손으로 만들 것인가 —
   Radix가 주던 것을 트랙 A는 못 받는다.
4. **`static/style.css`를 산출물로 바꾸는 것에 동의하는가** — 지금 이 파일을 직접 고치는
   습관이 있다면(실제로 D-261이 그랬다) 소스가 `src/input.css`로 옮겨간다는 뜻이다.

## 8. 이 문서가 다루지 않는 것

- 관리자 화면의 React 재작성(§3 C안) — 별도 설계 필요
- 디자인 자체의 개편 — 이 문서는 **표현 수단**의 이야기이지 새 디자인 시안이 아니다
- `apps/chat`(NativeWind)·`examples/next-starter` — 이미 각자 Tailwind를 쓰고 있고 코어와
  스타일을 공유하지 않는다
