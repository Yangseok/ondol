# 외부 연동 API 설계 (D-057)

> 외부 프로그램이 Ondol 콘텐츠를 가져다 쓰고(읽기), 허용된 경우 글쓰기·주문까지
> 할 수 있게 하는 OAuth2 기반 공개 API. Ondol는 뼈대 프로젝트(D-026)이므로
> 특정 서비스 가정 없이 설정·스코프로 제어한다. 성숙한 API 플랫폼(Stripe·GitHub·
> 네이버·페북) 수준의 개발자 경험을 목표로 한다.

상태: **Phase 1~3 구현 완료** (읽기·쓰기·주문·인증 3종·멱등·웹훅·OpenAPI·개발자 문서).
D-112 에서 reserve·books 읽기가, D-126 에서 통합검색이 추가됐다. 진행 상황은 DECISIONS D-057.

> 이 문서는 사람이 읽는 설계·규약 문서다. **엔드포인트의 정본은 `/api/openapi.json`** 이며,
> 라우터·openapi·개발자 HTML 문서의 경로 집합은 통합 테스트가 대조한다 (D-138/D-145) —
> 셋 중 하나만 빠뜨리면 CI 가 실패한다.

---

## 1. 핵심 결정 요약

- **OAuth2 기반** 공개 API(`/api/v1`, JSON). 세션 웹 인증과 분리된 미들웨어.
- **셀프서비스 등록**(네이버/페북식): 회원(개발자)이 `/developer/apps`에서 직접 앱 생성·자격 발급. **읽기 스코프 즉시**, **쓰기·주문 스코프는 관리자 승인**. 관리자는 감독·승인만 → 병목 제거.
  단 **채팅(`message:*`)만 예외** — 셀프서비스에서 제외하고 관리자만 만든다 (D-207, §3 참고).
- **계층형 인증**: 읽기=Client Credentials(앱 토큰). 쓰기·주문=**클라이언트별 정책**(`app`=앱토큰+서비스회원 귀속 / `user`=사용자 위임). 셀프 앱은 `user` 기본, `app`은 관리자 승격.
- **토큰**: 단기 access + 장기 **refresh**(user). **revoke/introspect** 엔드포인트. 공개 클라이언트(SPA/모바일)는 **PKCE**.
- **이벤트 웹훅**: 새 글·댓글·주문 등을 앱 URL로 푸시(HMAC 서명·재시도).
- **멱등성**: 주문 등 쓰기에 `Idempotency-Key`로 재시도 중복 방지.
- **개발자 경험**: OpenAPI 스펙 + 문서 페이지 + 앱 대시보드(호출수·에러율) + **샌드박스/테스트 모드**.
- **운영 표준**: 레이트리밋 헤더, 일관 에러 + `X-Request-Id`, 시크릿 해시·1회노출·**2개 로테이션**, 앱별 CORS, HTTPS 강제, 감사 로그.

## 2. 클라이언트(앱) 관리 — 셀프서비스 + 관리자 오버사이트

### 2.1 개발자 영역 (회원) — `/developer/apps`
- 앱 **생성**: 이름·설명·로고, **개인정보처리방침/이용약관 URL**, redirect_uri 목록(user 모드), **CORS 허용 출처**, 요청 스코프, 클라이언트 유형(`confidential`=서버/시크릿 보관, `public`=SPA·모바일/PKCE).
- 발급: `client_id`(공개) + `client_secret`(1회 노출, 해시). **시크릿 2개 동시 운영**(무중단 로테이션). public 클라이언트는 시크릿 없이 PKCE.
- 스코프: `*:read`는 생성 즉시 활성. `board:write`/`shop:order`는 `pending` → 관리자 승인 후 활성.
  **`message:*`(채팅)는 이 화면에 나타나지 않는다 — 관리자 전용이다 (D-207).**
- **테스트 모드**: 앱마다 `test`/`live` 자격 별도. 테스트 토큰은 격리된 테스트 데이터에만 접근.
- 대시보드: 호출수·에러율·레이트리밋 잔량·최근 사용·웹훅 전송 상태.
- 셀프 앱의 write/order 인증 모드는 **`user` 고정**. 회원당 앱 개수 제한.

### 2.2 관리자 영역 (오버사이트) — `/admin/api` (cap: 신규 `Capability::Api`)
- 전체 앱·소유자·사용량·정지/삭제.
- **스코프 승인 큐**: `board:write`/`shop:order` 요청 승인/거부(위키 승인 D-047 패턴). 심사 시 개인정보처리방침·약관 URL 참고.
- 특정 앱 **`app` 모드 승격** + 서비스 회원 바인딩, 레이트리밋 상향, **앱 검증(verified) 배지**.
- **앱 로그인 설정 — `/admin/api/{id}/settings` (D-304)**: redirect_uri(한 줄에 하나, `https://` 절대 주소 — `http` 는 루프백만, `#` 금지)와
  **로그인 허용 그룹**(D-048 그룹, 비우면 제한 없음)을 지정한다. 직원 전용 외부 앱(예: 사내 위키)은 여기서 그룹을 고른다.
  **동의 생략**(D-305)을 켜면 그 앱은 동의 화면 없이 바로 code 를 받는다 — 기밀 앱(시크릿 보유) + redirect_uri 등록 앱만,
  신원 스코프(`openid profile email`)만 요청할 때만, 그룹 검사는 그대로. 회원 콘솔(`/developer/apps`)에는 없는 설정이다.
- **앱 생성 — `/admin/api/apps` (D-207)**: 채팅 스코프를 포함한 **전 스코프**로 앱을
  만들 수 있는 유일한 화면. 회원 콘솔(2.1)에는 `message:*` 선택지가 없으므로, 채팅에 닿는
  서드파티 앱은 반드시 이 경로를 지난다.

## 3. 스코프

| 스코프 | 동작 | 인증 |
|---|---|---|
| `board:read` | 게시판/글/댓글 조회 | 앱 토큰 |
| `wiki:read` | 위키 문서/검색 | 앱 토큰 |
| `shop:read` | 상품/카테고리/재고 조회 | 앱 토큰 |
| `search:read` | 통합검색 | 앱 토큰 |
| `reserve:read` | 예약 회차·좌석 가용성·일자별 점유 조회 (D-112) | 앱 토큰 |
| `book:read` | 발행된 책 서가·목차·본문 조회 (D-112) | 앱 토큰 |
| `board:write` | 글·댓글 작성/수정/삭제 | 클라이언트 정책(app/user) · **관리자 승인** |
| `shop:order` | 주문 생성/조회 | 클라이언트 정책(app/user) · **관리자 승인** |
| `message:read` | 채팅 대화·메시지·안읽음 조회 (D-169) | **사용자 토큰 전용** · **관리자만 앱 생성**(D-207) |
| `message:write` | 메시지 전송·읽음 처리·대화 관리·친구·신고/차단 (D-169) | **사용자 토큰 전용** · **관리자만 앱 생성**(D-207) |

**OIDC 신원 스코프 (D-304)** — 앱 허용 스코프에 적지 않아도 사용자 위임(authorize)에서 항상 부여된다.
앱 토큰(client_credentials)에는 부여되지 않는다.

| 스코프 | 동작 | 인증 |
|---|---|---|
| `openid` | `/api/oauth/userinfo` 호출 허용 + `sub`(회원 id) | 사용자 토큰 전용 |
| `profile` | userinfo 에 `name`(닉네임)·`preferred_username`(아이디) | 사용자 토큰 전용 |
| `email` | userinfo 에 `email`·`email_verified` | 사용자 토큰 전용 |

> 위키 쓰기는 협업 특성상 외부 자동작성 위험이 커 **v1 범위 제외**(읽기만).

> **채팅 스코프가 회원 셀프서비스에서 빠진 이유 (D-207)**: OAuth 동의는 **한 사람**이 하는데
> 채팅에서 읽히는 것은 **두 사람의 대화**다. B 가 승인하면 A 와 B 의 1:1 대화가 그 앱으로
> 나가는데 A 는 동의한 적이 없다. 게시판(원래 공개)·주문(본인 것)과 달리 채팅만 "내 데이터"가
> 남의 데이터와 분리되지 않아, 다른 읽기 스코프와 같은 칸에 둘 수 없다. 개인 메신저
> (카카오톡·LINE·WhatsApp)가 이 API 를 열지 않는 것과 같은 이유다 — 대화가 조직 자산인
> 워크스페이스 채팅(Slack `channels:history`)과는 전제가 다르다.
> 앱 토큰(client_credentials)으로는 **애초에 채팅에 닿을 수 없다**(`actor()` → `user_token_required`).

## 4. 토큰 & 인증 흐름

### 4.1 Client Credentials (읽기 / app 모드 쓰기·주문)
```
POST /api/oauth/token
  grant_type=client_credentials&client_id=..&client_secret=..&scope=board:read shop:read
→ { access_token, token_type:"Bearer", expires_in, scope }
```

### 4.2 Authorization Code + PKCE (user 모드 쓰기·주문) — Phase 2
```
1) GET /oauth/authorize?response_type=code&client_id=..&redirect_uri=..   # 웹 로그인·동의 화면(브라우저) — /api 접두사 없음
        &scope=shop:order&state=..&code_challenge=..&code_challenge_method=S256
   → (미로그인 시 로그인) → 동의 화면 → redirect_uri?code=..&state=..
   # 동의 생략 앱(D-305)은 동의 화면 없이 바로 redirect_uri?code=..&state=..
   # prompt=consent → 언제나 동의 화면 · prompt=none → 화면 없이 code 또는 error=login_required|consent_required|access_denied
2) POST /api/oauth/token
   grant_type=authorization_code&code=..&client_id=..[&client_secret=..]
        &redirect_uri=..&code_verifier=..
   → { access_token, refresh_token, expires_in, scope }
```
- **public 클라이언트**는 `client_secret` 없이 PKCE(`code_verifier`)로 증명.
- 기밀 클라이언트 자격은 본문(`client_id`·`client_secret`, client_secret_post) 또는
  `Authorization: Basic`(client_secret_basic, RFC 6749 §2.3.1) 어느 쪽으로 보내도 된다 — 한 요청에 둘을 섞으면 400 (D-304).
- 기밀 클라이언트는 PKCE(`code_challenge`)를 함께 써도 **시크릿이 필요**하다 (D-304, RFC 6749 §4.1.3).

### 4.3 Refresh / Revoke / Introspect — Phase 2
```
POST /api/oauth/token   grant_type=refresh_token&refresh_token=..&client_id=..
POST /api/oauth/revoke  token=..            (RFC 7009)
POST /api/oauth/introspect token=..         (RFC 7662 → active/scope/exp)
```

### 4.4 UserInfo (OIDC Core 1.0 §5.3) — D-304
```
GET|POST /api/oauth/userinfo
  Authorization: Bearer <사용자 access_token (scope 에 openid)>
→ { "sub":"42", "name":"닉네임", "preferred_username":"아이디", "email":"a@b.c", "email_verified":true }
```
- 토큰 검증은 `/api/v1` 과 같은 미들웨어(만료·철회·레이트리밋·감사로그). 스코프에 없는 클레임·빈 이메일은 키째 빠진다.
- `email` 은 **확인된 주소**다 (D-306): 회원이 `/profile` 에서 이메일을 바꾸면 새 주소로 보낸 확인 링크를 누를 때까지
  userinfo 는 기존 이메일을 낸다. 소셜(카카오·구글) 가입은 제공자가 확인한 이메일만 받는다.
  관리자가 `/admin/members/{id}` 에서 바꾼 이메일은 확인 없이 즉시 반영된다(감사 로그 `member_email_change`).
- `403 user_token_required`(앱 토큰) · `403 insufficient_scope`(openid 없음) ·
  `401 invalid_token`(정지·탈퇴 유예·휴면·이메일 미인증 회원, 또는 앱의 **로그인 허용 그룹** 밖).
- id_token·discovery(`/.well-known/openid-configuration`)는 **미구현** — 클라이언트에 세 주소를 직접 적는다:
  `{site}/oauth/authorize` · `{site}/api/oauth/token` · `{site}/api/oauth/userinfo`.
- **로그인 허용 그룹**이 지정된 앱: 그룹 밖 회원은 동의 화면 대신 안내를 보고 `redirect_uri?error=access_denied` 로 돌아간다.
  코드 교환·refresh 도 `invalid_grant` 로 거부된다(그룹에서 빠진 뒤의 세션 연장 차단).

## 5. 엔드포인트 (v1)

읽기(Phase 1):
```
GET /api/v1/boards
GET /api/v1/boards/{slug}/posts?page=&q=
GET /api/v1/posts/{id}                 (+ comments)
GET /api/v1/wiki/pages?q=
GET /api/v1/wiki/pages/{title}
GET /api/v1/shop/products?category=&q=&page=
GET /api/v1/shop/products/{id}
GET /api/v1/search?q=
```
헤드리스 확장(D-112) — 파생 포트폴리오의 예약·책 화면이 쓰는 읽기 전용 API:
```
GET /api/v1/reserve/events                      # reserve:read — 회차 목록
                                                #   {id,title,venue,kind,starts_at,price,capacity,
                                                #    state,remaining,total} — 내부 필드(queue_enabled·
                                                #    is_active)는 노출하지 않는다 (D-165)
GET /api/v1/reserve/events/{id}/seats           # reserve:read — 좌석 배치·점유
GET /api/v1/reserve/events/{id}/days            # reserve:read — 일자별 점유 {day,dnum,booked}
GET /api/v1/books                               # book:read    — 발행된 책 서가
GET /api/v1/books/{id}                          # book:read    — 책 상세·목차
GET /api/v1/books/{id}/nodes/{node}             # book:read    — 절 본문
```
쓰기·주문(Phase 2, `Idempotency-Key` 헤더 지원):
```
POST /api/v1/boards/{slug}/posts
POST /api/v1/posts/{id}/comments
POST /api/v1/shop/orders
GET  /api/v1/shop/orders/{id}
```
웹훅 관리(Phase 3): `GET/POST/DELETE /api/v1/webhooks` 또는 개발자 영역 UI.

## 6. 웹훅 (Phase 3)

- 앱이 **이벤트 구독** + 수신 URL 등록. 이벤트 발생 시 서버가 그 URL로 `POST`.
- 이벤트 예: `post.created`, `comment.created`, `order.created`, `order.status_changed`.
- **HMAC-SHA256 서명**: `X-RBoard-Signature: sha256=..`(앱별 webhook secret). 수신측이 본문 검증.
- **재시도**: 실패 시 지수 백오프 재전송(최대 N회), 전송 이력(`api_webhook_deliveries`)·상태 조회. 멱등 위해 `event_id` 동봉.
- 백그라운드 워커가 큐를 비동기 전송(메일 큐 D-027 패턴 재사용).

## 7. 멱등성 (Phase 2)

- 쓰기/주문 요청에 `Idempotency-Key: <uuid>` 헤더.
- 같은 키 + 같은 엔드포인트의 재요청은 **저장된 첫 응답을 그대로 반환**(중복 주문 방지). 키는 일정 기간 보관(`api_idempotency_keys`).
- 키는 **작업 전에 선점**한다(D-148). 따라서 첫 요청이 **아직 처리 중일 때** 같은 키가 들어오면
  중복 실행 대신 `409 idempotency_in_flight` 로 답한다 — 잠시 후 같은 키로 재시도하면 저장된 응답을 받는다.
- **실패 응답은 캐시하지 않는다**: 4xx/5xx 로 끝난 요청은 선점을 풀어, 요청을 고쳐 같은 키로 다시 보낼 수 있다.
- 응답 없이 서버가 죽은 선점은 2분 뒤 자동 해제되어 같은 키를 다시 쓸 수 있다.

## 8. 운영 표준 (레이트리밋·에러·페이지네이션)

- **레이트리밋**: 키별 분당 한도. 응답 헤더 `X-RateLimit-Limit/Remaining/Reset`, 초과 시 `429` + `Retry-After`.
- **요청 추적**: 모든 응답에 `X-Request-Id`(감사 로그·지원 문의 연결).
- **에러 포맷**(문서화된 코드):
```jsonc
{ "error": { "code":"forbidden_scope", "message":"...", "request_id":"..." } }
```
  코드 예: `invalid_token` 401, `forbidden_scope` 403, `rate_limited` 429, `not_found` 404,
  `out_of_stock`·`unavailable`·`idempotency_in_flight` 409(D-138/D-148). `request_id` 는 **응답 헤더 `X-Request-Id`** 로만 나간다(본문 아님).
- **페이지네이션**: offset 방식(`page`/`per_page`, per_page 최대 100 · page 최대 1,000,000 — D-138).
  cursor 방식은 **미구현**(대용량 수요가 생기면 추가).

## 9. 보안

- `client_secret`·`access_token`·`refresh_token`·`code`·webhook secret은 **해시 저장**, 평문은 발급 순간 1회만.
- access 단기 만료(예 1h) + refresh 장기·폐기 가능. user 토큰은 동의 회원 귀속.
- `/api/*`는 CSRF 무관(쿠키 세션 아님). 브라우저 호출은 **앱별 CORS 허용 출처**만.
- 행동 귀속: app 모드=`service_user_id`, user 모드=동의 회원. app 모드 주문의 고객/배송지는 요청 본문.
- 감사 로그(`api_request_log`) + 웹훅 전송 로그. HTTPS 강제(운영).

## 10. 개발자 경험 (Phase 3)

- **OpenAPI 3 스펙**(`/api/openapi.json`) + **인터랙티브 문서 페이지**(`/developer/docs`).
- **앱 대시보드**: 호출수·에러율·레이트리밋·웹훅 전송 통계.
- **샌드박스/테스트 모드**: 앱별 test 자격 + 격리 테스트 데이터로 안전 시험.
- **앱 검증/심사 메타데이터**: 개인정보처리방침·약관 URL, verified 배지(민감 스코프 신뢰도).

## 11. 테이블

```
api_clients(
  id, client_id UNIQUE, secret_hash, secret_hash_prev NULL,  -- 2개 로테이션
  owner_user_id BIGINT,                 -- 셀프서비스 소유 회원
  name, description, logo_url, privacy_url, terms_url,
  client_type TEXT,                     -- 'confidential' | 'public'(PKCE)
  redirect_uris TEXT, cors_origins TEXT,
  scopes TEXT, pending_scopes TEXT,
  write_mode TEXT,                      -- 'user'(기본) | 'app'
  service_user_id BIGINT NULL,
  is_test BOOL, verified BOOL,
  rate_limit_per_min INT, is_active BOOL, created_at, last_used_at,
  skip_consent BOOL                     -- D-305 동의 생략(관리자만, 기밀+redirect 등록 앱만)
)
api_tokens(id, token_hash UNIQUE, refresh_hash NULL, client_id, user_id NULL,
           scopes, is_test BOOL, expires_at, refresh_expires_at, created_at, revoked BOOL)
api_client_login_groups(client_id → api_clients CASCADE, group_id → member_groups RESTRICT) -- D-304 로그인 허용 그룹(없으면 제한 없음)
api_auth_codes(code_hash UNIQUE, client_id, user_id, scopes, redirect_uri,
               code_challenge, expires_at, used BOOL)               -- Phase 2
api_idempotency_keys(idem_key, client_id, endpoint, response_json, status, state, created_at) -- Phase 2 (state: in_flight|done, D-148)
api_webhooks(id, client_id, url, secret_hash, events TEXT, is_active, created_at) -- Phase 3
api_webhook_deliveries(id, webhook_id, event_id, event_type, status, attempts,
                       last_attempt_at, response_code)               -- Phase 3
api_request_log(id, client_id, user_id NULL, method, path, status, request_id, ip, created_at)
```

## 12. 단계

- **Phase 1 (토대 + 읽기)**: `api_clients`/`api_tokens`/`api_request_log`, 개발자 셀프서비스 등록(`/developer/apps`)·관리자 오버사이트(`/admin/api`), `/api/oauth/token`(client_credentials)·revoke·introspect, `/api/v1` 읽기 엔드포인트, 인증·스코프 미들웨어, **레이트리밋 헤더·X-Request-Id·일관 에러**, 시크릿 2개 로테이션, 앱별 CORS, 감사로그. (LIFECYCLE.html에 API 미들웨어 계층 반영 — D-039)
- **Phase 2 (사용자 위임 + 쓰기/주문)**: `/oauth/authorize` + 동의 화면, **PKCE**, **refresh 토큰**, `api_auth_codes`, 관리자 **스코프 승인 큐**, `board:write`·`shop:order` 엔드포인트 + **멱등키**(`api_idempotency_keys`), 클라이언트별 `write_mode`.
- **Phase 3 (개발자 경험 + 웹훅)**: **웹훅**(이벤트·HMAC·재시도 워커·이력), **OpenAPI 스펙 + 개발자 문서 페이지**, **앱 대시보드 통계**, **샌드박스/테스트 모드**, 앱 검증 메타데이터.

## 13. 미해결 (구현 중 확정)

- app 모드 주문의 buyer/배송지 표현(고객정보 요청 본문 vs 서비스회원 고정).
- 토큰 저장: 불투명 토큰(테이블·해시 조회, 초기 채택) vs JWT(무상태). 초기엔 불투명.
- 스코프 세분화(보드/상품 화이트리스트)는 v1.1 옵션.
- 웹훅 비동기 전송: 단일서버 전제 인프로세스 큐 vs 별도 워커(D-024 단순화 원칙).

## 14. 향후 선택 확장 (필요 시 — 기본 범위 외)

단일서버 스켈레톤(D-026)엔 과하지만, 외부 공개 규모가 커지면 추가할 수 있도록 확장 지점만 남겨둔다. **지금 구현하지 않음.**

- **과금 / 요금제 / 쿼터 티어**: 앱(또는 소유 회원)에 `plan`(free/pro/…)을 두고 플랜별 레이트리밋·월 호출 쿼터·기능 게이트. `api_request_log` 집계로 사용량 미터링, 청구는 외부 PG/구독 연동.
  - 확장 지점: `api_clients.plan`, `api_usage_monthly(client_id, ym, calls)`; 미들웨어가 플랜별 한도 적용.
- **상태 페이지 (Status/Uptime)**: 공개 상태·장애 이력 페이지(`/status`). 엔드포인트 헬스체크 + 인시던트 기록. 외부(예: 별도 모니터)와 연동 가능.
  - 확장 지점: 헬스 메트릭 수집 + 정적 상태 페이지. 운영 절차(백업 cron 등)와 같은 계층.
- **ML 이상탐지 / 남용 감지**: `api_request_log`(+웹훅 실패율)를 오프라인 분석해 비정상 급증·스캐닝·키 유출 패턴 탐지·자동 차단/알림. 기존 WAF(D-040)·레이트리밋의 상위 보강.
  - 확장 지점: 감사 로그를 분석 파이프라인으로 내보내기(배치) + 차단 룰 피드백. 초기엔 단순 임계치 규칙으로 시작 가능.

> 원칙: 이 셋은 **데이터 모델(감사 로그·앱 메타)을 처음부터 깔아두면** 나중에 위에 얹기 쉽다. 그래서 Phase 1의 `api_request_log`·앱 메타에 충분한 필드를 확보한다.

## `GET /api/site` — 사이트 메타 (무인증 공개)

`/api/v1` **밖**에 있는 공개 엔드포인트다. 토큰이 필요 없고 CORS 가 열려 있으며,
헤드리스 프런트가 사이트 크롬(이름·메뉴·테마 토큰)을 그리는 데 쓴다 (D-066 P3).

```
GET /api/site        # 토큰 불필요
```

```json
{
  "name": "Ondol",
  "description": "...",
  "menus": [{ "id": 1, "title": "게시판", "url": "/board/free", "children": [] }],
  "theme": "default",
  "tokens": { "color-primary": "#..." },
  "render_mode": "server"
}
```

- `render_mode` 는 **프런트 렌더 신호**다 — 이 값을 바꿔도 서버 렌더는 그대로 동작한다 (D-157).
- `tokens` 는 활성 테마 `theme.toml` 의 `[tokens]` 섹션이다. 테마를 바꾸면 값이 바뀐다.

> 프런트 10벌이 매 요청 호출하는데 **세 문서 어디에도 없었다** (D-165).
> 문서에 없는 공개 엔드포인트는 "바꿔도 되는 줄 알고" 바뀌기 쉽다.
