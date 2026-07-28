# Ondol Chat (Expo)

Ondol 채팅 API(D-169)를 백엔드로 쓰는 React Native 앱. 기획은 [`docs/CHAT-APP-PLAN.md`](../../docs/CHAT-APP-PLAN.md),
구현 결정은 `docs/DECISIONS.md` **D-170**.

> **현재 상태: 화면만 완성 — 서버에 연결하지 않는다.**
> 데이터는 `src/data/mockDb.ts` 의 인메모리 목업이 만든다. 설정 화면이 "목업 (서버 미연결)"이라고
> 밝히므로, 실서버로 착각할 여지를 남기지 않는다.

## 실행

```bash
cd apps/chat
npm install
npm start          # Expo Go / 시뮬레이터
npm run web        # 브라우저에서 바로 보기(가장 빠른 확인 경로)
npm run typecheck  # tsc --noEmit — CI 가 도는 것과 같은 검사
```

네이티브 모듈을 쓰지 않으므로 **Expo Go 와 웹에서 그대로 돈다**(dev build 불필요).

## 구조

```
app/                      Expo Router (파일 = 경로)
  _layout.tsx             제공자(React Query·SafeArea) + 인증 가드
  (auth)/login.tsx        로그인 — 나중에 PKCE 왕복이 들어갈 자리
  (tabs)/index.tsx        대화 목록 (안읽음 배지·마지막 메시지)
  (tabs)/new.tsx          새 대화 (검색 → 1명이면 1:1, 여러 명이면 그룹)
  (tabs)/settings.tsx     계정·언어·알림·데이터 소스
  chat/[id]/index.tsx     대화방 (말풍선·낙관적 전송·읽음 처리)
  chat/[id]/info.tsx      참여자·초대·나가기
src/
  api/types.ts            **서버 응답 계약** — 백엔드 DTO 와 같은 모양
  data/chatClient.ts      화면과 서버 사이의 유일한 경계 (지금은 목업)
  data/mockDb.ts          인메모리 목업 (연결 시 삭제 대상)
  hooks/chat.ts           React Query 훅 — 서버 상태의 소유자
  stores/session.ts       Zustand — 토큰·언어처럼 클라이언트 전용 상태만
  i18n/                   ko/en/ja 카탈로그 (한국어 하드코딩 금지, D-093)
  ui/                     nativewind 프리미티브
```

**상태 소유 원칙**: 대화·메시지는 React Query 캐시가 갖고, Zustand 에는 서버 데이터를 넣지 않는다.

## 서버를 붙일 때 (다음 단계)

1. **로그인** — `expo-auth-session` 으로 PKCE 코드 챌린지 → `/oauth/authorize` → `/api/oauth/token`,
   토큰은 `expo-secure-store` 에. 백엔드는 준비돼 있다(공개 클라이언트 `client_type='public'`).
2. **데이터** — `src/data/chatClient.ts` 에 `httpClient` 를 만들어 `chatClient` 가 그것을 내보내게 한다.
   `Authorization: Bearer <access_token>` 만 붙이면 되고, **화면과 훅은 건드리지 않는다**.
3. **실시간** — `/api/v1/chat/ws` 를 열어 `ChatEvent` 를 받아 `queryClient.setQueryData` 로 캐시에 붙인다
   (타입은 `src/api/types.ts` 에 이미 있다). 끊기면 재조회로 메운다.
4. **푸시** — `expo-notifications` 토큰을 `/api/v1/chat/push_token` 에 등록(백엔드 워커는 M5 미구현).

API 명세: `/api/openapi.json` · 사람이 읽는 문서: `/developer/docs`
