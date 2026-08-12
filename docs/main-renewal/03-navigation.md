# 03 · 내비게이션 — 메뉴를 파생 특색에 맞게

> [README](README.md) 단계 4. DB 를 새로 구축하므로 시드 메뉴를 다시 설계한다.

## 1. 지금 메뉴의 문제 3가지

```rust
// crates/ondol-core/src/db.rs — 현재 시드
("홈", "/", 1), ("공지사항", "/board/notice", 2), ("자유게시판", "/board/free", 3),
("상점", "/shop", 4), ("예매", "/reserve", 5),
```

| # | 문제 | 왜 문제인가 |
|---|---|---|
| 1 | **한국어 하드코딩** | 사이트는 ko/en/ja 3언어인데 메뉴만 한국어로 남는다. EN 으로 전환해도 "자유게시판" 이다 |
| 2 | **feature 를 모른다** | `default-features = false` 파생에서 `/shop`·`/reserve` 는 **404 로 가는 메뉴**다 |
| 3 | **평면 5개** | `menus.parent_id` 로 2뎁스 드롭다운을 지원하는데(D-050) 시드가 안 쓴다. 게시판이 늘면 헤더가 터진다 |

## 2. 새 IA

파생 10종의 성격을 축으로 묶는다 — **커뮤니티계 / 읽을거리계 / 커머스계 / 지식계**.

| 1뎁스 | 2뎁스 | URL | feature |
|---|---|---|---|
| **커뮤니티** | 자유게시판 | `/board/free` | — |
| | 질문답변 | `/board/qna` | — |
| | 갤러리 | `/board/gallery` | — |
| | 토론 | `/board/forum` | — |
| **읽을거리** | 매거진 | `/board/magazine` | — |
| | 블로그 | `/board/blog` | — |
| | 서재 | `/books` | `studio` |
| **스토어** | 전체 상품 | `/shop` | `shop` |
| | 주문 조회 | `/shop/orders` | `shop` |
| **예약·예매** | 공연·전시 | `/reserve` | `reserve` |
| | 내 예매 | `/reserve/mine` | `reserve` |
| **지식** | 위키 | `/wiki` | `wiki` |
| | FAQ | `/faq` | — |
| | 1:1 문의 | `/inquiry` | — |
| **공지** | — | `/board/notice` | — |

"홈"은 뺀다 — 로고가 이미 `/` 다. 메뉴 한 칸을 로고와 같은 일에 쓰지 않는다.

**1뎁스 항목은 링크가 아니라 묶음이다.** 부모의 `url` 은 대표 자식과 같게 두어(예: 커뮤니티 →
`/board/free`) 모바일에서 부모를 눌러도 어딘가로 가게 한다 — 헤더는 `has-sub` 일 때
부모에 `<a>` 를 그대로 쓴다(현재 `partials/header.html` 그대로).

## 3. 문제 1 — 메뉴 문구의 언어

`partials/header.html` 주석은 이렇게 말한다:

> 메뉴명 등 DB 콘텐츠는 운영자 입력이라 번역 대상이 아니다

**원칙은 맞다.** 운영자가 "우리 동네 장터"라고 지은 메뉴를 코어가 번역할 수는 없다.
문제는 **시드 메뉴는 운영자가 지은 것이 아니라 우리가 넣은 것**이라는 점이다.

**결정: 시드가 넣을 때 번역해 넣는다.**

```rust
// db.rs::seed — 시드 시점에 DEFAULT_LANG 카탈로그로 해석해 저장
let t = |k: &str| crate::i18n::translate(default_lang, k);
menus::ActiveModel { title: Set(t("seed.menu.community")), url: Set("/board/free".into()), .. }
```

- 신규 키 `seed.menu.*` `seed.board.*` 를 ko/en/ja 세 카탈로그에 추가(파리티 테스트가 강제)
- `seed()` 는 이미 `default_lang` 을 인자로 받고 있다 — 배선이 이미 있다
- 설치 후 운영자가 바꾸면 그 뒤로는 운영자 것이다. **번역은 초기값에만 관여한다**

> 대안(기각) — `menus` 에 언어별 제목 컬럼/테이블 추가. 운영자 입력 메뉴까지 다국어가 되지만,
> 관리 화면이 언어 수만큼 복잡해지고 스키마가 는다. 실제로 필요한 것은 **초기값의 언어**뿐이라
> 여기서 멈춘다. 필요해지면 그때 D-번호로 다시 연다.

## 4. 문제 2 — feature 를 따라가는 메뉴

죽은 링크를 시드가 만들지 않게 한다.

```rust
let mut items: Vec<(&str, &str, i64, Option<&str>)> = vec![ /* 항상 있는 것 */ ];
#[cfg(feature = "shop")]
items.extend([("seed.menu.store", "/shop", 30, None), ("seed.menu.shop_all", "/shop", 31, Some("store"))]);
#[cfg(feature = "reserve")]
items.extend([ /* 예약 묶음 */ ]);
```

`db.rs` 는 이미 같은 방식의 매니페스트를 갖고 있다 — `required_feature()` 가 스키마
테이블을 feature 로 거른다(D-163). **메뉴도 같은 자리에서 같은 방식으로** 거른다.

## 5. 문제 3 — 게시판 시드와의 정합

메뉴가 가리키는 게시판이 없으면 그것도 죽은 링크다. [README](README.md) §4 의 경계대로 나눈다.

| 게시판 | slug | 스킨 | 어디서 시드하나 |
|---|---|---|---|
| 공지사항 | `notice` | list | **코어** (현행) |
| 자유게시판 | `free` | list | **코어** (현행) |
| 질문답변 | `qna` | list | **코어** (현행) |
| 갤러리 | `gallery` | gallery | `sites/main` |
| 토론 | `forum` | list | `sites/main` |
| 매거진 | `magazine` | magazine | `sites/main` |
| 블로그 | `blog` | blog | `sites/main` |

코어는 3개를 그대로 두고(파생이 상속하는 최소 골격), main 이 4개를 더한다.
**메뉴도 같이 갈린다** — 커뮤니티/공지/지식 묶음은 코어 시드, 읽을거리의 매거진·블로그와
갤러리·토론 항목은 `sites/main` 시드.

`skins/` 에 `gallery` `magazine` `blog` 가 이미 있다(D-066/D-097) — 새로 만들 것이 없다.

## 6. 헤더 자체는 그대로 두나

`partials/header.html` 은 이미 2뎁스 드롭다운·모바일 햄버거·검색·언어 전환을 갖췄다.
**구조는 유지하고 스타일만 `themes/main` 이 손본다** — 드롭다운 패널의 여백·그림자,
1뎁스 항목의 활성 표시, 모바일에서 2뎁스가 펼쳐지는 방식.

단 하나 구조적으로 더할 것: **현재 위치 표시**. 지금은 어느 메뉴에 있는지 표시가 없다.
`page_context` 가 이미 메뉴 트리를 만들고 있으므로, 요청 경로와 `m.url` 접두사 비교로
`.menu-item.on` 을 붙인다. 판정은 순수 함수로 빼고 단위 테스트를 붙인다
(`/board/free?page=2` 가 "커뮤니티"에 붙어야 하고, `/board/freetalk` 는 붙으면 안 된다).

## 7. 좁은 화면 — 햄버거와 2뎁스

코어 헤더는 이미 **JS 없는 CSS 전용 햄버거**를 갖고 있다(D-054):
`<input type="checkbox" id="nav-toggle">` + `<label class="nav-burger">` + `~` 형제 선택자.
구조는 그대로 쓰고 **스타일과 펼침 동작만** `themes/main` 이 정의한다.

| 항목 | 정하는 것 |
|---|---|
| 분기점 | **940px**. 메뉴가 6묶음이라 760px 까지 버티면 그 사이 구간에서 로고·검색과 겹친다 |
| 버거 → X | 체크 시 막대 3개가 X 로 (`transform` 만, 요소 추가 없음) |
| 패널 | 헤더 아래 전폭. `max-height:calc(100vh - 62px)` + `overflow-y:auto` — 메뉴가 길어져도 화면을 넘지 않는다 |
| **2뎁스** | **펼친 채로 보인다.** 모바일엔 hover 가 없으므로 `.submenu` 를 `position:static` 으로 되돌리고, 자식들을 칩 줄로 눕힌다 |
| 검색 | 패널 최상단으로 옮긴다 — 좁은 화면에서 헤더 바에 남길 자리가 없다 |
| 접근성 | `:focus-visible` 로 버거에 포커스 링. `aria-label` 은 코어 템플릿의 i18n 키를 그대로 |

**2뎁스를 아코디언으로 만들지 않는다.** 체크박스를 묶음마다 하나씩 더 두면 6개가 되고,
열고 닫는 조작이 한 단계 더 생긴다. 묶음당 자식이 2~4개뿐이라 **전부 펼쳐도 한 화면**이고,
칩 줄로 눕히면 세로 길이도 짧다. 조작을 늘리는 대신 다 보여 준다.

미리보기의 `preview.html` 이 이 동작을 그대로 구현하고 있다 — 창을 940px 아래로 줄이면 확인된다.
