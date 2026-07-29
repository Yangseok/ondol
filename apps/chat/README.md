# Ondol Chat (Expo)

Ondol 채팅 API(D-169)를 백엔드로 쓰는 React Native 앱. 기획은 [`docs/CHAT-APP-PLAN.md`](../../docs/CHAT-APP-PLAN.md),
구현 결정은 `docs/DECISIONS.md` **D-170**.

> **현재 상태: 화면만 완성 — 서버에 연결하지 않는다.**
> 데이터는 `src/data/mockDb.ts` 의 인메모리 목업이 만든다. **화면에는 목업이라는 표기를 두지 않는다**
> (D-170 번복) — 화면 검토가 목적이면 화면은 실제 제품과 같아야 하기 때문이다. 지금이 목업이라는
> 사실은 이 문단과 `chatClient.IS_MOCK` 에 있고, 서버를 붙이기 전에는 아무에게도 배포되지 않는다.

## 화면 문구 규칙 (D-184) — **임시 문구를 두지 않는다**

"연동 예정", "개발 빌드에서 동작", "테스트 중" 같은 **개발 상태 문구를 화면에 적지 않는다.**
아직 동작하지 않는 기능이 있으면 그 사실은 **대화로 알리고 문서에 적지**, 화면에 적지 않는다.

이유는 D-170 번복과 같다: 화면 검토가 목적이면 화면은 **실제 제품과 같아야** 한다.
임시 문구가 섞이면 검토자는 그것이 최종 화면인지 아닌지를 매번 되물어야 하고,
지우는 것을 잊으면 그대로 출시된다.

## 실행

```bash
cd apps/chat
npm install
cp .env.example .env   # 서버 주소 등 — 값은 빌드 시점에 박힌다
npm start          # Expo Go / 시뮬레이터
npm run web        # 브라우저에서 바로 보기(가장 빠른 확인 경로)
npm run typecheck  # tsc --noEmit — CI 가 도는 것과 같은 검사
npm test           # vitest — 규칙 거울(src/data/rules.ts) 단위 테스트 (D-183)
```

네이티브 모듈을 쓰지 않으므로 **Expo Go 와 웹에서 그대로 돈다**(dev build 불필요).

### 설정은 전부 `.env` (D-184)

서버 주소·클라이언트 id 는 소스에 박지 않는다 — 파생 서비스가 **코드를 고치지 않고** 자기 서버를
가리킬 수 있어야 한다(D-026). 키 목록은 [`.env.example`](.env.example), 읽는 곳은 `src/config.ts`.
Expo 는 `EXPO_PUBLIC_` 접두사만 번들에 넣으므로 **여기 있는 값은 전부 공개값**이다 — 비밀은 두지 않는다.

### 목업으로 실패 화면 보기 (연결 시 사라짐)

로그인 화면에서 어려운 것은 성공이 아니라 **실패 경로**다. 아이디에 아래 값을 넣으면 각 화면이 나온다
(비밀번호는 아무 값이나). 표는 `src/data/authClient.ts` 의 `MOCK_TRIGGERS`:

| 아이디 | 나오는 화면 |
|---|---|
| `wrong` | 자격증명 오류 배너 (아이디/비밀번호를 **구분하지 않는다**) |
| `captcha` | 산술 캡차 — 문제(`3 + 4 = ?`)가 화면에 뜨고, **맞혀야** 통과한다 |
| `locked` | 시도 초과 안내 |
| `dormant` | 휴면 계정 안내 |
| `withdrawn` | 삭제 예약 계정 → 영구 삭제 예정일 + 복구/유지를 **묻는** 화면 |

그 밖의 아이디는 전부 성공한다.

### 목업으로 정책·표시 갈래 보기

| 무엇 | 어디를 바꾸면 | 화면에서 달라지는 것 |
|---|---|---|
| 보존 안내 문구 | `mockDb.ts` 의 `mockPolicy.retention_mode` → `'anonymize'` | "삭제됩니다" → "내용이 지워집니다. 보낸 사람과 시각은 남습니다" |
| 보존 안내 숨김 | `mockPolicy.retention_days` → `0` (대화 1 의 `retention_days` 도 `null`) | 배너가 사라지고 대화 정보는 "제한 없음" |
| 아바타 대체 표시 | `USERS` 의 `avatar` 를 `''` 로 | 사진 대신 **이름 첫 글자** (사람마다 다르므로 줄을 구분할 수 있다) |

현재 시드는 전역 180일 + 대화 1(온돌 스터디)만 30일이다 — **짧은 쪽이 이긴다**는 규칙이
화면에 드러나도록 둔 값이다. 아바타도 김온돌·이보리만 사진이 있어 두 갈래가 한 화면에 함께 보인다.

## 구조

```
app/                      Expo Router (파일 = 경로)
  _layout.tsx             제공자(React Query·SafeArea) + 인증 가드
  (auth)/login.tsx        로그인 — 나중에 PKCE 왕복이 들어갈 자리
  (tabs)/index.tsx        대화 목록 (안읽음 배지·마지막 메시지)
  (tabs)/new.tsx          새 대화 (검색 → 1명이면 1:1, 여러 명이면 그룹)
  (tabs)/settings.tsx     계정·언어·알림·로그아웃
  chat/[id]/index.tsx     대화방 (말풍선·낙관적 전송·읽음 처리)
  chat/[id]/info.tsx      참여자·초대·나가기
src/
  api/types.ts            **서버 응답 계약** — 백엔드 DTO 와 같은 모양
  config.ts               .env(EXPO_PUBLIC_*) 를 읽는 유일한 곳 (D-184)
  data/chatClient.ts      화면과 서버 사이의 유일한 경계 (지금은 목업)
  data/authClient.ts      로그인·소셜·탈퇴 재인증 경계 (지금은 목업)
  data/rules.ts           **서버 도메인 규칙의 거울** — `@server` 주석으로 대조 (D-183)
  data/rules.test.ts      그 거울의 단위 테스트 (CI 게이트)
  data/mockDb.ts          인메모리 목업 (연결 시 삭제 대상)
  hooks/chat.ts           React Query 훅 — 서버 상태의 소유자
  stores/session.ts       Zustand — 토큰·언어처럼 클라이언트 전용 상태만
  i18n/                   ko/en/ja 카탈로그 (한국어 하드코딩 금지, D-093)
  ui/                     nativewind 프리미티브
```

**상태 소유 원칙**: 대화·메시지는 React Query 캐시가 갖고, Zustand 에는 서버 데이터를 넣지 않는다.

## 다음 단계 — 화면 먼저, 연결은 마지막 (D-171)

**순서가 정해져 있다: 아래 ①의 화면이 전부 선 뒤에야 ②를 시작한다.** 화면이 무엇을 필요로 하는지
먼저 드러나야 API 를 붙이는 일이 단순해지기 때문이다(D-170). 범위와 스키마·API 계약은
[`docs/CHAT-APP-PLAN.md` §11](../../docs/CHAT-APP-PLAN.md) 에 확정돼 있으니 **목업은 그 문서를 구현한다**.

### ① 화면(목업) — M7
1. **로그인 폼** — 아이디/비밀번호 입력 + 소셜 3종(§11-1). 지금의 버튼 하나를 대체한다
2. **친구** — 목록·요청함(승인제)·친구 추가. 탭이 `친구 / 대화 / 설정` 으로 재편된다(§11-2)
3. **신고·차단** — 말풍선 롱프레스 → 사유 선택, 설정의 차단 목록(§11-3)
4. **대화 기능** — 첨부·메시지 삭제·그룹 제목 변경·알림 끄기/고정/숨김·검색·아바타(§11-4)
5. **초대 링크·공개 채널** — 채널 찾기, 대화 정보의 초대 링크 절(§11-5)
6. **보존 정책 표시** — "이 대화의 메시지는 N일 후 삭제됩니다" 안내(§11-6)

> 목업 드리프트를 막는 규칙: 화면은 `src/api/types.ts`(서버 DTO) **외의 타입을 만들지 않는다**.
> 도메인 규칙은 `src/data/rules.ts` 에 서버 `domain/chat.rs` 와 **같은 함수명**으로 둬서, 연결할 때
> 목업과 서버의 판정을 눈으로 대조할 수 있게 한다.

### ② 연결 — M9 (①이 끝난 뒤)
1. **로그인** — `POST /api/v1/auth/login`(1st-party 폼 로그인, §11-1)으로 토큰을 받아
   `expo-secure-store` 에. 소셜은 `expo-auth-session` 으로 브라우저 왕복. 갱신은 기존
   `/api/oauth/token` `grant_type=refresh_token`.
2. **데이터** — `src/data/chatClient.ts` 에 `httpClient` 를 만들어 `chatClient` 가 그것을 내보내게 한다.
   `Authorization: Bearer <access_token>` 만 붙이면 되고, **화면과 훅은 건드리지 않는다**. `IS_MOCK=false`.
3. **실시간** — `/api/v1/chat/ws` 를 열어 `ChatEvent` 를 받아 `queryClient.setQueryData` 로 캐시에 붙인다
   (타입은 `src/api/types.ts` 에 이미 있다). 끊기면 재조회로 메운다.
4. **푸시** — `expo-notifications` 토큰을 `/api/v1/chat/push_token` 에 등록(백엔드 워커는 M5 미구현).

API 명세: `/api/openapi.json` · 사람이 읽는 문서: `/developer/docs`
