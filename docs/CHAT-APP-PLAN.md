# Ondol 채팅 앱 — 기획 & 개발 문서

> 상태: **백엔드 구현 완료(M0~M4) / 앱 진행 중** · 작성 2026-07-25 · 최종 갱신 2026-07-28
> 백엔드 착수 결정은 **D-137**, 구현 결정은 **D-169** (`docs/DECISIONS.md`)
> 앱은 화면 6종까지 완성(목업) — 남은 것: 앱↔서버 연결 · 푸시 발송 워커(M5) · EAS 배포(M6)
> 앱 구현 결정(gluestack·gifted-chat 유보 등)은 **D-170**, 앱 문서는 `apps/chat/README.md`
> 대상: Ondol CMS API를 백엔드로 쓰는 **React Native(Expo) 그룹 채팅 앱** (모노레포)
> 이 문서는 (1) 스택·설계 결정, (2) **백엔드에 추가할 채팅 API**, (3) 앱 구조, (4) 개발 순서를 정의한다.

## 확정된 결정 (2026-07-25)

1. **백엔드 채팅 API를 이 저장소(Ondol)에 구현** ✅ → D-137
2. **OAuth 공개 클라이언트(PKCE) 지원** ✅ (모바일은 client_secret 미보관)
3. **디자인 라이브러리 = gluestack-ui v2** (+ 채팅 화면은 gifted-chat) ✅
4. **처음부터 그룹 채팅** ✅ (1:1은 참여자 2명인 conversation의 특수 케이스) — 신규 스키마
5. **모노레포** ✅ — Expo 앱을 이 저장소 `apps/chat/`에 둔다
6. **채팅 API는 `/developer/docs`(HTML) + `/api/openapi.json`에 함께 문서화** ✅ (reserve·books와 동일 방식)

---

## 0. 한눈에 — 핵심 결론

- **모바일 스택**: Expo(RN) + TypeScript + Zustand + React Query + Expo Router. EAS로 빌드/배포. 모노레포 `apps/chat/`.
- **디자인 라이브러리**: **일반 UI = gluestack-ui v2**(+ nativewind), **채팅 화면 = `react-native-gifted-chat`**. → §3.
- **채팅 모델 = 그룹 우선**: `chat_conversations` / `chat_participants` / `chat_messages` 신규 스키마(§5-B). 1:1은 참여자 2명 대화. 기존 세션 기반 쪽지(`messages`)와는 별개.
- **인증**: OAuth2 `authorization_code`+**PKCE**+`refresh_token`(D-057, PKCE 지원 확인됨).
- **⚠️ 순서**: 백엔드 채팅 API(§5)가 앱의 전제 — **백엔드 먼저/병행**. 착수 = D-137.

---

## 1. 목표와 범위

### MVP (Phase 1) — 그룹 채팅
- 사용자 로그인(Ondol 계정, OAuth2 + PKCE)
- 대화 목록(1:1 + 그룹, 마지막 메시지·안읽음 배지)
- 대화방(메시지 주고받기, 실시간 수신, 읽음 표시, 타이핑)
- 대화 생성: 상대 검색 → 1:1 또는 여러 명 선택 → 그룹 생성(제목)
- 그룹 참여자 관리(초대/나가기, 방장 권한)
- 푸시 알림(새 메시지)

### 비범위(후속)
- 이미지·파일 전송(1차 텍스트, 2차 첨부 — uploads/FileStore D-082 재사용)
- 메시지 수정/삭제, 반응(이모지), 답장
- 공개 채널/디렉터리, 초대 링크
- 음성/영상 통화, E2E 암호화

---

## 2. 기술 스택 (모바일)

| 영역 | 선택 | 이유 |
|---|---|---|
| 런타임/프레임워크 | **Expo (managed) + React Native** | EAS 빌드·OTA·푸시 일괄. 네이티브 모듈 필요 시 config plugin/dev client |
| 언어 | **TypeScript** | 타입 안전, API 응답 타입 공유 |
| 라우팅 | **Expo Router** (파일 기반) | Expo 표준, 딥링크·인증 가드 쉬움 |
| 서버 상태 | **TanStack Query (React Query)** | 대화·메시지 목록 캐싱/페이지네이션/리트라이. **서버 데이터는 Zustand에 넣지 말 것** |
| 클라이언트 상태 | **Zustand** | 세션(토큰)·현재 사용자·소켓 연결 상태·UI 토글 등 |
| 채팅 UI | **react-native-gifted-chat** | 말풍선·입력바·타이핑·이미지 등 채팅 UX 완비 |
| 일반 UI | **gluestack-ui v2 + nativewind** (확정) | 모던·커스터마이즈 자유, 브랜드 테마. §3 |
| 실시간 | **WebSocket**(기본) / SSE·폴링(폴백) | 백엔드 §5-C |
| 저장소 | **expo-secure-store**(토큰) + **AsyncStorage/MMKV**(캐시) | 토큰은 반드시 SecureStore |
| 알림 | **expo-notifications** + EAS 푸시 | 백그라운드 새 메시지 |
| 폼/검증 | react-hook-form + zod | 로그인·검색 |
| 국제화 | i18next (Ondol이 ko/en/ja이므로 정합) | |

> **상태관리 원칙(중요)**: 서버에서 온 데이터(대화·메시지)는 **React Query 캐시**가 소유하고, Zustand는 **클라이언트 전용 상태**(토큰, 현재 열린 방, 소켓 상태, 낙관적 전송 큐)만 갖는다. 둘을 섞으면 동기화 지옥이 된다.

---

## 3. 디자인 라이브러리 — 무엇을 쓸까

채팅 화면과 일반 화면을 **분리**해서 보는 게 핵심이다.

### 3-1. 채팅 화면 → `react-native-gifted-chat` (강력 추천)
말풍선·시간·아바타·입력바·타이핑 인디케이터·이미지 메시지·무한 스크롤을 기본 제공. 채팅 UI를 직접 만들면 몇 주가 사라진다. 렌더링만 담당하고 데이터·전송은 우리가 붙인다. (유지보수는 다소 느리지만 여전히 사실상 표준. 성능 이슈 시 `FlashList` 기반 커스텀으로 후속 교체 가능.)

### 3-2. 일반 UI(로그인·목록·설정) → 아래 중 택1

| 라이브러리 | 장점 | 단점 | 추천 상황 |
|---|---|---|---|
| **gluestack-ui v2** ⭐ 확정 | 모던·커스터마이즈 자유(Tailwind식 `nativewind`), 헤드리스, 다크모드 | 설정 학습곡선, 비교적 신생 | **본 프로젝트 선택** |
| React Native Paper | 성숙·안정, Expo 무설정, Material 3 | 디자인이 Material에 갇힘 | 초고속 MVP 대안 |
| **Tamagui** | 최고 성능(컴파일 최적화) | 설정 복잡, 러닝커브 큼 | 성능 극한 필요 시 |

**확정: gluestack-ui v2 + nativewind.** 초기 설정에 nativewind(Tailwind for RN) 구성이 필요하니 M0에서 처리한다. gifted-chat 말풍선도 nativewind 토큰과 색을 맞춰 일관성 유지.

> 아이콘: `@expo/vector-icons`, 폰트: `expo-font`, 애니메이션: `react-native-reanimated`(gifted-chat도 사용).

---

## 4. 아키텍처

```
┌─────────────── React Native (Expo) 앱 ───────────────┐
│  Expo Router (화면)                                    │
│   ├─ React Query (대화/메시지 캐시·동기화)             │
│   ├─ Zustand (토큰·현재방·소켓상태·전송큐)            │
│   └─ WebSocket 클라이언트 (실시간 수신/타이핑)         │
└───────────────┬───────────────────┬──────────────────┘
     REST(HTTPS) │                   │ WebSocket(WSS)
                 ▼                   ▼
┌──────────────────── Ondol API (Axum) ─────────────────┐
│  OAuth2 (authorization_code + refresh) — 로그인        │
│  [신설] /api/v1/chat/* REST — 대화·메시지 CRUD         │
│  [신설] /api/v1/chat/ws — 실시간 (axum ws, D-070 패턴) │
│  [신설] message:read / message:write 스코프            │
│  기존: users·messages 테이블 재사용/확장               │
└────────────────────────────────────────────────────────┘
```

### 인증 흐름 (OAuth2 authorization_code + PKCE)
1. 앱이 시스템 브라우저(`expo-auth-session`)로 `/api/oauth/authorize?...&code_challenge=...` 오픈
2. 사용자가 Ondol 로그인·동의 → `code` 리다이렉트(딥링크 `ondolchat://auth`)
3. 앱이 `/api/oauth/token`(grant=authorization_code, code_verifier)로 **access_token + refresh_token** 획득
4. access_token은 **SecureStore**에, 만료 시 refresh_token으로 갱신(React Query 인터셉터)

> **백엔드 확인 필요(§9)**: 현재 authorization_code가 **공개 클라이언트(PKCE, 시크릿 없음)** 를 허용하는지. 모바일은 시크릿을 숨길 수 없으므로 PKCE 필수. 미지원이면 백엔드에 PKCE 추가.

### 실시간 전략
- **1차: WebSocket**(`/api/v1/chat/ws`, 토큰 인증). 코드에 axum ws + 인메모리 `tokio::sync::broadcast` 패턴이 이미 있음(스튜디오 outline `book_progress`, D-070) → 이를 채팅 대화 브로드캐스트로 재사용.
- **폴백: 폴링**(`GET /chat/conversations/{id}/messages?before=`로 최신 재조회) — 소켓 미연결/백그라운드 시.
- **다중 인스턴스 확장 = Postgres LISTEN/NOTIFY** (Redis pub/sub 대신 — §5-D 참고). PG는 어차피 필수 의존이고, 실시간을 Redis(선택적 feature, D-104)에 묶으면 Redis가 새 필수 의존이 되어 뼈대 성격(D-026)에 역행하기 때문.

---

## 5. 백엔드 확장 스펙 (Ondol API에 신설) — **앱보다 먼저/병행** · D-137

> **CMS 저장소의 신규 작업.** 착수 결정은 D-137로 기록됨. 구현은 DDD 계층(D-035)·마이그레이션 러너(D-073)·
> 기존 API 규약(응답 `{data,page}`, OAuth 스코프)을 따른다. TDD 대상(도메인 규칙: 참여자 권한·읽음 계산).

### 5-A. 스코프 (OAuth2)
- `message:read` — 대화·메시지·안읽음 조회
- `message:write` — 메시지 전송, 읽음 처리, 대화 생성, 참여자 초대/나가기

### 5-B. 데이터 모델 (그룹 우선, 신규 테이블 — 마이그레이션)

기존 세션 기반 쪽지(`messages`)와 **분리**해 채팅 전용 스키마를 만든다(1:1은 참여자 2명 그룹).

```
chat_conversations
  id BIGSERIAL PK · kind TEXT('direct'|'group') · title TEXT(그룹명, direct는 빈값)
  created_by BIGINT · created_at TIMESTAMPTZ
chat_participants
  conversation_id BIGINT · user_id BIGINT · role TEXT('owner'|'member')
  last_read_message_id BIGINT · joined_at · PK(conversation_id,user_id)   -- 안읽음 = 이 값 이후 메시지 수
  FK ON DELETE CASCADE (대화·회원 삭제 시 정합 — D-005)
chat_messages
  id BIGSERIAL PK · conversation_id BIGINT · sender_id BIGINT
  content TEXT · created_at · INDEX(conversation_id, id DESC)
```
- **1:1 중복 방지**: direct 생성 시 두 user의 기존 direct 대화가 있으면 그걸 반환(신규 생성 안 함).
- **안읽음**: `chat_participants.last_read_message_id` 기준으로 대화별/전체 계산.

### 5-C. REST 엔드포인트 (`/api/v1/chat/*`) — 대화(conversation) 중심

| 메서드/경로 | 스코프 | 설명 |
|---|---|---|
| `GET /chat/conversations` | message:read | 내 대화 목록(참여자 미리보기·마지막 메시지·안읽음 수·시각) |
| `POST /chat/conversations` | message:write | 대화 생성 `{ kind, title?, participant_ids[] }` → direct는 기존 반환(dedupe) |
| `GET /chat/conversations/{id}` | message:read | 대화 상세(제목·참여자·내 role) |
| `GET /chat/conversations/{id}/messages?before=<id>` | message:read | 메시지 목록(커서 페이지네이션) |
| `POST /chat/conversations/{id}/messages` | message:write | 전송 `{ content }` → 생성 메시지 반환 |
| `POST /chat/conversations/{id}/read` | message:write | `{ up_to_message_id }` 까지 읽음 |
| `POST /chat/conversations/{id}/participants` | message:write | 초대 `{ user_ids[] }` (그룹, owner만) |
| `DELETE /chat/conversations/{id}/participants/{userId}` | message:write | 내보내기(owner)/나가기(본인) |
| `GET /chat/unread_count` | message:read | 전체 안읽음 배지 |
| `GET /users/search?q=` | message:read | 상대 찾기(닉네임/아이디, 공개 프로필 D-133 기반) |
| `POST /chat/push_token` | message:write | EAS 푸시 토큰 등록 |

- **응답 규약**: 기존과 동일 `{ "data": …, "page": {…} }`. 시간 UTC ISO8601. 인증 `Authorization: Bearer`.
- **권한**: 참여자만 해당 대화 접근. 초대/내보내기/제목변경은 `owner`. (도메인 규칙 → TDD)
- **차단/신고·스팸**: D-136 판정 파이프라인을 메시지에 연결 가능(선택, `classify_and_record` 재사용).

### 5-D. 실시간 (`/api/v1/chat/ws`)
- WebSocket 업그레이드, access_token 인증 → user_id. 접속 시 내가 속한 대화들을 구독.
- 서버가 **대화 참여자에게** 브로드캐스트. 이벤트(JSON):
  - `{ "type":"message", "data": { id, conversation_id, sender_id, content, created_at } }`
  - `{ "type":"read", "conversation_id": N, "user_id": N, "up_to_message_id": N }`
  - `{ "type":"typing", "conversation_id": N, "user_id": N }`
  - `{ "type":"participant", "conversation_id": N, "action":"joined|left", "user_id": N }`
- 스튜디오 outline WS 루프(D-070) 구조 재사용. 단일 인스턴스는 로컬 `tokio::sync::broadcast`로 충분.

#### 다중 인스턴스 fan-out = `RealtimeBus` 트레이트 (PG 기본 · Redis 선택)

실시간 fan-out을 **PSA 트레이트로 추상화**해 배포별로 갈아끼운다. 기존 `ReservationStore`(D-104,
`reserve.rs::from_config`)와 **동일 패턴**. WS 루프는 트레이트만 의존 → 구현 교체 시 앱 로직 불변.

```rust
pub trait RealtimeBus: Send + Sync {
    fn publish(&self, ev: ChatEvent);                      // 인스턴스 넘어 발행
    fn subscribe(&self) -> broadcast::Receiver<ChatEvent>; // WS 루프가 구독
}
// from_config(config, pool):
//   REDIS_URL 없음            → PgListenNotifyBus   (기본, 새 의존 0)
//   REDIS_URL 있음 + feature   → RedisPubSubBus      (고부하 배포)
//   REDIS_URL 있음 + feature X → 기동 실패(fail-fast, 조용한 강등 금지 — reserve와 동일 정책)
```

**선택 방법 = 기존 `REDIS_URL` 하나 재사용**(새 설정 없음). 예약에 Redis 쓰는 배포는 실시간도 자동 Redis,
Redis 없는 파생 사이트는 자동 PG. `AppState.realtime: Arc<dyn RealtimeBus>`를 `reserve` 옆에 둔다.

**기본 구현 — `PgListenNotifyBus`** (PG LISTEN/NOTIFY):
```
워커/핸들러(A) ──publish()=pg_notify('chat_events', payload)──> PostgreSQL
                                                        │ (LISTEN chat_events)
                          ┌──> 리스너 태스크(A) ──> 로컬 broadcast ──> WS 루프
                          └──> 리스너 태스크(B) ──> 로컬 broadcast ──> WS 루프
```
- 기동 시 **`sqlx::postgres::PgListener` 태스크 하나**가 `LISTEN chat_events` → 받은 JSON을 로컬
  `tokio::sync::broadcast`에 재발신(`book_progress`, D-070 재사용). `publish()`는 로컬 broadcast 즉시 send +
  타 인스턴스용 `pg_notify`. **WS 루프 코드 불변.**
- 왜 PG가 기본인가: `sqlx`에 이미 `PgListener` 있음(**새 의존 0**), PG는 필수 의존. Redis는 선택 feature(`redis`,
  `--no-default-features`로 제거 가능)라 실시간을 여기 묶으면 채팅 쓰는 파생 사이트에서 **Redis가 필수화 → D-026 역행**.

**선택 구현 — `RedisPubSubBus`** (feature `redis`): 초당 수천 건 이상 지속되는 고부하 배포용. 원 처리량·지연은
Redis가 우위이나 채팅(초당 수십~수백)에선 PG로 충분 → **기본은 PG, 필요 시 환경변수로 Redis**가 정답.

**공통 주의 3가지**:
1. **NOTIFY 페이로드 ≤ 8000바이트**(PG 구현) — 채팅 이벤트는 작아 여유. 큰 본문은 envelope(ids)만 보내고 클라가 fetch.
2. **전달 미보장(fire-and-forget)** — 재접속 순간 유실 가능하나 메시지는 `chat_messages`에 영속 →
   **WS 재연결 시 클라 refetch + 폴링 폴백**으로 흡수(무해). 리스너/소켓은 끊기면 재연결.
3. 채널은 단일(`chat_events`), payload의 `conversation_id`로 서버가 대상 참여자만 로컬 전송(팬아웃은 앱 계층).

### 5-E. 푸시 알림
- `POST /chat/push_token`으로 EAS 토큰 등록(사용자·기기별 `chat_push_tokens` 테이블).
- 새 메시지 시 오프라인/미구독 참여자에게 Expo Push 발송 — 메일 큐(D-013/D-027) 유사 워커 패턴.

### 5-F. 문서화 — `/developer/docs` + OpenAPI **(reserve·books와 동일 방식)**
채팅 API 구현과 **같은 커밋에서** 다음을 갱신한다(D-112 때 HTML 문서 누락했던 실수 반복 방지):
- `crates/ondol-core/src/handlers/api/public.rs`의 `openapi` — `message:read`/`message:write` 스코프 + `/chat/*` paths 추가
- `templates/developer/docs.html` — 채팅 엔드포인트 블록 + 목차(그룹 헤딩 "Chat") + i18n `dv.*`(ko/en/ja)
- 즉 프로필 → API 앱 → **API 문서에 채팅이 자동으로 함께 노출**되도록 한다.

---

## 6. 모노레포 & 앱 구조

이 저장소는 **Cargo 워크스페이스(백엔드)** 다. Expo 앱을 최상위 `apps/chat/`에 얹어 모노레포로 둔다.

```
(repo root)
  crates/ondol-core/          # 백엔드 (채팅 API를 여기 추가 — §5)
  sites/                      # 서버 렌더 사이트들
  apps/
    chat/                     # ← Expo 채팅 앱 (신규)
      app/                    # Expo Router
        (auth)/login.tsx
        (tabs)/index.tsx      # 대화 목록(1:1+그룹)
        (tabs)/new.tsx        # 새 대화(검색·다중선택→그룹 생성)
        (tabs)/settings.tsx
        chat/[id].tsx         # 대화방 (GiftedChat)
        chat/[id]/info.tsx    # 그룹 정보·참여자 관리
      src/
        api/                  # REST + zod + React Query 훅
        realtime/socket.ts    # WS → React Query 캐시 갱신
        stores/               # Zustand (session, chatUi)
        ui/                   # gluestack 테마·래퍼
        i18n/
      eas.json · app.json
  .gitignore                  # apps/chat/node_modules 등 제외
```

- **CI 분리**: 기존 Rust CI(GitHub Actions)와 별개로 앱용 잡(lint/typecheck/EAS) 추가. 경로 필터로 트리거 분리.
- **툴체인**: 루트에 Rust, `apps/chat`에 Node. 서로 간섭 없게 `apps/chat`에 독립 `package.json`.
- **타입 공유(선택)**: 백엔드 OpenAPI(§5-F)에서 `openapi-typescript`로 앱 API 타입 생성 → 응답 타입 일치.

### 상태 소유 원칙
- **React Query(서버)**: `useConversations`, `useMessages(id)`(무한스크롤), `useSendMessage`(낙관적), `useUnreadCount`
- **Zustand(클라이언트)**: `useSession`(토큰·유저), `useChatUi`(현재 방·초안·소켓 상태·전송 큐)
- WS 수신 → `queryClient.setQueryData`로 캐시 append(폴링 불필요)

---

## 7. 화면 목록 (MVP)

1. **로그인** — Ondol OAuth(PKCE) 버튼, 최초 진입 가드
2. **대화 목록** — 1:1/그룹 구분, 참여자·마지막 메시지·시각·안읽음 배지, 당겨서 새로고침
3. **새 대화** — 회원 검색 → 1명(1:1) 또는 다중 선택 + 그룹명 입력 → 생성
4. **대화방** — GiftedChat, 실시간 수신, 낙관적 전송, 읽음 표시, 타이핑
5. **그룹 정보** — 제목, 참여자 목록, 초대/나가기(방장 권한)
6. **설정** — 프로필, 알림 on/off, 로그아웃

---

## 8. 개발 순서 (마일스톤)

> 백엔드(§5, D-137)와 앱을 **병행**하되 각 앱 단계는 해당 API가 준비돼야 진행된다. **백엔드 우선.**
> 각 백엔드 마일스톤은 §5-F(문서화)를 **같은 커밋에서** 반영한다.

### M0 — 모노레포 & 준비 (0.5~1주)
- 백엔드(D-137 기록): 스키마 마이그레이션(§5-B) + `message:*` 스코프 + `/api/v1/chat` 라우트 골격
- 앱: `apps/chat`에 `create-expo-app`(TS) + Expo Router + **gluestack-ui v2 + nativewind** + Zustand + React Query + gifted-chat. `eas init`, dev client 빌드, 루트 `.gitignore`·CI 경로 필터

### M1 — 인증 (1주)
- 백엔드: authorization_code + **PKCE** 검증(공개 클라이언트 허용)
- 앱: `expo-auth-session`(PKCE) 로그인 → 토큰 SecureStore → refresh 인터셉터 → 인증 가드

### M2 — 대화 목록 + 생성(그룹) + 조회 (1.5~2주)
- 백엔드: `GET/POST conversations`(direct dedupe·group), `GET conversations/{id}(/messages)`, `unread_count`, `users/search` + **문서화(§5-F)**
- 앱: 대화 목록, 새 대화(검색·다중선택→그룹), 대화방 읽기(GiftedChat + 무한스크롤)

### M3 — 전송 + 읽음 + 참여자 (1~1.5주)
- 백엔드: `POST messages`, `POST read`, `POST/DELETE participants`(권한 규칙 TDD) + 문서화
- 앱: 낙관적 전송·롤백, 읽음 처리, 그룹 정보·초대/나가기

### M4 — 실시간 (1.5주)
- 백엔드: `/api/v1/chat/ws`(대화 참여자 브로드캐스트: message/read/typing/participant)
- 앱: WS 연결·재연결(백그라운드 복귀), 이벤트→캐시 갱신, 폴링 폴백

### M5 — 푸시 알림 (1주)
- 백엔드: `chat_push_tokens` + Expo Push 발송 워커(오프라인 참여자)
- 앱: `expo-notifications` 권한·토큰 등록·수신 탭 딥링크

### M6 — 다듬기 & 배포 (1주)
- 접근성·다크모드·i18n(ko/en/ja), 에러/빈 상태, 오프라인
- EAS 빌드(iOS/Android) → 내부 배포(TestFlight/Internal) → 스토어 제출

**대략 7~9주**(1인 기준, 백엔드 병행). 첨부·메시지 수정/반응은 이후.

---

## 9. EAS 빌드/배포 메모

- `eas.json` 프로필: `development`(dev client), `preview`(내부 배포 apk/ipa), `production`(스토어)
- 딥링크 스킴 `ondolchat://` (OAuth 리다이렉트) — `app.json`의 `scheme`
- 시크릿: `eas secret`으로 OAuth client_id 등 주입(**client_secret은 모바일에 넣지 않음** → PKCE)
- 푸시: `eas credentials`로 APNs/FCM 설정, `expo-notifications`
- OTA: `eas update`로 JS 번들 무선 업데이트(네이티브 변경 없을 때)

---

## 10. 결정 완료 (2026-07-25)

1. ✅ 백엔드 채팅 API를 이 저장소에 구현 — **D-137**
2. ✅ OAuth 공개 클라이언트(PKCE) 지원 — M1에서 검증/보강
3. ✅ 디자인 = **gluestack-ui v2 + nativewind** (+ gifted-chat)
4. ✅ **처음부터 그룹 채팅** — 신규 스키마(§5-B), 1:1은 참여자 2명 대화
5. ✅ **모노레포** — `apps/chat/`

### 남은 확인(구현 착수 시)
- PKCE 실제 동작 여부(코드 확인 → 필요 시 authorize/token에 code_challenge/verifier 처리 추가)
- 다중 인스턴스 확장 시 WS fan-out = **Postgres LISTEN/NOTIFY**(§5-D). Redis 아님(선택 의존 유지, D-026). 단일 서버면 로컬 broadcast로 충분
- 스팸 메시지에 D-136 판정 연결 여부(선택)

---

## 부록 — 근거(현 백엔드 실측, 2026-07-25)

- 쪽지 모델: `crates/ondol-core/src/entities/messages.rs` (sender_id·receiver_id·content·is_read·created_at, **1:1**, API 미노출)
- OAuth 그랜트: `handlers/api/oauth.rs` — client_credentials·**authorization_code**·refresh_token (D-057)
- WebSocket 선례: `handlers/studio/outline.rs` (axum ws + 인메모리 브로드캐스트, D-070, 단일서버+폴링폴백)
- 공개 API 스코프: board·wiki·shop·search·reserve·book (**message 없음**)
- 공개 프로필: `/user/{id}` (D-133) — 상대 찾기 기반 재사용 가능
- Redis(확장용): D-104 (다중 인스턴스 실시간 시 pub/sub)
