# Ondol 채팅 앱 — 기획 & 개발 문서

> 상태: **MVP 백엔드 완료(M0~M4) / 앱 화면 6종 완료(목업) / Phase 2 스펙 확정(§11)** · 작성 2026-07-25 · 최종 갱신 2026-07-28
> 백엔드 착수 결정은 **D-137**, 구현 결정은 **D-169** (`docs/DECISIONS.md`)
> 앱 구현 결정(gluestack·gifted-chat 유보 등)은 **D-170**, 앱 문서는 `apps/chat/README.md`
> **Phase 2 범위와 순서는 §11 (D-171)** — 로그인 폼 · 친구 · 신고/차단 · 첨부 등 · 초대 링크/공개 채널 · 보존 정책.
> **앱↔서버 연결은 화면이 전량 완성된 뒤 마지막에** 한다(§11-0, 사용자 결정)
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

> **둘 다 회원 셀프서비스에서 제외한다 (D-207)**. 동의는 한 사람이 하는데 읽히는 것은
> 두 사람의 대화라, 다른 읽기 스코프와 같은 칸에 둘 수 없다. `/developer/apps`(회원)에는
> 선택지가 없고 `/admin/api/apps`(관리자, 신설 예정)에서만 이 스코프로 앱을 만든다.
> 사용자 위임 토큰 전용인 것은 그대로다 — 앱 토큰에는 "나"가 없어 채팅에 닿을 수 없다.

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

### 5-E. 푸시 알림 — **구현 완료 (D-208)**
- `POST /chat/push_token`으로 EAS 토큰 등록(사용자·기기별 `chat_push_tokens` 테이블).
- 새 메시지 시 오프라인/미구독 참여자에게 Expo Push 발송. 메일 큐가 아니라 **웹훅 전송 큐**
  (`api_webhook_deliveries`)와 같은 골격(`chat_push_deliveries`, 20초 주기) — 수신자
  계산(안읽음·뮤트)은 적재 시점이 아니라 **발송 시점**에 한다(§11-4 참고).
- 앱 쪽 `expo-notifications` 권한·토큰 등록·수신 탭 딥링크는 아직 남아 있다(M9 연결 작업).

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
- 백엔드: `chat_push_tokens` + Expo Push 발송 워커(오프라인 참여자) — **구현 완료 (D-208)**
- 앱: `expo-notifications` 권한·토큰 등록·수신 탭 딥링크 — 잔여(M9 연결 작업)

### M6 — 다듬기 & 배포 (1주)
- 접근성·다크모드·i18n(ko/en/ja), 에러/빈 상태, 오프라인
- EAS 빌드(iOS/Android) → 내부 배포(TestFlight/Internal) → 스토어 제출

**대략 7~9주**(1인 기준, 백엔드 병행).

> M0~M4 는 완료, M5(푸시)·M6(배포)는 남아 있다. **그 뒤의 범위는 §11(Phase 2, D-171)** 로 이어지고
> 마일스톤도 §11-7 에서 M7~M10 으로 다시 짠다 — 첨부·메시지 삭제는 "이후"가 아니라 그 안에 들어왔다.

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
- 스팸 메시지에 D-136 판정 연결 여부(선택) → **§11-4 에서 연결 확정**

---

## 11. Phase 2 기능 스펙 (2026-07-28 확정 · D-171)

> MVP(§1)로는 **실제로 쓸 수 있는 메신저가 되지 않는다**는 판단에서 나온 2차 범위다.
> 아래는 전부 착수 확정 항목이며, 각 절이 스키마·API·도메인 규칙·화면까지 정의한다.
> 백엔드 구현은 §5 와 같은 규약을 따른다(DDD 계층 D-035, 마이그레이션 러너 D-073, `{data,page}` 응답,
> 문서화 §5-F 를 **같은 커밋에서**). 도메인 규칙은 전부 TDD 대상이다(D-103).

### 11-0. 진행 순서 — 화면 전량 완성 후 연결 (사용자 결정)

```
① 앱 화면(목업)   ─ 아래 전 기능의 화면을 목업 위에서 완성
② 백엔드 구현     ─ ①과 병행 가능 (스키마·API·워커)
③ 앱↔서버 연결    ─ 화면이 전부 선 뒤에 일괄 (PKCE/로그인·httpClient·WS·푸시)
④ EAS 배포
```

**왜 이 순서인가**: 화면이 무엇을 필요로 하는지 먼저 드러나야 API 를 붙이는 일이 단순해진다(D-170).
**이 순서의 위험은 목업 드리프트다** — 규칙이 늘수록 목업이 서버와 다른 답을 낼 여지가 커지고,
그때는 화면이 "서버에 없는 동작"에 기대게 된다. 네 겹으로 막는다:

1. **스키마·API 를 화면보다 먼저 문서로 확정**한다 — 이 §11 이 그 확정본이다. 목업은 이 문서를 구현한다.
2. 화면은 `src/api/types.ts`(서버 DTO) **외의 타입을 만들지 않는다**. 목업 전용 필드 금지.
3. 목업도 **도메인 규칙을 같은 이름의 함수로** 구현한다(`src/data/rules.ts`) — 서버 `domain/chat.rs` 와
   함수명·판정을 1:1 로 맞춰, 연결 시 대조가 눈으로 끝나게.
4. CI `chat-app` 잡(`tsc --noEmit`) 유지 — 계약이 어긋나면 컴파일이 깨진다.

### 11-1. 로그인 — 1st-party 자격증명 엔드포인트

**결정: 앱 안에서 아이디/비밀번호를 직접 받는다.** 단 OAuth2 ROPC(`grant_type=password`)는 쓰지 않는다 —
OAuth 2.1 에서 폐기된 그랜트를 뼈대에 새로 심으면 파생 사이트가 전부 물려받는다. 대신 **1st-party 전용
로그인 엔드포인트**를 따로 둔다.

**왜 브라우저 왕복(RFC 8252)이 아닌가**: 브라우저 왕복의 핵심 이점은 *서드파티 앱에 비밀번호를 주지 않는 것*인데,
이 앱은 인증 서버와 **같은 조직이 만든 1st-party** 다 — 앱이 이미 신뢰 경계 안에 있어 그 이점이 성립하지 않는다.
남는 것은 왕복 UX 비용뿐이다.

**단, 소셜 로그인(D-087)은 계속 브라우저 왕복이다.** 카카오/네이버/구글은 우리가 비밀번호를 만질 수 없다.
→ 로그인 화면은 **자체 계정 = 앱 내 폼 / 소셜 = 시스템 브라우저** 하이브리드가 된다.

#### 스키마
```sql
ALTER TABLE api_clients ADD COLUMN first_party BOOLEAN NOT NULL DEFAULT FALSE;
```
`client_type`(confidential|public)에 값을 더하지 않는다 — 그건 **시크릿 보유 여부**의 축이고,
`first_party` 는 **신뢰 여부**의 축이라 서로 직교한다. 채팅 앱은 `client_type='public'`(PKCE 가능) +
`first_party=true` 다. 관리자 화면에서만 켤 수 있고, 기본값 FALSE 라 기존 클라이언트는 영향 없다.

#### API
| 메서드/경로 | 설명 |
|---|---|
| `POST /api/v1/auth/login` | `{ client_id, login_id, password, captcha? }` → 토큰 |
| (갱신) `POST /api/oauth/token` | `grant_type=refresh_token` **기존 것 재사용** — 새 경로를 만들지 않는다 |

> **캡차 계약 보완 (2026-07-29, M7 구현 중 발견 · D-184)**: 처음에는 `captcha_token?` 하나만 적었는데,
> 그것만으로는 **앱이 무엇을 보고 답하는지**를 줄 수 없다 — 화면에 입력칸만 생긴다.
> 웹은 문제와 정답을 세션에 두지만(`security::captcha::CAPTCHA_KEY`) **앱에는 세션이 없다**.
> → `403 captcha_required` 응답에 **챌린지를 함께 싣고**, 재시도는 그 `id` 와 답을 보낸다:
>
> ```jsonc
> // 403 captcha_required 응답 본문
> { "error": { "code": "captcha_required", "message": "..." },
>   "challenge": { "id": "...", "kind": "arithmetic|image|turnstile",
>                  "question": "3 + 4", "image_url": null, "site_key": null } }
> // 재시도 요청
> { "client_id": "...", "login_id": "...", "password": "...",
>   "captcha": { "id": "...", "answer": "7" } }
> ```
>
> `kind` 3종은 기존 프로바이더 선택제(D-091)와 같고, `CaptchaChallenge` 는 서버 `CaptchaView` 의
> 거울이다(`apps/chat/src/api/types.ts`). 챌린지는 **1회용**이며 틀리면 새 문제를 발급한다 —
> 같은 문제를 다시 주면 사용자가 답을 고쳤는지 화면이 알 수 없다.

- 성공 `200`: `{ access_token, refresh_token, token_type:"Bearer", expires_in, scopes, user:{id,name,avatar} }`
  발급 토큰은 `api_tokens.user_id` 가 채워진 **사용자 위임 토큰**(채팅이 요구하는 그것, D-169)이고
  스코프는 해당 클라이언트의 승인 스코프로 제한된다.
- 실패: `401 invalid_credentials` — **아이디 오류와 비밀번호 오류를 구분하지 않는다**(계정 존재 여부 유출).
  `403 captcha_required` · `429 too_many_attempts` · `403 dormant_account`(`users.is_dormant`) ·
  `403 client_not_first_party`(플래그 없는 클라이언트가 호출).

#### 도메인 규칙 (TDD)
- 비밀번호 검증은 **블로킹 풀 경유**(D-062) — 로그인 스파이크가 런타임을 막지 않는다.
- 실패 카운트는 **IP · login_id 두 축**으로 센다(한 축만 세면 분산 IP 나 아이디 스프레이 중 하나가 샌다).
  임계 초과 → 캡차 요구(D-091 프로바이더 선택제 그대로), 더 초과 → 잠금 창.
- 성공 시 마지막 로그인 IP 기록(D-028) — 웹 로그인과 **같은 경로를 탄다**(두 경로가 갈리면 감사 기록이 반쪽).
- ~~휴면(`is_dormant`) 계정은 토큰을 발급하지 않고 해제 안내 코드를 준다.~~
  → **번복 (D-194 구현)**: 서버는 이미 **휴면이면 로그인이 성립하고 그 자리에서 복원**한다
  (`domain::member::evaluate_login`). 앱만 거부하면 정책이 웹과 둘로 갈리므로(D-175 의 교훈)
  서버 정책을 따랐다. `dormant_account` 코드는 앱 계약에 남긴다 — 파생 사이트가 정책을 바꿀 수
  있는 지점이고, 서버가 보내면 앱이 문구를 갖고 있어야 한다.
- 탈퇴 유예(D-023) 계정은 토큰을 발급하지 않고 영구 삭제 예정일과 함께 `withdrawal_pending` 을 준다.

#### 소셜 로그인 — **Apple 로그인은 선택이 아니라 심사 통과 조건이다**

App Store 심사 가이드라인 **4.8(Login Services)**: 앱이 서드파티/소셜 로그인을 제공하면 **동등한
프라이버시 보호 로그인 수단을 함께 제공해야 한다.** 우리는 카카오·네이버·구글을 넣으므로 이 조항에
걸리고, 실무상 그 요건을 확실히 만족시키는 것은 **Sign in with Apple** 이다. 넣지 않으면 **리젝된다.**

> 자체 계정(아이디/비밀번호)만 있는 앱이라면 4.8은 적용되지 않는다 — 걸리는 원인은 소셜 3종이다.
> 소셜을 빼는 선택지도 이론상 있지만, 가입 이탈을 감수할 이유가 없으므로 Apple 을 넣는 쪽으로 간다.

**함께 걸리는 조항 — 5.1.1(v) 계정 삭제**: 계정을 만들 수 있는 앱은 **앱 안에서 계정 삭제**를 제공해야
한다. 현재 탈퇴(D-023 유예 포함)는 **웹에만 있다** → 설정에 탈퇴 화면이 필요하다(§11-4 에 항목 추가).
이것도 없으면 리젝 사유다.

##### 두 개의 경로가 필요하다
| 환경 | 방식 |
|---|---|
| **iOS 앱** | `expo-apple-authentication` 네이티브 시트 → `identityToken`(JWT)을 서버에 제출 |
| **웹·Android** | Apple 의 OIDC 브라우저 왕복(`appleid.apple.com/auth/authorize`) |

##### 백엔드 — 기존 `OauthProvider` 트레이트로는 안 덮인다
현재 트레이트는 `authorize URL → token URL → userinfo URL` 3단 패턴을 전제하는데(카카오·네이버·구글),
Apple 은 셋 다 어긋난다:

1. **`client_secret` 이 정적 문자열이 아니다** — 개인키(.p8)로 서명한 **ES256 JWT** 를 매 요청 만들어야
   하고 최대 6개월 만료다. `.env` 에 넣는 값은 `APPLE_TEAM_ID`·`APPLE_KEY_ID`·`APPLE_CLIENT_ID`·
   `APPLE_PRIVATE_KEY`(P8) 네 개이고, 시크릿은 **런타임에 생성**한다.
2. **userinfo 엔드포인트가 없다** — 사용자 정보는 `id_token` 클레임에서 뽑는다.
3. **`response_mode=form_post`** — scope(name·email)를 요청하면 콜백이 GET 이 아니라 **POST** 로 온다.
   기존 콜백 라우트가 GET 전용이면 그대로 깨진다.

→ 트레이트에 **선택 훅**(동적 시크릿 생성 / id_token 클레임 파싱 / 콜백 메서드)을 더하거나, Apple 만
별도 핸들러로 둔다. **별도 핸들러를 권한다** — 하나뿐인 예외를 위해 공용 트레이트를 넓히면 나머지 셋이
쓰지 않는 구멍이 트레이트에 남는다(D-161: 공개 표면은 계약이다).

**앱 전용 엔드포인트**: `POST /api/v1/auth/social/apple { identity_token, nonce, full_name? }`
- 검증: Apple JWKS(`https://appleid.apple.com/auth/keys`, 캐시)로 **서명 검증** → `iss=https://appleid.apple.com`
  · `aud=` 우리 client_id · `exp` 미경과 · `nonce` 일치. **토큰을 디코드만 하고 믿으면 누구나 남의 계정으로
  로그인한다** — 서명 검증이 이 기능의 전부다.
- 연결: `user_identities(provider='apple', provider_uid=<sub>)` — 기존 테이블 그대로. 신규면 회원 생성 +
  link-on-login(D-088).

##### 반드시 지켜야 할 함정 3가지
1. **이름·이메일은 최초 1회만 온다.** 두 번째 로그인부터는 `sub` 만 온다 — 최초 응답에서 저장하지 않으면
   **영영 못 받는다**(사용자가 iOS 설정에서 앱 연결을 지우고 다시 로그인해야 복구된다). 최초 응답 처리 실패를
   조용히 넘기면 안 되는 이유다(D-101 계열 — 삼켜지는 실패 금지).
2. **Private Relay 이메일**(`@privaterelay.appleid.com`): 사용자가 "이메일 가리기"를 고르면 릴레이 주소가 온다.
   메일은 갈 수 있지만 **발신 도메인을 Apple 에 등록**(Email Sources)해야 전달된다. 그리고 이 주소로는
   **이메일 기준 계정 병합이 성립하지 않는다** — 계정 매칭은 반드시 `sub` 기준으로 한다
   (기존 정책과 같다: `user_identities.email` 은 표시용이지 매칭용이 아니다, D-087).
   `users.email` UNIQUE(0020) 와 충돌하지 않도록 릴레이 주소도 정상 이메일로 취급해 저장한다.
3. **네이티브 모듈이다.** `expo-apple-authentication` 은 **Expo Go 에서 돌지 않고 dev build 가 필요하다** —
   D-170 이 네이티브 모듈을 피한 이유(즉시 확인 가능한 화면)가 여기서 처음 무너진다.
   → **M7(화면)에서는 Apple 버튼의 자리와 눌렀을 때의 흐름만 목업으로 두고, 실제 연동은 M9(연결) +
   dev build 부터** 한다. iOS 외 플랫폼에서는 버튼을 감춘다(`Platform.OS === 'ios'`).

##### 권장(필수 아님)
Apple **Server-to-Server Notifications**(계정 삭제·연결 해제 통지) 수신 엔드포인트 — 사용자가 Apple 쪽에서
연결을 끊었는데 우리 DB 에 identity 가 남아 있는 상태를 정리한다.

#### 앱 화면 — **구현 완료** (M7 묶음 1)
`(auth)/login.tsx` 를 폼으로 교체 — react-hook-form + zod, 아이디/비밀번호, 오류 문구 i18n,
자동 로그인 토글, 하단에 회원가입·비밀번호 찾기 링크(웹으로 이동).
소셜 버튼은 **Apple(iOS 최상단) · 카카오 · 네이버 · 구글** — Apple 은 자체 디자인 가이드(버튼 모양·문구·
색상 규정)를 따라야 하므로 `expo-apple-authentication` 이 제공하는 네이티브 버튼을 쓴다(임의 스타일 리젝 사유).

구현하며 정해진 것 (D-184):
- **오류는 필드 옆이 아니라 폼 위 배너**로 — 아이디/비밀번호를 구분하지 않는다는 규칙이 배치로도 지켜져야 한다
- **캡차는 요구받은 뒤에만** 나타나고(정상 사용자에게 미리 비용을 물리지 않는다), **문제와 함께** 그린다
- `withdrawal_pending` 은 배너가 아니라 **전용 화면**(영구 삭제 예정일 + 복구/유지 선택)
- 오류 코드 → 문구 키 매핑은 앱의 `Record<AuthErrorCode, MessageKey>` — 코드가 늘면 **컴파일이 깨진다**
- 웹 링크 도메인·클라이언트 id 는 `.env`(`EXPO_PUBLIC_*`) — 소스에 박지 않는다
- **화면에 개발 상태 문구를 두지 않는다** — Apple 이 dev build 를 요구한다는 사실은 이 문서에 적고 화면에는 적지 않는다

### 11-2. 친구 — 승인제(요청 → 수락)

> ⚠️ **§13(D-219)에서 위치와 문구가 바뀐다** — 승인제 **구조는 그대로**지만, 친구는 입구가 아니라
> **방에서 만난 뒤의 결과물**이 되고(참여자 목록에서 바로 추가), 화면에서 "친구"라는 명사를
> 쓰지 않는다(동사 카피로 우회). 아래 스팸 방지 근거는 여전히 유효하다.

**결정: 요청 후 상대가 수락해야 친구가 된다(페북식).** 즉시 추가(카톡식)는 전화번호부처럼 *이미 아는 사이*라는
외부 근거가 있을 때 성립하는 모델인데, 여기엔 그 근거가 없다 — 아이디 검색만으로 일방적 연결이 되면
**스팸의 입구가 그대로 열린다**. 승인제는 그 입구에 사람을 세운다.

#### 스키마
```sql
CREATE TABLE chat_friends (
    id BIGSERIAL PRIMARY KEY,
    requester_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    addressee_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    status TEXT NOT NULL CHECK (status IN ('pending','accepted','rejected')),
    -- 'min:max' — direct_key(D-169)와 같은 방식의 DB 방어선.
    -- 두 사람이 동시에 서로에게 요청해도 관계는 하나만 성립한다.
    pair_key TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    responded_at TIMESTAMPTZ
);
CREATE INDEX idx_chat_friends_req ON chat_friends(requester_id, status);
CREATE INDEX idx_chat_friends_adr ON chat_friends(addressee_id, status);
```
**행은 하나다**(양방향 2행 미러링 아님). 미러링은 읽기가 인덱스 한 방이라 빠르지만 두 행이 갈라질 수
있고, 갈라지면 어느 쪽이 진실인지 코드가 답하지 못한다. 방향은 `requester_id` 가 갖는다 —
"내가 보낸 요청"과 "받은 요청"을 화면이 구분해야 하므로 방향 정보는 버릴 수 없다.

#### API
| 메서드/경로 | 설명 |
|---|---|
| `GET /chat/friends?status=accepted\|incoming\|outgoing` | 목록 |
| `POST /chat/friends` | `{ user_id }` 요청 — 멱등 |
| `POST /chat/friends/{userId}/accept` | 수락 |
| `POST /chat/friends/{userId}/reject` | 거절 |
| `DELETE /chat/friends/{userId}` | 끊기(수락 상태 해제) |
| `GET /chat/friends/pending_count` | 배지 |

#### 도메인 규칙 (TDD)
- 자기 자신에게 요청 금지.
- **교차 요청은 즉시 성립**: A→B 가 pending 인데 B→A 가 오면 새 행을 만들지 않고 그 행을 `accepted` 로.
  (안 그러면 서로 요청해 놓고 둘 다 상대의 수락을 기다린다.)
- 이미 `accepted` 면 재요청은 성공 응답 + 무변경(멱등).
- **차단 관계면 요청 거부** — 차단이 친구보다 세다(§11-3).
- 거절은 행을 `rejected` 로 **남긴다**(지우면 즉시 재요청이 가능해 거절이 무의미해진다).
  재요청은 `responded_at + 7일` 이후. 단 **거절한 쪽이 먼저 요청하면 즉시 성립**한다(마음이 바뀐 경우).
- 친구 수 상한 2000 — 무제한이면 목록 화면과 스팸 방어가 동시에 무너진다.
- 끊기는 양쪽 즉시 해제하되 **기존 direct 대화는 지우지 않는다**(대화 기록은 관계와 별개다).

#### 정책 설정
`site_settings`: `chat_direct_requires_friend`(기본 **false**). true 면 친구가 아닌 상대와 direct 대화를
열 수 없다. 뼈대이므로 하드코딩하지 않고 설정으로 둔다(D-026).

#### 앱 화면
탭 구성을 **친구 / 대화 / 설정** 으로 재편(현재 대화/새 대화/설정). "새 대화"는 대화 탭 우상단 버튼으로.
- 친구 목록 — 검색·프로필·탭하면 direct 대화로
- 요청함 — 받은 요청(수락/거절) · 보낸 요청(취소), 받은 요청 수 배지
- 친구 추가 — 아이디/닉네임 검색 → 요청

### 11-3. 신고 · 차단

신고와 차단은 **짝으로 간다**. 신고만 있으면 처리될 때까지 계속 당하고, 차단만 있으면 가해자가
다음 사람에게 간다.

#### 스키마
```sql
CREATE TABLE chat_reports (
    id BIGSERIAL PRIMARY KEY,
    reporter_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    reported_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    conversation_id BIGINT REFERENCES chat_conversations(id) ON DELETE SET NULL,
    message_id BIGINT,                  -- FK 없음: 원본이 지워져도 신고는 남아야 한다
    reason TEXT NOT NULL CHECK (reason IN ('spam','abuse','sexual','illegal','other')),
    detail TEXT NOT NULL DEFAULT '',
    -- 신고 시점의 메시지 사본(대상 ± 앞뒤 5건). 이것이 이 테이블의 핵심이다.
    snapshot JSONB NOT NULL,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','actioned','dismissed')),
    handled_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    handled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (reporter_id, message_id)    -- 같은 메시지 중복 신고 방지
);
CREATE TABLE chat_blocks (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    blocked_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, blocked_id)
);
```

**기존 `reports` 테이블을 쓰지 않는 이유**: 그 테이블은 `post_id`/`comment_id` 전용이라 대상을 표현할 수 없고,
컬럼을 더 붙이면 게시판 신고와 채팅 신고가 한 테이블에서 섞여 어느 쪽 규칙도 명확하지 않게 된다.

**왜 스냅샷인가**: 신고 직후 가해자가 메시지를 지우면(§11-4 2-2 로 삭제가 가능해진다) **증거가 사라진다.**
신고 시점에 본문을 박제해 두면 원본이 지워져도 판단할 수 있고, 동시에 관리자가 **대화 전체를 열람하지
않아도 된다** — 사적 대화의 열람 범위를 신고된 구간으로 좁히는 것이 프라이버시 경계다.
`message_id` 에 FK 를 걸지 않는 것도 같은 이유다(원본 삭제가 신고를 지우면 안 된다).

#### 차단의 효과 (도메인 규칙)
| 상황 | 동작 |
|---|---|
| 차단 상대와 direct 생성 | 거부 `409 blocked` |
| 차단 상대의 메시지 | 내 화면에서 숨김(그룹은 "차단한 사용자의 메시지" 접힘, 펼치기 가능) |
| 차단 상대의 친구 요청 | 거부, 기존 친구 관계는 해제 |
| 차단 상대가 나를 그룹에 초대 | 거부 |
| 이미 같은 그룹에 있음 | **나를 내보내지 않는다** — 그룹 소속은 방장의 몫이고, 나는 메시지만 안 보면 된다 |
| 차단 사실의 통지 | **알리지 않는다** — 알리면 우회 계정을 만드는 신호가 된다 |

#### API
`POST /chat/reports` · `GET /chat/blocks` · `POST /chat/blocks {user_id}` · `DELETE /chat/blocks/{userId}`
관리자: `/admin/chat/reports` 목록·상세(스냅샷 뷰)·처리. 처리 결과는 `admin_audit_log` 와
조정 아카이브(D-136 라벨 보존)에 함께 남긴다 — ML 학습 라벨이 여기서 나온다.

#### 앱 화면
말풍선 롱프레스 → 신고/차단, 사유 선택 시트. 설정에 차단 목록(해제 가능).

### 11-4. Tier 2 — 대화 기능 완성 (전량 착수)

| # | 기능 | 스펙 |
|---|---|---|
| 2-1 | **첨부(이미지·파일)** | `chat_attachments(id, message_id, path, mime, size, width, height, thumb_path)`. 업로드는 **2단계**(`POST /chat/conversations/{id}/attachments` → 반환 id 로 메시지 전송) — 전송 실패 재시도 시 파일을 다시 올리지 않는다. FileStore(D-082)·클라 축소(D-099)·고아 정리(file_jobs, D-065) 재사용. `chat_messages.content` CHECK 을 `length BETWEEN 0 AND 4000` 으로 완화하고 "본문·첨부 둘 다 빈 메시지 금지"는 도메인 규칙으로 |
| 2-2 | **메시지 삭제** | 소프트 삭제(`deleted_at`,`deleted_by`) → "삭제된 메시지입니다". 본인 or 그룹 방장. **신고 스냅샷은 영향받지 않는다**(§11-3). WS `message_deleted` 이벤트 추가 |
| 2-3 | **그룹 제목·아바타 변경** | `PATCH /chat/conversations/{id} {title?, avatar?}` — owner 만. **현재 API 공백**(생성 시에만 title 지정 가능). WS `conversation_updated` |
| 2-4 | **전송 레이트리밋** | 대화당·사용자당 창(기본 10초 20건 / 1분 60건), 초과 `429 rate_limited`. `security/rules.rs` 재사용. 대화 생성·초대·친구 요청·신고에도 각각의 창 |
| 2-5 | **스팸 자동 판정** | `send_message` 에 `classify_and_record`(D-136) 연결. **기본은 라벨만 적재**하고 차단하지 않는다(Phase 0 = 라벨 보존). 임계 초과 시 신고 큐에 자동 등재 |
| 2-6 | **대화별 알림 끄기·고정·숨김** | `chat_participants` 에 `muted_until`,`pinned_at`,`hidden_at`. `PATCH /chat/conversations/{id}/settings`. **푸시 워커가 mute 를 존중**해야 의미가 있다. 숨김은 나가는 것과 다르다 — 새 메시지가 오면 목록에 복귀 |
| 2-7 | **메시지 검색** | `GET /chat/search?q=&conversation_id=`. pg_trgm GIN(D-083)과 같은 방식. **내가 참여한 대화만**, 열람 범위는 2-11 정책을 따른다 |
| 2-8 | **오프라인 전송 큐** | 앱이 실패 메시지를 보관·재시도. 서버는 **멱등키 필수** — `chat_messages.client_message_id UUID` + `UNIQUE(conversation_id, client_message_id)`, 재시도는 기존 메시지를 그대로 반환(D-148 선점) |
| 2-9 | **아바타 표시** | `users.avatar` 가 이미 있다 — 참여자·메시지 DTO 에 필드 추가와 화면 반영만 |
| 2-10 | **푸시 딥링크** | 알림 payload 에 `conversation_id` → 탭하면 해당 대화방. `ondolchat://chat/{id}` |
| 2-12 | **앱 내 계정 삭제(탈퇴)** | App Store 5.1.1(v) **필수**. 웹 탈퇴와 **정확히 같은 동작**(`WithdrawService` 재사용 — 정책을 둘로 나누지 않는다). 상세와 두 건의 선결 과제는 아래 §11-4-A |
| 2-11 | **과거 메시지 열람 범위** | `chat_conversations.history_visibility('all'\|'since_join')`. 지금은 초대된 사람이 **가입 전 대화 전부를 본다** — 사적 그룹은 그게 자연스럽지만 공개 채널(§11-5)에선 곤란하다. 기본: direct·group = `all`, channel = `since_join`. 판정은 `chat_participants.joined_at` 기준 |

#### 11-4-A. 계정 삭제 — 현재 동작과 두 건의 선결 과제

**현재 웹 탈퇴는 소프트 삭제다**(`user/profile.rs` → `WithdrawService`, D-023):

| 설정 | 동작 |
|---|---|
| `withdraw_grace_days > 0` (기본 7) | **소프트 삭제** — `deleted_at` 표시, 유예 경과 후 유지보수 워커가 **글·댓글까지 영구 삭제** |
| `withdraw_grace_days = 0` | **즉시 하드 삭제** |

앱도 **같은 서비스를 쓴다** — 웹은 유예, 앱은 즉시처럼 갈라지면 어느 쪽이 회사의 정책인지 아무도
답하지 못하게 된다. 다만 그대로 옮기면 걸리는 것이 둘 있다.

**선결 1 — 소셜 전용 회원은 지금 탈퇴할 수 없다 (심사 차단 결함)**
`WithdrawService::withdraw()` 는 **비밀번호 검증을 요구**하는데, 소셜 가입 회원은 가입 시
**무작위 UUID 비밀번호**가 들어간다(`social.rs`, "로컬 로그인 불가"). 즉 Apple·카카오로 가입한 사람은
자기 비밀번호를 **알 수 없어 탈퇴 자체가 막혀 있다**. Apple 로그인을 넣는 순간 이 경로의 사용자가
생기고, 5.1.1(v)는 바로 그 사용자에게 삭제 수단을 요구한다.
→ 재인증 수단을 **비밀번호 or 소셜 재인증 or 최근 로그인 확인** 중 하나로 일반화한다.
(웹에도 같은 결함이 있다 — 앱만 고치면 정책이 또 갈라진다.)

**선결 2 — 유예 중 로그인의 자동 철회를 앱에서는 명시적으로 묻는다**
지금은 유예 중 로그인하면 탈퇴가 **조용히 철회**된다(`evaluate_login`). 사용자가 "삭제"를 눌렀는데
로그인 한 번으로 계정이 되살아나는 동작은 심사에서 "삭제가 아니라 비활성화"로 읽힐 여지가 있고,
사용자 의도로 봐도 **로그인이 곧 복구 동의는 아니다**.
→ 앱은 자동 철회 대신 "삭제 예약된 계정입니다. 복구할까요?"를 묻고, 화면에 **영구 삭제 예정일**을 적는다.

**API**: `DELETE /api/v1/auth/account` — 재인증 증빙 필요, 성공 시 토큰 전량 폐기(`api_tokens.revoked`).

### 11-5. 초대 링크 · 공개 채널  ✅ 서버 구현 완료 (D-201, 2026-07-31)

> **구현과 달라진 점 두 가지.**
> ① 폐기 경로가 `DELETE /chat/invites/{code}` 가 아니라
> **`DELETE /chat/conversations/{id}/invites/{code}`** 다 — 코드만으로 지우면 남의 대화 링크를
> 코드 추측으로 없앨 수 있다. 앱 `inviteClient.revoke()` 도 대화 id 를 함께 받도록 고쳤다.
> ② 수락 경로가 `POST /chat/invites/{code}/accept` 인 것은 계획 그대로이고, 목록 조회
> `GET /chat/conversations/{id}/invites` 가 추가됐다(방장 관리 화면이 필요로 한다).
>
> **미룬 것**: 공개 채널 생성 권한의 회원 레벨 제한(설정). ROADMAP M8 에 항목으로 있다.

**초대 링크**란: 방장이 링크를 만들어 앱 밖(문자·메일·다른 메신저)으로 뿌리면, 받은 사람이 그 링크를 열어
스스로 대화에 들어오는 방식이다. 지금은 방장이 회원을 **검색해 초대**해야만 해서, 상대의 아이디를 모르면
모을 방법이 없다.

**공개 채널**이란: 목록에서 검색해 누구나 들어올 수 있는 대화다(디스코드 서버·텔레그램 공개 채널).
초대라는 행위 자체가 없고, 공지형(방장만 쓰기)으로 두면 **방송 채널**이 된다.

#### 스키마
```sql
ALTER TABLE chat_conversations
  DROP CONSTRAINT chat_conversations_kind_check,
  ADD CONSTRAINT chat_conversations_kind_check CHECK (kind IN ('direct','group','channel'));
ALTER TABLE chat_conversations
  ADD COLUMN visibility TEXT NOT NULL DEFAULT 'private' CHECK (visibility IN ('private','public')),
  ADD COLUMN slug TEXT UNIQUE,          -- 공개 채널 주소
  ADD COLUMN read_only BOOLEAN NOT NULL DEFAULT FALSE,   -- 공지형: 방장만 쓰기
  ADD COLUMN history_visibility TEXT NOT NULL DEFAULT 'all'
      CHECK (history_visibility IN ('all','since_join'));

CREATE TABLE chat_invites (
    id BIGSERIAL PRIMARY KEY,
    conversation_id BIGINT NOT NULL REFERENCES chat_conversations(id) ON DELETE CASCADE,
    code TEXT NOT NULL UNIQUE,          -- CSPRNG 22자 (base64url 128bit)
    created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    expires_at TIMESTAMPTZ NOT NULL,    -- NULL 불가 — 무기한 링크는 만들지 않는다
    max_uses INT,                       -- NULL = 무제한
    used_count INT NOT NULL DEFAULT 0,
    revoked_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE chat_invite_uses (
    invite_id BIGINT NOT NULL REFERENCES chat_invites(id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    used_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (invite_id, user_id)
);
```

#### API
`POST /chat/conversations/{id}/invites` (owner) → `{code, url, expires_at}` ·
`GET /chat/invites/{code}` (미리보기: 대화명·인원수, **로그인 없이도 조회 가능하되 내용은 안 준다**) ·
`POST /chat/invites/{code}/accept` · `DELETE /chat/invites/{code}` (폐기) ·
`GET /chat/channels?q=` (공개 채널 디렉터리) · `POST /chat/conversations/{id}/join` (공개 채널 참여)

#### 도메인 규칙 (TDD)
- **만료는 필수**다(`expires_at NOT NULL`, 기본 7일). 무기한 링크는 유출 시 회수 수단이 링크 폐기밖에 없다.
- 사용 횟수 상한·폐기·`chat_invite_uses` 기록 — 누가 언제 어느 링크로 들어왔는지 남는다.
- 차단한 사람은 링크로도 못 들어온다(§11-3 우선).
- `read_only` 채널에서 멤버의 전송은 `403 read_only_conversation`.
- 공개 채널은 **참여자 상한 100(D-169)을 적용하지 않는다** — 대신 초대·참여 레이트리밋과 방장 승인 옵션.
- 공개 채널 생성 권한은 회원 레벨(D-019)로 제한 가능 — 설정.

#### 앱 화면
채널 찾기(디렉터리 검색·참여) · 대화 정보에 "초대 링크" 절(생성·복사·폐기) ·
딥링크 `ondolchat://invite/{code}` 로 앱이 열리면 미리보기 → 참여.

### 11-6. 메시지 보존 정책 (retention)

**왜 필요한가**: (1) 대화는 무한히 쌓이는데 지우는 사람이 없다, (2) 개인정보는 목적 달성 후 지우는 것이
원칙이고, (3) 사고가 났을 때 **없는 데이터는 유출되지 않는다**.

#### 정책 축 2개 (D-227: 대화별 축은 없앴다 — 아래 참고)
| 축 | 위치 | 기본값 |
|---|---|---|
| 보존 기간 | `site_settings.chat_retention_days` | `0` = 무제한(뼈대 기본은 아무것도 지우지 않는다) |
| 삭제 방식 | `site_settings.chat_retention_mode` | `hard`(행 삭제) \| `anonymize`(본문만 비우고 시각·발신자 유지) |

**대화별(방장) 축은 만들지 않는다(D-227)** — 운영자가 정한 전역 값 하나만 관리자가
`/admin/settings`에서 정한다. 애초 계획엔 방장이 자기 방만 더 짧게 설정할 수 있는 축이
있었지만, 이 뼈대 규모에 비해 과한 설계로 판단해 접었다. 전역 정책 하나로도 위 "왜
필요한가" 세 목적은 충분히 달성된다.

#### 워커 (`chat_retention`, 일 1회)
- 대상: `created_at < now() - interval` 인 메시지를 **배치 상한**(예: 10,000건/틱)으로 나눠 삭제.
- 첨부는 행만 지우고 물리 파일은 `file_jobs` 큐로(D-065) — 워커 안에서 파일 IO 를 하면 한 건이 막을 때
  전체가 밀린다.
- 다중 인스턴스 대비 **advisory lock**(D-154), 패닉 격리·데드레터·밀린 틱 처리(D-150) — 기존 워커 규약 그대로.
- **신고 스냅샷은 보존 기간의 예외다**: 원본이 지워져도 `chat_reports.snapshot` 은 남는다(증거).
  다만 영구는 아니다 — `chat_report_retention_days`(기본 365) 뒤 신고 자체를 정리한다.
- 읽음 커서(`last_read_message_id`)가 삭제된 메시지를 가리켜도 **무해하다** — 커서는 정수 비교라 대상 행의
  존재를 요구하지 않는다(D-169 의 단조·상한 규칙 그대로 성립).

#### 사용자에게 알린다
보존 정책이 켜져 있으면 모든 대화방 상단에 "이 대화의 메시지는 N일 후 삭제됩니다"를 **항상 표시**한다
(전역 정책 하나이므로 대화마다 문구가 갈리지 않는다). 지워지는데 알리지 않으면 사용자는 그것을 사고로
여긴다 — 운영 중인 시스템은 사용자에게 거짓을 말하지 않는다(D-157).

#### 탈퇴 회원
지금은 `sender_id` 만 `SET NULL`(익명화)이고 본문은 남는다 — 남은 참여자의 대화 맥락을 지키기 위한 선택이다(D-169).
`site_settings.chat_purge_on_withdraw` 로 "탈퇴 시 본문까지 삭제"를 선택할 수 있게 한다(기본 false).

### 11-7. 마일스톤 (M7~M10)

| | 범위 | 산출물 |
|---|---|---|
| **M7** 화면(목업) | §11-1 로그인 폼 → §11-2 친구 → §11-3 신고·차단 → §11-4 → §11-5 → §11-6 표시 | 앱 화면 전량 + `src/data/rules.ts`(서버 규칙 미러) |
| **M8** 백엔드 | 마이그레이션 0030~ · API · 도메인 규칙 TDD · 관리자 신고 큐 · 보존 워커 · **문서화(§5-F)** | 서버 기능 전량 |
| **M9** 연결 | 로그인 실연결 · `httpClient` · WS 구독 · 푸시(M5) · **딥링크 × 인증 게이트** · 목업 삭제 | `IS_MOCK=false` |
| **M10** 배포 | EAS 빌드 · 내부 배포 · 스토어 | |

M7 과 M8 은 병행 가능하다. **M9 는 M7 이 끝난 뒤에 시작한다**(§11-0).

#### 딥링크 × 인증 게이트 — M9 에서 닫음 (D-216)

초대 딥링크(`ondolchat://invite/{code}`)로 **비로그인 상태에서** 들어오면 인증 게이트가 로그인 화면으로
보내고, 예전엔 로그인이 끝나면 대화 목록으로 갔다 — **초대 맥락이 사라졌다.**

M7 에서 닫지 않은 이유는 참여(`accept`)에 어차피 세션이 필요해서, 목업 단계에서는 "로그인 후 복귀"를
검증할 진짜 로그인이 없었기 때문이다. M9 에서 로그인을 실연결하며 **원래 목적지 보존**을 함께 넣었다:
`app/_layout.tsx::useAuthGate`가 튕기기 직전 경로를 세션 스토어의 `pendingRedirect`(비영속)에
기억해 뒀다가 로그인 성공 시 그리로 돌아간다. 초대만의 문제가 아니었다 — 경로 하나만 기억하는 일반
메커니즘이라 푸시 알림에서 특정 대화로 진입하는 경로(아직 미구현, `expo-notifications` 잔여)가
나중에 붙어도 같은 길을 탄다. 순수 판정은 `src/data/rules.ts`(`shouldRememberDestination`/
`destinationAfterLogin`) + vitest로 고정.

---

## 12. 회원 계정 인프라 — 가입 경로 · 디바이스 (2026-07-28 · D-172)

> **이것은 채팅 기능이 아니라 코어 기능이다.** 앱 때문에 필요해졌을 뿐, feature 와 무관하게 모든 파생
> 사이트에 적용된다(D-026). 구현되면 구조 설명은 `ARCHITECTURE.md` 로 옮기고 여기는 근거만 남긴다.
> §11 보다 **먼저** 한다 — 뒤에 하면 이미 가입한 회원들의 경로를 영영 알 수 없다.

### 12-1. 가입 경로 — 지금은 "어떻게 가입했는지"를 알 수 없다

현재 `users` 에는 `signup_ip` 만 있다. 소셜 가입 여부는 `user_identities` 로 짐작할 수 있지만
**제공자를 나중에 추가 연결하면 최초 경로를 구분할 수 없고**, 웹 가입과 앱 가입은 아예 구분되지 않는다.
Apple·카카오·구글이 늘어날수록 이 공백이 커진다.

```sql
ALTER TABLE users
  -- 채널은 우리가 아는 다섯이 전부다. 오타 하나가 통계를 망치므로 CHECK 로 닫는다.
  ADD COLUMN signup_channel TEXT NOT NULL DEFAULT 'web'
      CHECK (signup_channel IN ('web','app','admin','import','api')),
  -- 제공자는 닫지 않는다 — 파생 사이트가 SiteHooks::oauth_providers() 로 더하기 때문(D-164).
  -- 닫힌 열거는 그 확장을 그대로 막는다.
  ADD COLUMN signup_provider TEXT NOT NULL DEFAULT 'local',
  -- 앱이 여럿일 수 있다(채팅 앱·다른 파생 앱) → 어느 클라이언트에서 가입했는지
  ADD COLUMN signup_client_id BIGINT REFERENCES api_clients(id) ON DELETE SET NULL,
  ADD COLUMN signup_user_agent TEXT NOT NULL DEFAULT '';
```
- `signup_ip` 는 이미 있으므로 재사용한다(새 컬럼을 만들지 않는다).
- **백필은 짐작이 아니라 근거로 한다**: `user_identities.created_at` 이 가장 이른 행의 `provider` 를
  `signup_provider` 로 채운다 — 최초 연결이 곧 가입 경로인 경우가 대부분이라 정확도가 높다.
  identity 가 없으면 `local`, 채널은 전부 `web`(앱이 없던 시절이므로 사실이다).
- 관리자 회원 목록(D-043 공통 목록)에 **채널·제공자 필터**를 얹는다 — 기록만 하고 볼 수 없으면 없는 것과 같다.

### 12-2. 디바이스 — 앱은 기기가 여럿이다

목적은 셋이다: **① 내 기기 목록 + 원격 로그아웃**(폰을 잃어버리면 그 기기만 끊어야 한다) ·
**② 푸시 대상** · **③ 새 기기 로그인 알림**.

```sql
CREATE TABLE user_devices (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- 앱이 설치 시 만들어 SecureStore 에 보관하는 안정적 UUID(설치 단위). 재설치하면 새 값이 된다.
    device_id TEXT NOT NULL,
    platform TEXT NOT NULL CHECK (platform IN ('ios','android','web')),
    model TEXT NOT NULL DEFAULT '',        -- "iPhone 15 Pro"
    os_version TEXT NOT NULL DEFAULT '',
    app_version TEXT NOT NULL DEFAULT '',
    label TEXT NOT NULL DEFAULT '',        -- 사용자가 붙이는 이름(선택)
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_ip TEXT NOT NULL DEFAULT '',
    revoked_at TIMESTAMPTZ,
    -- 전역 UNIQUE 가 아니라 회원 스코프인 이유는 아래 참고
    PRIMARY KEY (user_id, device_id)
);
CREATE INDEX idx_user_devices_seen ON user_devices(user_id, last_seen_at DESC);

ALTER TABLE api_tokens       ADD COLUMN device_id TEXT;  -- 기기별 토큰 폐기의 연결고리
ALTER TABLE chat_push_tokens ADD COLUMN device_id TEXT;  -- 기기 = 푸시 대상
```

**PK 를 `(user_id, device_id)` 로 두는 이유**: `device_id` 는 **클라이언트가 주장하는 값**이다. 전역
UNIQUE 로 두면 남의 `device_id` 를 주장해 그 행을 건드릴 수 있다. 회원 스코프 안에 가두면 주장으로
벌어질 수 있는 최악이 "내 목록에 이상한 줄이 하나 생긴다"로 끝난다.

**기기 폐기는 토큰 폐기까지 가야 한다**: `revoked_at` 을 찍으면서 `api_tokens SET revoked=true
WHERE device_id=…` 를 **같은 트랜잭션에서** 수행한다. 목록의 "로그아웃"이 실제로 끊지 못하면
그 화면은 거짓말을 하는 것이다(D-157).

**푸시 토큰과 합치지 않는다**: `chat_push_tokens` 는 feature `chat` 뒤에 있고(D-163) `user_devices` 는
코어다 — 채팅을 쓰지 않는 파생 사이트도 기기 관리는 필요하다. 그래서 통합 대신 `device_id` 로 잇는다.

**웹은 1차 범위에서 뺀다**: 웹 세션은 `tower_sessions` 의 PostgresStore 가 소유하는 불투명 테이블이라
기기 정보를 얹으려면 라이브러리 소유 스키마를 건드려야 한다. `platform` 에 `'web'` 을 열어는 두되
채우는 것은 나중이다 — 지금 넣으면 남의 테이블에 기대는 구조가 생긴다.

**갱신은 스로틀한다**: 로그인·토큰 갱신 시 upsert 하고, 그 외에는 `last_seen_at` 을 **15분에 한 번만**
갱신한다. 매 요청 쓰면 읽기 위주 테이블이 쓰기 폭증한다.

**유령 기기 정리**: 재설치하면 새 `device_id` 가 생겨 옛 줄이 남는다 → 사용자가 직접 삭제 + 미접속
180일 자동 정리(유지보수 워커). 기기 수 상한 20, 초과 시 가장 오래 미사용 기기부터 자동 폐기.

**새 기기 알림**: 처음 보는 `(user_id, device_id)` 면 메일 발송(D-151 다국어 템플릿 재사용),
`site_settings` 로 on/off.

#### API
| 메서드/경로 | 설명 |
|---|---|
| `GET /api/v1/auth/devices` | 내 기기 목록(현재 기기 표시) |
| `PATCH /api/v1/auth/devices/{deviceId}` | 이름(label) 변경 |
| `DELETE /api/v1/auth/devices/{deviceId}` | 원격 로그아웃 — 토큰까지 폐기 |
- 등록은 별도 경로가 아니라 **로그인·토큰 갱신 요청에 실어 보낸다**:
  `POST /api/v1/auth/login { …, device: { device_id, platform, model, os_version, app_version } }`
- 웹 프로필에도 같은 목록 화면을 둔다(표시만, 웹 세션은 1차 제외).

#### 도메인 규칙 (TDD)
- 폐기된 기기의 토큰으로 오는 요청은 `401` — 폐기가 즉시 유효해야 "원격 로그아웃"이 성립한다.
- 자기 자신(현재 기기)을 폐기하면 그 자리에서 로그아웃된다.
- 기기 수 상한 초과 시 **가장 오래 미사용** 기기부터 폐기(최근 것을 끊으면 쓰던 사람이 튕긴다).
- 탈퇴 시 기기는 CASCADE 로 사라지고 토큰은 폐기된다(§11-4-A 와 같은 처리).

---

## 13. 로비 모델 전환 — "방 먼저" (2026-08-05 · D-219)

§11(Phase 2)을 다 만들고 나서 방향을 다시 잡았다. 결정 전문과 근거는 **D-219**, 작업 분해는
[ROADMAP.md Phase 16-3](ROADMAP.md). 여기에는 스펙만 남긴다.

### 13-1. 무엇이 바뀌나

```
지금(§11):  친구 = 대화의 전제조건   아이디 검색 → 요청 → 수락 → 대화
바꿈(§13):  친구 = 대화의 결과물     방 목록 → 입장 → 대화 → 이어지기
```

레퍼런스는 네이트온 토크온: 아무나 방을 만들고, 목록에서 골라 들어가고, 방장이 정원을
조정하고, 비밀방이 있고, 거기서 만난 사람과 나중에 이어진다.

**신원 앵커(계정)는 바꾸지 않는다.** 전화번호 전환은 D-219에서 기각 — 로비 모델은 계정
앵커로 성립하고(디스코드), 뼈대의 "게시판 회원 = 채팅 회원"(같은 `users` 테이블) 전제를
깨지 않는다.

### 13-2. 이미 있는 것 / 진짜 없는 것

**있다** (D-171/D-191): `kind='channel'`(스스로 들어옴) · `visibility='public'` · `slug` ·
공개 채널 부분 인덱스 · 참여 레이트리밋 · `chat/channels.tsx` 화면.
→ 앱에서 **묻혀 있을 뿐**이다.

**없다** — 넷뿐이다:

| # | 없는 것 | 지금 상태 |
|---|---|---|
| 1 | 정원 | 그룹은 100명 고정(`MAX_PARTICIPANTS`), 채널은 상한 미적용 |
| 2 | 비밀방 | `public`/`private` 이분법뿐. "목록엔 보이되 비번 필요"가 없다 |
| 3 | 참여자 → 추가 | `chat/[id]/info.tsx` 에 친구 관련 코드 **0줄** |
| 4 | 방 만들기 폼 | `chat/new.tsx` 는 *사람을 고르는* 화면이다 |

### 13-3. 스키마 (추가 2컬럼) ✅ 서버 구현 완료 (D-221, 2026-08-05)

```sql
ALTER TABLE chat_conversations ADD COLUMN max_members INT;          -- NULL = 무제한
ALTER TABLE chat_conversations ADD COLUMN password_hash TEXT;       -- NULL = 자유 입장
```

`password_hash` 는 **`visibility` 와 직교한 축**이다. 3-state로 만들지 않는 이유: 목록 노출
여부와 입장 조건은 별개 축이고, 컬럼 추가만으로 끝나 기존 데이터 마이그레이션이 없다.

| visibility | password_hash | 결과 |
|---|---|---|
| `public` | NULL | 자유방 — 목록에 뜨고 그냥 들어간다 |
| `public` | 있음 | **비밀방** — 목록엔 뜨지만 입장 시 비번 확인 |
| `private` | (무관) | 초대 링크 전용 — 목록에 안 뜬다 |

### 13-4. 도메인 규칙 (TDD — 테스트 먼저) ✅ 서버 구현 완료 (D-221, 2026-08-05)

- [x] `can_admit_participant(current, adding, custom_cap)` — `kind` 분기를 없애고 정원
  인자로 통일(`effective_capacity`). `MAX_PARTICIPANTS=100`(D-169)은 **상한의 상한**으로
  남는다 — 방장이 무제한을 부를 수 없다.
- [x] **마지막 한 자리 동시 입장**: `chat_invites.used_count`(카운터+UPDATE, D-152) 대신
  대화 행을 `FOR UPDATE`로 잠가 직렬화했다 — 세는 대상(`chat_participants`)이 정원을 든
  테이블과 달라 카운터 컬럼을 두면 참여·나가기마다 동기화가 필요해 드리프트 위험이
  생긴다(근거는 D-221). 디렉터리 참여(`repo.join`)에 적용, **초대 링크 경로
  (`consume_and_join`)는 아직 미적용** — B2(방 만들기 폼)로 정원 있는 채널이 실사용되기
  전까지는 리스크가 없어 유예(D-221 스코프 결정 참고).
- [x] 비밀번호는 **해시로만**(`pwhash::hash`/`verify`, 계정 비밀번호와 같은 bcrypt 경로)
  저장. **틀린 입장 시도 레이트리밋은 이번 범위에서 뺐다** — 별도 PG 공유 카운터
  (`LoginThrottle`류)를 새로 만들 만큼 방 비밀번호가 계정 탈취급 위험은 아니라고 판단했다;
  실제 오남용 신호가 보이면 그때 추가(§16-3 후속 항목으로 옮길 것).
- [x] 방장만 정원·비밀번호를 바꾼다 — 새 판정 함수 없이 기존 `can_rename`을 재사용
  (제목 변경과 같은 권한 등급).
- [x] 정원을 **현재 인원보다 작게** 줄이면? → 이미 있는 사람은 내보내지 않는다(줄이는 것은
  "더 안 받는다"는 뜻). 새 입장만 막힌다 — `set_capacity`는 단순 컬럼 갱신이라 기존 인원에
  영향 없음.

### 13-5. 앱 정보 구조

```
[탭바]   🧭        💬        👥        ⚙️
        방 찾기    내 대화    사람     설정      ← 라벨 없음(아이콘 전용)
        ^^^^^^ 초기 화면
```

- `tabBarShowLabel: false`. 방 찾기 `compass-outline` / 내 대화 `chatbubbles-outline` —
  **둘 다 말풍선이면 구분이 안 된다.**
- 접근성 라벨은 남긴다(스크린리더·스토어 심사). 화면에 안 보이는 값이라 톤 고민 없이
  기능적으로: `방 찾기 / 대화 / 사람 / 설정`.
- 방 목록 항목: `방 이름 · 12/30 · 🔒`

### 13-6. 관계에 이름을 붙이지 않는다

"친구"가 무겁다는 지적에서 출발했지만, 대안(연락처·버디·메이트)을 검토하다 **이름이 관계
모델을 규정한다**는 것을 확인했다 — "연락처"류는 일방향이라 지금의 요청→수락 구조와
어긋난다(*"민수님이 연락처 추가를 요청했어요"*가 어색해지는 이유).

그래서 **명사를 쓰지 않고 동사로 우회**한다:

| 자리 | 문구 |
|---|---|
| 빈 화면 | 아직 이어진 사람이 없어요 / 방에서 만난 사람을 추가해보세요 |
| 참여자 목록 | `[+ 추가]` |
| 알림 | 민수님이 추가를 요청했어요 → `[수락]` `[거절]` |
| 설정 | 차단 목록 |

관계를 명명하지 않으면 사용자가 알아서 해석한다. **뼈대 관점에서 결정적이다** — 파생
사이트가 "우리는 이걸 뭐라 부를까"를 정할 필요가 없고, i18n 3개국어(D-093)에서 그 어휘가
통째로 빠진다. 키 이름도 중립화한다(`nav.friends` → `nav.people`).

§11-2(친구 — 승인제)의 **기능은 그대로 유지**된다. 바뀌는 것은 **위치와 문구**뿐이다.

### 13-7. WebRTC 화상채팅 — 부가 기능, 순서 뒤

로비 모델이 선다. 그 다음에 1:1부터. 근거와 제약(다자는 SFU 필요 · `react-native-webrtc` 는
dev client 필수라 Expo Go 워크플로가 깨짐 · 미디어 서버 의존은 feature 격리)은 D-219와
[ROADMAP.md Phase 16-3 E](ROADMAP.md) 참고. **착수 전 별도 결정으로 다룬다.**

---

## 부록 — 근거(현 백엔드 실측, 2026-07-25)

- 쪽지 모델: `crates/ondol-core/src/entities/messages.rs` (sender_id·receiver_id·content·is_read·created_at, **1:1**, API 미노출)
- OAuth 그랜트: `handlers/api/oauth.rs` — client_credentials·**authorization_code**·refresh_token (D-057)
- WebSocket 선례: `handlers/studio/outline.rs` (axum ws + 인메모리 브로드캐스트, D-070, 단일서버+폴링폴백)
- 공개 API 스코프: board·wiki·shop·search·reserve·book (**message 없음**)
- 공개 프로필: `/user/{id}` (D-133) — 상대 찾기 기반 재사용 가능
- Redis(확장용): D-104 (다중 인스턴스 실시간 시 pub/sub)
