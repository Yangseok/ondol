//! OpenAPI 3 스펙 (D-145, D-160 분해) — `GET /api/openapi.json`.
//!
//! **이 파일이 API 계약의 정본이다** (D-145). 응답 스키마는 공통 4종을 `$ref` 로 참조하며,
//! 계약 테스트가 실제 응답과의 일치를 강제한다. HTML 문서는 여기서 파생된 설명일 뿐이다.

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use crate::AppState;

// ───────────────────── 개발자 경험: OpenAPI + 문서 (Phase 3b) ─────────────────────

/// GET /api/openapi.json — 기계 가독 OpenAPI 3 스펙 (공개). Redoc가 이걸 렌더한다.
pub async fn openapi(State(state): State<AppState>) -> Response {
    let site = &state.config.site_url;
    let scopes = json!({
        "board:read": "Read boards/posts/comments",
        "wiki:read": "Wiki pages/search",
        "shop:read": "Products/categories",
        "search:read": "Unified search",
        "reserve:read": "Reservation events / seat availability",
        "book:read": "Published books (shelf/TOC/section)",
        "message:read": "Read conversations/messages/unread (user token only)",
        "board:write": "Create posts/comments (approval required)",
        "shop:order": "Create/read orders (approval required)",
        "message:write": "Send messages, mark read, manage conversations (user token only)"
    });

    // 파라미터/응답/본문 헬퍼 — 반복 줄이기
    let p = |name: &str, loc: &str, typ: &str, req: bool, d: &str| {
        json!({ "name": name, "in": loc, "required": req, "description": d, "schema": { "type": typ } })
    };
    let idem = p("Idempotency-Key", "header", "string", false, "Idempotency key (arbitrary string). Repeating a request with the same key returns the original response.");
    let page = p("page", "query", "integer", false, "Page (default 1)");
    let per_page = p("per_page", "query", "integer", false, "Items per page (default 20, max 100)");
    // 오류 응답은 전 엔드포인트 공통 봉투다 — 한 번 정의하고 참조한다 (D-145).
    let err_ref = |desc: &str| {
        json!({ "description": desc, "content": { "application/json": {
            "schema": { "$ref": "#/components/schemas/Error" } } } })
    };
    // 성공 응답에 **실제 구조**를 붙인다. 예전에는 `{"200": {"description": "Success"}}` 뿐이라
    // 기계 가독 스펙에 필드 계약이 아예 없었고, 실질 문서가 HTML `<pre>` 예시 하나였다
    // (그 예시는 게이트 밖이라 이미 틀려 있었다 — `days` 응답 3필드 오기).
    let ok_ref = |schema: &str| {
        json!({ "description": "Success", "content": { "application/json": {
            "schema": { "$ref": format!("#/components/schemas/{schema}") } } } })
    };
    let r_get_of = |schema: &str| {
        json!({
            "200": ok_ref(schema),
            "401": err_ref("Invalid/missing token"),
            "403": err_ref("Insufficient scope"),
            "404": err_ref("Not found"),
            "429": err_ref("Rate limit exceeded")
        })
    };
    let r_get = r_get_of("Envelope");
    let r_post_of = |schema: &str| {
        json!({
            "201": ok_ref(schema),
            "400": err_ref("Bad request"),
            "401": err_ref("Invalid/missing token"),
            "403": err_ref("Insufficient scope"),
            "404": err_ref("Not found"),
            "409": err_ref("Idempotency conflict / insufficient stock"),
            "429": err_ref("Rate limit exceeded")
        })
    };
    let r_post = r_post_of("CreatedId");
    // 대화 생성은 **두 가지 성공**이 있다 — 새로 만들면 201, 기존 direct 를 재사용하면 200 (D-169).
    let chat_create_responses = json!({
        "200": ok_ref("Envelope"),
        "201": ok_ref("Envelope"),
        "400": err_ref("Bad request"),
        "401": err_ref("Invalid/missing token"),
        "403": err_ref("Insufficient scope / user token required"),
        "429": err_ref("Rate limit exceeded")
    });
    // WebSocket 은 업그레이드가 성공 상태다 — 본문 스키마가 있는 200 이 아니다.
    let ws_responses = json!({
        "101": { "description": "Switching Protocols (WebSocket)" },
        "401": err_ref("Invalid/missing token"),
        "403": err_ref("Insufficient scope / user token required")
    });
    let body = |required: serde_json::Value, props: serde_json::Value| {
        json!({ "required": true, "content": { "application/json": {
            "schema": { "type": "object", "required": required, "properties": props } } } })
    };

    let description = format!(
        "# Ondol API\n\n\
외부 프로그램이 Ondol 콘텐츠를 가져다 쓰고(읽기), 허용된 경우 글쓰기·주문까지 하는 OAuth2 API입니다.\n\n\
## 인증과 스코프\n\n\
모든 `/api/v1/*` 호출에는 `Authorization: Bearer <토큰>` 헤더가 필요합니다.\n\n\
**스코프(scope)** 는 토큰이 할 수 있는 일의 범위(권한)입니다. 앱을 만들 때 필요한 스코프를 요청하고, \
발급된 토큰은 그 스코프만큼만 동작합니다. 엔드포인트마다 **필요 스코프**가 표시되며, 없으면 `403 forbidden_scope`가 납니다.\n\n\
- `board:read` 게시판/글/댓글 조회\n- `wiki:read` 위키 문서/검색\n- `shop:read` 상품/카테고리 조회\n\
- `search:read` 통합검색\n- `reserve:read` 예약 회차/좌석 가용성 조회 (D-112)\n- `book:read` 발행된 책 서가/목차/본문 조회 (D-112)\n\
- `message:read` 채팅 대화·메시지·안읽음 조회 (D-169)\n- `board:write` 글·댓글 작성 (관리자 승인 필요)\n- `shop:order` 주문 생성/조회 (관리자 승인 필요)\n\
- `message:write` 메시지 전송·읽음 처리·대화 관리 (D-169)\n\n\
> **채팅(`message:*`)은 사용자 위임 토큰에서만 동작합니다.** 앱 토큰(client_credentials)에는 \
\"나\"가 없어 대화의 주체가 될 수 없으므로 `403 user_token_required` 를 받습니다.\n\n\
## 토큰 발급 (앱 토큰 · 읽기)\n\n\
```\ncurl -X POST {site}/api/oauth/token \\\n  -d grant_type=client_credentials \\\n  \
-d client_id=발급ID -d client_secret=발급SECRET \\\n  -d \"scope=board:read shop:read\"\n```\n\n\
응답의 `access_token`을 Bearer 헤더로 보냅니다. 쓰기·주문(사용자 명의)은 `{site}/oauth/authorize`로 \
로그인·동의(authorization code + PKCE) 후 코드를 토큰으로 교환합니다.\n\n\
**외부 앱 로그인(OIDC, D-304)**: scope 에 `openid profile email` 을 넣어 사용자 토큰을 받고 \
`GET {site}/api/oauth/userinfo` 를 부르면 `sub`·`name`·`preferred_username`·`email`·`email_verified` 를 받습니다. \
앱에 로그인 허용 그룹이 지정돼 있으면 그 그룹 회원만 통과합니다.\n\n\
## 오류 / 레이트리밋\n\n\
에러는 `{{ \"error\": {{ \"code\", \"message\" }} }}` 형식이며 모든 응답에 `X-Request-Id`가 붙습니다. \
키별 분당 한도가 있고 초과 시 `429`와 `X-RateLimit-*`·`Retry-After`를 반환합니다."
    );

    let spec = json!({
        "openapi": "3.0.3",
        "info": { "title": "Ondol API", "version": "1.0.0", "description": description },
        "servers": [{ "url": format!("{site}/api/v1") }],
        "tags": [
            { "name": "Read", "description": "Read public content" },
            { "name": "Write/order", "description": "JSON body · Idempotency-Key recommended" },
            { "name": "Auth", "description": "OAuth2 token issuance/management" }
        ],
        "components": {
            // 응답 스키마 (D-145) — 최소한 **봉투와 공통 오류**는 기계 가독이어야 한다.
            // 엔드포인트별 상세 필드까지 전부 적는 것은 유지보수 비용이 크고 실제와 어긋나기 쉬워,
            // 공통 구조 + 대표 객체만 정의하고 나머지는 `additionalProperties` 로 열어둔다.
            "schemas": {
                "Error": {
                    "type": "object",
                    "required": ["error"],
                    "properties": { "error": {
                        "type": "object",
                        "required": ["code", "message"],
                        "properties": {
                            "code": { "type": "string", "description": "Machine-readable error code" },
                            "message": { "type": "string" }
                        }
                    }}
                },
                "Page": {
                    "type": "object",
                    "properties": {
                        "page": { "type": "integer" },
                        "per_page": { "type": "integer" },
                        "total": { "type": "integer", "description": "Omitted on endpoints without a count" }
                    }
                },
                "Envelope": {
                    "type": "object",
                    "required": ["data"],
                    "description": "All read endpoints wrap their payload in `data`; list endpoints add `page`.",
                    "properties": {
                        "data": { "description": "Object or array depending on the endpoint" },
                        "page": { "$ref": "#/components/schemas/Page" }
                    }
                },
                "CreatedId": {
                    "type": "object",
                    "required": ["data"],
                    "properties": { "data": {
                        "type": "object",
                        "required": ["id"],
                        "properties": { "id": { "type": "integer" } }
                    }}
                }
            },
            "securitySchemes": {
                "oauth2": { "type": "oauth2", "flows": {
                    "clientCredentials": { "tokenUrl": format!("{site}/api/oauth/token"), "scopes": scopes.clone() },
                    "authorizationCode": {
                        "authorizationUrl": format!("{site}/oauth/authorize"),
                        "tokenUrl": format!("{site}/api/oauth/token"), "scopes": scopes }
                }}
            }
        },
        "security": [{ "oauth2": [] }],
        "paths": {
            // `/api/site` 는 `/api/v1` 밖의 **무인증 공개** 엔드포인트다 (D-165).
            // 프런트 10벌이 매 요청 호출하는데 세 문서 어디에도 없었다 — 문서에 없는 공개
            // 엔드포인트는 "바꿔도 되는 줄 알고" 바뀌기 쉽다.
            "/site": {
              // `servers` 는 **경로(Path Item) 레벨**에 둔다 — "이 경로 전체가 다른 서버에
              // 산다"는 뜻이라 오퍼레이션이 아니라 경로의 성질이다.
              "servers": [{ "url": format!("{site}/api") }],
              "get": {
                "tags": ["Read"], "summary": "Site metadata (public, no token)",
                "description": "Site name/description, navigation menu tree, active theme design tokens, and render mode. Used by headless front-ends to draw the site chrome. No authentication; CORS is permissive. (D-066 P3)",
                "security": [],
                "responses": r_get
              }
            },
            "/boards": { "get": {
                "tags": ["Read"], "summary": "Board list", "description": "List of public (list level 1) boards.",
                "security": [{ "oauth2": ["board:read"] }], "responses": r_get
            }},
            "/boards/{slug}/posts": {
                "get": {
                    "tags": ["Read"], "summary": "Board post list",
                    "security": [{ "oauth2": ["board:read"] }],
                    "parameters": [ p("slug","path","string",true,"Board slug"), page.clone(), per_page.clone(), p("q","query","string",false,"Title search query"), p("cat","query","string",false,"Exact category filter (D-114)") ],
                    "responses": r_get
                },
                "post": {
                    "tags": ["Write/order"], "summary": "Create post", "description": "The author is the token subject (user/service member).",
                    "security": [{ "oauth2": ["board:write"] }],
                    "parameters": [ p("slug","path","string",true,"Board slug"), idem.clone() ],
                    "requestBody": body(json!(["title","content"]), json!({ "title": {"type":"string"}, "content": {"type":"string","description":"HTML (sanitized server-side)"} })),
                    "responses": r_post
                }
            },
            "/posts/{id}": { "get": {
                "tags": ["Read"], "summary": "Post detail (+comments)",
                "security": [{ "oauth2": ["board:read"] }],
                "parameters": [ p("id","path","integer",true,"Post ID") ], "responses": r_get
            }},
            "/posts/{id}/comments": { "post": {
                "tags": ["Write/order"], "summary": "Create comment",
                "security": [{ "oauth2": ["board:write"] }],
                "parameters": [ p("id","path","integer",true,"Post ID"), idem.clone() ],
                "requestBody": body(json!(["content"]), json!({ "content": {"type":"string"} })),
                "responses": r_post
            }},
            "/wiki/pages": { "get": {
                "tags": ["Read"], "summary": "Wiki page list/search",
                "security": [{ "oauth2": ["wiki:read"] }],
                "parameters": [ p("q","query","string",false,"Title/body search query"), page.clone(), per_page.clone() ], "responses": r_get
            }},
            "/wiki/pages/{title}": { "get": {
                "tags": ["Read"], "summary": "Wiki page",
                "security": [{ "oauth2": ["wiki:read"] }],
                "parameters": [ p("title","path","string",true,"Page title") ], "responses": r_get
            }},
            "/shop/products": { "get": {
                "tags": ["Read"], "summary": "Product list",
                "security": [{ "oauth2": ["shop:read"] }],
                "parameters": [ p("q","query","string",false,"Product name search"), p("category","query","integer",false,"Category ID"), page.clone(), per_page.clone() ], "responses": r_get
            }},
            "/shop/products/{id}": { "get": {
                "tags": ["Read"], "summary": "Product detail",
                "description": "Response is { data (product), rating (avg star 1-5 as float, null if none), review_count, reviews[] }. Each review has id, author, rating, content, created_at.",
                "security": [{ "oauth2": ["shop:read"] }],
                "parameters": [ p("id","path","integer",true,"Product ID") ], "responses": r_get
            }},
            "/shop/orders": { "post": {
                "tags": ["Write/order"], "summary": "Create order", "description": "Products without options. Stock is deducted in a transaction.",
                "security": [{ "oauth2": ["shop:order"] }],
                "parameters": [ idem.clone() ],
                "requestBody": body(
                    json!(["items","orderer_name","phone","address"]),
                    json!({
                        "items": { "type":"array", "description":"Order items", "items": { "type":"object", "required":["product_id","qty"], "properties": { "product_id": {"type":"integer"}, "qty": {"type":"integer","description":"1 or more"} } } },
                        "orderer_name": {"type":"string","description":"Recipient"},
                        "phone": {"type":"string"}, "address": {"type":"string"},
                        "memo": {"type":"string","description":"Delivery request (optional)"},
                        "depositor_name": {"type":"string","description":"Depositor name (defaults to recipient)"}
                    })
                ),
                "responses": r_post
            }},
            "/shop/orders/{id}": { "get": {
                "tags": ["Read"], "summary": "Read order (own)",
                "security": [{ "oauth2": ["shop:order"] }],
                "parameters": [ p("id","path","integer",true,"Order ID") ], "responses": r_get
            }},
            "/search": { "get": {
                "tags": ["Read"], "summary": "Unified search", "description": "Response is { posts, wiki }.",
                "security": [{ "oauth2": ["search:read"] }],
                "parameters": [ p("q","query","string",true,"Search query") ], "responses": r_get
            }},
            "/reserve/events": { "get": {
                "tags": ["Read"], "summary": "List reservation events",
                "description": "Active events. Response fields: id, title, venue, kind, starts_at, price, capacity, state (open/upcoming/soldout/closed), remaining, total. Internal operational fields (queue_enabled, is_active) are not exposed. (D-112/D-165)",
                "security": [{ "oauth2": ["reserve:read"] }], "responses": r_get
            }},
            "/reserve/events/{id}/seats": { "get": {
                "tags": ["Read"], "summary": "Seat availability",
                "description": "Seats with confirmed-booking flags. Transient holds are not exposed.",
                "security": [{ "oauth2": ["reserve:read"] }],
                "parameters": [ p("id","path","integer",true,"Event (slot) ID") ], "responses": r_get
            }},
            "/reserve/events/{id}/days": { "get": {
                "tags": ["Read"], "summary": "Per-day occupancy (stay events)",
                "description": "Daily confirmed occupancy for calendar UIs. Range <= 92 days. (D-113)",
                "security": [{ "oauth2": ["reserve:read"] }],
                "parameters": [ p("id","path","integer",true,"Event (slot) ID"),
                                p("from","query","string",false,"Start date (YYYY-MM-DD, default today)"),
                                p("to","query","string",false,"End date (default from+60d)") ],
                "responses": r_get
            }},
            "/books": { "get": {
                "tags": ["Read"], "summary": "Published books shelf",
                "security": [{ "oauth2": ["book:read"] }], "responses": r_get
            }},
            "/books/{id}": { "get": {
                "tags": ["Read"], "summary": "Book cover + node tree (part/chapter/section)",
                "security": [{ "oauth2": ["book:read"] }],
                "parameters": [ p("id","path","integer",true,"Book ID") ], "responses": r_get
            }},
            "/books/{id}/nodes/{node}": { "get": {
                "tags": ["Read"], "summary": "Section content",
                "security": [{ "oauth2": ["book:read"] }],
                "parameters": [ p("id","path","integer",true,"Book ID"), p("node","path","integer",true,"Node ID") ],
                "responses": r_get
            }},
            // 채팅 (D-169) — 모바일 앱 백엔드. 전부 **사용자 위임 토큰** 전용이다.
            "/chat/policy": { "get": {
                "tags": ["Read"], "summary": "Site-wide chat policy",
                "description": "Retention settings (days/mode) shared across every conversation — fetch once, not per conversation.",
                "security": [{ "oauth2": ["message:read"] }], "responses": r_get
            }},
            "/chat/conversations": {
                "get": {
                    "tags": ["Read"], "summary": "My conversations",
                    "description": "Conversations I take part in, newest activity first. Each item carries participants[], last_message, unread and my_role.",
                    "security": [{ "oauth2": ["message:read"] }],
                    "parameters": [ page.clone(), per_page.clone() ], "responses": r_get
                },
                "post": {
                    "tags": ["Write/order"], "summary": "Create conversation",
                    "description": "kind='direct' reuses the existing conversation between the same two members and answers 200 with created=false; a new one answers 201. kind='channel' starts with only the creator (others self-join later) and needs `visibility`/`slug` if it should be public. `max_members`/`password` are channel-only (§16-3-A) and silently ignored for direct/group — omit both for the old unlimited/open behaviour.",
                    "security": [{ "oauth2": ["message:write"] }],
                    "requestBody": body(
                        json!(["kind","participant_ids"]),
                        json!({
                            "kind": {"type":"string","enum":["direct","group","channel"]},
                            "title": {"type":"string","description":"Group/channel name (ignored for direct)"},
                            "participant_ids": {"type":"array","items":{"type":"integer"},"description":"Other members; the caller is added automatically (ignored for channel — it always starts solo)"},
                            "visibility": {"type":"string","enum":["private","public"],"description":"Channel only; default private"},
                            "slug": {"type":"string","description":"Channel address, required when visibility=public"},
                            "read_only": {"type":"boolean","description":"Channel only — announcement-style, only the owner can post"},
                            "max_members": {"type":"integer","description":"Channel only. 2-100; omit for the global default (100)"},
                            "password": {"type":"string","description":"Channel only. 4-64 chars; omit for open (no password) join"}
                        })
                    ),
                    "responses": chat_create_responses
                }
            },
            "/chat/conversations/{id}": {
                "get": {
                    "tags": ["Read"], "summary": "Conversation detail",
                    "security": [{ "oauth2": ["message:read"] }],
                    "parameters": [ p("id","path","integer",true,"Conversation ID") ], "responses": r_get
                },
                "patch": {
                    "tags": ["Write/order"], "summary": "Rename the conversation, change its avatar, or (channel) its capacity/password",
                    "description": "Only the fields you send are changed. Group/channel owners only — a 1:1 conversation has no title or avatar of its own (the peer's name/photo is drawn instead), so either field answers `direct_fixed_participants`. The title goes through the **same normalisation as creation**, otherwise a title rejected when creating would be accepted when renaming. `avatar` is a path obtained from the attachment upload endpoint (§2-1) — this endpoint does not accept file bytes directly. `max_members`/`password` are channel-only (§16-3-A); send `null` to clear either (unlimited capacity / open join) — `null` and \"not sent\" are distinguishable, same as `/settings` below.",
                    "security": [{ "oauth2": ["message:write"] }],
                    "parameters": [ p("id","path","integer",true,"Conversation ID") ],
                    "requestBody": body(json!([]), json!({
                        "title": {"type":"string","description":"1-100 characters"},
                        "avatar": {"type":"string","description":"Path from a prior attachment upload"},
                        "max_members": {"type":"integer","description":"Channel only. 2-100, or null to remove the custom cap"},
                        "password": {"type":"string","description":"Channel only. 4-64 chars, or null to remove the password"}
                    })),
                    "responses": r_get
                }
            },
            "/chat/conversations/{id}/settings": { "patch": {
                "tags": ["Write/order"], "summary": "Mute, pin, hide (per member)",
                "description": "These live on the participant row because they differ per person — on the conversation row, one member pinning would pin it for everyone. Each field is optional and **only the fields you send change**: sending `null` clears one, omitting it leaves it alone, so `null` and \"not sent\" must stay distinguishable. `muted_until` is a **time, not a boolean**, so \"mute for an hour\" is expressible and expires by itself. Hiding is not leaving: the conversation returns to the list as soon as a new message arrives.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("id","path","integer",true,"Conversation ID") ],
                "requestBody": body(
                    json!([]),
                    json!({
                        "muted_until": {"type":"string","description":"RFC 3339, or null to unmute"},
                        "pinned_at": {"type":"string","description":"RFC 3339, or null to unpin"},
                        "hidden_at": {"type":"string","description":"RFC 3339, or null to unhide"}
                    })
                ),
                "responses": r_get
            }},
            "/chat/search": { "get": {
                "tags": ["Read"], "summary": "Search my messages",
                "description": "Narrowed three ways: **only conversations I take part in** (a participant join, not a filter), deleted messages excluded (otherwise deleting means nothing), and the history window (2-11) honoured. An empty query returns an empty list rather than everything — a stray empty request must not spill a conversation. Matching uses the same pg_trgm approach as post search (D-083) so a phrase found on a board is also found in chat.",
                "security": [{ "oauth2": ["message:read"] }],
                "parameters": [ p("q","query","string",true,"Search text"),
                                p("conversation_id","query","integer",false,"Limit to one conversation"),
                                p("limit","query","integer",false,"Max results (default 30, max 50)") ],
                "responses": r_get
            }},
            "/chat/conversations/{id}/messages": {
                "get": {
                    "tags": ["Read"], "summary": "Messages (cursor pagination)",
                    "description": "Newest first. Pass `before` = page.next_before to load older messages; next_before is null when exhausted. When the conversation is `since_join`, messages from before I joined are cut from the page — so a page may come back shorter than `limit`. Deleted messages keep their slot with an empty `content` and a `deleted_at`.",
                    "security": [{ "oauth2": ["message:read"] }],
                    "parameters": [ p("id","path","integer",true,"Conversation ID"),
                                    p("before","query","integer",false,"Return messages older than this id"),
                                    p("limit","query","integer",false,"Page size (default 30, max 100)") ],
                    "responses": r_get
                },
                "post": {
                    "tags": ["Write/order"], "summary": "Send message",
                    "description": "Body and attachments may not both be empty — that rule lives in the domain because attachments are in another table. `client_message_id` makes a retry idempotent: the same key returns the existing message with **200** instead of creating a second one (a fresh send answers 201), and a retry is not counted against the rate limit. Sending is limited by two windows at once (20 per 10s and 60 per 60s) — one window alone can be gamed. Only the owner may post in a read-only conversation.",
                    "security": [{ "oauth2": ["message:write"] }],
                    "parameters": [ p("id","path","integer",true,"Conversation ID") ],
                    "requestBody": body(
                        json!([]),
                        json!({
                            "content": {"type":"string","description":"0-4000 characters; may be empty when attachments are present"},
                            "client_message_id": {"type":"string","description":"UUID — idempotency key for the offline queue"},
                            "attachment_ids": {"type":"array","description":"IDs from the attachments endpoint; only your own unattached uploads are linked"}
                        })
                    ),
                    "responses": r_post_of("Envelope")
                }
            },
            "/chat/conversations/{id}/read": { "post": {
                "tags": ["Write/order"], "summary": "Advance read cursor",
                "description": "The cursor never moves backwards and never past the newest existing message.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("id","path","integer",true,"Conversation ID") ],
                "requestBody": body(json!(["up_to_message_id"]), json!({ "up_to_message_id": {"type":"integer"} })),
                "responses": r_get
            }},
            "/chat/conversations/{id}/participants": { "post": {
                "tags": ["Write/order"], "summary": "Invite members (group owner)",
                "description": "Already-present members are skipped; the response lists who was actually added.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("id","path","integer",true,"Conversation ID") ],
                "requestBody": body(json!(["user_ids"]), json!({ "user_ids": {"type":"array","items":{"type":"integer"}} })),
                "responses": r_get
            }},
            "/chat/conversations/{id}/participants/{user_id}": { "delete": {
                "tags": ["Write/order"], "summary": "Leave (self) or remove (group owner)",
                "description": "When the owner leaves, the earliest-joined remaining member becomes owner; when the last member leaves, the conversation is deleted.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("id","path","integer",true,"Conversation ID"), p("user_id","path","integer",true,"Member to remove") ],
                "responses": r_get
            }},
            "/chat/messages/{id}": { "delete": {
                "tags": ["Write/order"], "summary": "Delete a message (soft)",
                "description": "Leaves the slot behind — a message vanishing without trace makes the conversation read as if it had been mangled, and the report snapshot (§11-3) would lose the row it points at. The author or the group owner may delete. Deleting again is refused so that `deleted_by` keeps recording who did it. A message in a conversation you do not take part in answers 404, not 403, so message IDs cannot be probed. The response is the deleted message with an empty body.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("id","path","integer",true,"Message ID") ],
                "responses": r_get
            }},
            "/chat/conversations/{id}/attachments": { "post": {
                "tags": ["Write/order"], "summary": "Upload an attachment (step 1 of 2)",
                "description": "Separate from sending so a failed send can be retried **without uploading the file again**. Pass the returned id in `attachment_ids` when sending. Multipart field name is `file`; max 10 MB (the same limit as editor images, so no file uploads on the web but not in the app). Executable extensions are refused (D-142) — an attachment opens by URL, so `.svg`/`.html` would run scripts for everyone in the conversation. Only a participant may upload; others get 404. Also reused by the group avatar change (`PATCH .../conversations/{id}` takes the returned path) — pass `?purpose=avatar` then so the file lands under `uploads/chat/avatar/` instead of `uploads/chat/attach/` (D-212).",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [
                    p("id","path","integer",true,"Conversation ID"),
                    p("purpose","query","string",false,"'avatar' to store under chat/avatar/ instead of chat/attach/ (used by group avatar change)"),
                ],
                "responses": r_get
            }},
            "/chat/unread_count": { "get": {
                "tags": ["Read"], "summary": "Total unread badge",
                "security": [{ "oauth2": ["message:read"] }], "responses": r_get
            }},
            "/chat/push_token": { "post": {
                "tags": ["Write/order"], "summary": "Register push token (Expo)",
                "security": [{ "oauth2": ["message:write"] }],
                "requestBody": body(json!(["token"]), json!({ "token": {"type":"string"}, "platform": {"type":"string","description":"ios|android (optional)"} })),
                "responses": r_get
            }},
            "/chat/ws": { "get": {
                "tags": ["Read"], "summary": "Realtime events (WebSocket)",
                "description": "Upgrades to a WebSocket carrying events for the conversations I take part in: message, read, typing, participant. Read-only — sending and read receipts go through REST so that scopes and audit logging stay on one path. Delivery is best-effort; refetch after reconnecting.",
                "security": [{ "oauth2": ["message:read"] }],
                "responses": ws_responses
            }},
            // 앱 로그인 (§11-1) — **security 가 없다**: 토큰을 얻으려는 요청이므로 토큰을
            // 요구할 수 없다. 인증은 `client_id` + 자격증명이 하고, `first_party` 가 세워진
            // 클라이언트만 통과한다(ROPC 가 아니다 — 우리 앱 하나에만 열린 문이다).
            "/auth/login": { "post": {
                "tags": ["Write/order"], "summary": "First-party app login (ID + password)",
                "description": "Issues a user-delegated token for the first-party mobile app. Only clients with `first_party` may call this. Failures do not distinguish a wrong ID from a wrong password. After a few failures a captcha challenge is returned with the 403 body; answer it with `captcha.id` + `captcha.answer`. Accounts pending withdrawal get 403 `withdrawal_pending` with the purge date instead of a token.",
                "requestBody": body(
                    json!(["client_id", "login_id", "password"]),
                    json!({
                        "client_id": {"type":"string"},
                        "login_id": {"type":"string"},
                        "password": {"type":"string"},
                        "scope": {"type":"string","description":"Space separated; empty means every scope granted to the client"},
                        "captcha": {"type":"object","description":"Present only when retrying after captcha_required","properties":{"id":{"type":"string"},"answer":{"type":"string"}}},
                        "device": {"type":"object","description":"Registers/refreshes this device (§12-2). Omit to skip device management for this session.","properties":{"device_id":{"type":"string"},"platform":{"type":"string","description":"ios | android | web"},"model":{"type":"string"},"os_version":{"type":"string"},"app_version":{"type":"string"}}},
                        "lang": {"type":"string","description":"UI language of the caller — used for the new-device-login email, if one is sent"}
                    })
                ),
                "responses": r_get
            }},
            // Apple 로그인 (App Store 4.8) — **security 가 없다**: 토큰을 얻으려는 요청이다.
            "/auth/social/apple": { "post": {
                "tags": ["Write/order"], "summary": "Sign in with Apple (native identityToken)",
                "description": "Exchanges the `identityToken` from Apple's native sheet for a user-delegated token. The signature is verified against Apple's JWKS by `kid`, and the claims must name this site (`aud` may be the service ID or the app bundle ID). If the Apple account is not linked yet a member is created — unless a member already uses the same verified email, in which case 409 `social_email_taken` asks the user to link on the web instead of silently creating a second account. Returns 501 `provider_disabled` when Apple credentials are not configured.",
                "requestBody": body(
                    json!(["client_id", "identity_token"]),
                    json!({
                        "client_id": {"type":"string"},
                        "identity_token": {"type":"string","description":"JWT from expo-apple-authentication"},
                        "nonce": {"type":"string","description":"Must match the token's nonce when the app sent one"},
                        "name": {"type":"string","description":"Apple gives the name on first sign-in only"},
                        "scope": {"type":"string"},
                        "device": {"type":"object","description":"Same shape as /auth/login's device field (§12-2)"},
                        "lang": {"type":"string"}
                    })
                ),
                "responses": r_get
            }},
            "/auth/restore": { "post": {
                "tags": ["Write/order"], "summary": "Cancel a pending withdrawal and sign in",
                "description": "Logging in is not by itself consent to undo a deletion, so the login endpoint stops at `withdrawal_pending`; the undo happens only here, when the user explicitly asks. Credentials are verified again because the app has no session to remember that the password was just accepted. Returns 409 `not_withdrawing` if there is nothing to undo.",
                "requestBody": body(
                    json!(["client_id", "login_id", "password"]),
                    json!({
                        "client_id": {"type":"string"}, "login_id": {"type":"string"}, "password": {"type":"string"},
                        "device": {"type":"object","description":"Same shape as /auth/login's device field (§12-2)"},
                        "lang": {"type":"string"}
                    })
                ),
                "responses": r_get
            }},
            "/auth/devices": { "get": {
                "tags": ["Read"], "summary": "My registered devices (§12-2)",
                "description": "Devices are registered via the `device` field on /auth/login, /auth/social/apple and /auth/restore — there is no separate registration call. Lists active (non-revoked) devices, most recently used first; `current` marks the device this very request's token belongs to. Web sessions and third-party app tokens have no device, so this list is empty for them.",
                "security": [{ "oauth2": [] }],
                "responses": r_get
            }},
            "/auth/devices/{device_id}": {
                "patch": {
                    "tags": ["Write/order"], "summary": "Rename a device (label only)",
                    "description": "Only the label changes — platform/model/versions are set by the device itself at login. 404 if the device is not mine or already revoked.",
                    "security": [{ "oauth2": [] }],
                    "parameters": [ p("device_id","path","string",true,"Device ID") ],
                    "requestBody": body(json!(["label"]), json!({ "label": {"type":"string"} })),
                    "responses": r_get
                },
                "delete": {
                    "tags": ["Write/order"], "summary": "Remote sign-out for this device",
                    "description": "Marks the device revoked and, in the same transaction, revokes every `api_tokens` row tied to it — a 'remote logout' that only removed the device from the list without also killing its tokens would be lying (D-157). Revoking the device this very request authenticated with signs that device out immediately (its next request answers 401). 404 if the device is not mine or already revoked.",
                    "security": [{ "oauth2": [] }],
                    "parameters": [ p("device_id","path","string",true,"Device ID") ],
                    "responses": r_get
                }
            },
            "/auth/withdrawal-options": { "get": {
                "tags": ["Read"], "summary": "Re-authentication methods and grace policy",
                "description": "What the account actually has. Social-only members cannot know their password (a random UUID is stored at signup), so drawing a password field alone would leave them unable to delete their account. `grace_days` comes from the same setting the web uses — the policy is not split in two.",
                "security": [{ "oauth2": [] }],
                "responses": r_get
            }},
            "/auth/account": { "delete": {
                "tags": ["Write/order"], "summary": "Delete my account",
                "description": "Exactly the same behaviour as web withdrawal — the same service and the same grace setting. With a grace period the account is soft-deleted and `purge_at` says when it becomes permanent; with grace 0 it is deleted immediately and `purge_at` is null. Every token of the account is revoked on success. Requires a user-delegated token.",
                "security": [{ "oauth2": [] }],
                "requestBody": body(
                    json!(["kind"]),
                    json!({ "kind": {"type":"string","description":"password | social"}, "password": {"type":"string","description":"Required when kind=password"} })
                ),
                "responses": r_get
            }},
            "/auth/captcha/{id}": { "get": {
                "tags": ["Read"], "summary": "Captcha image (SVG)",
                "description": "Distorted SVG for an `image` challenge. Fetching it does not consume the challenge — reloading the picture is not answering it.",
                "parameters": [ p("id","path","string",true,"Challenge ID from the captcha_required response") ],
                "responses": r_get
            }},
            // 친구 (§11-2) — 관계는 **행 하나**이고 방향은 요청자가 갖는다.
            "/chat/friends": {
                "get": {
                    "tags": ["Read"], "summary": "My friends / requests",
                    "description": "`status=accepted` (default) lists friends; `incoming` lists requests I can answer; `outgoing` lists requests I can cancel. An unknown value falls back to the friend list rather than failing — and never to someone else's requests. Members who withdrew are omitted.",
                    "security": [{ "oauth2": ["message:read"] }],
                    "parameters": [ p("status","query","string",false,"accepted|incoming|outgoing"), p("limit","query","integer",false,"Max results (default 100, max 200)") ],
                    "responses": r_get
                },
                "post": {
                    "tags": ["Write/order"], "summary": "Send a friend request",
                    "description": "Answers 200 with an `outcome` rather than an error, because every result is a normal flow the screen must word differently: `requested`, `accepted` (a crossing request settled on the spot), `already_friends`, `self`, `blocked`, `limit_reached`, `rejected_recently`. An unknown member answers exactly like a blocked one so member IDs cannot be probed. Requires the write scope because a request notifies the other person. `rejected_recently` only applies after 3 consecutive rejections from the same requester (a single or double rejection may have been accidental, so re-requesting right away is allowed); once the streak reaches 3, a cooldown applies until 7 days after the latest rejection.",
                    "security": [{ "oauth2": ["message:write"] }],
                    "requestBody": body(json!(["user_id"]), json!({ "user_id": {"type":"integer"} })),
                    "responses": r_get
                }
            },
            "/chat/friends/pending_count": { "get": {
                "tags": ["Read"], "summary": "Incoming request badge",
                "security": [{ "oauth2": ["message:read"] }], "responses": r_get
            }},
            "/chat/friends/{user_id}": { "delete": {
                "tags": ["Write/order"], "summary": "Unfriend or cancel my request",
                "description": "Deletes the row — unlike rejecting, which keeps it so the re-request cooldown has something to stand on. Idempotent: removing a relation that is already gone still succeeds, because a 404 would make the screen show a failure while the user is in fact no longer a friend.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("user_id","path","integer",true,"The other member") ],
                "responses": r_get
            }},
            "/chat/friends/{user_id}/accept": { "post": {
                "tags": ["Write/order"], "summary": "Accept an incoming request",
                "description": "Only a **received** request can be answered — accepting my own request would make us friends without the other person's consent, which is what the approval step exists to prevent. Answers 409 `not_pending` otherwise.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("user_id","path","integer",true,"The requester") ],
                "responses": r_get
            }},
            "/chat/friends/{user_id}/reject": { "post": {
                "tags": ["Write/order"], "summary": "Reject an incoming request",
                "description": "Keeps the row so a re-request can be held off for a cooldown period once a pattern shows (3 consecutive rejections); deleting it would make rejection meaningless. The rejecting side may ask again without waiting — that is a change of mind, not a bypass.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("user_id","path","integer",true,"The requester") ],
                "responses": r_get
            }},
            // 신고·차단 (§11-3) — 짝으로 간다: 신고만이면 처리될 때까지 계속 당하고,
            // 차단만이면 가해자가 다음 사람에게 간다.
            "/chat/reports": { "post": {
                "tags": ["Write/order"], "summary": "Report a message or conversation",
                "description": "Freezes a **snapshot** of the reported message plus five messages either side. That copy is the point: the offender can delete the message afterwards, and an administrator should not have to read the whole conversation to judge — the snapshot narrows the disclosure to the reported stretch. Who was reported is decided by the server from the message, never from the request body. Only a participant may report; a non-participant gets 404 rather than 403 so the existence of the conversation is not revealed. Reporting the same message twice answers 409 `already_reported`. The response carries the receipt only — no target details, no handling progress.",
                "security": [{ "oauth2": ["message:write"] }],
                "requestBody": body(
                    json!(["reason"]),
                    json!({
                        "reason": {"type":"string","description":"spam|abuse|sexual|illegal|other — an unknown value is refused, not mapped to 'other'"},
                        "conversation_id": {"type":"integer"},
                        "message_id": {"type":"integer","description":"Omit to report the conversation; then the latest messages form the snapshot"},
                        "detail": {"type":"string"}
                    })
                ),
                "responses": r_get
            }},
            "/chat/blocks": {
                "get": {
                    "tags": ["Read"], "summary": "Members I blocked",
                    "description": "Only members **I** blocked. Who blocked me is never returned — surfacing it would reveal their block, and a block is deliberately not announced.",
                    "security": [{ "oauth2": ["message:read"] }],
                    "responses": r_get
                },
                "post": {
                    "tags": ["Write/order"], "summary": "Block a member",
                    "description": "Also ends an existing friendship — leaving it would produce a member who is a friend whose messages are hidden, a contradiction visible on screen. The block is **not announced** to the other side, because that would be the signal to create a second account. Blocking yourself answers 400.",
                    "security": [{ "oauth2": ["message:write"] }],
                    "requestBody": body(json!(["user_id"]), json!({ "user_id": {"type":"integer"} })),
                    "responses": r_get
                }
            },
            "/chat/blocks/{user_id}": { "delete": {
                "tags": ["Write/order"], "summary": "Unblock a member",
                "description": "Does **not** resurrect the friendship the block ended — an unintended relationship coming back is worse than asking again. Idempotent: unblocking someone who is not blocked still succeeds.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("user_id","path","integer",true,"The blocked member") ],
                "responses": r_get
            }},
            // 초대 링크·공개 채널 (§11-5) — 사람을 모으는 두 경로. 링크는 대화의 존재를
            // 아는 사람만 쓰고, 디렉터리는 대화가 공개돼 있음을 전제한다.
            "/chat/conversations/{id}/invites": {
                "get": {
                    "tags": ["Read"], "summary": "Invite links of a conversation",
                    "description": "Owner only. A member gets 403 and a non-participant gets 404 — the id must not reveal that someone else's conversation exists.",
                    "security": [{ "oauth2": ["message:read"] }],
                    "parameters": [ p("id","path","integer",true,"Conversation id") ],
                    "responses": r_get
                },
                "post": {
                    "tags": ["Write/order"], "summary": "Create an invite link",
                    "description": "Owner only, and never for a direct conversation — a link there would break the two-participant premise in one click. **Every link expires**: an omitted `ttl_days` defaults to 7 and an absurd value is clamped, because the only way to withdraw a link that never expires is for somebody to notice it leaked. A `max_uses` of 0 or less is read as unlimited rather than as a link that is dead on arrival.",
                    "security": [{ "oauth2": ["message:write"] }],
                    "parameters": [ p("id","path","integer",true,"Conversation id") ],
                    "requestBody": body(
                        json!([]),
                        json!({
                            "ttl_days": {"type":"integer","description":"Default 7, clamped to 90"},
                            "max_uses": {"type":"integer","description":"Omit or 0 for unlimited"}
                        })
                    ),
                    "responses": r_get
                }
            },
            "/chat/conversations/{id}/invites/{code}": { "delete": {
                "tags": ["Write/order"], "summary": "Revoke an invite link",
                "description": "Scoped to its own conversation on purpose: revoking by code alone would let a guessed code destroy someone else's link. Idempotent — revoking a link that is already gone still succeeds, because a 404 would draw a failure on screen and the user would believe the link is still live. An already-revoked link keeps its original timestamp, so who came in before it closed stays explainable.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("id","path","integer",true,"Conversation id"), p("code","path","string",true,"Invite code") ],
                "responses": r_get
            }},
            "/chat/invites/{code}": { "get": {
                "tags": ["Read"], "summary": "Preview an invite link",
                "description": "The one chat endpoint that does **not** require a user-delegated token: the app opens a link before the user has signed in, and demanding a login first means signing in without knowing what for. What comes back is therefore narrow — conversation name, member count, expiry, and whether it can be used. No participant list and no messages, because showing the conversation to whoever picked up the link would make the link itself the reading permission. `usable` is decided by the server so the screen cannot disagree with it over a clock difference, and a blocked viewer sees exactly what the holder of an expired link sees.",
                "security": [{ "oauth2": ["message:read"] }],
                "parameters": [ p("code","path","string",true,"Invite code") ],
                "responses": r_get
            }},
            "/chat/invites/{code}/accept": { "post": {
                "tags": ["Write/order"], "summary": "Join through an invite link",
                "description": "A block beats a working link (§11-3 wins) — otherwise a blocked member undoes the block with one link. Expiry, revocation, exhaustion and a block all answer 410 `invite_unusable` with no distinction between them: separating them would tell whoever picked up the link that they personally were blocked. Opening the same link twice does not burn a second seat; the second call answers 200 with `joined: false`. The seat is claimed and counted in a single statement, so two simultaneous accepts cannot take the same last seat.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("code","path","string",true,"Invite code") ],
                "responses": r_get
            }},
            "/chat/channels": { "get": {
                "tags": ["Read"], "summary": "Public channel directory",
                "description": "Public channels only — a private conversation never appears here. Matches on both name and address, because a user recalls whichever of the two stuck. `joined` lets the screen show 'open' instead of 'join'. `max_members` (null = global default) and `locked` (password set) let the list show capacity and a lock icon before joining (§16-3-A) — the password itself is never sent. `sort=popular` (default, by participant count) or `sort=recent` (by creation time); an unrecognized value falls back to `popular` rather than 400 (§16-3-F).",
                "security": [{ "oauth2": ["message:read"] }],
                "parameters": [ p("q","query","string",false,"Search name or address"), p("sort","query","string",false,"'popular' (default) or 'recent'"), p("page","query","integer",false,"Page"), p("per_page","query","integer",false,"Page size") ],
                "responses": r_get
            }},
            "/chat/conversations/{id}/join": { "post": {
                "tags": ["Write/order"], "summary": "Join a public channel",
                "description": "Requires **both** a channel and public visibility; checking visibility alone would let anyone walk into a group that was made public by accident. Anything else answers 404 `not_joinable`. Unlike the link path a block is stated plainly here (403), because the channel's existence is already public and there is nothing left to conceal. Idempotent — a second call answers 200 with `joined: false` and no 'joined' event is published, so nobody sees the arrival twice. A locked room (§16-3-A) answers 400 `password_required` with no body, or 403 `wrong_password`; a full room answers 400 `too_many_participants`.",
                "security": [{ "oauth2": ["message:write"] }],
                "parameters": [ p("id","path","integer",true,"Conversation id") ],
                "requestBody": body(json!([]), json!({
                    "password": {"type":"string","description":"Required only if the channel is locked (§16-3-A)"}
                })),
                "responses": r_get
            }},
            "/users/search": { "get": {
                "tags": ["Read"], "summary": "Find members to chat with",
                "description": "Partial match on nickname/username. Requires a query; results are capped so a token cannot enumerate the member list.",
                "security": [{ "oauth2": ["message:read"] }],
                "parameters": [ p("q","query","string",true,"Search query"), p("limit","query","integer",false,"Max results (default 20, max 30)") ],
                "responses": r_get
            }}
        }
    });
    Json(spec).into_response()
}
