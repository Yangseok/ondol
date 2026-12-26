# AI 장편 저작 스튜디오 — 설계 (D-070, 미구현)

> 로컬/원격 LLM으로 **책 한 권 분량(한국어 ≈ 10만~14만 자)** 의 장편을 기획·집필하는 **독립 저작 서비스**.
> Ondol 게시판과 결합하지 않는다(게시판은 여러 **출력처** 중 하나일 뿐). 이 문서는 구현 전 합의용
> 기준 문서이며 단계별로 갱신된다. (요지는 `docs/DECISIONS.md` D-070)

## 0. 용어 쉽게 풀이 (초등학생도 알 수 있게 — UI에도 같은 도움말 필수)

> **원칙**: 아래 전문 용어는 화면 어디에 나오든 **물음표(?)나 한 줄 도움말**로 이 쉬운 설명을 함께 보여준다.

| 용어 | 쉬운 설명 |
|---|---|
| **로그라인(logline)** | 이야기 전체를 **한 문장**으로 줄인 것. "○○가 ○○하려다 ○○하는 이야기." |
| **시놉시스(synopsis)** | **줄거리 요약**. 처음부터 끝까지 무슨 일이 일어나는지 A4 1~2장으로 정리. |
| **톤(tone)** | 글의 **분위기·말투**. 밝은지/어두운지, 진지한지/유쾌한지. |
| **서술 시점(POV)** | **누구의 눈으로** 이야기하는가. 1인칭("나는…"), 3인칭("그는…"). |
| **캐릭터 시트** | 등장인물 **정보 카드**. 이름·성격·목표 등을 적어두는 표. |
| **동기(motivation)** | 그 인물이 무언가를 하려는 **이유·목표**. |
| **결핍(flaw)** | 그 인물의 **약점·부족한 점**(고쳐야 할 단점). |
| **캐릭터 아크(arc)** | 이야기 동안 인물이 **어떻게 변하는가**(겁쟁이 → 용감해짐). |
| **관계망** | 인물들 사이의 **관계**(친구·적·가족). |
| **세계관/설정(lore)** | 이야기가 벌어지는 **세상의 규칙과 배경**(시대·장소·마법 규칙·고유 용어). |
| **플롯(plot)** | **사건의 흐름**. 무슨 일이 순서대로 일어나는가. |
| **플롯 비트(beat)** | 이야기의 **중요한 사건 지점**(발단·위기·절정·결말 같은 단계). |
| **3막 구조** | 이야기를 **시작–중간–끝** 세 덩어리로 나누는 가장 흔한 틀. |
| **영웅의 여정** | 주인공이 **모험을 떠나 시련을 겪고 성장해 돌아오는** 이야기 틀. |
| **기승전결** | 동양식 **4단 구성**(시작–전개–전환–마무리). |
| **바이블(설정집)** | 이 작품의 **모든 설정을 모아둔 노트**. 집필 내내 참고하는 기준. |
| **캐논/정전(canon)** | **절대 바뀌면 안 되는 확정 사실**(주인공 이름, 핵심 설정). 요약해서 줄이지 않고 늘 그대로 참고. |
| **복선(foreshadowing)** | 나중에 터질 사건을 **미리 살짝 깔아두는 것**. 깔았으면 **반드시 회수**(나중에 결말로 연결)해야 함. |
| **연속성(continuity)** | 앞뒤 내용이 **서로 안 어긋나는 것**(어제 죽은 인물이 오늘 멀쩡하면 연속성 오류). |
| **논지(thesis)** | 글쓴이가 말하려는 **핵심 주장**(비소설). |
| **개요(outline)** | 글의 **뼈대·목차**. |
| **토큰(token)** | AI가 글을 세는 **단위**. 한글은 대략 1글자 ≈ 1토큰 안팎. |
| **컨텍스트 윈도우** | AI가 **한 번에 읽을 수 있는 글의 최대 길이**(토큰 수). |
| **롤링 요약** | 지금까지 쓴 내용을 **계속 요약해 들고 다니는 것**(다음 글 쓸 때 참고). |
| **RAG** | 필요한 **관련 부분만 찾아서 같이 참고**하는 기법(이미 쓴 내용 검색). |
| **리비전(revision)** | 같은 글의 **저장된 옛 버전**(되돌리기용). |

## 1. 포지셔닝 — 별도 서비스

책을 **기획→집필→교정→발행**하는 독립 도메인이다.

- 자체 도메인(`book_*` 테이블), 자체 라우트(`/studio/**`), 자체 권한(`Capability::Studio`).
- 게시판/카테고리/글에 **매핑하지 않는다.** 책 구조(부/장/절)는 책 자신의 것.
- **발행(export)은 어댑터**: 마크다운 · PDF · TXT · EPUB · DOCX(D-328) · 게시판 · 위키(§8). 안 해도 스튜디오 안에서 완결.
- **작품 종류**: 1차부터 **픽션·논픽션 동시**(`project.kind`로 기획 항목 분기).
- 코드 경계: 1차는 `ondol-core` 내 독립 모듈(`book/` + `handlers/studio.rs`), 게시판 결합 금지. 향후 크레이트 분리 가능.

## 1.5 통합 모델 & 접근 권한 (Ondol와 어떻게 합쳐지나 — 확정)

- **접근 주체 = 권한 기반**: `Capability::Studio`로 게이트. **기본은 관리자**(슈퍼관리자 보유), 운영자가 RBAC(D-048)로 **"작가 그룹"** 을 만들어 부여하면 그 그룹 회원도 사용. → 코드 변경 없이 *관리자만 / 특정 그룹만 / 회원 다수* 를 **설정만으로 커버**(뼈대 D-026 원칙). 파생 서비스가 정책만 바꾼다.
- **권한 자동 세팅(DB 재초기화 시)**: `Capability::Studio`를 enum + `access::ALL` 배열에만 추가하면 끝. Ondol 권한 모델은 `is_admin`이면 `SuperAdmin`을 함의하고(`Access::build`), `SuperAdmin`은 모든 cap을 통과(`Access::has`)하므로, **DB를 삭제하고 새로 초기화해도 기본 관리자(D-027 자동 생성)가 별도 시드 INSERT 없이 즉시 Studio 권한을 보유**한다. `ALL`에 추가하면 RBAC UI(회원그룹 권한 체크박스)에도 자동 노출되어 '작가 그룹'에 부여 가능. → **수동 권한 세팅 불필요.**
- **진입점(권한 보유자에게만 조건부 노출)** + **새 탭**: 관리자는 관리자 네비에, 작가 그룹 회원은 공개 헤더의 사용자 드롭다운에 "AI 저작 스튜디오" 링크(템플릿에서 `"studio" in user.caps or user.is_admin` 검사 — D-064 `ai_enabled` 노출 패턴과 동일). 링크는 **`target="_blank" rel="noopener"`(새 탭)** — 풀스크린 워크스페이스 몰입 + 집필 잡이 도는 동안 다른 작업 병행. (강제 팝업창 `window.open`은 차단·창관리 문제로 미사용)
- **남용/비용 방지**: 사용자별 **동시 진행 프로젝트 수 + 일일 생성 할당량**(D-064 `daily_limit` 확장). 전용 워커 **동시성 1**이라 큐는 FIFO(한 명이 점유하면 대기). 외부 API는 비용, 로컬은 시간 — 할당량으로 통제. 할당량의 기본은 한도 없음이므로 회원에게 연 사이트는 `AI_DAILY_LIMIT` 에 숫자를 적는다(D-332).
- **레이아웃 = 독립 도메인 + 공유 셸(B안)**: `base.html`을 상속(로그인·세션·메타·푸터·**디자인 토큰** 공유)하되 header 블록을 **스튜디오 전용 워크스페이스 셸**(메뉴 띠 + 콘텐츠, 아래 "화면 틀")로 교체. 관리자 레이아웃(`admin/base.html`)에 **편입하지 않는다** — 작가 그룹 회원에게 관리자 헤더는 부적합.
- **디자인 = Ondol 토큰 통합**: 목업(`BOOK-STUDIO-MOCKUP.html`)의 인디고/다크는 *데모용*. 실제 구현은 Ondol CSS 변수(`--c-*`) 재사용. 메뉴 띠도 같은 토큰을 쓴다(D-335). 버튼/카드/뱃지는 기존 컴포넌트(`.btn`/`.card`/`.badge`) 재사용 → 별도 CSS 최소화.
- **모바일 = 햄버거 서랍**: 820px 이하에서는 메뉴와 회차 목록이 한 서랍(☰)에 들어간다. 콘텐츠는 단일 컬럼으로 쌓임.
- **데이터 통합 지점**: 발행 어댑터만 **단방향**(완성본 → `posts`/`attachments`, D-069). 그 외 `book_*` 도메인은 독립.

## 2. 저작 파이프라인 (4단계 + 게이트)

```
① 기획(프리프로덕션)   ─게이트─▶  ② 목차   ─게이트─▶  ③ 집필(자동)  ──▶  ④ 교정·발행
   캐릭터·시놉시스·세계관·플롯       부/장/절 트리        섹션 순차 생성       검토/재생성/export
   ↑ 사람이 확정(AI 보조)          ↑ 사람이 확정         (백그라운드 잡)      ↑ 사람이 검토
```

**휴먼인더루프**: 기획·목차는 **사람이 확정**, 본문 집필은 **자동 일괄**, 사후 섹션별 검토·재생성. (매 섹션 승인은 50~100회라 비현실적)

## 3. ① 기획(집필 전 준비)

본문 품질은 **집필 전에 무엇을 정하느냐**가 좌우한다. AI 초안 제안 → 사람 편집·확정 → 모든 생성의 컨텍스트로 주입.

### 공통(픽션·논픽션)
- **작품 메타**: 제목, 장르, **로그라인**, 톤, 독자층, 목표 분량, **서술 시점**
- **시놉시스**: 전체 줄거리(픽션) 또는 핵심 논지·개요(논픽션)

### 픽션
- **캐릭터 시트**(여러 명): 이름·역할·외형·성격·**동기**·**결핍**·**캐릭터 아크**·말투·**관계망**
- **세계관/설정**: 배경·규칙·분위기·고유 용어
- **플롯 구조**: 템플릿(**3막**·**영웅의 여정**·**기승전결**) → **비트**에 사건 배치

### 논픽션
- **논지**, 독자 사전지식, **개요**, 근거/사례, 용어 정의

## 3.5 일관성 장치 (★ A — 장편의 성패) 

롤링 요약만으로는 50섹션 뒤 초반 디테일이 흐려져 **캐릭터 변질·복선 미회수**가 생긴다. 그래서 **"잊으면 안 되는 것"을 요약과 분리**한다.

1. **캐논(Canon, 정전·불변 정보)** — 절대 바뀌면 안 되는 확정 사실(주인공 이름/핵심 설정/이미 일어난 큰 사건). **요약하지 않고 원문 그대로** 매 생성에 주입(작아서 비용 낮음). 기획의 확정 항목 + 집필 중 "확정된 사실"이 자동 승격.
2. **복선·미해결 추적(Open Threads)** — 깔아둔 복선/떡밥을 등록(planted at 절). **회수될 때까지** 컨텍스트에 유지하고, 회수되면 닫는다. 발행 전 **미회수 복선 경고**.
3. **연속성 점검(Continuity Check)** — 섹션 생성 직후 캐논·바이블과 **모순 여부**를 점검. 1차는 규칙(이름/날짜/상태 키워드 대조), 2차는 LLM 판정. 모순 의심 시 'needs_review' 표시.
4. **롤링 요약** — 가변 맥락(분위기·최근 전개)은 계속 요약해 압축. 캐논(불변) + 롤링(가변)의 **2층 구조**가 핵심.

### AI에 보내지 않기 (D-324)

작가만 알아야 하는 설정(결말, 인물의 비밀)을 모델에 보내지 않는다. 작품 바이블의 "AI에 보내지 않기" 탭에서 항목마다 켠다.

| 대상 | 칸 |
|---|---|
| 캐논·세계관·플롯 비트·복선 | 항목 전체(`ai_hidden`) |
| 인물 | 전체(`ai_hidden`) 또는 칸별(`ai_hidden_fields`: `role`·`personality`·`voice`·`motivation`·`secret`). 이름만 따로 숨길 수는 없다 |
| 인물의 비밀(`secret`) | 처음부터 숨김 |

- 켠 것은 집필·퇴고·비평·리포트·제안·목차·고른 문장 AI 어디에도 들어가지 않는다. 거르는 곳은 `book/bible.rs` 의 `PromptBible::load` 하나다.
- 제안은 숨긴 이름을 모델에 알려 주지 않고, 같은 이름의 제안은 서버가 뺀다.
- 무언가를 숨기면 그 전에 받은 비평은 퇴고에 쓸 수 없다(다시 받는다). 비평에서 나온 퇴고는 워커가 집을 때 버리고, 그 절의 화면에 까닭을 남긴다(`book_jobs.last_error = st.review.dropped_hidden`). 가르는 기준은 시각이 아니라 순번이다(`book_projects.ai_hidden_seq`, 비평·잡의 `hidden_seq`).
- 이미 돌고 있는 잡은 시작할 때 읽은 설정으로 끝까지 간다. 다음 잡부터 빠진다.
- 원고·절 요지·시놉시스에 직접 쓴 내용은 막지 않는다. 화면이 이 점을 알린다.
- `POST /studio/{id}/bible/{kind}/{item}/visibility` — `kind` 는 `canon`·`character`·`lore`·`beat`·`thread`, `hidden` 은 `1`/`0`(다른 값·빈 값은 거절), 인물의 칸 하나만 바꿀 때 `field`.
  답은 `{"ok":true,"hidden":…,"critiques_stale":…,"dropped_reviews":n}` 또는 `{"error":…}`(403 `auth`, 404 `not_found`, 400 `field`·`hidden`). `dropped_reviews` 는 이번에 거둔 대기 퇴고의 수.
- 숨긴 항목은 설정 자료 탭·복선 화면·집필 화면의 설정 탭에 그대로 보이고 "AI에 보내지 않음" 표시가 붙는다. 집필 화면의 "AI가 함께 읽는 것"은 숨기지 않은 것만 센다.

### 관계·사건·복선 — 회차를 따라가는 설정 (D-326)

작품 바이블의 관계·사건·복선 탭에서 적는다. 셋 다 **회차**(절)에 매여 있고, 모델에는 지금 쓰는 절까지의 것만 간다.

| 탭 | 적는 것 | 모델에 가는 것 |
|---|---|---|
| 관계 | 누가 → 누구를, 어떤 관계, 덧붙일 말, 언제부터(처음부터 또는 회차) | 두 사람마다 그 절까지 시작된 것 가운데 가장 나중 것 하나 |
| 사건 | 무슨 일, 이야기 속 언제, 나오는 회차. 차례는 목록에서 옮긴다 | 그 절까지 나온 사건, 이야기 속 차례대로 |
| 복선 | 심은 내용, 심은 회차, 거둘 회차 | 거두지 않은 것 모두. 그 절에서 거두기로 한 것에는 "이번 절에서 회수" |

- 싣는 길은 본문 집필·퇴고·고른 문장 AI(이어쓰기 포함)다. 비평·리포트·바이블 제안·설정 찾기·목차 생성에는 관계·사건을 싣지 않는다.
- 시작 회차가 지워진 관계, 나오는 회차가 지워진 사건은 "위치 없음"이 되어 모델에 가지 않는다. "처음부터"로 바뀌지 않는다. 관계는 화면에서 회차를 다시 고른다.
- 숨긴 관계·사건과 숨긴 인물이 낀 관계는 가지 않는다(D-324). "AI에 보내지 않기" 탭에 관계·사건 묶음이 있다.
- 지금 쓰는 회차 = 앞에서부터 쓴 회차가 이어진 마지막 회차(없으면 첫 회차). 쓴 회차는 글이 있는 완성 회차이고, 앞 회차를 고쳐 `stale` 이 된 회차도 센다. 사건 탭의 "아직 보내지 않음", 복선의 "거두지 못하고 지난 것"·"이번 회차에서 거둘 것"이 이것으로 갈린다. 관계 탭은 기준 회차를 골라 그 회차의 관계를 본다(`?at=절 번호`).
- 글자 상한(`Budget::story_cap`)을 넘으면 뒤의 것(사건은 가장 최근 일)부터 빼고, 고른 문장 AI 의 "보내지 못한 자료"에 관계·사건 몇 건인지 보인다. 줄을 잘라 보내지는 않는다. 한 줄의 길이는 서버가 막는다(관계의 말·사건 이름 200자, 덧붙임 500자, 이야기 속 언제 100자 — 넘으면 400 `long`).
- "거둠"은 언제나 지금 쓰는 회차에서 거둔 것으로 적는다. 거둔 회차는 거둔 복선의 줄에서 골라 고친다. 거둘 회차는 심은 회차보다 앞일 수 없다(400, 고르기는 `early`).
- 관계·사건은 줄 끝의 "수정"·지우기 단추로 고치고 지운다. 나오는 회차가 지워진 사건("위치 없음")은 "수정"에서 회차를 다시 고른다.
- 가장 나중 관계만 숨기면 그 앞의 관계가 모델에 간다 — 숨기기는 줄 단위다.
- 집필 화면의 "AI가 함께 읽는 것"은 그 회차에 보내는 관계·사건의 수도 적는다.
- 인물을 지우면 그 인물이 낀 관계도 지워진다. 지우기 전에 몇 개인지 묻는다.

| 길 | 답 |
|---|---|
| `POST /studio/{id}/bible/relation/add` (`from`·`to`·`label`·`note`·`start`) | `{"ok":true,"id"}`. 400 `label`·`long`·`same`·`character`·`dup`·`node` |
| `POST /studio/{id}/bible/relation/{item}` (보낸 칸만 고친다: `label`·`note`·`start`) | `{"ok":true}`. 400 `label`·`long`·`dup`·`node`, 404 `not_found` |
| `POST /studio/{id}/bible/event/add` (`title`·`note`·`story_time`·`node`) | `{"ok":true,"id"}` — 차례의 맨 뒤. 400 `title`·`long`·`node` |
| `POST /studio/{id}/bible/event/{item}` (보낸 칸만) | `{"ok":true}`. 400 `title`·`long`·`node`, 404 |
| `POST /studio/{id}/bible/event/{item}/move` (`dir` = `up`·`down`) | `{"ok":true,"moved":bool}`. 400 `dir`, 404 |
| `POST /studio/{id}/threads/{tid}/due` (`due_node`, 비우면 안 정함) | `{"ok":true,"due":번호|null}`. 400 `node`·`early`(심은 회차보다 앞), 404 |
| `POST /studio/{id}/bible/{relation|event}/{item}/delete` | 그 탭으로 돌아간다 |

로그인이 풀렸으면 모두 403 `{"error":"auth"}` 다. 화면은 관계·사건을 옆 패널에서 적고(틀린 까닭은 패널 안에 보이고 적은 글은 남는다), 복선은 같은 패널의 보통 폼으로 보낸다.

### 일관성 점검과 실행 전 예상 (D-327)

점검은 캐논·인물·복선·회차 요약을 모델이 한 번에 읽고 어긋난 곳을 적는다. 원고는 바꾸지 않는다.

- 화면(`/studio/{id}/report`)은 누르기 전에 예상 비용·토큰·호출 수·읽는 자료·못 읽는 자료·모델을 보이고, 지난 리포트를 최근 것부터 50개 보인다.
- 성공한 점검만 `book_reports` 에 남는다. 칸: `body`, `model`, `est_input_low`·`est_input_high`, `est_cost_low_micros`·`est_cost_high_micros`·`est_cost_currency`(셋 다 있거나 셋 다 NULL), `omitted`(JSON: `canon`·`summaries` 는 수, `episodes[]` 는 `no`·`title`), `hidden_seq`(설정을 읽기 전의 숨김 순번 — 책의 `ai_hidden_seq` 가 더 크면 그 뒤에 숨긴 것이 있다), `created_at`.
- 담는 양은 모델의 창으로 정한다. 캐논을 먼저 담고(넘치면 나중에 적은 것부터 뺀다) 남은 자리에 회차 요약을 담는다(넘치면 앞쪽부터 뺀다). 남은 첫 회차의 장 제목은 남긴다.
- 답을 기다리는 동안 설정을 숨기면 결과를 버린다. 끝난 뒤에 숨기면 리포트에 표시하고, 작가가 지울 수 있다.
- 한 책에서 점검은 한 번에 하나만 돈다. 리포트 화면은 바깥 그림을 부르지 않는다.
- 집필·재개·퇴고·비평·비평 적용은 누르면 확인 창이 먼저 뜬다. 폼에 `data-est="write|resume|review|critique|apply"`(절 하나면 `data-est-node="번호"`, 비평 적용이면 `data-est-critique="번호"`)를 붙이고 `studio/estimate_dialog.html` 을 넣으면 걸린다.

| 작업 | 절마다 부르는 수 | 한도를 내는 사람 |
|---|---|---|
| 집필 | 보통 2(집필·요약), 최대 4(분량 보충·교정) | 책 주인 |
| 요약만 빚진 절(`pp_quota`·`pp_retry`)의 "이어가기"·"재개" | 1(요약) — 본문은 그대로 둔다. 앞 절이 바뀌었으면 본문부터 | 책 주인 |
| 퇴고 | 보통 1, 최대 2 | 책 주인 |
| 점검·비평 | 한 번(절 수와 무관) | 누른 사람 |

- 단가는 관리자 ▸ AI 모델 관리에서 프리셋마다 적는다(100만 토큰당, 소수 여섯째 자리까지). 빈칸은 모름, 0 은 공짜다. 모르면 금액을 보이지 않는다.

| 길 | 답 |
|---|---|
| `GET /studio/{id}/estimate?action=report|write|resume|review|critique|apply` (`chapter`·`node`·`directive`=지시문의 글자 수, `apply` 는 `critique`=비평 번호와 `scope`=`flagged`\|`chapter`) | `targets`, `calls_min`·`calls_max`, `in_low`·`in_high`, `out_high`(상한을 모르면 null), `cost`(`low`·`high`·`free` 또는 null), `cost_unknown`(`price`·`cap`·`currency` 또는 null), `model`, `reads`, `missing`·`missing_names`, `omitted`, `quota`, `title`, `html`. 모델이 없으면 200 `{"error":"ai"}`. 400 `action`, 403 `auth`, 404 `not_found` |
| `POST /studio/{id}/report/run` | 303 — 끝나면 `/report/{번호}`, 아니면 `/report?err=fail`·`quota`·`ai`·`busy`(이미 도는 중)·`hidden`(기다리는 동안 숨겨 버림) |
| `GET /studio/{id}/report/{번호}` | 결과 화면. 이 책의 것이 아니면 점검 화면으로 |
| `POST /studio/{id}/report/{번호}/delete` | 303 `/report`. 이 책의 것만 지운다 |

### 원고 가져오기 · 내보내기 (D-328)

화면은 `/studio/{id}/import` 하나고 탭이 둘이다(내보내기는 `#export`). 모델을 부르지 않는다.

- 가져오기: TXT·마크다운(UTF-8·UTF-16·CP949, 5MB·회차 1,000개·회차당 10만 자까지)을 회차로 나눠 보여 주고, 누르면 목차 맨 끝에 붙인다. 원고의 장 제목("제2장"·`#`)은 장이 되고, 없으면 파일 이름이 장 제목이다. 있던 회차는 바꾸지 않는다. 가져온 글은 사람 글(`drafted`, 버전 사유 `st.rev.imported`)이라 "이어가기"가 덮지 않는다. 글이 없는 회차만 `pending` 이다.
- 전체 공개 중이면 공개 범위를 지금 있는 회차 수로 정해, 가져온 글이 저절로 공개되지 않는다. 회차·장 **제목**은 공개 중인 책이면 바로 독자 목차에 보이므로 누르기 전에 알린다. 범위 0 은 발행 화면에 "공개한 회차 없음(0)"으로 보이고 저장해도 0 이다(빈칸은 전체 공개).
- 내보내기: 확정한 본문만 담는다. 고치던 초안이 있는 회차는 화면이 알린다. 바이블은 담지 않는다.

| 길 | 답 |
|---|---|
| `POST /studio/{id}/import/preview` (multipart `rule`=`auto`\|`episode`\|`chapter`\|`markdown`\|`none`, `file`) | `sha256`, `encoding`, `total`, `base`(지금 회차 수), `sections[]`(`title`·`chars`·`head`), `chapters[]`(`title`·`count` — `sections` 를 앞에서부터 나눈 수), `file_chapter`(파일 이름으로 만든 장 제목 또는 null), `left_out[]`(넣지 않는 작품 제목·소개), `public`(공개 중인가), `public_upto`(공개 범위를 바꿀 때만, 아니면 null). 아무것도 저장하지 않는다 |
| `POST /studio/{id}/import` (위 칸 + `sha256`=미리 본 값) | `count`, `first`·`last`(회차 번호), `no_summary`, `public`, `public_upto` |
| `GET /studio/{id}/export/{txt,epub,docx}` | 파일(`attachment`, `private, no-store`) |

가져오기의 거절은 `{"error":…}`: 400 `request`, 403 `auth`, 409 `changed`(미리 본 파일과 다름)·`busy`(`no`=쓰는 중인 회차 또는 null), 413 `size`, 422 `empty`·`decode`(`sample`)·`many`(`count`)·`long`(`title`). multipart 라 CSRF 토큰은 주소의 `?csrf_token=` 으로 보낸다(D-067).

### 원고에서 설정 찾기 (D-325, 이름과 자리는 D-335)

원고에 새로 나온 인물·캐논·세계관·복선을 모델이 찾아 카드로 보여 준다. **작가가 누른 카드만, 한 장씩** 바이블에 들어간다.

- 찾기: 작품 바이블의 "원고에서 찾기" 탭(`/studio/{id}/proposals`)이나 집필 화면 바이블 탭의 "찾은 카드 N장"에서 회차마다 누른다. 코드와 표의 이름은 제안(proposal)·뽑기(extract) 그대로다. 확정된 본문을 읽고(초안은 읽지 않는다) 하루 한도에 한 번으로 센다. 누르기 전에 호출 수와 입력 토큰 예상을 보인다.
- 카드: 종류·이름·칸(인물은 역할·성격·말투, 세계관은 설명)·근거 구절. 구절이 원고에 있는지는 서버가 본다. 없으면 "확인 안 됨"으로 따로 묶이고, 뽑은 뒤 원고가 바뀌면 "이전 판 기준"이 붙는다. 집필 화면에서는 펼친 카드의 구절을 원고에 칠한다.
- 추가: 인물은 `book_characters`(비밀 칸은 비어 있고 숨김), 캐논은 승인된 `book_canon`, 세계관은 `book_lore`(`kind='setting'`), 복선은 그 회차에 심은 `book_threads`. 같은 이름이 이미 있으면 넣지 않고 카드를 남긴다.
- 버리기: 바이블은 그대로다. 버린 내용은 표기만 다른 것(공백·대소문자·따옴표·끝 문장부호·보이지 않는 글자·풀어 쓴 한글·전각/반각)까지 다시 카드가 되지 않는다. **이름과 설명이 모두 같아야** 같은 내용이다 — 설명이 달라지면 다시 카드로 나온다(인물은 역할·성격·말투, 세계관은 설명까지 견준다). 조사나 낱말, 띄어쓰기 자리가 다르면 다른 내용이다. "이미 바이블에 있다"와 "숨긴 항목과 같다"는 이름만 본다.
- 모델의 글에 든 보이지 않는 글자와 방향을 뒤집는 글자는 카드에 남기지 않는다.
- "원고에서 찾기"와 "원고에서 다시 찾기"는 카드가 있는지가 아니라 뽑은 적이 있는지로 가른다 — 새 카드가 없어도 뽑은 것이고, 대기 캐논 카드를 버린 것은 뽑은 것이 아니다.
- 카드로 넣은 캐논은 집필이 남긴 캐논과 같은 출처(`writing`)라, 그 회차를 비우는 "완료 보존 초기화"에서 함께 지워진다. 바이블 화면에서 지운 승인 전 캐논은 버린 것으로 기억하지 않는다.
- 숨긴 항목(D-324)은 뽑기 프롬프트에 가지 않고, 같은 이름의 제안은 카드가 되지 않는다.
- 집필이 남긴 승인 전 캐논(D-158)도 같은 자리에 카드로 나온다(근거 구절 없음). 바이블 화면의 승인 단추도 그대로 쓸 수 있다.
- 관계·사건도 받는다(D-326). 관계 카드의 이름은 두 사람이고, 받으면 뽑은 회차부터의 관계가 된다 — 설정 자료에 없는 인물이 있으면 409 `character` 로 답하고 카드를 남긴다. 사건 카드는 뽑은 회차에 나온 사건으로 차례의 맨 뒤에 들어간다. 숨긴 인물이 낀 관계는 카드가 되지 않는다. 관계의 대기 카드는 두 사람과 관계의 말로 가른다 — 앞 회차의 카드를 정하지 않아도 다른 회차의 달라진 관계는 새 카드가 된다.

| 길 | 답 |
|---|---|
| `POST /studio/{id}/node/{nid}/extract` (`estimate=1` 이면 예상만) | `{"added":n,"dropped":n,"unread":n}` 또는 `{"estimate":{"in_low","in_high","calls":1},"unread":n}`. 403 `auth`, 404 `not_found`, 422 `empty`, 409 `busy`, 모델 쪽 사정은 200 의 `error`: `ai`·`quota`·`fail`·`parse` |
| `GET /studio/{id}/node/{nid}/proposals` | `{"cards":[{"id","kind","title","fields":[[칸,값]],"quote","quote_state","stale"}],"ran":bool}`. `ran` 은 이 회차에서 뽑은 적이 있는가. `quote_state` 는 `found`·`missing`·`gone`·`none` |
| `POST /studio/{id}/proposals/{card}/accept` | `{"ok":true}`(다시 눌렀으면 `"already":true`). 409 `duplicate`(같은 내용이 이미 있음)·`dismissed`·`character`(관계 카드의 인물이 설정 자료에 없음, D-326), 404 `not_found` |
| `POST /studio/{id}/proposals/{card}/dismiss` | `{"ok":true}`. 409 `accepted`, 404 `not_found` |
| `GET /studio/{id}/proposals?node=` | 화면. 카드의 글은 싣지 않는다 — `/static/studio-proposals.js` 가 위 JSON 을 받아 글자로 넣는다 |

## 4. 데이터 모델

```
book_projects
  id, title, kind(fiction|nonfiction), genre, logline, synopsis,
  tone, audience, pov, target_chars,
  status(planning|outlined|writing|drafted|published),
  -- 모델 설정은 §B로 분리(아래 book_model_config 참고)
  created_by, created_at

book_characters       id, project_id, name, role, appearance, personality,
                      motivation, flaw, arc, voice, relationships, order_index,
                      secret, ai_hidden, ai_hidden_fields                                    -- D-324
book_lore             id, project_id, kind(setting|rule|term|fact), key, value, order_index
book_plot_beats       id, project_id, order_index, label, description
book_canon            id, project_id, statement, source(plan|writing), locked, created_at   -- 불변 정전(§3.5)
book_threads          id, project_id, label, planted_node, resolved_node,
                      status(open|resolved), created_at                                      -- 복선 추적(§3.5)
                      -- book_lore·book_plot_beats·book_canon·book_threads 에도 ai_hidden (D-324)
book_proposals        id, project_id, node_id(회차를 지우면 NULL — 버린 기억은 남는다),
                      kind(canon|character|lore|thread|relation|event),
                      payload(JSON, 종류마다 정해 둔 칸만), dedupe_key(이름의 열쇠, 관계는 두 사람+관계의 말 — 대기 카드의 유일함. 버린 내용은 payload 로 견준다),
                      quote, quote_found(서버가 원고와 견준 값), content_version(뽑을 때의 본문 판),
                      status(pending|accepted|dismissed), created_at, decided_at             -- 찾은 설정 카드(D-325)
                      -- 같은 내용의 대기 카드는 책에 한 장(부분 유일 색인). 설정 자료 표에 쓰는 길은 "추가" 하나.
book_proposal_runs    node_id, project_id, ran_at   -- 설정을 뽑은 회차. 단추 문구를 가른다(D-325)
book_relations        project_id, from_character, to_character, label, note,
                      from_start, from_node(회차, 지워지면 NULL = 위치 없음), ai_hidden      -- 인물 관계(D-326)
book_events           project_id, title, note, story_time, story_order, node_id(나오는 회차), ai_hidden  -- 사건 순서(D-326)
book_threads.due_node 거둘 회차(D-326)

book_nodes            id, project_id, parent_id, order_index, depth,
                      kind(part|chapter|section), title, brief,
                      status(pending|generating|drafted|reviewed|approved|stale|needs_review|failed),
                      content, summary, char_count, target_chars, updated_at,
                      content_version   -- 본문이 바뀔 때마다 트리거가 올린다(D-313)
book_node_drafts      node_id, content, base_version, draft_version, updated_by, updated_at   -- 자동 저장(D-314)
book_node_revisions   id, node_id, content, summary, source(ai|human),
                      reason, created_at                                                      -- 버전 보관(§C)

book_jobs             id, project_id, node_id, kind(section|review),  -- 구현: 집필=section, 퇴고=review
                      status(pending|running|done|failed), attempts, last_error,
                      directive, heartbeat_at, created_at
                      -- (outline·plan은 동기 처리라 잡 없음. summary·continuity는 section 후처리에 통합)
book_exports          id, project_id, format(markdown|pdf|board|wiki), ref, created_at
book_model_config     id, project_id, role(planner|writer|summarizer|embedder),
                      provider, model, base_url, api_key_env(키 자체 아닌 env 이름),
                      context_window, output_tokens, summary_budget, rag_k                    -- §B
-- RAG: book_nodes.summary 임베딩(pgvector). 1차 키워드, 2차 임베딩.
```

기존 자산 재사용: `AiWriter`·`synthesize_long`·`max_tokens` 프리셋(D-064), 잡큐 워커, 첨부 인프라(D-069).

## B. 모델 설정 — 외부 모델 지원 + D-064와 분리 (★ 사용자 지시)

- **D-064(글쓰기 보조)와 완전 분리**: D-064는 전역 `AI_*` env + 단일 `state.ai`로 짧은 보조를 처리. 스튜디오는 **프로젝트별 모델 설정**(`book_model_config`)을 별도로 갖는다. 둘은 서로 간섭하지 않는다.
- **외부 모델 가능**: provider = `openai_compat`(로컬 Ollama/vLLM·외부 게이트웨이) | `anthropic`(Claude) 등. `AiWriter` 추상화를 재사용하되 **전역 `state.ai`가 아니라 프로젝트 설정으로 writer 인스턴스를 생성**(`book::ai::writer_for(role, cfg)`).
- **역할별 모델 분리(role)**: `planner`(목차·기획), `writer`(본문), `summarizer`(요약), `embedder`(임베딩, 2차). 예) 목차·요약은 큰 외부 모델(품질), 본문은 로컬(비용) — 프로젝트가 혼합 선택 가능. 기본은 한 모델을 모든 role에 적용.
- **키 보안**: API 키를 DB 평문 저장하지 않는다. `api_key_env`에 **환경변수 이름**만 저장하고 값은 `.env`에서 읽는다(이식성 D-026·유출 방지). 로컬 모델은 키 불필요.

## 5. ③ 집필 — 섹션 단위 생성

**섹션 1개 = 생성 1회**를 50~100회 이어붙인다(섹션당 ≈2,000자 × 50 = 10만 자).

섹션 생성 잡(`book_jobs`, kind=section):
1. **컨텍스트 조립**(§6) → system+user 2. `writer.generate(...)` → 본문
3. **요약·캐논 갱신**: 본문 요약(`synthesize_long`) 저장 + 확정 사실은 캐논 승격, 복선 등록/회수 갱신
4. **연속성 점검**(§3.5) → 모순 의심 시 needs_review
5. 다음 pending 섹션. 진행률 표시

## 6. 컨텍스트 조립 — 한 섹션 생성 시

```
system: 작품 메타 + 시놉시스 압축 + [캐논 전문](불변, 항상)         [고정]
user:
  [목차 맥락]   전체 목차 제목 + 현재 절 위치
  [관련 캐릭터] 이 절 등장 캐릭터 시트만
  [관련 설정]   관련 세계관/용어/규칙
  [열린 복선]   아직 회수 안 된 복선 목록(잊지 않도록)
  [플롯 위치]   현재 플롯 비트
  [누적 요약]   직전까지 롤링 요약(가변 맥락)
  [직전 꼬리]   바로 앞 절 마지막 1~2문단 원문
  [관련 절 RAG] 같은 사건/용어 다룬 절 요약 K개
  [현재 지시]   node.brief
```
핵심: **캐논(불변)은 원문, 나머지는 요약·선별 주입.**

## 7. 토큰 예산 ("컨텍스트 사이즈 설정")

```
W = system(메타+시놉시스+캐논) + 입력컨텍스트(§6) + output_tokens
```
UI는 **모델 컨텍스트 크기**만 받고 자동 분배:

| 컨텍스트 | output | summary_budget | rag_k | 캐논 상한 |
|---|---|---|---|---|
| 8K | 3K | 1.5K | 2 | 1K |
| 32K | 4K | 8K | 4 | 3K |
| 128K | 6K | 24K | 8 | 8K |

초과 시: 롤링 요약 재압축 → RAG·캐릭터 수 축소 → (그래도 넘으면) 캐논 우선 보존. → **8K 모델도 책 한 권 가능.**

## C. 섹션 수정·버전·파급 (★ 모범 시나리오 + 버전 보관)

- **버전 보관**: 섹션을 재생성하거나 사람이 편집할 때마다 이전 내용을 `book_node_revisions`에 스냅샷(source=ai|human, reason). **언제든 되돌리기**.
- **수정 시 하류(downstream) 파급 — 모범 시나리오**:
  1. 사람이 N절을 수정/재생성 → N절 요약 재계산, 캐논/복선 영향 재평가.
  2. N+1~끝 절은 N절 요약에 의존하므로 **`stale`(재검토 필요)** 로 표시(본문은 보존, 자동 삭제·재생성 안 함).
  3. 사용자에게 3택 제시:
     - **(기본) 본문 유지 + stale 배지** — 영향 범위만 보여주고 사람이 판단.
     - **요약만 갱신** — 하류 본문은 두고 요약/캐논만 다시 계산(가벼움).
     - **하류 재생성** — N+1부터 다시 씀(명시적 버튼, 기존 수정 날아갈 수 있어 경고+버전 보관 전제).
     - **뒤 회차에 영향 없음** — 저장할 때 고르면 하류를 stale 로 만들지 않는다(D-315). 오탈자처럼 내용이 그대로일 때.
  4. 원칙: **자동 전체 재생성은 하지 않는다**(사람 수정 보호·비용). stale은 발행 전 확인 항목으로 노출.

### 자동 저장과 확정 저장 (D-313 ~ D-315)

| | 자동 저장 | 확정 저장 |
|---|---|---|
| 경로 | `POST /studio/{id}/node/{nid}/draft` | `POST /studio/{id}/node/{nid}/edit` |
| 쓰는 곳 | `book_node_drafts` | `book_nodes.content` + 버전 |
| 뒤 회차 | 그대로 | stale (`no_downstream_impact` 면 그대로) |
| 워커가 쓰는 중 | 받는다 | 거절(`busy`) |
| 내가 본 판이 아니면 | 거절(`conflict`), 보낸 글은 버전 기록에 | 같음 |
| 이미 저장된 글과 같으면 | 저장됨(지금 초안의 판, 확정됐으면 0) | `unchanged` |
| 빈 글 | 거절(`empty`) | 본문이 있으면 거절(`empty`) |

입력은 모두 폼(`application/x-www-form-urlencoded` + `csrf_token`)이다. 화면은 `Accept: application/json` 을 함께 보내야 한다 —
없으면 4xx 본문이 HTML 에러 화면으로 바뀐다. 확정 저장은 `X-Requested-With: fetch` 일 때만 JSON 으로 답한다.

목차를 만드는 중에도 둘 다 받는다. 그사이 저장된 글이 있으면 목차를 바꾸지 않는다(D-316).

충돌을 풀며 저장할 때는 `draft` 에 `keep_replaced=1` 을 더한다. 덮이는 다른 탭의 초안이 버전으로 남는다(D-323).
지운 글을 되살린 뒤 처음 저장할 때는 `keep_replaced=draft` 다. 덮이는 초안이 "덮이기 전 초안" 버전으로 남는다. 충돌 아닌 버전에 같은 글이 있으면 남기지 않는다(D-322).

### 화면 틀 (D-335)

모든 스튜디오 화면이 같은 틀을 쓴다 — `static/studio-frame.css`·`.js`, `templates/studio/rail.html`(메뉴 띠)·`left_head.html`(회차 목록 머리)·`folds.html`(접기 단추).

- 왼쪽 메뉴 띠는 모든 화면에 있다. 목차·집필·원고에서 설정 찾기 화면은 그 옆에 회차 목록이 있다. 집필 화면은 같은 창에서 연다.
- 머리줄의 "메뉴"·"회차"·"도구"는 그 칸을 완전히 숨기고, "원고만"(⌘/Ctrl+\)은 셋을 함께 접는다. 글줄 폭은 접어도 680px 이다. 단추는 그 화면에 있는 칸의 것만 나온다.
- 접은 상태는 기기마다 브라우저에 남는다. 집필 화면(`ondol.studio.fold.write`)과 다른 화면(`ondol.studio.fold.other`)이 따로다.
- 1240px 이하에서 도구 칸을 열면 회차 목록이 저절로 접히고, 닫으면 돌아온다. 이 접힘은 저장하지 않는다.
- 접힌 칸에는 초점이 가지 않는다. 휴대폰에는 접기 단추가 없고 서랍을 쓴다.
- 목차에는 글을 보는 옆 패널이 없다. "집필 화면 열기"는 글이 없는 절에도 나온다. AI 가 쓰는 단추는 "AI로 쓰기"다.

### 한 화면 집필 (D-322)

`GET /studio/{id}/node/{nid}` — `templates/studio/node.html`, `static/studio-write.js`·`.css`. 스크립트가 없으면 폼으로 읽고 확정·승인·되돌리기를 한다.

- 입력이 1초 멈추면 임시 저장한다. 한글 조합 중에는 기다리지만, 저장 안 된 글이 20초를 넘으면 조합 중이라도 보낸다. 쓰기 요청은 한 번에 하나다.
- 실패하면 글을 화면에 두고 3초부터 늘려 가며(최대 20초) 다시 보낸다. 로그인이 끊겼으면(403) 새 토큰으로 한 번만 다시 보내고 멈춘다. 다시 로그인하고 이 탭으로 돌아오면 잇는다. 너무 길면(413) 글이 바뀔 때만 다시 보낸다.
- 화면의 글은 서버가 갖고 있는 것이 확인된 뒤에만 다른 글로 바뀐다. "새 글 불러오기"도 잃을 글이 있으면 충돌 화면을 연다.
- 답을 못 받은 글이 서버에 있으면 내 글로 보고 이어 저장한다. 충돌로 묻지 않는다.
- 글을 모두 지우면: 본문이 없는 절은 초안을 버전에 남기고 버린다. 본문이 있는 절은 저장하지 않고 "본문 비우기"를 알린다. 이때 "글 되살리기"는 비우기 직전의 글을 저장 여부와 상관없이 돌려준다(지우개로 이어 지웠으면 지우기 시작할 때의 글).
- 409 면 자동 저장을 멈추고 문단마다 남길 쪽을 고르게 한다.
- 승인·퇴고·다시 쓰기·비우기는 먼저 확정하고, 되돌리기·비교·이동은 먼저 임시 저장한다. 저장이 안 되면 그 동작을 하지 않는다. 떠나는 동안에는 입력을 멈추고, 5초를 넘기면 "여기서 계속 쓰기"를 보인다.
- 다른 곳에서 생긴 새 판은 `outline/status` 로 알고 알림만 띄운다. 화면의 글을 저절로 바꾸지 않는다.
- 마지막에 연 탭은 브라우저(`ondol.studio.tab`)에 남는다. 휴대폰에서는 패널이 원고를 덮으므로 저절로 열지 않는다.
- 단축키: ⌘/Ctrl+S 지금 임시 저장, ⌘/Ctrl+Enter 고른 문장 도구(고른 것이 없으면 이어쓰기), Esc 닫기.

무작위 순서 시험은 `e2e/tests/studio-model.spec.ts` 다. 진짜 화면과 스크립트에 가짜 시계·서버 모형을 물려 씨앗마다 60걸음을 간다. 실패하면 씨앗과 행동 목록을 찍는다.
`STUDIO_SEED=123 npx playwright test studio-model` 로 되풀이하고, `STUDIO_SEEDS=20000` 으로 많이 돌린다. 저장 코드를 고치면 많이 돌린다.

### 버전 비교와 되돌리기 (D-319, D-320)

`GET /studio/{id}/node/{nid}/revision/{rev}/diff[?with=draft]` — 고른 버전(옛 글)과 지금 본문(새 글)을 문단으로 견준다.
`with=draft` 면 저장된 초안이 있을 때 초안과 견준다.

- 응답: `{"revision_id","content_version","draft_version","too_large":false,"changed","parts":[{"op":"same|del|add","text"}]}`.
  조각 하나가 문단 하나이고 `text` 에 빈 줄은 없다. `draft_version` 이 0 이면 본문과 견준 것이다. `changed` 는 바뀐 문단 수.
- 너무 크면 `parts`·`changed` 대신 `"too_large":true,"old","new"`.
- 거절: 403 `auth`, 404 `not_found`.

`POST /studio/{id}/node/{nid}/revert/{rev}` — 입력은 `base_version`. `X-Requested-With: fetch` 면 JSON, 아니면 절 화면으로 보낸다.

- 성공: `{"ok":true,"content_version","content","draft_revision_id"}`. 확정하지 않은 초안은 지우고 버전으로 남기며, `draft_revision_id` 가 그 버전이다(초안이 없었으면 null).
- 거절: 409 `conflict`(`current_version` 포함)·`busy`, 404 `not_found`, 403 `auth`, 400·422 `form`. 거절되면 본문도 초안도 그대로다.
- 화면은 되돌리기 전에 자동 저장을 끝내야 한다. 서버가 모르는 글은 남길 수 없다.

`GET /studio/{id}/outline/status` 는 절마다 `content_version` 도 준다. 내가 본 판보다 크면 다른 곳에서 본문이 바뀐 것이다.
진행 알림(WebSocket)의 이벤트에는 판이 없다. 절이 끝났다는 알림을 받으면 이 조회로 확인한다.

### 고른 문장 AI 와 이어쓰기 (D-317)

`POST /studio/{id}/node/{nid}/assist` 는 제안만 돌려준다. 원고·초안·버전은 바꾸지 않는다.

| 입력 | |
|---|---|
| `mode` | `polish` 다듬기 · `expand` 늘리기 · `dialogue` 대사 · `tone` 문체 · `continue` 이어쓰기 |
| `selection` | 고른 글(1~6,000자). 이어쓰기는 쓰지 않는다 |
| `before`·`after` | 고른 글(이어쓰기는 커서) 바로 앞·뒤(각 1,200자까지). 이어쓰기는 `before` 가 있어야 한다 |
| `directive` | 작가의 지시(2,000자까지, 선택) |
| `base_version` | 본문의 판(필수) |
| `estimate=1` | 모델을 부르지 않고 예상만 |

- 예상: `{"estimate":{"in_low","in_high","out_high","calls":1,"may_exceed_output"},"omitted":{…}}` — 토큰 수. 금액은 없다.
  `out_high` 는 모델에 실제로 보내는 출력 상한이고, 보내지 않으면 null 이다. `may_exceed_output` 이 켜지면 결과가 끊길 수 있다(추정) — 문구는 `st.assist.warn.may_exceed_output`.
- 실행: `{"text":"…","omitted":{"canon","summaries","stale_summaries"}}` — `omitted` 는 넣지 못한 자료의 수.
  `text` 는 그 자리에 그대로 넣는다. 고른 글의 앞뒤 공백은 유지되고, 이어쓰기는 새 문단이면 줄바꿈으로 시작한다.
- 거절: `{"error":…}` — 403 `auth`, 404 `not_found`, 422 `mode`·`empty`·`too_long`·`output_limit`(출력 상한을 넘을 것이 분명함, 예상에서도 같음), 400·422 `form`(칸이 빠졌거나 숫자가 아님), 409 `conflict`(`current_version` 포함)·`busy`.
  모델 쪽 사정은 200 으로 `ai`(모델 없음)·`quota`·`fail`·`parse`. 문구는 `st.assist.err.<코드>`.

적용 순서: 편집기에 확정하지 않은 글이 있으면 먼저 `edit` 로 확정 → 받은 `content_version` 으로 `assist` →
고른 글이 그대로인지 확인 → 바꾼 본문 전체를 `edit`(`origin=ai`)로 저장. 그래야 적용 직전 글로 되돌아갈 수 있다.

## D. 발행(export) — 마크다운·PDF·게시판·위키

- **마크다운**: 전문 1개 `.md`(보존성).
- **TXT·EPUB·DOCX**(D-328): 서버가 바로 만든다. EPUB 은 `epubcheck` 로 검사한다. 화면은 "가져오기 · 내보내기".
- **PDF**: 1차 = **인쇄 최적화 HTML**(브라우저 "PDF로 저장", 의존성 0·한글 완벽). 서버 PDF 파일이 필요한 경우(게시판 첨부) **Typst CLI**(단일 바이너리·한글, 경로 `.env`) 어댑터, 미설치 시 md+인쇄HTML 폴백. *(md→Typst 마크업 변환 + 한글 폰트 임베딩 필요 — 그래서 1차는 인쇄HTML 우선, 서버 PDF는 2차.)*
- **게시판**: **요약본 본문 + 전문 첨부**. 책 1권 = 게시글 1개(본문 = 표지+목차+시놉시스+장별 요약, 첨부 = PDF+md, D-069 첨부 재사용). 게시글 `TEXT`에 전문이 DB상 들어가도 한 페이지 렌더가 UX 불리하기 때문. 장별 연재는 2차.
- **위키**: 장/절을 문서 트리로(2차).

## E. 운영 — 모범 시나리오 (★)

- **중단·재개**: `book_jobs.status` 로 멱등 처리. 워커는 pending 을 집어 running → done.
  **서버 재시작/모델 다운**: 남은 running 잡·generating 노드를 **워커 진입 시 일괄 회수**한다
  (advisory lock 이 유일 처리자를 보장하므로, 진입 시점의 running 은 전부 중단된 이전 프로세스의
  고아다). 타임아웃을 기다리지 않으므로 재시작 후 다음 틱(~10초)에 재개된다.
  `heartbeat_at` 은 **마지막 시작 시각(관찰용)** 일 뿐 회수 판정에 쓰지 않는다 —
  기획 단계의 "heartbeat 타임아웃 reclaim"은 구현되지 않았고, 위 방식이 단일 처리자 전제에서
  더 빠르고 단순하다 (D-156에서 문서 정정). 사용자에 **일시정지/재개** 버튼(프로젝트 status 플래그).
- **목표 분량 제어**: `target_chars` → 목차 생성 시 LLM에 "총 N자·장 M개·절당 ≈K자"를 지시해 각 `book_nodes.target_chars`로 배분. 집필 시 output_tokens를 절 목표에 맞추고, 결과가 목표의 70% 미만이면 **"이어쓰기"로 보충**(1회).
- **품질 게이트**: 섹션 생성 후 자동 점검 — ①길이(목표 대비 과소), ②직전 절과 과도 중복(요약 유사도), ③주제 이탈(brief 키워드 미포함). 실패 시 **1회 자동 재시도** 후에도 불량이면 `needs_review`로 사람에게. (규칙 1차, LLM 점검 2차)
- **장 비평 → 절 정밀 퇴고 (D-107)**: "이 장 비평" — 장 전문+캐논·인물·복선을 편집자 페르소나(`studio_critic` 프리셋, 집필과 다른 모델 배정 권장)에 주고 **문제 있는 절만** 구조화로 지목받아 저장·표시. "지적된 절만 퇴고"는 각 절에 자기 지적만 directive로(멀쩡한 절 불변), "장 전체 퇴고"는 장 소견을 전 절에. 장별 md 내보내기(`export/markdown?chapter=`)로 외부 검토·백업도 지원. 절 목표 글자수는 목차 폼에서 편집(300~10만 클램프).
- **큐 정합·초기화 (D-106)**: 워커는 잡 등록순이 아니라 **현재 목차의 서사 순서**로 처리하고, 이어가기는 대기 큐를 재구성한다(큐 = 목차의 거울, 안내 숫자 = 남은 절 수). 목차 상단 진행 스트립과 대시보드가 "지금 쓰는 절"을 보여준다. `POST /reset`(완료 보존 초기화)은 앞의 연속 완료 구간만 남기고 본문·이력·파생 상태(임베딩·자동 캐논(출처 절 기록 기반)·복선 회수)를 원점으로 — 중간 완료 섬은 마지막 본문을 이력 1건으로 보관 후 리셋.
- **검토 사유·검토 정지 (D-105)**: needs_review 확정 시 구체 사유를 `book_nodes.review_reason`(key␟params, D-093 humanize)에 저장해 목차 배지·절 화면에 표시 — 집필 실패/후처리 실패/연속성 모순/품질 게이트를 구분. 프로젝트 `pause_on_review`(기본 켬)면 needs_review 발생 즉시 자동 일시정지해 문제 절 위에 후속 절이 이어 쓰이는 연쇄 오염을 차단(대시보드에서 토글). 본문 0자 절은 목차에서 "▶ 집필"로 바로 재집필, "본문 비우기"는 리비전 보관 후 pending 복귀. 목차 편집은 중간 삽입(`after`)·순서 이동(`plan_move` 순수 함수, 절=형제 내·장=블록)까지 지원하고, 삭제·비우기·이동 모두 하류 stale 규칙(§C)을 따른다.

## 9. 기술 결정 — 모범안(확정)

| 항목 | 결정 |
|---|---|
| 작품 종류 | 픽션·논픽션 동시(1차), `kind`로 기획 항목 분기 |
| 권한 | 신규 `Capability::Studio` — 기본 관리자, RBAC로 '작가 그룹' 부여 확장 + 사용자별 할당량 |
| 레이아웃 | 독립 도메인 + 공유 셸(B): `base.html` 상속, header 블록=전용 워크스페이스, 관리자 레이아웃 미편입 |
| 디자인 | Ondol 토큰(`--c-*`) 재사용, 왼쪽 메뉴 띠 하나(D-335), 컴포넌트 재사용 |
| 모바일 | 메뉴와 회차 목록을 한 서랍에(D-335) |
| 모델 설정 | **D-064와 분리**, 프로젝트별 `book_model_config`, 외부/로컬·role별 모델, 키는 env 이름 참조 |
| 일관성 | 캐논(불변 원문)+복선추적+연속성점검+롤링요약 2층 구조 |
| 수정 파급 | 버전 보관(revisions) + 하류 stale 표시(자동 재생성 안 함) |
| 워커 | 전용 저작 워커(advisory lock·동시성 1·진입 시 고아 회수) |
| RAG | MVP 키워드 → 2차 pgvector+로컬 임베딩(`nomic-embed-text`) |
| 휴먼인더루프 | 기획·목차 사람 확정 → 본문 자동 → 사후 검토 |
| 발행 | md+PDF 기본(인쇄HTML→Typst), 게시판=요약본+첨부, 위키 옵션 |
| 코드 경계 | `book/` 독립 모듈, 게시판 결합 금지 |

## 10. UI 플로우

**진입 동선**: `/studio`(내 책 목록) → "새 책 만들기"(제목·종류·한 줄 주제·모델 최소 입력 → 빈 프로젝트 생성) **또는** 기존 책 선택 → `/studio/{id}` 작업 화면(좌상단에 '현재 열린 책' 고정). "생성"은 빈 프로젝트를 만들 뿐, **본문 생성은 ③ 집필 단계**에서 시작.

**실제 구현 라우트**(설계의 `/characters`·`/lore`·`/plot`·`/canon`은 한 화면 `/bible`로 통합. 복선도 `/bible` 의 탭이다 — D-326):
```
/studio                     내 책 목록 + 새 책 만들기
/studio/{id}                대시보드(진행률·게이트)
/studio/{id}/plan           기획(메타·시놉시스) + AI 전체 초안(plan/draft)
/studio/{id}/bible          작품 바이블 — 탭 다섯: 설정 자료(캐논·캐릭터·세계관·플롯비트) + AI 제안(suggest),
                            관계(#relations) · 사건(#events) · 복선(#threads, AI 제안) · AI에 보내지 않기(#ai)
/studio/{id}/threads        옛 복선 화면의 주소 — /bible#threads 로 보낸다(D-326). POST …/threads/… 는 그대로
/studio/{id}/outline        목차 트리(생성·편집, WebSocket 진행)
/studio/{id}/node/{n}       섹션 검토·재생성·퇴고·버전
/studio/{id}/report         일관성 점검 — 실행 전 예상 + 지난 리포트, 결과는 /report/{번호} (D-327)
/studio/{id}/estimate       집필·재개·퇴고·비평·점검의 실행 전 예상(JSON, D-327)
/studio/{id}/import         원고 가져오기 · 내보내기 화면, POST 로 확정 (…/import/preview 는 미리보기, D-328)
/studio/{id}/export/{형식}  내려받기 — markdown · pdf · print · txt · epub · docx (txt·epub·docx 는 D-328)
/studio/{id}/settings       모델·컨텍스트(§7,B — 컨텍스트 크기로 예산 자동분배)
/studio/{id}/publish        발행(md/pdf/board/serial/wiki)
```
모든 전문 용어 입력칸에 §0의 쉬운 설명을 물음표/도움말로 노출(필수). 각 기획 화면에 "AI 초안 제안".

**사이트가 늘리는 것**(D-329): 회차 상태·일정·예약처럼 한 사이트에만 필요한 기능은 `sites/studio` 에 둔다. 코어는 책의 주인 확인(`ondol_core::studio::StudioProject`),
1분 주기 훅(`SiteHooks::minutely`), 작품 메뉴와 발행 화면의 빈자리(`studio/site_nav.html`·`studio/site_publish.html`)만 연다. 쓰는 법은 `docs/DERIVED-SITES.md` 의 "저작 스튜디오를 늘리는 것".

**작업대**(D-330, `sites/studio` 만): `/desk/{id}` 와 `/desk/{id}/calendar`.
- 회차 상태(구상·초고·퇴고·완료)는 작가의 표시다. 절 상태·이어가기·공개 판정과 서로 영향을 주지 않는다.
- 하루 기록은 그날 **확정한** 글이 바꾼 글자 수다(공백 포함, 줄이면 음수). AI 제안을 넣은 것은 따로 세고 목표에 넣지 않는다. 가져오기·되돌리기·모델이 직접 쓴 회차는 세지 않고, 본문이나 목차를 비워 없앤 글자도 빼지 않는다. 지난 날은 다시 세지 않되, 자정 직후와 서버가 멈췄던 사이에 확정한 글은 이어 센다.
- 하루는 `SITE_TIMEZONE` 의 자정에 바뀐다. 목표는 사람마다 하나이고 채운 양은 책마다 센다.

**공개 범위와 목차 편집**(D-331): 공개 범위는 앞에서부터 센 절의 개수다. 절을 지우거나 옮기거나 끼우면 범위를 다시 세어, 비공개이던 절이 저절로 열리지 않게 한다. 비공개 절을 공개 구간으로 옮기면 거기서 공개가 끊긴다. 목차를 새로 만들거나 비우면 0 이 된다. 지우거나 옮겨서 범위가 줄면 목차 화면이 몇 개에서 몇 개로 줄었는지 말한다(D-332). 되돌려도 저절로 늘지 않으므로 발행 화면에서 다시 정한다. 발행 화면을 연 뒤 공개 설정이 바뀌었으면 저장하지 않고 다시 묻는다.

**예약 공개**(D-331, `sites/studio` 만): `/desk/{id}/calendar`.
- 회차를 고르고 때를 정하면 그때 그 회차까지 함께 공개된다. 앞 회차를 건너뛸 수 없고, 앞뒤가 뒤집힌 예약은 받지 않는다. 제한 없이 공개하는 책은 먼저 발행 화면에서 회차 수를 정한다.
- 그때 글이 없거나 재검토 상태인 회차가 끼어 있으면 공개하지 않고 까닭을 남긴다. 저절로 다시 공개하지 않는다.
- 정한 때보다 먼저 열리지 않고 1분쯤 늦을 수 있다. 예약이 있는 책의 공개 설정을 발행 화면에서 바꾸면 먼저 묻는다.
- 예약은 본문만 가린다. 회차 제목은 책을 공개한 때부터 차례와 공개 API 에 보인다. 완료 보존 초기화로 책이 비공개가 되면 대기 중인 예약은 취소된다(D-332).

**가상 독자**(D-331, `sites/studio` 만): `/desk/{id}/reader`. 회차 하나를 세 가지 독자(처음 온·매회 읽는·까다로운) 가운데 하나로 읽힌 평이다.
- 그 회차의 제목과 본문, 앞 회차 요약만 보낸다. 기획과 바이블은 보내지 않는다. 하루 AI 한도에 든다.
- 평은 저장해 보이기만 하고 집필·퇴고 프롬프트에 싣지 않는다.

## 11. 로컬 LLM 운영 고려

- **최소 권장**: 컨텍스트 32K+ 권장(8K도 동작하나 장편 일관성·문체 유지가 약함). 예: Qwen2.5-14B/Llama3.1-8B급 이상, 또는 외부 API(목차·요약만 외부, 본문 로컬도 가능 — §B role 분리).
- 출력 토큰 2K 내외로 섹션 분할. 잡큐+진행률 필수. 임베딩은 2차(pgvector).

## 12. 단계별 로드맵

- **MVP(1단계)**: 프로젝트 + 모델 설정(§B) + 기획(폼+AI초안, 용어 도움말) + **캐논/복선 기본**(§3.5) + 목차 생성/편집 + 섹션 순차 집필(롤링요약+캐논 주입) + **버전 보관**(§C) + **마크다운/PDF(인쇄HTML) 발행**. RAG·연속성 LLM점검·게시판발행 제외.
- **2단계**: 키워드 RAG + 연속성 점검 + 하류 stale 파급 UI + **게시판 발행(요약본+첨부)** + Typst 서버 PDF + 재생성/부분 수정.
- **3단계**: 임베딩 RAG(pgvector) + 위키 발행 + 컨텍스트 자동 튜닝 + 장별 연재 + 플롯 일관성 리포트.

### 모델 유래 텍스트의 경계 (D-158)

LLM 출력이 다시 프롬프트로 들어가는 두 경로(비평 → 퇴고 지시, 후처리 → 캐논)는 **출처를 표시**한다.

- 퇴고 지시는 `book_jobs.directive_origin`(human|model)을 갖는다.
  `model` 이면 system 의 "최우선 지시"로 승격하지 않고 user 블록에 `[모델 제안 — 참고]` 로만 싣는다.
- 지시문은 `escape_directive` 로 프롬프트 구분자(`「」`·줄머리 `[섹션]`)를 무력화하고 2000자로 자른다.
- 고른 문장·이어쓰기의 원고는 이스케이프하지 않고, 보내는 글 어디에도 없는 길이의 `=` 줄로 감싼다 (D-317).
- 프롬프트용 설정 조회는 `book/bible.rs` 의 `PromptBible` 한 곳이다 (D-318).
- 자동 승격 캐논은 `book_canon.status='pending'` 으로 저장되며, **작가가 승인해야** 주입된다.
  집필·퇴고·비평·바이블 제안·리포트의 캐논 조회는 모두 `status='approved'` 만 본다.

지금은 프로젝트가 소유자 1인 데이터라 교차 사용자 탈취가 성립하지 않는다 —
막고 있는 것은 **품질 폭주**(잘못된 설정의 자기강화)다. 공동 저작으로 확장하면 그대로 보안 경계가 된다.

