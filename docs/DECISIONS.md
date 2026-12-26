# 의사결정 기록 (Decision Log)

> 이 파일은 프로젝트의 기술/아키텍처 의사결정을 기록한다.
> **새 결정이 내려지면 반드시 이 파일에 추가한다.** (세션이 바뀌어도 맥락이 유지되도록)
> 형식: `## D-번호: 제목` / 날짜 / 결정 / 이유 / 대안 검토

## D-001: 기술 스택 — Rust + Axum + Tera

- **날짜**: 2026-06-11
- **결정**: 웹 프레임워크 Axum 0.8, 템플릿 Tera(서버사이드 렌더링), 세션 tower-sessions, 비밀번호 bcrypt
- **이유**: 그누보드 스타일 CMS는 SSR 게시판 구조가 자연스럽고, Axum은 tower 생태계와 호환되는 사실상 표준
- **대안**: actix-web(생태계 분리), askama(컴파일 타임 템플릿 — 동적 수정 불편)

## D-002: 데이터베이스 — PostgreSQL (실서버 확정)

- **날짜**: 2026-06-11
- **결정**: 운영 DB는 PostgreSQL. 개발 환경도 동일하게 PostgreSQL(docker-compose) 사용
- **이유**: 실서버 PostgreSQL 확정. "개발 SQLite / 운영 PG" 혼용은 방언 차이로 운영에서만 터지는 버그를 만들기 때문에 개발도 PG로 통일
- **경과**: 최초 MVP는 SQLite로 구현했다가 전환함 (플레이스홀더 `?`→`$n`, AUTOINCREMENT→BIGSERIAL, last_insert_rowid→RETURNING 등)

## D-003: 데이터 접근 — SeaORM + sqlx 하이브리드

- **날짜**: 2026-06-11
- **결정**: 단순 쿼리(단건 조회, INSERT/UPDATE/DELETE, count)는 **SeaORM**, 복잡한 쿼리(조인+집계+검색+페이지네이션)는 **sqlx 원시 SQL**
- **이유**: SeaORM은 sqlx 위에서 동작하므로 커넥션 풀 하나를 공유 가능(`db.get_postgres_connection_pool()`). 단순 쿼리는 타입 안전하게, 복잡한 쿼리는 SQL을 직접 제어
- **규칙**:
  - 새 단순 CRUD → `src/entities/` 엔티티 사용
  - 조인/집계/검색이 섞이면 → sqlx `query_as` + `FromRow` 구조체 (`$1, $2` 바인딩)
  - `AppState`는 `db: DatabaseConnection`(SeaORM)과 `pool: PgPool`(sqlx) 둘 다 보유

## D-004: 스키마 관리 — 당분간 raw DDL, 운영 전 sea-orm-migration

- **날짜**: 2026-06-11
- **결정**: 현재는 `src/db.rs`의 `CREATE TABLE IF NOT EXISTS`로 부트스트랩. 운영 배포 전 `sea-orm-migration`으로 전환 예정 (**미완료 TODO**)
- **이유**: MVP 단계에서 마이그레이션 크레이트는 과한 보일러플레이트

## D-005: 삭제 정합성 — FK ON DELETE CASCADE

- **날짜**: 2026-06-11
- **결정**: 게시판→글→댓글, 회원→글/댓글 삭제는 애플리케이션 코드가 아닌 DB FK CASCADE로 처리
- **이유**: 누락 위험 없는 정합성. 핸들러 코드 단순화 (PostgreSQL 전환 때 적용)

## D-006: 시간 처리 — UTC 저장, KST 표시

- **날짜**: 2026-06-11
- **결정**: DB는 `TIMESTAMPTZ`(UTC), 화면 표시는 Tera `date` 필터의 `timezone="Asia/Seoul"`
- **이유**: 저장은 표준(UTC), 표시는 사용자 시간대 — 서버 이전/다국적 확장에 안전

## D-007: 세션 저장소 — 임시 MemoryStore → **D-017로 해소됨**

- **날짜**: 2026-06-11
- **결정**: 최초 MemoryStore로 시작했으나 같은 날 D-017에서 PostgreSQL 저장소로 교체 완료

## D-008: 웹 에디터 — Toast UI Editor + ammonia 정화

- **날짜**: 2026-06-11
- **결정**: 글 본문은 Toast UI Editor(CDN, WYSIWYG)로 작성하고 HTML로 저장. 저장 시 서버에서 `ammonia`로 정화(스크립트 등 제거) 후 템플릿에서 `| safe`로 렌더
- **이유**: 한국형 CMS에 적합한 무료(MIT) 에디터. XSS 방어는 클라이언트가 아닌 서버 정화가 원칙
- **주의**: 에디터의 붙여넣기 이미지가 base64 data URL로 본문에 들어가므로 ammonia url_schemes에 `data` 추가. 본문 크기는 20MB 제한이 상한
- **대안**: Quill(한글 IME 이슈 보고), CKEditor(라이선스)

## D-009: 파일 업로드 — 로컬 uploads/ 디렉터리 + UUID 파일명

- **날짜**: 2026-06-11
- **결정**: 첨부파일은 `uploads/`에 `uuid.확장자`로 저장, 메타데이터는 attachments 테이블. 다운로드는 `/attachment/{id}`(원본명, RFC5987 인코딩), 이미지 인라인은 `/uploads/` 정적 서빙. 요청 본문 20MB 제한
- **이유**: MVP에 오브젝트 스토리지는 과함. 경로 추측 방지를 위해 UUID 사용
- **추후**: 다중 서버/대용량이면 S3 호환 스토리지로 이전

## D-010: 대댓글 — 인접 리스트(parent_id + depth) + Rust DFS 정렬

- **날짜**: 2026-06-11
- **결정**: comments에 `parent_id`(자기참조 FK, CASCADE)와 `depth`(최대 8) 컬럼. 목록은 평면 조회 후 Rust에서 DFS로 트리 순서 정렬, 들여쓰기는 depth×28px
- **이유**: 글 하나의 댓글 수 규모에선 재귀 CTE보다 단순. 부모 삭제 시 하위 답글도 CASCADE 삭제(그누보드와 동일하게 안내 후 삭제)

## D-011: 알림 — notifications 테이블 + 클릭 시 읽음 처리 후 이동

- **날짜**: 2026-06-11
- **결정**: 댓글 작성 시 수신자 = 글 작성자 + 부모 댓글 작성자 + 전체 관리자 (작성 본인 제외, 중복 제거). 헤더에 미읽음 배지, `/notifications`에서 클릭하면 읽음 처리 후 해당 글 `#comments`로 리다이렉트
- **이유**: 폴링/웹소켓 없는 페이지 새로고침 기반이 SSR 구조와 일치

## D-012: 포인트 제도 — 가입 1000 / 글 10 / 댓글 5, 삭제 시 회수

- **날짜**: 2026-06-11
- **결정**: 모든 적립/차감은 `src/points.rs`의 `give()`를 통해서만 수행하고 point_history에 기록. 글/댓글 삭제 시 동일 포인트 회수. 관리자는 회원 상세에서 임의 지급/차감 가능
- **이유**: 단일 경로 강제로 users.point와 history의 정합성 유지

## D-013: 메일 발송 — lettre + SMTP 환경변수

- **날짜**: 2026-06-11
- **결정**: `lettre`(STARTTLS) 사용, 설정은 SMTP_HOST/SMTP_PORT/SMTP_USER/SMTP_PASS/SMTP_FROM 환경변수. 미설정 시 발송 버튼 비활성 + 안내. 전체 회원 또는 개별 회원 선택 발송
- **이유**: 설정 파일보다 환경변수가 컨테이너 배포에 적합
- **추후**: 대량 발송 시 큐(백그라운드 작업)로 전환 필요

## D-014: 테마/스킨 — CSS 변수 전역 테마 + 게시판별 skin

- **날짜**: 2026-06-11
- **결정**: 색상을 style.css의 `:root` CSS 변수로 추출하고, `/static/themes/{default,dark,forest}.css`가 변수를 재정의(전역 테마, site_settings에 저장). 게시판별로는 `skin` 컬럼(list/gallery) — gallery는 첫 이미지 첨부를 썸네일로 쓰는 카드 그리드
- **이유**: 템플릿 복제 없이 CSS만으로 테마 전환. 그누보드의 스킨 개념을 단순화
- **추후**: 새 테마 추가 시 admin.rs의 `THEMES` 배열과 themes/*.css 파일을 함께 추가

## D-015: 환경 설정 — .env 파일 (dotenvy) + src/config.rs

- **날짜**: 2026-06-11
- **결정**: 설정은 `.env` 파일(dotenvy로 로드) 또는 시스템 환경변수로 주입. `src/config.rs`의 `Config::from_env()`가 단일 진입점이고 `AppState.config`로 전 핸들러에서 접근. `.env`는 gitignore, 키 목록과 기본값은 `.env.example`에 커밋
- **키**: `DATABASE_URL`, `BIND_ADDR`(기본 127.0.0.1:3000), `MAX_UPLOAD_MB`(기본 20, DefaultBodyLimit), `UPLOAD_DIR`(기본 uploads), `SMTP_*`(mail.rs가 직접 환경변수 조회)
- **이유**: 12-factor 방식 — 코드 수정 없이 환경별(개발/운영) 설정 분리, 컨테이너 배포 호환
- **부가**: 업로드 용량 초과 시 500 대신 `?error=upload`로 작성 폼에 리다이렉트해 안내 메시지 표시
- **규칙**: 새 설정 추가 시 `Config` 구조체 + `.env.example` + 이 문서를 함께 갱신한다

## D-016: CSRF 방어 — 세션 토큰 + 미들웨어 일괄 검사

- **날짜**: 2026-06-11
- **결정**: `page_context()`가 세션에 UUID 토큰을 발급해 모든 템플릿에 `csrf_token`으로 제공. `src/security.rs`의 axum 미들웨어가 모든 POST를 검사 — urlencoded 폼은 본문을 버퍼링(1MB 상한)해 `csrf_token` 필드 확인 후 본문 복원, 멀티파트(파일 업로드)는 본문이 크므로 **쿼리 스트링**의 토큰 확인. 불일치 시 403
- **규칙**: 새 POST 폼에는 반드시 `{% include "partials/csrf.html" %}` 추가. 멀티파트 폼은 action에 `?csrf_token={{ csrf_token }}`. curl 테스트는 폼 페이지 GET으로 토큰을 먼저 얻어야 함
- **대안**: 핸들러별 토큰 필드 검사(누락 위험), Double-submit 쿠키(세션 방식이 더 강함)

## D-017: 세션 PostgreSQL 저장소 + 자동 로그인 (D-007 해소)

- **날짜**: 2026-06-11
- **결정**: `tower-sessions-sqlx-store`(PostgresStore, sqlx 풀 공유)로 교체. 서버 재시작에도 로그인 유지 확인. 만료 세션은 1시간 주기 백그라운드 정리. 로그인 폼 "로그인 유지" 체크 시 `Expiry::OnInactivity(30일)`, 미체크 시 브라우저 종료 시 만료. 로그인/가입 시 `session.cycle_id()`로 세션 고정 공격 방지
- **비고**: 세션 테이블(`tower_sessions.session`)은 store의 `migrate()`가 자동 생성

## D-018: 조회수 중복 방지 — 세션 기반

- **날짜**: 2026-06-11
- **결정**: 세션에 본 글 id 목록(최대 200개 FIFO)을 저장해 같은 세션의 재조회는 hit를 올리지 않음
- **대안**: IP 기반(공유 IP 오차), 별도 테이블(글마다 행 누적) — 그누보드도 세션/쿠키 방식

## D-019: 회원 레벨/게시판별 권한 제도 (Phase 2)

- **날짜**: 2026-06-11
- **결정**:
  - **회원 레벨 1~10**: `users.level` (가입 기본 2). 비로그인=1. `is_admin`은 별도 플래그로 유지하고 코드에서 항상 실효 레벨 10으로 취급 (`CurrentUser.level`에서 계산)
  - **게시판별 권한**: `boards.{list,read,write,comment,download}_level` — 목록/읽기/쓰기/댓글/다운로드 각각 필요 레벨. 권한 부족 시 목록은 홈으로, 읽기는 목록으로(`?error=read` 안내) 리다이렉트. 홈의 게시판 목록·최근 글도 list_level로 필터(제목 노출 방지)
  - **게시판별 포인트**: `boards.point_{write,comment,download}` — 글/댓글 적립량은 게시판마다, 다운로드는 차감량(0=무료, 작성자/관리자 무료, 같은 세션 재다운로드 중복 차감 없음, 잔액 부족 시 403)
  - **부관리자**: `boards.manager_id` — 해당 게시판의 글/댓글 관리(수정/삭제)와 레벨 무시 권한. 전역 /admin 접근은 불가
  - 권한 판단 헬퍼는 `auth.rs`의 `level_of()` / `is_board_admin()`로 일원화
- **마이그레이션**: 기존 `admin_only_write`는 DO 블록(컬럼 존재 검사)으로 `write_level=10` 이전 후 컬럼 삭제 — 부트스트랩 DDL이 매번 돌아도 안전
- **대안**: 역할(role) 테이블 — 그누보드 호환 수준에서는 레벨 숫자가 단순하고 충분

## D-020: Phase 3 체감 기능 묶음 설계

- **날짜**: 2026-06-11
- **공지 고정글**: `posts.is_notice`. 게시판 관리 권한자(전체/부관리자)만 지정. 목록에서 페이지와 무관하게 항상 상단 별도 표시(메인 목록에서는 제외)
- **비밀글**: `posts.is_secret`. 작성자/게시판 관리 권한자만 열람, 그 외는 목록으로 안내 리다이렉트. 검색(q) 시 비밀글은 결과에서 제외해 제목/본문 유출 방지
- **추천/비추천**: `post_votes`(UNIQUE post+user) + `posts.likes/dislikes` 비정규화 카운터. 1인 1회, 본인 글 불가
  - *(2026-06-12 변경)* 사용 검토 피드백으로 **변경/취소 허용**: 다른 버튼 → 전환(카운터 이동), 같은 버튼 재클릭 → 취소
- **비밀번호 재설정**: `password_resets`(uuid 토큰 PK, 1시간 만료, 1회용). 계정 존재 여부와 무관하게 동일 안내(계정 탐색 방지). SMTP 미설정 시 기능 비활성 안내
- **페이지 관리**: `pages`(slug, Toast UI 편집, ammonia 정화) → `/page/{slug}`. 메뉴 관리에서 연결
- **스크랩**: `scraps`(UNIQUE user+post), 토글 방식, `/scraps` 목록
- **신고**: `reports`(post_id/comment_id 택1), 관리자 신고함에서 처리 완료 표시. 삭제는 기존 글/댓글 삭제 기능 활용
- **쪽지**: `messages`. 받은/보낸 쪽지함, 읽음 처리, 헤더 미읽음 배지(알림과 별도). 실시간 아님(새로고침 기반)
- **프로필 이미지**: `users.avatar`(uploads/ 저장, 이미지 확장자만). 글/댓글 작성자 옆 표시
  - *(2026-06-12 변경)* 제한 2MB→**8MB** (폰 사진 대응), 실패 시 조용히 무시하던 것을 **사유 메시지 표시**로 수정 (type/size/none)
- **환경설정**: site_settings 확장(site_name/site_description/footer_text). page_context가 일괄 로드해 `site` 객체로 전 템플릿 제공
- **보류**: 비회원 글쓰기 — 캡차 없이는 스팸 통로라 Phase 4(캡차)와 함께 구현하기로 함

## D-021: Phase 4 운영/스팸 방어 묶음 설계

- **날짜**: 2026-06-11
- **캡차**: 산술 문제(세션 저장, 1회용) — `security::new_captcha/verify_captcha`. 회원가입·비회원 글/댓글에 적용. 단순 봇만 차단하므로 정교한 봇 대응이 필요하면 이미지 캡차/Cloudflare Turnstile로 교체
- **도배 방지**: 세션 기반 마지막 작성 시각 + `write_interval_sec` 설정(기본 30초, 0=해제). 관리자 면제
- **금지어**: `banned_words` 설정(쉼표 구분, 대소문자 무시) — 글 제목/본문/댓글에 적용
- **비회원 글쓰기/댓글**: posts/comments의 user_id NULL 허용 + guest_name/guest_password(bcrypt). `write_level/comment_level=1`인 게시판에서만 가능, 캡차 필수. 표시는 "이름 (손님)". 비회원 글은 비밀번호 검증으로 삭제(수정은 미지원), 포인트/알림 미발생. 모든 작성자 조인은 LEFT JOIN + COALESCE로 전환
- **회원 차단**: `users.is_blocked` — 로그인 거부 + 기존 세션도 `current_user`에서 무력화
- **IP 차단/관리자 IP 제한**: `banned_ips`(전체 차단), `admin_ips`(빈 값=제한 없음, /admin 한정) 설정. `security::ip_guard` 미들웨어(최외곽) + `into_make_service_with_connect_info`로 클라이언트 IP 획득. **주의: 리버스 프록시 뒤에서는 프록시 IP가 잡히므로 X-Forwarded-For 처리가 필요(미해결 과제)**
- **통합검색**: `/search` — 목록 권한(list_level) 게시판만, 비밀글 제외(본인 글 예외), 헤더에 검색창
- **방문자 통계**: `visitor_log`(날짜+방문자키 UNIQUE) — 세션당 하루 1회 page_context에서 기록, 대시보드에 오늘/어제/전체/최근 7일

## D-022: Phase 5 확장 기능 묶음 설계

- **날짜**: 2026-06-11
- **이메일 인증 가입**: `require_email_verification` 설정(기본 꺼짐) + SMTP 가능 시에만 작동. 가입 시 `email_tokens`(24시간, 1회용) 발급해 메일 발송, 인증 전 로그인 거부. 기존 회원은 `email_verified=true`로 마이그레이션
- **약관 동의**: 가입 폼에 이용약관/개인정보 동의 체크 필수(서버 검증). `terms`/`privacy` 페이지를 시드하고 가입 폼에서 링크 — 내용은 관리자가 페이지 관리에서 수정
- **답변글**: `posts.reply_root`(스레드 최상위)+`reply_depth`(최대 8). 목록 정렬 `ORDER BY COALESCE(reply_root,id) DESC, id ASC`로 원글 아래 답변 모음, ↳ 들여쓰기. 원글 작성자(회원)에게 알림. 답변글은 공지 지정 불가
- **댓글 좋아요**: `comment_votes`(UNIQUE comment+user) + `comments.likes` 카운터. 1인 1회, 본인 불가
- **비밀댓글**: `comments.is_secret` — 관리 권한자/글 작성자/댓글 작성자만 열람, 그 외는 서버에서 "🔒 비밀댓글입니다."로 마스킹 후 렌더
- **RSS/사이트맵**: `/rss/{slug}`(공개 게시판, 비밀글 제외, 20건, 태그 제거 요약 200자), `/sitemap.xml`(홈+공개 게시판+페이지+최근 글 500). XML 수동 생성 + 이스케이프
- **인기검색어/강조**: `search_log`에 검색어 기록, 최근 30일 TOP 10 표시. 결과 제목은 HTML 이스케이프 후 `<mark>` 삽입(서버 측, XSS 안전)
- **FAQ / 1:1 문의**: `faqs`(공개 /faq), `inquiries`(회원 /inquiry, 관리자 답변 시 알림 발송)
- **글 이동**: 게시판 관리 권한자가 스레드(원글+답변글) 전체를 다른 게시판으로. 카테고리는 초기화
- **보류 항목과 사유**: 소셜 로그인(OAuth 앱 키 등 외부 설정 필요), 설문조사/팝업·배너(요청 시), 임시저장/일괄 삭제(요청 시), 휴면회원/탈퇴 유예(스케줄러 필요), 백업/복원(pg_dump 운영 절차로 대체 권장)

## D-023: 설문/팝업·배너, 임시저장/복사/일괄삭제, 휴면/탈퇴 유예 + 스케줄러

- **날짜**: 2026-06-11
- **백그라운드 스케줄러**: `src/maintenance.rs` — tokio interval(1시간, 기동 직후 1회 포함)로 ①휴면 전환 ②탈퇴 유예 만료 영구삭제(첨부 파일 정리 후 CASCADE) ③만료 토큰 정리. ~~단일 프로세스 전제(다중 인스턴스 배포 시 중복 실행)~~ → D-025에서 advisory lock으로 해소
- **휴면회원**: `users.last_login_at/is_dormant`. `dormant_days` 설정(기본 365, 0=꺼짐), 관리자 제외. 휴면 회원이 로그인하면 자동 해제 + 알림. 로그인 차단은 하지 않음(표시/관리 목적)
- **탈퇴 유예**: `users.deleted_at` 소프트 삭제. `withdraw_grace_days`(기본 7, 0=즉시 영구삭제). 유예 중 세션은 무효화되지만 로그인하면 자동 철회 + 알림. 만료 시 스케줄러가 글/댓글 포함 영구 삭제
- **설문조사**: `polls/poll_items/poll_votes`(UNIQUE poll+user). 활성 설문 중 최신 1개를 홈에 표시, 회원 1인 1표, 투표 후/비로그인은 결과 막대그래프
- **팝업/배너**: `popups`(레이어, ammonia 정화, localStorage로 "오늘 하루 보지 않기"), `banners`(이미지 URL+링크, 홈 상단). 관리는 /admin/promo
- **임시저장**: `posts.is_draft`. 작성 폼의 "임시저장" 버튼(회원만) → `/drafts` 초안함. 목록/검색/RSS/사이트맵/최근글/글수 집계에서 모두 제외, 열람은 작성자/관리 권한자만. 발행 시 created_at 갱신 + 그때 포인트 적립
- **글 복사**: 관리 권한자, 단일 글 + 첨부파일(물리 파일을 새 이름으로 복사해 독립 삭제 가능). 댓글은 복사하지 않음
- **일괄 삭제**: `/admin/posts` 게시판별 체크박스(최대 100건 표시). 다중 값 폼 파싱은 `axum-extra::Form`(serde_html_form) 사용 — axum 기본 Form은 `Vec<i64>` 미지원
- **변경 이력 (2026-06-12, 검토 피드백)**:
  - 설문 목록 500 수정 — `SUM(BIGINT)`이 NUMERIC을 반환해 i64 디코딩 실패 → `::BIGINT` 캐스팅 (컨벤션을 ARCHITECTURE.md에 추가)
  - 메뉴/그룹 인라인 수정 추가 — 목록 행에서 바로 수정·저장 (`/admin/{menus,groups}/{id}/edit`). 행을 가로지르는 폼은 HTML5 `form` 속성으로 연결

## D-024: 분산 배포 전략 — 업로드는 NFS, 앱 수정 항목은 Phase 6

- **날짜**: 2026-06-12
- **결정**:
  - **업로드 파일은 NFS 마운트로 공유** — 코드 수정 없이 운영에서 `UPLOAD_DIR`을 마운트 경로로 지정. S3 전환(D-009 추후안)은 NFS가 한계에 달할 때 재검토
  - 세션은 이미 PostgreSQL 공유(D-017)라 sticky session 불필요 — LB는 단순 라운드로빈 가능
  - 나머지 멀티 인스턴스 필수 작업(스케줄러/부트스트랩 advisory lock, X-Forwarded-For, 헬스체크, graceful shutdown, 풀 크기/secure cookie 설정화)은 **ROADMAP Phase 6**으로 등재
- **이유**: NFS는 현 규모에서 충분하고 즉시 적용 가능. 앱 쪽 위험 요소는 중복 실행(데이터 정합성)과 IP 오인(차단 오작동)이 가장 크므로 Phase 6 최우선 항목으로 배치

## D-025: Phase 6 — 다중 인스턴스 배포 지원 구현

- **날짜**: 2026-06-12
- **결정**:
  - **advisory lock 키**: `727_001`(db::init), `727_002`(maintenance) — 임의 고정값, 한 곳씩만 사용
    - `db::init`은 `pg_advisory_lock`(블로킹) — 동시 기동 시 한 인스턴스씩 순서대로 init 수행(멱등이라 안전), 시드 중복 차단
    - `maintenance::run_locked`는 `pg_try_advisory_lock`(논블로킹) — 못 잡으면 이번 주기 건너뜀(다른 인스턴스가 수행 중). 잠금/해제는 **같은 커넥션**에서 (`pool.acquire()`로 커넥션 고정 — advisory lock은 세션 단위)
  - **클라이언트 IP 복원**: `.env TRUSTED_PROXIES`(쉼표 구분 IP 목록). 접속 소켓 IP가 이 목록에 있을 때만 `X-Forwarded-For`를 신뢰 — 직접 접속 클라이언트의 XFF 위조 차단. XFF는 오른쪽(가장 가까운 프록시)부터 신뢰 목록을 걷어내고 처음 만나는 비신뢰 IP를 채택 (`security::client_ip`). 미설정 시 기존 ConnectInfo 그대로
  - **헬스체크**: `GET /health` — `SELECT 1`로 DB까지 확인, 실패 시 503. `ip_guard`에서 차단 검사 없이 통과(LB가 차단 IP여도 헬스체크는 응답)
  - **graceful shutdown**: `with_graceful_shutdown` + SIGINT/SIGTERM 대기 — 롤링 배포 시 처리 중 요청 완료 후 종료
  - **풀 크기**: `.env DB_MAX_CONNECTIONS`(기본 10) → SeaORM `ConnectOptions::max_connections`. 운영 수칙: 인스턴스 수 × 풀 크기 ≤ PG `max_connections`
  - **secure cookie**: `.env SESSION_SECURE=1` 시 세션 쿠키에 `Secure` 속성 (프록시 HTTPS 종단 환경용, http 개발 환경 기본 0)
- **검증**: /health 200, XFF 차단(신뢰 프록시 경유 시만 적용·미설정 시 위조 무시), SIGTERM 정상 종료, psql로 727001 점유 시 두 번째 인스턴스가 해제까지 기동 대기 — 모두 확인
- **대안**: 스케줄러 분리 배포(별도 cron 바이너리) — 현 규모에서 과함. IP 복원에 tower-http `SetRequestIp` 류 미들웨어 — CIDR 미지원 등 요구와 안 맞아 직접 구현(20줄)

## D-026: Ondol는 여러 서비스의 뼈대(베이스 스켈레톤)

- **날짜**: 2026-06-12
- **결정**: 이 저장소는 단일 서비스가 아니라 **여러 파생 서비스의 공통 베이스**로 사용한다. 파생 프로젝트는 이 저장소를 복제해 시작한다.
- **설계 원칙**:
  - 특정 서비스 전용 하드코딩 금지 — .env 또는 site_settings로 설정화하거나 명확한 확장 지점으로
  - 외부 의존(키/호스트/경로)은 전부 .env — 복제 직후 .env만 채우면 기동되어야 함
  - docs/(ARCHITECTURE, DECISIONS, ROADMAP)만 읽으면 파생 시점에 구조 파악이 가능해야 함
- **이유**: 사용자 방침(2026-06-12) — "이 서비스는 다른 프로젝트의 뼈대로 쓸 거야. 이 베이스 위에서 여러 서비스를 만들거야."

## D-027: 오픈 전 정비 — admin 비밀번호, 업로드 폴더 구분, 에디터 업로드 API, 메일 큐, CIDR

- **날짜**: 2026-06-12
- **admin 초기 비밀번호**: 시드 시 `ADMIN_INITIAL_PASSWORD` 미설정이면 랜덤 16자(hex)를 생성해 **콘솔에 1회 출력**. 기존 DB의 admin이 여전히 admin123이면 기동 때마다 경고 출력(강제 변경은 하지 않음 — 개발 편의). 기동 배너에서 비밀번호 노출 제거
- **업로드 폴더 구분**: `uploads/attach/`(게시판 첨부) · `uploads/avatar/`(프로필) · `uploads/editor/`(에디터 이미지). DB에는 상대경로(`attach/uuid.ext`)로 저장하므로 **과거 루트에 저장된 파일은 마이그레이션 없이 호환**(읽기/삭제 모두 상대경로 join)
- **에디터 이미지 업로드 API**: `POST /upload/editor-image` (multipart `image` 필드, CSRF는 쿼리, JSON `{url}` 응답). **회원 전용**(401) — 비회원 글쓰기는 기존 base64 인라인으로 폴백(업로드 실패 시도 동일). 확장자 화이트리스트 + 8MB 제한. Toast UI `addImageBlobHook`으로 연결 → 본문에 base64 대신 URL이 들어가 본문 비대화 해소 (D-008 주의사항 해소)
  - ~~미해결: 에디터 이미지는 DB 추적이 없어 글 삭제 시 고아 파일이 남음~~ → D-028에서 해소
- **대량 메일 큐**: `mail_queue` 테이블(status: pending/sent/failed, attempts, last_error). `/admin/mail` 발송은 큐 적재만 하고 즉시 응답, 백그라운드 워커(60초 주기, ~~advisory lock **727003**~~ → **D-180에서 claim 방식 병렬 처리로 전환**)가 20건씩 배치 발송, 실패는 3회 재시도 후 failed. SMTP 미설정이면 큐는 대기 상태로 보존. 비밀번호 재설정 등 **트랜잭션 메일은 즉시성 때문에 기존 직접 발송 유지**
- **TRUSTED_PROXIES CIDR**: `ipnet` 크레이트 도입 — 단일 IP("127.0.0.1" → /32)와 CIDR("10.0.0.0/24") 혼용 파싱, 매칭은 `IpNet::contains`. **미설정 시 기본 동작: 접속 소켓 IP를 그대로 사용하고 XFF는 완전히 무시**(위조 불가)
- **대안**: 메일 큐에 외부 잡 큐(RabbitMQ 등) — 뼈대 프로젝트(D-026) 특성상 PostgreSQL 테이블 큐가 의존성 최소. 에디터 업로드를 비회원에도 허용 — 익명 업로드 endpoint는 남용 위험이 커서 제외

## D-028: 에디터 고아 이미지 정리 + 마지막 로그인 IP 기록

- **날짜**: 2026-06-12
- **에디터 고아 이미지**: `editor_images` 추적 테이블(stored_name UNIQUE, user_id, created_at). 업로드 시 행 추가, maintenance 스케줄러(1시간)가 **업로드 24시간 경과 + 어떤 본문(posts/pages/popups의 content LIKE)에도 미참조**인 이미지의 파일과 행을 삭제
  - **본문 LIKE 검색을 진실의 원천으로 채택** — 글 작성/수정/삭제/복사 어느 경로로 참조가 생기고 사라져도 연동 코드 없이 정확. post_id 연결 방식은 글 복사(한 이미지를 여러 글이 참조)에서 깨져서 기각
  - 24시간 유예는 작성 중(아직 등록 전) 이미지 보호용. LIKE는 인덱스를 못 타지만 1시간 주기 + 고아 후보만 검사라 현 규모에서 무리 없음
- **마지막 로그인 IP** (그누보드 `mb_login_ip` 대응): `users.last_login_ip` — 로그인 성공 시 `security::client_ip()`(소켓 IP, 신뢰 프록시 설정 시 XFF 복원)로 기록. 관리자 회원 상세에 "마지막 로그인 (시각 + IP)" 표시
  - 참고: "실 IP"의 근원은 TCP 소켓 주소(ConnectInfo)다. 프록시 미사용 시 소켓 IP가 곧 실 IP(위조 불가), 프록시 뒤에서는 신뢰 프록시가 부착한 XFF 외에 방법 없음 (D-025/D-027 정책 그대로 적용)

## D-029: 접속자 통계 상세 (그누보드 접속자집계 대응)

- **날짜**: 2026-06-12
- **결정**:
  - `visitor_log`에 `ip`/`user_agent`/`referer`/`created_at` 추가. 기록 지점을 `page_context`에서 **미들웨어 `handlers::visitor_track`로 이동** — IP·헤더는 요청 단계에서만 접근 가능하기 때문. 계층 순서: 세션 안쪽, CSRF 바깥쪽
  - 기록 규칙은 기존과 동일(세션당 하루 1회). GET이 아니거나 `/static` `/uploads` `/health` `/favicon` `/rss` `/sitemap` 경로는 제외. IP는 `security::client_ip()`(신뢰 프록시 시 XFF 복원) 사용, UA/리퍼러는 300자 절단
  - `/admin/visitors` 페이지: 최근 접속 100건(시각/IP/브라우저/OS/유입경로), 최근 30일 일별 방문자, 브라우저/OS 분포(표본 5000건)
  - **브라우저/OS 분류는 표시 시점에 서버에서 간이 파싱**(`parse_user_agent` — Edge/Opera/Samsung/Whale/Chrome/Firefox/Safari/IE/봇 + Windows/Android/iOS/macOS/Linux). 원본 UA는 그대로 저장하므로 분류 로직을 바꿔도 과거 데이터에 소급 적용됨
- **대안**: UA 파싱 크레이트(woothee 등) — 의존성 추가 대비 이득이 작아 직접 분류(뼈대 프로젝트의 의존성 최소화, D-026). 정밀 분석이 필요하면 그때 교체

## D-030: 뼈대-파생 사이트 관리 전략 — 업스트림 머지 모델

- **날짜**: 2026-06-12 (사용자 채택)
- **결정**:
  - 뼈대 저장소(원격: NAS)가 **업스트림**. 파생 사이트는 뼈대를 clone해 자체 저장소로 시작하고 `git remote add upstream <뼈대>`를 건다
  - 뼈대는 **태그(v0.x)로 릴리스**하고 CHANGELOG를 유지. 파생 사이트는 태그 단위로 `git merge`해 개선/보안 수정을 받는다 (보안 수정은 즉시, 기능은 분기별)
  - **수정 영역 분리**: 파생 사이트는 templates(오버레이)/static/.env/site_settings/자기 크레이트만 수정. 코어(crates/ondol-core) 수정 금지 — 코어 수정이 필요하면 뼈대에 일반화해 반영 후 머지로 받는다
  - 뼈대 README에 파생 사이트 목록(+기반 버전)을 유지 — 보안 수정 전파 체크리스트
  - 파생 사이트는 `docs/SITE.md`에 기반 뼈대 버전과 차이점을 기록
- **배포(단일 서버 다중 사이트)**: nginx 도메인별 vhost → 사이트별 포트(systemd 유닛), PostgreSQL 인스턴스 1개에 사이트별 DB 분리, 사이트별 .env/uploads. 배포 절차 = merge → `cargo build --release` → `systemctl restart` (graceful shutdown + 기동 시 자동 마이그레이션)
- **대안**: 템플릿 복사(동기화 불가, 보안 수정 전파 안 됨 — 기각), git submodule(앱 뼈대에 부적합 — 기각)

## D-031: 워크스페이스 전환 — ondol-core 라이브러리 + 사이트 크레이트

- **날짜**: 2026-06-12
- **결정**: 파생 사이트가 4~5개를 넘을 전망이라 코어/사이트를 크레이트로 분리
  - `crates/ondol-core`(라이브러리): 기존 src/ 전부. `run<S: SiteHooks>(site)`가 진입점, `core_router()`가 전체 라우트
  - `sites/main`(bin, 패키지명 ondol): 레퍼런스 사이트. 워크스페이스 default-member라 루트 `cargo run` 그대로 동작
  - **SiteHooks 트레이트** (확장 지점, 전부 기본 구현 있음): `name()`(배너), `routes()`(코어에 merge — 경로 중복 시 기동 패닉으로 즉시 발견), `init_db()`(코어 init과 같은 advisory lock 안), `hourly()`(maintenance와 같은 잠금 안 — 다중 인스턴스 1개만)
  - **템플릿 오버레이**: `.env SITE_TEMPLATE_DIR` — 코어 템플릿(TEMPLATE_DIR, 기본 templates/) 로드 후 같은 상대 경로의 사이트 템플릿으로 덮어씀. 파생 사이트는 바꿀 파일만 둔다. `STATIC_DIR`도 설정화
  - **의존성 재노출**: ondol-core가 axum/sea_orm/sqlx/tera/tokio/anyhow/chrono/serde를 `pub use` — 사이트가 자체 버전을 추가해 타입 불일치 나는 것을 차단. 사이트는 `ondol_core::axum::...`으로 사용
- **이유**: 업스트림 머지(D-030)만으로는 사이트 수가 늘수록 코어 충돌 위험 증가. 크레이트 경계가 "코어 수정 금지" 규칙을 컴파일러 수준에서 강제한다
- **검증**: 기본 사이트 부팅/홈/헬스 200, login.html 오버레이 반영(다른 템플릿은 코어 유지), 커스텀 사이트로 4개 훅 전부 동작 확인(배너 이름, /site-test 라우트, site_test_marker 테이블, hourly 출력)

## D-032: 상점(영카트 대응) MVP

- **날짜**: 2026-06-12
- **범위**: 상품/카테고리, 장바구니, 무통장입금 주문, 재고, 구매 포인트, 관리자(상품·카테고리·주문)
- **결정**:
  - **테이블 5개**: `shop_categories`, `shop_products`(price/stock/summary/content/image/is_active), `shop_cart`(UNIQUE owner_key+product), `shop_orders`(order_no/배송정보/total/status), `shop_order_items`(**상품명·가격 스냅샷** — 상품 삭제·가격 변경에도 주문 이력 보존, product_id는 SET NULL)
  - **장바구니는 비회원 가능**: owner_key = 회원 `u:{id}` / 비회원 `s:{visitor_id}`(세션). 로그인 시 비회원 장바구니 병합은 미구현(미해결 과제)
  - **주문은 회원 전용**, 결제는 무통장입금 — 계좌는 `shop_bank_account` 설정으로 주문서/주문상세에 안내. PG(카드) 연동은 외부 키 필요로 보류
  - **재고**: 주문 트랜잭션에서 `UPDATE ... SET stock = stock - $qty WHERE stock >= $qty` 조건부 차감 — 동시 주문에도 음수 불가, 부족 시 전체 롤백 후 장바구니로 안내
  - **상태 흐름**: pending(입금대기) → paid(결제완료) → shipping → done, pending/paid → cancelled. **취소된 주문은 되살리지 않음**(재고/포인트 정합). paid 전환 시 `shop_point_rate`%(기본 1) 포인트 적립, 취소 시 재고 복원 + (paid 이후였다면) 적립 회수 — 모두 points::give 경로(D-012)
  - 상품 이미지는 `uploads/shop/`(D-027 폴더 규칙), 상품 설명은 ammonia 정화 후 저장
- **검증**: 등록→목록/상세→담기/수량변경→주문(재고 10→8, 장바구니 비움)→입금확인(+300P, 이력 기록)→취소(재고 복원, -300P, 재변경 차단)→비회원 담기 가능/주문은 로그인 유도→재고 부족 시 롤백+안내 — 전부 통과
- **버그 교훈**: `SELECT 1`은 INT4라 i64 디코딩 실패(SUM과 동일 유형) — 컬럼을 직접 SELECT하거나 `::BIGINT` 캐스팅
- **미해결**: 로그인 시 비회원 장바구니 병합, 상품 옵션(사이즈/색상), 배송비 정책, 비회원 주문, PG 연동, 상품 후기

## D-033: 상점 운영화 — 옵션/배송비/운송장/후기/장바구니 병합

- **날짜**: 2026-06-12
- **상품 옵션**: `shop_product_options`(name/extra_price/stock/sort_order). **옵션이 1개라도 있으면 재고는 옵션 단위로 관리**(상품 stock 무시, 목록 품절 판정은 옵션 재고 합). 단가 = 상품가 + 추가금(음수 허용). 장바구니 유니크 키를 `(owner, product, COALESCE(option,0))` 표현식 인덱스로 교체(기존 제약 DROP 마이그레이션). 주문 품목에 `option_name` 스냅샷 — 옵션 삭제에도 이력 보존
- **배송비**: 설정 `shop_ship_fee`(기본 0)/`shop_free_ship_threshold`(상품 금액 기준, 0=비활성). 주문에 `ship_fee` 스냅샷, total = 상품금액 + 배송비. **포인트 적립 기준은 배송비 제외 상품 금액**
- **무통장 운영**: 주문에 `depositor_name`(입금자명, 기본=받는사람) — 관리자 주문 목록에 표시해 입금 대조
- **운송장**: 주문에 `courier`/`tracking_no` — 관리자 상태 변경 폼에서 함께 저장, 사용자 주문 상세에 표시
- **사용자 취소**: 입금대기 상태만, `UPDATE ... WHERE status='pending'` 조건부 — 관리자 입금확인과 경합해도 한쪽만 성공. 재고 복원은 `shop::restore_stock`(옵션 인지)으로 일원화
- **상태 변경 알림**: 관리자가 상태를 바꾸면 기존 알림함(notifications, post_id NULL)으로 주문자에게 발송
- **장바구니 병합**: 로그인 성공 시(cycle_id 전에 visitor_id 읽기) 비회원 장바구니를 회원 것으로 INSERT ON CONFLICT 수량 합산 후 삭제
- **후기**: `shop_reviews`(UNIQUE product+user, rating 1~5). 작성 자격 = 해당 상품을 paid/shipping/done 주문으로 구매한 회원. 상세 페이지에 평균 별점/목록/작성 폼, 삭제는 본인·관리자. 목록 카드에도 평점 표시
- **목록**: 상품명 검색(ILIKE) + 페이지네이션(20개). 관리자 주문 목록 상태 필터 + 대시보드에 입금대기/배송 처리중 카드
- **검증**: 옵션 미선택 거부, 옵션 단가/재고, 배송비/무료배송 기준, 입금자명, 사용자 취소(재고 복원), 입금확인 적립(배송비 제외 150P)·알림 2건, 운송장 표시, 후기 등록/별점, 게스트 장바구니 로그인 병합 — 전부 통과
- **여전히 보류**: PG(카드) 연동 — 외부 가맹 키 필요. 도입 시 결제수단 추상화(무통장/PG 선택)부터 설계

## D-034: 설계 원칙을 Spring 의미체계로 정렬 + PSA/예외변환 도입

- **날짜**: 2026-06-13
- **배경**: Ondol는 뼈대(D-026)라 "왜 이렇게 짰는가"가 흩어진 D-번호가 아니라 하나의 원칙 체계로 있어야 파생 사이트가 일관되게 확장한다. 사용자 방침(2026-06-13): "설계 원칙을 Spring과 동일한 의미로 문서화하고, 부족한 부분을 보강한 뒤 그 원칙대로 구현하라."
- **결정**:
  - **원칙 문서화**: `docs/DESIGN-PRINCIPLES.md` 신설 — Spring의 5대 설계 철학 + 핵심 기둥(IoC/DI, POJO/비침투성, **PSA**, AOP, Convention over Configuration, Template Method) + 보편 원칙(SOLID/SoC/DRY)을 Ondol에 매핑하고 충족/부분/미충족을 표기
  - **현 상태 진단**: 이미 충족 — AOP(미들웨어 ip_guard/csrf/visitor_track), POJO(평범한 async 핸들러), CoC(멱등 부트스트랩·.env 기본값), OCP/확장(SiteHooks, D-031), 하위 호환(업스트림 머지, D-030). 최대 갭 — **PSA 부재**(메일·저장소가 구현체에 직접 결합), **예외 변환 부재**(모든 오류 500), **자동 테스트 0건**
  - **이번에 구현(완료)**:
    - **PSA — 메일**: `mail::Mailer` 트레이트 + `SmtpMailer`(lettre) + `LogMailer`(SMTP 미설정 폴백). 기동 시 `mail::from_env()`가 환경에 맞는 구현체를 `AppState.mailer: Arc<dyn Mailer>`로 주입(DI). 호출부(user.rs 가입인증/비밀번호찾기, admin.rs 대량메일, 큐 워커)는 전송 수단을 모른 채 `state.mailer.send(...)`/`is_enabled()`만 사용 — 흩어져 있던 `mail::config_from_env()` 검사를 전부 제거. async-trait 의존성 없이 박싱 future(`MailFuture`)로 dyn 호환 확보(D-026 의존성 최소화)
    - **예외 변환**: `error::AppError`를 `status + 사용자안전메시지 + source(내부오류)` 구조로 교체. 기본 `From<E>`는 그대로 500으로 변환(기존 `?` 호출부 무수정 호환)하되 **내부 오류 상세는 HTTP 응답에서 제거하고 로그로만**(보안). 의도된 클라이언트 오류용 생성자 추가: `bad_request/unauthorized/forbidden/not_found`
  - **계획(ROADMAP Phase 8)**: PSA 파일 저장소(`FileStore` 트레이트 → 추후 S3, D-009 추후안 실현), 서비스/리포지토리 계층 분리(SoC — 핸들러에서 도메인 로직 분리), 자동 테스트 도입(도메인 순수 함수부터), SiteHooks 폐기(deprecation) 정책 명문화
- **방침**: 동작하는 뼈대를 한 번에 갈아엎지 않고 **점진 적용** — 갭이 큰 순서로 작은 단위 도입, 매 단계 `cargo check` 검증, 새 추상화마다 DESIGN-PRINCIPLES.md 현황표 갱신
- **대안**: 서비스/리포지토리 계층까지 한 번에 도입 — 거대 리팩터(post/admin/shop 전반)라 회귀 위험이 커 단계화. async-trait 크레이트 — dyn async를 깔끔히 하지만 의존성 추가 대비 이득이 작아 박싱 future 직접 사용
- **후속 (2026-06-13, 자동 테스트 — Phase 8)**:
  - **단위 테스트 14건** — `error`(예외 변환 상태코드/내부오류 은닉), `mail`(Mailer PSA: SmtpMailer/LogMailer is_enabled, LogMailer 무발송 Ok), `security`(client_ip XFF 위조 방지 3종), `handlers`(금지어), `admin`(UA 파싱). DB 불필요 순수 함수라 빠르고 안정적
  - **기능(통합) 테스트 — Spring식 구조로 전 기능 커버**: 사용자 요구("현재 구현된 모든 기능을 테스트하도록 설계를 스프링처럼"). 실제 PostgreSQL + HTTP 서버(임의 포트)를 띄우고 reqwest(쿠키 보존)로 end-to-end 검증
    - **공유 테스트 컨텍스트**(`tests/common/mod.rs`) = Spring의 `@SpringBootTest` + `TestRestTemplate` + 테스트 픽스처에 해당. `TestApp` 하네스 + 픽스처 헬퍼(`register`/`register_admin`/`create_board`/`write_post`/`create_product`/`post_form`/`csrf`/`user_point` 등). CSRF는 폼 HTML(숨은 필드/멀티파트 action 쿼리)에서, 캡차는 노출된 산술문제를 파싱해 계산
    - **기능별 슬라이스**(Spring의 컨트롤러별 테스트 슬라이스): `auth`(8) `posts`(8) `comments`(5) `permissions`(6) `shop`(6) `admin_content`(6) `extras`(6) `site_settings`(3) = **48건**(이후 D-035에서 증가). 회원가입/로그인/프로필/비번찾기, 글 작성·조회수·수정·삭제·목록·검색·비밀글·공지·추천·스크랩, 댓글·대댓글·삭제·좋아요·비밀댓글, 권한(관리자/레벨/읽기레벨/부관리자/차단), 상점(상품·장바구니·주문·재고·취소·입금적립·후기), 관리자(게시판·그룹·메뉴·페이지·FAQ·설문·회원포인트), 알림·쪽지·문의·RSS·사이트맵·헬스, 환경설정·금지어·도배방지를 모두 검증
    - **공유 DB 안정화**: 스키마 부트스트랩(`db::init`의 `ALTER ... IF NOT EXISTS`는 no-op이라도 ACCESS EXCLUSIVE 락)을 매 spawn마다 호출하면 병렬 테스트의 DML과 **데드락** → `OnceCell`로 프로세스당 1회만 실행해 해소. 전역 `site_settings`를 바꾸는 테스트(설정/금지어/도배)는 같은 바이너리 내 `Mutex`로 직렬화(다른 바이너리는 cargo가 순차 실행하므로 무간섭). 데이터 충돌은 고유 접미사(`uniq()`)로 회피
    - **DB 미가동 시 각 테스트는 조용히 skip**(자동 실행 훅이 빨갛지 않도록)
  - **테스트 가능화 리팩터**: `run()`에서 라우터+미들웨어 조립을 `pub async fn build_app(state, site_routes)`로 추출 — run()과 통합 테스트가 공유(DRY). 배경 워커(메일/유지보수)는 run()에 남김
  - **자동 실행**: `.claude/hooks/run-tests.sh`를 Stop 훅에 추가 — 작업 완료 시 `cargo test` 자동 실행, 실패하면 결과를 보여주고 블록(수동 클릭 테스트 대체). .rs 변경이 없으면 마커(`.claude/.last-test-ok`)로 빌드 skip. 통합 테스트용 dev-dependency: reqwest(배포 바이너리 미포함)
  - **현황(D-034 시점)**: 단위 14 + 기능 48 = **62건** 전부 통과(이후 D-035에서 단위 28/통합 49로 증가). 새 기능을 추가하면 해당 슬라이스(또는 새 `tests/<기능>.rs`)에 흐름을 더한다

## D-035: DDD-lite 계층 + TDD 워크플로 도입 (상점 컨텍스트 레퍼런스)

- **날짜**: 2026-06-13
- **배경**: 사용자 방침(2026-06-13) — "도메인 주도 개발과 테스트 주도 개발을 포함한 설계로 변경." 한 번에 전면 전환은 과설계 위험(D-026 KISS/최소의존)이라, **상점(주문) 컨텍스트를 레퍼런스로 먼저 적용**하고 효과를 보고 확대한다. D-034 Phase 8의 "서비스/리포지토리 계층 분리"의 구체화.
- **결정 (계층 = 헥사고날/포트-어댑터)**:
  - `crates/ondol-core/src/domain/` — **순수 도메인**(프레임워크/DB 무의존). `shop.rs`: 값 객체 `Money`(음수 불가)·`Quantity`(1 이상), `ShippingPolicy`(배송비 계산), `CartLine`, 애그리거트 `DraftOrder`(빈 장바구니/합계/배송비/총액 불변식), `OrdererInfo`(필수항목 검증+입금자명 기본값), `OrderError`
  - `crates/ondol-core/src/application/` — **유스케이스**. `place_order.rs`: 포트 `ShopRepository`(트레이트, `impl Future + Send` RPITIT — async-trait 의존성 없음, D-026), `PlaceOrderService`(주입된 repo+배송정책으로 주문 오케스트레이션), 결과 타입 `Placement`/`PlaceFailure`
  - `crates/ondol-core/src/infrastructure/` — **어댑터**. `shop_repository.rs`: `SqlxShopRepository`가 포트 구현(장바구니 적재 + 재고 차감/주문기록/장바구니비움 트랜잭션). 기존 checkout 핸들러의 SQL이 이리로 이동
  - **표현 층**: `handlers::shop::checkout`이 **얇은 컨트롤러**로 축소 — 폼→도메인 값 변환, `PlaceOrderService` 위임, 결과(주문id/빈장바구니/재고부족)를 라우팅만
  - 데이터 접근 하이브리드(D-003)는 어댑터 내부 구현 디테일로 캡슐화. PSA(D-034)의 포트/어댑터를 메일에 이어 영속 계층으로 확장
- **TDD**: 도메인 규칙 10건(값 객체·배송비·총액·불변식) + 유스케이스 4건을 **인메모리 가짜 리포지토리**로 DB 없이 단위 테스트(빠름). 기존 상점 통합 테스트 6건이 **리팩터 안전망**으로 동작(재배선 후 동작 보존 확인). 배송비 정책 end-to-end 1건 추가. 테스트 피라미드가 단위 쪽으로 이동(단위 14→28)
- **현황**: 단위 28 + 통합 49 = **77건** 전부 통과
- **확대 방침**: 효과가 확인되면 글/회원/포인트 컨텍스트로 같은 4계층 패턴을 점진 적용. 새 컨텍스트는 `domain/<ctx>.rs` + `application/<usecase>.rs` + `infrastructure/<ctx>_repository.rs` + 얇은 핸들러로 추가하고, 도메인/유스케이스는 TDD(테스트 먼저)로 작성
- **대안**: 전면 DDD 일괄 전환 — 게시판 CMS 스킬레톤엔 과설계라 컨텍스트 단위 점진 도입. async-trait 크레이트 — RPITIT(`impl Future + Send`)로 충분해 미도입(SiteHooks와 동일 패턴)

## D-036: 전체 코드베이스를 DDD + TDD로 점진 전환

- **날짜**: 2026-06-13
- **배경**: 사용자 방침(2026-06-13) — "도메인 주도 개발과 테스트 주도 개발을 포함한 설계로 전부 변경." D-035(상점 레퍼런스)를 전 컨텍스트로 확대한다.
- **결정**:
  - **이행 계획을 [DDD-MIGRATION.md](DDD-MIGRATION.md)로 관리** — 컨텍스트 인벤토리·단계 순서·체크리스트·완료 로그. 컨텍스트 단위로 점진 전환하며 매 단계 `cargo test` 검증
  - **전환 순서**: 상점✅ → 글(post) → 댓글 → 포인트(형식화) → 회원 → 알림/쪽지(포트만) → 관리자 컨트롤러 정리
  - **과설계 방지(중요)**: 진짜 도메인 규칙이 있는 컨텍스트(글/댓글/회원/상점/포인트)만 풀 4계층. 단순 CRUD(페이지/FAQ/문의/설문/배너)와 읽기 전용(검색/피드/통계)은 현행 유지하거나 리포지토리 포트만 — "전부"의 해석을 **로직이 있는 곳은 DDD, 없는 곳은 가벼운 일관성**으로 둔다. D-026(KISS/YAGNI)과의 균형
  - **TDD 규율**: 도메인/유스케이스는 테스트 먼저(가짜 리포지토리), 기존 통합 테스트가 리팩터 안전망
- **이유**: 일관된 구조로 추론·테스트·파생 사이트 확장이 쉬워진다. 단, 게시판 CMS 스킬레톤이라 무가치한 보일러플레이트는 피한다
- **대안**: 전 컨텍스트 일괄(동시) 전환 — 회귀 위험·리뷰 불가로 기각, 컨텍스트 단위 커밋. 모든 CRUD까지 DDD화 — 단순 CRUD엔 이득 없어 제외(위 과설계 방지)

## D-037: 블로그 스킨 (운영수준) — 게시판 인프라 재사용

- **날짜**: 2026-06-14
- **배경**: 사용자 요청 — "블로그 페이지를 운영수준의 기능으로." 별도 모듈 대신 **기존 게시판에 `blog` 스킨 추가**(D-014 스킨 개념 확장)로 글/댓글/카테고리/첨부/RSS/권한을 그대로 재사용(사용자 선택, DRY·D-026).
- **결정**:
  - **스킨**: `boards.skin`에 `blog` 추가(list/gallery/blog). 목록은 카드(대표이미지+제목+요약발췌+작성자+날짜+댓글수) + 사이드바 인기 태그 클라우드
  - **스키마**: `posts.summary`(요약), `posts.cover_image`(대표이미지 URL), `post_tags(post_id, tag)` 테이블 + tag 인덱스
  - **자동 파생(도메인 `domain/blog.rs`, 순수+TDD)**: 요약 미입력 시 본문에서 태그 제거 후 발췌(200자), 대표이미지 미입력 시 본문 첫 `<img src>` 추출, 태그는 쉼표 분리·트림·중복제거·개수(10)/길이(30) 제한
  - **글 작성/수정 통합**: 이미 DDD화한 NewPost/EditedPost에 summary/cover_image/tags 필드를 더하고, 응용 층(WritePostService/EditPostService)이 `blog::derive_fields`로 파생해 채움. 포트 시그니처는 불변(어댑터가 NewPost/EditedPost에서 읽어 posts 갱신 + post_tags 교체)
  - **상세(post_view)**: 태그 칩(→태그 페이지), 이전/다음 글, 같은 태그 관련 글, **OpenGraph 메타**(og:title/description=요약/image=대표이미지, canonical) — base.html `{% block head %}` 추가
  - **태그 페이지**: `GET /board/{slug}/tag/{tag}` — 해당 태그 글을 블로그 카드로 (board.html 재사용)
  - **보안**: 대표이미지/태그 URL은 사용자 입력이라 템플릿에서 변수 출력(자동 이스케이프)으로만 렌더 — `| safe` 미사용(XSS 방지). Tera가 `/`를 `&#x2F;`로 이스케이프해도 브라우저는 정상 디코드
- **검증**: 단위 6(발췌/첫이미지/태그파싱/파생) + 통합 5(자동 파생, 카드+태그클라우드, 태그칩+OG, 태그페이지 필터, 이전/관련글). 단위 106 / 통합 56
- **대안**: 독립 블로그 모듈 — 댓글/권한/RSS 중복 구현이라 기각. 태그를 posts에 CSV 컬럼 — 태그 페이지/집계 쿼리에 불리해 정규화 테이블 채택
- **후속 (2026-06-14, OG 전 상세 페이지로 확대)**: 사용자 요청으로 OpenGraph/canonical을 블로그뿐 아니라 **모든 상세 페이지**에 적용. base.html에 `{% block meta_description %}`(기본 site.description) 추가 → 상세 페이지가 오버라이드. 적용: ①게시판 글 상세(post_view, 블로그/일반 공통 — 요약/대표이미지는 모든 글에 자동 파생되므로 그대로 활용) ②상점 상품 상세(og:type=product, 이미지=/uploads/{image}) ③자유 페이지(page_view, 본문 발췌를 요약으로). 핸들러는 `site_url`을 컨텍스트에 주입. 통합 +2(상품 OG, 페이지 OG)

## D-038: 위키 기능 (운영수준) — 독립 컨텍스트

- **날짜**: 2026-06-14
- **배경**: 사용자 요청 — "위키 기능도." 게시판/블로그(글=순차 id) 모델에 맞지 않아(제목 식별·공동 편집·편집 이력·문서간 링크) **독립 컨텍스트**로 구현. DDD 패턴(D-036) 준수.
- **결정**:
  - **식별자 = 제목**: `/wiki/{제목}`(퍼센트 인코딩). 제목 정규화(공백 정리)가 곧 키. 슬러그 별도 없음(나무위키/위키백과 한국어 스타일)
  - **스키마**: `wiki_pages`(title UNIQUE, content, updated_at), `wiki_revisions`(page_id, content, editor_id/name, comment, created_at) + 인덱스. 저장 시 문서 upsert + 리비전 1건 기록(전 이력 보존)
  - **위키링크**: 본문(HTML)의 `[[제목]]` / `[[제목|표시]]`를 조회 시 앵커로 치환. 없는 문서는 `class="wiki-link new"`(빨간 링크). **href는 퍼센트 인코딩, 표시 텍스트는 HTML 이스케이프**해 XSS 방지(`| safe`로 출력하는 본문에 안전한 앵커만 주입). 도메인 `domain/wiki.rs`(extract_links/render_links/normalize_title/validate, 순수+TDD)
  - **편집 이력**: 역사(`/wiki/{t}/history`), 특정 판 보기(`/rev/{id}`), **되돌리기**(`/revert/{id}` — 과거 본문을 새 리비전으로 저장, 이력 유지)
  - **백링크**: "이 문서를 가리키는 문서"(content LIKE `[[제목]]`/`[[제목|`)
  - **권한**: 보기는 공개, 편집은 `wiki_edit_level` 설정(기본 2=회원) 이상 또는 관리자. 본문은 ammonia 정화 + 금지어 필터(D-021), 에디터는 Toast UI 재사용(이미지 업로드 API 경유)
  - **계층(DDD)**: 조회 시 링크 렌더 + 저장 시 검증/리비전은 `WikiService`+`WikiRepository`(domain/application/infrastructure). 이력/최근변경/목록/백링크 등 **읽기 전용은 단순 sqlx 핸들러**(D-036 — 과설계 방지)
  - **인덱스**: `/wiki` = 최근 변경 + 전체 문서 목록 + 제목 이동/생성
- **검증**: 단위 7(정규화/검증/링크 추출·렌더/이스케이프) + 4(유스케이스: 렌더·저장·빈내용) + 통합 5(생성·조회, 빨강→파랑 링크+백링크, 이력+되돌리기, 익명 편집 차단, 없는 문서 생성 안내). 단위 117 / 통합 62
- **대안**: 게시판 스킨으로 — 제목 식별·리비전·문서간 링크가 board/post 모델과 안 맞아 기각. 마크다운/위키 마크업 — 기존 Toast UI(HTML+ammonia) 재사용이 일관적이라 채택. 별도 slug 컬럼 — 제목 자체를 키로 충분(중복 정규화 회피)

## D-039: 라이프사이클 시각화 문서 (docs/LIFECYCLE.html)

- **날짜**: 2026-06-14
- **배경**: 사용자 요청 — 시스템 라이프사이클을 시각화한 HTML 문서를 두고, 라이프사이클이 바뀔 때마다 함께 갱신.
- **결정**:
  - `docs/LIFECYCLE.html` — 외부 의존 없는 단일 자기완결 HTML(인라인 CSS, D-026 이식성). 4단계(기동/요청처리/백그라운드/종료) + 미들웨어 양파 다이어그램 + DDD 핸들러 흐름 + 보안 계층 상세표를 도식화.
  - 출처는 `crates/ondol-core/src/lib.rs`(`run`/`build_app`/`core_router`/`shutdown_signal`)와 `security.rs`. 문서 상단에 최종 갱신일 표기.
  - **유지 규칙**: 다음 중 하나라도 바뀌면 이 문서를 같은 커밋에서 수정한다 — 미들웨어 계층 구성/순서, 기동 시퀀스(`run()`), `build_app()` 조립, 백그라운드 워커(주기/추가/삭제), 종료 처리, DDD 계층 흐름, 보안 계층 동작. CLAUDE.md에도 명시.
- **대안**: Mermaid/Graphviz — 렌더러/네트워크 의존이 생겨 파생 사이트 이식성(D-026)에 불리, 자기완결 HTML 채택. ARCHITECTURE.md 내 텍스트 다이어그램 — 시각성이 부족해 별도 HTML로 분리.

## D-040: 경량 인프로세스 WAF (모델 B) — 봇/스캐너 차단

- **날짜**: 2026-06-14
- **배경**: 기존 서비스는 nginx ↔ 앱 중간에 별도 WAF(DeepFinder)를 두고 봇 차단·로깅을 했다. Ondol에 동등 기능을 통합하는 방식을 검토 — 모델 A(외부 WAF 유지 + 협력 계약) vs 모델 B(앱 내 미들웨어). 외부 WAF가 없는 파생 사이트도 기본 방어선을 갖도록 **모델 B를 코어에 내장**하기로 결정(모델 A는 `TRUSTED_PROXIES` 신뢰 체인으로 이미 협력 가능, 후속 과제로 헤더 소비 여지).
- **결정**:
  - **최외곽 미들웨어** `security::waf_guard` — `ip_guard`보다 바깥, 모든 요청의 첫 관문. 요청마다 자동 실행(별도 프로세스/스케줄러 아님).
  - **규칙 3종**: 허니팟 경로(정확 일치, 403) · 악성 User-Agent(부분일치·대소문자 무시, 403) · IP당 분당 레이트리밋(429 + `Retry-After`). 모두 `site_settings` CSV로 운영(`banned_ips`와 동일 UX), `/admin/waf`에서 편집 → **재시작 없이 다음 요청부터 적용**.
  - **기본 시드**: 보편적 스캐너 함정 경로(`/wp-login.php,/xmlrpc.php,/.env,/.git/config`)만 기본 차단, UA 차단·레이트리밋은 오탐 방지 위해 기본 비활성(0/빈값).
  - **레이트리밋 상태**: 인메모리 `RateLimiter`(`Arc<Mutex<HashMap>>`, 고정 1분 윈도) — 단일 서버 전제. `build_app()`이 60초 주기 만료 청소 워커 spawn. 다중 인스턴스로 가면 인스턴스별 카운트라 공유 저장소 필요(Phase 6).
  - **DDD(D-036)**: 순수 판정은 `domain/waf.rs`(허니팟/UA/레이트 경계, TDD 단위), 미들웨어는 사실 수집 + DB I/O만. 규칙 로드는 `ip_guard`처럼 단일 쿼리(3키 IN). **fail-open**: 조회/기록 실패 시 통과(가용성 우선).
  - **로깅**: 차단을 `waf_events`(ip/ua/path/rule/action/ts)에 기록, `/admin/waf`에서 최근 200건 조회.
  - **면제 경로**: `/static·/uploads·/health·/favicon·/robots.txt`.
- **검증**: 단위 10(도메인 9: 파싱·UA·허니팟·레이트경계·면제 + RateLimiter 1) + 통합 5(기본 허니팟 차단+로그, 악성 UA 차단/정상 통과, 관리자 규칙 편집 즉시 반영, 비관리자 차단, 정상 요청 통과). 단위 127 / 통합 67.
- **대안**: 모델 A 단독(외부 WAF 전제) — 외부 WAF 없는 파생 사이트가 무방비라 기각. SiteHooks `waf_rules()` 훅 — 미들웨어가 SiteHooks를 못 보므로 상태 주입 복잡, 설정(`site_settings`) 주도로 충분해 보류. governor/dashmap 크레이트 — 의존성 최소화(D-026) 위해 std `Mutex<HashMap>`로 충분.

## D-041: SEO 강화 (상세 페이지 구조화 데이터 + SNS + robots/sitemap)

- **날짜**: 2026-06-14
- **배경**: 게시물·상품·블로그·위키 상세에 OG/canonical은 있었으나(D-037 후속) 리치결과·SNS·크롤링 대응이 부족. 사용자 요청으로 SEO 전면 강화.
- **결정**:
  - **JSON-LD 구조화 데이터**: 핸들러(post.view/shop.item/wiki.view)에서 serde_json으로 생성 — 게시물/블로그=`Article`, 상품=`Product`(offers price/KRW/availability + reviews 있으면 aggregateRating), 위키=`Article`(dateModified), 모두 `BreadcrumbList` 동반. `@graph`로 묶어 1개 스크립트.
    - **보안**: JSON-LD는 `seo::ld_json()`이 `<`/`>`/`&`를 유니코드 이스케이프해 `</script>` 탈출(XSS) 차단 후 `| safe` 출력 (사용자 입력 제목/요약 포함하므로 필수).
  - **SNS 공통 메타**: `partials/seo.html` 공용 파트셜 — OpenGraph(페이스북·카카오톡·네이버·라인·링크드인 공통 표준: og:title/description/type/url/image+alt/**site_name**/**locale=ko_KR**) + Twitter Card(summary_large_image). 4개 상세가 `og_*` 컨텍스트만 채우고 include. 기존 인라인 OG는 제거(DRY).
  - **검색엔진 사이트 인증**: `site_settings`의 `google_site_verification`/`naver_site_verification` → base.html이 값 있을 때만 메타 렌더. 관리 `/admin/settings`(SEO 섹션).
  - **meta robots**: base.html `{% block robots %}` 기본 `index,follow`. 비밀/임시저장 글·없는 위키·검색결과 페이지는 `noindex,follow`로 오버라이드.
  - **robots.txt**: `/robots.txt` 라우트 — `/admin·/profile·/messages·/cart·/checkout·/orders·/search·/drafts·/scraps` 제외 + Sitemap 위치.
  - **sitemap 개선**: 상품(`/shop/item/{id}`)·위키(percent-encode 제목) URL 추가, 게시물/위키에 `<lastmod>`.
  - **전역 site_url**: `page_context`가 `site_url`을 항상 주입(절대 URL 구성 일원화).
- **검증**: 단위 2(`ld_json` 스크립트 탈출 차단, `abs_url`) + 통합 6(게시물 리치메타, 상품 Product JSON-LD, 위키 색인/없는문서 noindex, robots.txt, sitemap 콘텐츠, 인증 메타 조건부 렌더). 단위 129 / 통합 73.
- **대안**: JSON-LD를 Tera 템플릿에서 생성 — `</script>` 이스케이프가 까다롭고 XSS 위험이라 핸들러(serde_json) 생성 채택. 자유 페이지(page_view)는 기존 인라인 OG 유지(요청 범위 외, 동작 정상).

## D-042: SEO 전 영역 커버 (홈/목록 + 사적 페이지 noindex + 중앙화)

- **날짜**: 2026-06-14
- **배경**: D-041은 상세 3종만 강화. 정작 유입·색인에 중요한 홈/목록이 비어 있고, 로그인·장바구니 등 사적 페이지가 무분별하게 색인 노출되던 문제. 사용자 요청으로 전 영역 + 페이지 기능까지 확대.
- **결정**:
  - **OG/Twitter/canonical/JSON-LD를 base.html로 중앙화**: 핸들러가 `og_title/og_desc/og_type/og_url/og_image`·`jsonld` 컨텍스트만 채우면 base가 일괄 렌더. 미설정 시 사이트 기본값(name/description/site_url)로 폴백 → **모든 페이지가 자동으로 기본 OG 획득**. 기존 `partials/seo.html`·상세 템플릿의 인라인 OG 제거(DRY). `site_url`은 `page_context`가 전역 주입.
  - **공개 페이지 보강 (A)**: 홈/게시판목록/태그목록/상점목록/위키인덱스/FAQ/자유페이지에 per-page og_title·canonical 주입. **목록 canonical은 쿼리(`?page/q/cat`) 없는 정리 URL** → 중복 색인 방지.
  - **홈 구조화 데이터 (B)**: `WebSite`(+ `SearchAction` 사이트링크 검색창) + `Organization` JSON-LD.
  - **사적/기능 페이지 noindex (C)**: 로그인·가입·비번찾기/재설정·프로필·쪽지·알림·스크랩·임시저장·문의·글쓰기/수정·장바구니·결제·주문내역·주문상세·위키 편집/이력/리비전 18종에 `{% block robots %}noindex,follow`. (검색결과는 D-041에서 처리)
  - **페이지 기능 (자유 페이지)**: 인라인 구버전 OG를 중앙 방식으로 통일(og_* 주입) — Twitter/site_name 일관 적용.
  - **canonical/OG URL은 autoescape 유지**: Tera가 `/`를 `&#x2F;`로 이스케이프하나 브라우저가 디코드하므로 무해. 위키 제목 등 사용자 입력이 URL에 들어가므로 `| safe` 미사용(XSS 방지). JSON-LD URL은 핸들러에서 serde_json 직렬화(`seo::ld_json`)라 안전.
- **검증**: 통합 +4(홈 WebSite/SearchAction, 목록 정리 canonical+쿼리 미포함, 자유페이지 OG, 사적페이지 noindex). 단위 129 / 통합 77.
- **대안**: 템플릿마다 OG 반복 — 중복·누락 위험으로 base 중앙화 채택. noindex를 핸들러 플래그로 — 템플릿 블록이 더 국소적이라 채택. 목록 페이지 self-referencing canonical(쿼리 포함) — 중복 색인 방지 효과가 약해 정리 URL 채택.

## D-043: 관리자 목록 공통화 — 페이지네이션 + 키워드 검색

- **날짜**: 2026-06-15
- **배경**: 관리자 목록 16종 중 회원은 전체 로드(상한 없음), 주문/신고/문의/WAF는 고정 `LIMIT 200`이라 그 이상은 볼 수 없고, 회원/주문/글에 검색이 없었음. 무한 증가 목록의 성능·운영성 개선.
- **결정**:
  - **공용 헬퍼** `handlers::paginate(page, total, per_page) -> Pager`(범위 보정 + offset/total_pages/prev/next) + 상수 `ADMIN_PER_PAGE=30` + 공용 파라미터 `ListQuery{page,q}`. 렌더는 `partials/pager.html`(필터 보존 base_url + prev/next/처음/끝).
  - **검색 + 페이지네이션**: 회원(아이디/닉네임/이메일 ILIKE), 주문(주문번호/주문자/입금자 + 기존 상태필터 유지), 글관리(제목/글쓴이 + 기존 게시판필터 유지). 각 핸들러는 동일 WHERE로 `COUNT(*)` 후 `LIMIT $n OFFSET $n`. 검색어는 바인딩(`$n`)으로만 — SQL 인젝션 차단(D-003).
  - **페이지네이션만**(고정 LIMIT 제거): 신고·문의·WAF 로그.
  - **보존**: 게시판/그룹/메뉴/페이지/FAQ/설문/팝업은 소규모(설정성)라 제외(과설계 방지, D-036 기조).
  - **필터 보존**: 검색 폼은 기존 필터를 hidden으로, pager base_url은 status/board_id/q(urlencode)+page를 모두 포함해 페이지 이동 시 조건 유지.
- **검증**: 단위 2(`paginate` 경계/보정) + 통합 3(회원 검색+2쪽 분할+결과없음, 비관리자 차단, 주문 주문자 검색). 단위 131 / 통합 80.
- **후속(미적용)**: 접속자(visitors)는 "최근 100건" 위젯 성격 + 30일 차트 집계가 얽혀 이번 범위 제외 — 필요 시 최근 목록만 별도 페이지네이션. 컬럼 클릭 정렬·CSV 내보내기도 후속 후보.
- **대안**: SeaORM Paginator — 검색 WHERE가 sqlx 원시쿼리라 sqlx COUNT+OFFSET로 통일. 커서 페이지네이션 — 관리 목록엔 페이지 번호가 직관적이라 오프셋 채택(규모상 충분).

## D-044: 통합 테스트 전용 DB 분리

- **날짜**: 2026-06-15
- **배경**: 통합 테스트가 `TEST_DATABASE_URL`→`DATABASE_URL`→기본값 순으로 폴백해 결국 **개발 DB(`ondol`)를 그대로 사용** → 회원/주문/위키 등 테스트 데이터가 개발 DB에 누적(Stop 훅이 매 작업마다 실행되어 가중). 격리 필요.
- **결정**:
  - 테스트는 **전용 DB `ondol_test`** 사용. 하네스(`tests/common/mod.rs`)의 기본값을 `ondol_test`로 바꾸고 `DATABASE_URL` 폴백 제거(개발 DB로 새지 않게). `TEST_DATABASE_URL`로 재정의 가능.
  - **자동 생성**: `ensure_test_db()`가 관리용 `postgres` DB에 접속해 `CREATE DATABASE`를 시도(중복/접속불가는 무시) → 별도 셋업 없이 파생 클론에서도 동작(D-026). 스키마는 기존 `SCHEMA_READY`가 `db::init`으로 1회 구성.
  - **신규 클론 편의**: `scripts/init-test-db.sql`을 docker-compose의 `/docker-entrypoint-initdb.d/`에 마운트 → 볼륨 최초 초기화 시 `ondol_test` 생성(기존 볼륨엔 미적용이나 자동 생성이 보완). `.env.example`에 `TEST_DATABASE_URL` 주석 문서화.
- **검증**: `ondol_test` 미존재 상태에서 `cargo test` → DB 자동 생성 후 211건 통과. 개발 DB(`ondol`)에는 더 이상 테스트 데이터가 쌓이지 않음 확인.
- **후속**: 기존 개발 DB에 누적된 과거 테스트 데이터(약 2천여 행)는 수동 정리 대상(개발 DB라 보존/초기화는 사용자 판단). 운영 DB는 영향 없음.
- **대안**: 트랜잭션 롤백 격리 — 하네스가 실서버를 띄워 커넥션이 분리돼 부적합. 테스트마다 임시 DB 생성/삭제 — 비용 큼, 단일 전용 DB로 충분(테스트는 고유 접미사로 행 격리).
- **전역을 보는 테스트는 직렬화(2026-06-25)**: 대부분의 테스트는 고유 접미사로 행 격리되지만, **전체 회원을 재평가하는 등업 재평가(`/admin/promotions/reevaluate`)** 와 전역 `site_settings`(`promotion_allow_demote`)를 쓰는 promotion 테스트는 공유 `ondol_test`에서 병렬 시 서로 경합(간헐 실패·지연). → `serial_test`(dev-dep) `#[serial]`로 해당 파일 테스트를 직렬화. 행 격리로 안 되는 "전역 상태 의존" 테스트의 표준 처리.

## D-046: 권한 등급 직관화 (숫자 레벨 위 이름 오버레이, 비파괴)

- **날짜**: 2026-06-15
- **배경**: 권한이 그누보드식 숫자 레벨 1~10이라 관리 화면이 `write_level: Lv.2`처럼 의미 불명. 게시판·회원·위키가 모두 이 숫자에 의존해 엔진 교체는 위험.
- **결정**: **숫자 1~10은 엔진으로 유지(모든 비교 로직 무변경 = 게시판 등 무파괴)**, 표시/입력만 이름화.
  - `permissions.rs`: 5단계 등급 `TIERS`(1 누구나 / 2 회원 / 5 우수회원 / 8 운영진 / 10 관리자) + `level_label(n)`(정확 일치 이름, 아니면 "이하등급(레벨 n)").
  - Tera 필터 `level_label` 등록을 `register_template_filters()`로 공용화 → `run()`과 테스트 하네스가 동일 사용(미등록 시 렌더 실패하므로 양쪽 필수).
  - 게시판 편집/회원 상세의 레벨 드롭다운은 **10개 값 보존**하되 라벨만 `level_label`로(데이터 손실 방지). 목록(게시판/회원)도 라벨 표시. 신규 설정(위키 레벨)은 `TIERS` 5단계 드롭다운.
- **검증**: 단위 2(`level_label` 정확/보간). 
- **대안**: 역할 enum 전면 교체 — 모든 레벨 비교·게시판 데이터 마이그레이션 필요로 기각(사용자 "무파괴" 요구). 드롭다운을 5개 값으로 축소 — 기존 레벨 3/4/6 등이 매칭 안 돼 저장 시 값 손실 위험으로 10개 보존.

## D-047: 위키 접근제어 — 작성/편집 분리 + 문서 잠금 + 승인 워크플로

- **날짜**: 2026-06-15
- **배경**: 위키 `can_edit`이 `레벨 ≥ wiki_edit_level`(기본 2=회원)뿐이라 로그인한 누구나 문서를 **등록**할 수 있었고, 설정 노출도 없었음.
- **결정**:
  - **작성/편집 레벨 분리**: `wiki_create_level`(새 문서, 기본 5=우수회원) ≥ `wiki_edit_level`(기존 편집, 기본 2=회원). `may_save(exists, is_locked)`가 잠금/존재/레벨을 종합 판정. 인덱스 "새 문서 작성"·신규 편집 진입은 작성 레벨로 게이트.
  - **문서별 보호(잠금)**: `wiki_pages.is_locked` — 잠긴 문서는 관리자만 편집(🔒 표시·안내). 문서 페이지에서 관리자가 `/wiki/{t}/lock` 토글.
  - **승인 워크플로**: `wiki_require_approval` 켜면 **비관리자의 기존 문서 편집**이 `wiki_revisions.pending=true`로 접수(라이브 본문 미반영) → 관리자 `/admin/wiki` 큐에서 승인(본문 반영) / 반려(삭제). 새 문서 작성은 이미 작성 레벨로 제한되므로 즉시 반영(대기-신규문서의 page_id 부재 문제 회피).
  - **설정 노출**: `/admin/settings`에 작성/편집 등급 드롭다운(D-046) + 승인 체크박스. 관리자 네비에 "위키" 추가.
- **검증**: 통합 +5(우수회원 작성 동선, 레벨2 작성 차단, 레벨2 기존편집 허용, 잠금 차단, 승인 대기→반영). 단위 133 / 통합 86 = 219 전부 통과.
- **대안**: 새 문서까지 승인 대기 — page_id 없는 대기 리비전을 위해 스키마 확장 필요해 보류(작성은 레벨 제한으로 충분). 위키 전용 권한 플래그(컬럼) — 기존 레벨 제도(D-046)로 일관 처리.

## D-048: 통합 그룹 권한 모델 (RBAC) — 직무별 스코프 관리

- **날짜**: 2026-06-15
- **배경**: 권한이 그누보드식 숫자 레벨 1~10뿐이라 ① 직관성 부족 ② **계단식이라 "상점만 보는 직원"에게 위키·회원 관리까지 침범**. 직무별로 배타적인 관리 권한 위임이 불가능했다. 사용자가 "최소침범 타협 말고 깔끔한 최선"을 요구 → 권한 모델을 그룹 하나로 통일.
- **결정**: **"사람은 그룹에 속하고, 권한은 그룹에 준다."** 그룹이 두 면을 가진다.
  - **순위(rank)**: 콘텐츠 접근(게시판 읽기/쓰기·위키)용. 계단식("이 순위 이상")이 자연스러운 영역.
  - **권한(Capability)**: 관리 행위용. **평면·배타적**(`shop`/`wiki`/`members`/… + `superadmin`) → 침범 없음.
  - 회원 실효값 = 가진 그룹들의 `rank 최댓값` + `capability 합집합`. `is_admin`은 **슈퍼관리자 단축**으로 보존(전부 허용) → 기존 관리자·테스트 무파괴.
  - **DDD/TDD**: 순수 판정은 `domain/access.rs`(`Capability` enum + `Access` 값객체 `has()`/`is_staff()`/`rank_at_least()`, 단위 테스트). 적재는 `auth::current_user`(그룹→caps/rank, sqlx). 적용은 핸들러 `require_cap(cap)`/`require_staff()`가 `require_admin`을 대체. RBAC CRUD는 로직이 단순해 application 서비스 없이 핸들러 직접(D-036 과설계 방지).
  - **스키마**: `member_groups`(name·rank·is_system·sort_order), `member_group_caps`(group_id·capability), `user_groups`(user_id·group_id). 시드: 손님(1)/회원(2)/우수회원(5)/운영진(8)/전체관리자(10, superadmin). 멱등.
  - **UI**: `/admin/roles`(그룹 CRUD + 권한 체크박스), 회원 상세에서 그룹 배정, 관리 네비는 보유 권한 메뉴만 노출. 콘텐츠 접근(게시판/위키)은 기존 순위 비교 유지 + 등급 이름 표시(D-046).
  - **게시판 관리자**: `boards.manager_id` 유지(게시판 스코프) + `boards` 권한 보유자는 전체 게시판 관리(`is_board_admin`).
- **마이그레이션(무중단)**: `is_admin=true` = 슈퍼관리자(그룹 불필요). 기존 회원 레벨은 콘텐츠 순위로 그대로 동작(`max(level, 그룹 rank)`). 스태프는 관리자가 그룹 배정으로 임명.
- **검증**: 단위 5(`Access`: 슈퍼함의/스코프 배타/스태프 판정/순위/문자열 왕복) + 통합 4(상점 스태프 스코프+네비 노출, 일반회원 차단, roles 권한 게이트, 그룹 생성→배정→권한 획득). 단위 138 / 통합 90 = 228 전부 통과.
- **대안**: 레벨 유지+관리만 RBAC(앞선 최소침범안) — 사용자가 깔끔한 통일을 원해 기각([[prefers-bold-clean-design]]). 콘텐츠 접근까지 그룹 집합 비교 — 게시판 권한 전면 재작성·마이그레이션 위험 커서 순위 유지(계단식은 콘텐츠에선 침범 아님). 역할 enum 전면 교체 — 무파괴 위해 is_admin 단축 보존.
- **후속(정합성, 2026-06-15)**: 관리 페이지 외에 raw `is_admin`으로 게이트되던 상점 행위를 권한으로 정렬 — 주문 상세 열람·후기 삭제를 `user.has(Capability::Shop)`로 변경(상점 스태프가 남의 주문/후기 관리 가능). 통합 테스트 +1(상점 스태프 주문 열람). post/comment의 `is_admin`은 "도배 방지 예외"라 슈퍼관리자 전용 유지.
- **후속(일원화, 2026-06-15)**: ①회원 상세의 수동 "레벨" 드롭다운 제거 → 순위는 **그룹 배정으로만** 관리(member_update의 level 직접 설정 폐지). ③가입 시 **'회원' 그룹 자동 배정**(그룹 관리 화면이 실제 회원 반영, 통합 테스트 +1). ④대시보드 통계 블록을 **권한별 노출**(스코프 스태프는 자기 영역만). ②게시판 접근 드롭다운을 **그룹 전용 + 폴백**으로 전환(`perm_groups` 순위값 옵션, 그룹에 없는 기존 값은 "(사용자 지정)" 옵션으로 보존 → 값 손실 없음, 통합 테스트 +1). ⑤는 D-049로 구현.

## D-049: 게시판 다중 관리자 (board_managers)

- **날짜**: 2026-06-15
- **배경**: 게시판 관리자가 단일 `boards.manager_id`라 한 게시판에 여러 명을 둘 수 없었다. D-048 RBAC와 함께 "회원 여럿을 특정 게시판 관리자로 임명"을 지원.
- **결정**:
  - `board_managers(board_id, user_id)` 조인 테이블. 기존 `manager_id`는 멱등 이관 후 **목록 표시용 대표값**으로만 유지(소스 오브 트루스는 board_managers).
  - **동기 유지 설계**: `is_board_admin`이 동기 함수(post.rs 등 다수 호출부)라 DB 조회를 넣으면 async가 전파됨. 대신 로그인 시 `current_user`가 **`CurrentUser.managed_boards`(관리 게시판 id 목록)를 미리 적재** → `is_board_admin`은 `u.has(Boards) || u.managed_boards.contains(&board.id)`로 **동기 유지**. (caps 적재와 동일 패턴)
  - 관리 UI: 게시판 수정에서 관리자 username을 **쉼표/공백 다건** 입력 → `board_managers` 교체. 목록은 "대표 외 N명".
- **검증**: 통합 +1(비관리자→배정→남의 글 삭제 가능). 기존 manager_id 직접 설정 테스트는 board_managers로 이관. 단위 138 / 통합 94 = 232 전부 통과.
- **대안**: `is_board_admin`을 async로 — 전 호출부 전파라 기각(D-048 #5에서 보류했던 이유). 게시판 관리를 그룹 단위로(특정 그룹=게시판 관리) — 회원 개별 임명이 더 직관적이라 username 다건 채택.

## D-051: 디자인 리뉴얼 — Modern Light 디자인 시스템

- **날짜**: 2026-06-16
- **배경**: 전반 디자인이 평범 → "전문 디자이너 수준"의 일괄 리디자인 요청. Modern Light 방향 채택(밝은 여백·부드러운 그림자·인디고 강조·라운드).
- **결정**:
  - **클래스명 불변** — `style.css`의 토큰(:root)과 컴포넌트 규칙만 교체해 전 페이지·기능 CSS(블로그/위키/관리/그룹/메뉴)에 일괄 적용. 템플릿 변경 없음.
  - **디자인 토큰화**: 색(인디고 #6366f1 강조, 슬레이트 텍스트, 소프트 경계) + **간격/라운드(--radius)/그림자(--shadow*)/포커스 링(--ring)**. 컴포넌트는 토큰만 참조.
  - **라이트 헤더**: 기존 다크 슬레이트 → 흰 유리(`color-mix`+`backdrop-filter`, 폴백 포함) 스티키 헤더. 하드코딩 `#fff`(로고/네비)를 토큰화해 테마가 헤더색을 제어.
  - 버튼/카드/테이블/폼/뱃지/탭을 라운드+소프트섀도+hover 트랜지션으로 통일. 코드블록은 다크, 포커스 링 전역.
  - **테마 일관성**: `dark.css`/`forest.css`를 새 토큰 세트로 재정의(다크는 그림자/링까지 오버라이드).
- **검증**: 정적 CSS 변경(코드 무관) — 빌드/테스트 무영향, 234건 유지. 시각 확인은 앱 기동 후.
- **대안**: Warm Editorial / Dark Pro / Refined Classic — 사용자가 Modern Light 선택([[prefers-bold-clean-design]]). 별도 CSS 프레임워크 도입 — 의존성 최소화(D-026)·기존 클래스 유지 위해 순수 CSS 토큰 시스템 채택.

## D-050: 트리(2뎁스) 메뉴 — 서브메뉴 드롭다운

- **날짜**: 2026-06-16
- **배경**: 헤더 메뉴가 1뎁스 평면뿐 → "메뉴 안의 메뉴"(서브메뉴) 요청.
- **결정**:
  - `menus.parent_id`(self FK, ON DELETE CASCADE, NULL=최상위) 추가. **2뎁스 고정**(상위 + 서브) — nav 드롭다운의 일반적·깔끔한 형태.
  - `page_context`가 평면 목록을 `MenuNode{ id,title,url,children }` 트리로 빌드해 `menus`로 주입. 헤더는 자식 있으면 hover/focus 드롭다운(`.submenu`).
  - 관리: 생성/수정 폼에 "상위 메뉴" 셀렉트(최상위 메뉴만 후보). 2뎁스 유지 가드 — `resolve_menu_parent`가 ①빈값/②자기자신/③비최상위 부모를 모두 최상위로 보정, 수정 시 **자식 있는 메뉴는 하위로 못 만듦**(3뎁스 방지).
- **검증**: 통합 +1(상위→하위 생성, 헤더 서브메뉴 렌더 + parent_id 확인). 단위 138 / 통합 96 = 234 전부 통과.
- **대안**: 무제한 깊이 재귀 트리 — nav UX·관리 복잡도 대비 효용 낮아 2뎁스 채택(필요 시 확장). 클릭 토글 드롭다운(JS) — 의존성 최소화(D-026) 위해 CSS hover/focus-within로 처리.

## D-052: 관리자 전용 레이아웃 — 별도 헤더 + 메뉴 바

- **날짜**: 2026-06-16
- **배경**: 관리자 페이지가 공개 사이트 헤더를 그대로 쓰고 메뉴 버튼을 본문에 넣어, 운영 화면과 공개 화면의 구분이 약했음. 관리자 헤더를 별도로 가져가고 버튼식 메뉴를 그 헤더 영역에 두자는 요청.
- **결정**:
  - `base.html`의 공개 헤더를 `{% block header %}`로 감싸 **교체 가능**하게 함(공개 페이지는 기존 그대로).
  - `templates/admin/base.html` 신설 — `base.html`을 상속하되 `header` 블록을 **관리자 헤더**로 오버라이드. 관리자 페이지는 `{% block content %}`만 채움.
  - 관리자 23개 템플릿을 일괄 전환: `extends "base.html"` → `extends "admin/base.html"`, 본문의 `{% include "admin/_nav.html" %}` 제거(이제 헤더에 위치).
  - 관리자 헤더는 `--c-primary-dark` 배경으로 공개(라이트) 헤더와 시각 구분, `top:0` 스티키. 테마 토큰 사용 → Dark/Forest에서도 자연 추종.
  - **메뉴 스타일**: 20개 항목을 **헤더 한 줄에 통합한 카테고리 드롭다운**(브랜드 + `대시보드`·`콘텐츠▾`·`회원▾`·`상점▾`·`운영▾`·`설정▾` + 계정메뉴)으로. 카테고리명 hover/focus 시 하위 항목 드롭다운(`.admin-drop`, 6px 틈 브릿지). 별도 메뉴 바 제거 → 세로 점유를 56px 한 줄로 축소. 권한상 항목이 0개인 카테고리는 숨김.
  - 부수: 헤더 트리 서브메뉴의 hover 끊김(상위-서브 사이 6px 틈) 수정 — `.submenu::before` 투명 브릿지.
- **검증**: 관리자 통합 테스트 25건(admin_content/admin_lists/permissions/rbac) 전부 통과 — 새 레이아웃 정상 렌더. 234건 유지.
- **대안**: 공개 헤더 위에 관리자 바만 덧대기 — 운영/공개 구분이 약해 기각. 관리자 페이지별 헤더 개별 정의 — 중복·표류 위험으로 단일 `admin/base.html` 채택([[prefers-bold-clean-design]]).

## D-053: 관리자 입력 요소 외형 일반화 + 관리자 회원 등록

- **날짜**: 2026-06-16
- **배경**: D-051이 입력 스타일을 `.form`/`.admin-search input`/`.role-head`로 좁게 한정해, 테이블 인라인 편집(게시판그룹/메뉴/글관리)·WAF 폼(`.form-block`)·admin-search의 `select`가 스타일을 못 받아 브라우저 기본 모양으로 노출. roles의 순위 입력은 `display:block` 상속으로 라벨과 줄바꿈됨. 또 관리자가 회원을 직접 등록할 수단이 없었음.
- **결정**:
  - **입력 외형 일반화**: `.list-table input[type=text|number|email]`·`.list-table select`·`.admin-search select`·`.form-block` 입력에 공통 테두리/패딩/포커스링 부여. **width는 강제하지 않음** → 인라인 셀의 inline 폭(택배사/송장/순서 등)과 상점 주문행을 깨지 않음(D-051 회귀 방지 유지). 체크박스 제외.
  - `.role-head input`을 `inline-block`으로 바꿔 "순위 [입력]"이 한 줄에 표시.
  - **관리자 회원 등록**: 공개 가입과 동일한 `RegisterMemberService` 유스케이스를 재사용(D-036), 단 `email_verified=true`로 즉시 활성. `POST /admin/members`(목록과 동일 경로, 메서드 분리). 실패 시 `members_page` 헬퍼로 목록을 에러와 함께 재렌더(`mail_page` 선례).
- **검증**: 통합 +1(`admin_creates_member`: 생성 + 중복 에러 재렌더). 관리자/목록/권한 테스트 회귀 없음.
- **대안**: 전역 `input/select` 스타일 — 상점 인라인 행 회귀 위험으로 기각(D-051 교훈). 회원 등록 전용 페이지 — 다른 관리 목록(그룹/메뉴)과 동일하게 목록 하단 인라인 폼으로 통일.

## D-054: 모바일 공개 헤더 — CSS-only 햄버거

- **날짜**: 2026-06-16
- **배경**: 공개 헤더(`.header-inner`)에 반응형 처리가 없어, 좁은 화면에서 로고·전체 메뉴·검색·계정이 한 줄(`height:60px`)에 안 들어가 세로로 깨졌음.
- **결정**:
  - `base.html` 헤더에 체크박스 토글(`#nav-toggle`) + 버거 라벨(`.nav-burger`) 추가, 계정 nav에 `.account-nav` 클래스 부여.
  - **JS 없이 CSS만** — `≤720px`에서 메뉴/검색/계정을 숨기고 ☰ 표시, `.nav-toggle:checked ~ ...`로 전체폭 패널을 펼침(검색→메뉴→계정 순). 기존 드롭다운이 CSS hover로 동작하는 것과 일관(D-026 의존성 최소화).
  - 터치 환경 위해 모바일 패널에선 서브메뉴를 hover 대신 **항상 펼쳐 인라인 표시**(들여쓰기). ☰→✕ 전환 애니메이션. 데스크톱은 미디어쿼리 밖이라 무변.
- **검증**: base.html 렌더 정상(permissions 등 통과). 정적 CSS/HTML 변경이라 동작 테스트 무영향.
- **대안**: 약간의 JS 햄버거 — 매끄럽지만 의존성 추가로 기각. 반응형 줄바꿈만(토글 없음) — 메뉴가 항상 펼쳐져 세로 점유가 커 기각.

## D-055: 통합검색에 위키 포함 + 위키 index 검색/작성 분리

- **날짜**: 2026-06-16
- **배경**: 위키 index의 "문서 제목 입력 → 이동"이 검색처럼 보이지만 정확 제목 점프라 혼란. 또 통합검색(`/search`)이 게시판 글만 검색해 위키 문서가 안 잡힘. 입력칸은 무스타일(`.form` 밖).
- **결정**:
  - **통합검색에 위키 포함**: `/search`가 `wiki_pages`(title/content ILIKE, 최대 30건)도 검색해 별도 "위키 문서" 섹션으로 표기. 위키는 공개 읽기(읽기 레벨 게이트 없음)라 행별 권한 필터 불필요. 헤더 통합검색도 같은 핸들러라 자동 포함.
  - **위키 index 입력 역할 분리**: 혼란스러운 "이동"을 제거하고, 입력칸을 **통합검색(`GET /search`)** 으로 전환. 새 문서는 별도 **"✏ 새 문서"** 버튼(제목 prompt → `/wiki/{title}/edit`)으로 분리. 입력칸 스타일 부여(`.wiki-go input`).
- **검증**: 통합 +1(`wiki_appears_in_global_search`: 저장한 위키가 검색에 노출 + 문서 링크). 위키 작성 동선 테스트 문구 갱신.
- **대안**: 입력을 "새 문서 전용"으로 — 사용자가 검색/작성 명시 분리를 선택([[prefers-bold-clean-design]]). 위키 전용 검색 페이지 — 통합검색 재사용으로 단순화.

## D-056: 위키 index — 위키 전용 검색 + 새 문서 입력란 (D-055 정제)

- **날짜**: 2026-06-16
- **배경**: D-055에서 위키 index 입력을 헤더와 동일한 **통합검색**으로 뒀더니, 헤더에 이미 통합검색이 있어 하단에 또 전역검색이 있는 게 부자연스러움. 또 새 문서를 `prompt()`로 받는 UX가 나빴음.
- **결정**(D-055의 해당 부분 대체, "통합검색에 위키 포함"은 유지):
  - 위키 index 입력을 **위키 전용 검색**으로 — `GET /wiki?q=`가 `wiki_pages`만 검색해 같은 페이지에 결과 표기(헤더 통합검색과 역할 분리). 핸들러 `index`에 `q` 파라미터 추가.
  - 새 문서는 제목을 먼저 정하지 않는다 — `✏ 새 문서` → **`/wiki/new` 에디터(제목 입력란 + 내용 에디터)** 가 바로 열리고, 제목·내용을 함께 입력해 등록(`POST /wiki/new` → 생성 후 `/wiki/{title}`). `edit.html`을 `is_new` 분기로 재사용. `/wiki/new`는 matchit에서 `/wiki/{title}`보다 정적 우선이라 'new'는 문서 제목 예약어로 거부.
  - 위키 도구 영역을 `.wiki-tools`(검색 폼 + 작성 폼)로 정리, 입력 스타일 부여.
- **검증**: 통합 확장(`wiki_appears_in_global_search`에 `/wiki?q=` 위키 전용 검색 + 빈 결과 안내 추가). 위키 12건 통과.
- **대안**: 위키 전용 검색 페이지 신설 — index에 `q` 파라미터만 추가해 재사용(단순화). 헤더 통합검색에서 위키 제외 — 전역 한 곳에서 다 찾는 이점 유지 위해 미채택.

## D-057: 외부 연동 API — 계층형 OAuth2 (클라이언트별 인증 정책)

- **날짜**: 2026-06-16
- **배경**: 외부 프로그램이 콘텐츠를 가져다 쓰고(읽기) 허용 시 글쓰기·주문까지 하도록 "앱 등록 → 키 발급 → 키로 호출"(페북/네이버식) API 요청. 상세 스펙은 [docs/API.md](API.md).
- **결정**:
  - **OAuth2 기반** 공개 API(`/api/v1`, JSON). 세션 웹 인증과 분리된 미들웨어.
  - **계층형 인증**: 읽기=Client Credentials(앱 토큰), 쓰기·주문=**클라이언트별 정책**으로 관리자가 `app`(앱토큰+서비스회원 귀속) 또는 `user`(Authorization Code 사용자 위임) 선택. 돈/신원 위험을 앱 단위로 통제.
  - **셀프서비스 앱 등록**(네이버/페북식): 회원이 `/developer/apps`에서 직접 앱 생성·시크릿(해시·1회노출·폐기). **읽기 스코프는 즉시, 쓰기·주문 스코프는 관리자 승인**(`/admin/api` 오버사이트·승인 큐). 셀프 앱은 `user` 모드 기본, `app` 모드는 관리자 승격. 회원당 앱 수 제한. 스코프: `board:read/write`, `wiki:read`, `shop:read/order`, `search:read`(위키 쓰기 제외).
  - **성숙 플랫폼 수준 보강**(전부 채택): 웹훅(HMAC·재시도), 멱등키(주문 중복방지), refresh 토큰, revoke/introspect, PKCE(공개 클라이언트), 레이트리밋 헤더·X-Request-Id·일관 에러, OpenAPI+개발자 문서, 샌드박스/테스트 모드, 앱 검증 메타, 앱별 CORS·시크릿 2개 로테이션, 개발자 대시보드.
  - **단계 구현**: Phase 1(토대+읽기+셀프서비스 등록+운영표준), Phase 2(사용자위임 PKCE/refresh + 쓰기·주문 + 멱등키 + 스코프 승인), Phase 3(웹훅 + OpenAPI/문서 + 대시보드 + 샌드박스).
  - **향후 선택 확장**(지금 구현 안 함, 확장 지점만): 과금/요금제/쿼터 티어, 상태 페이지, ML 이상탐지 — `api_request_log`·앱 메타를 충분히 깔아 나중에 얹기 쉽게. (docs/API.md §14)
- **상태**: 구현 진행 중. **Phase 1 완료** — (1a) 스키마/`Capability::Api`/`/api/oauth/token`(client_credentials)/`require_api` 미들웨어/읽기 엔드포인트/CSRF 면제/LIFECYCLE 반영; (1b) 개발자 셀프서비스 `/developer/apps`(생성·시크릿 1회노출·재발급·삭제, 읽기 즉시·쓰기 pending, 회원당 한도) + 관리자 오버사이트 `/admin/api`(목록·스코프 승인·정지). 통합 테스트 3건. **Phase 2a 완료** — `/oauth/authorize` 동의화면(웹·CSRF, 로그인 후 복귀), authorization_code+**PKCE(S256)**, **refresh** 토큰, `/api/oauth/revoke`·`introspect`(RFC 7009/7662), `api_auth_codes`. 통합 +1(동의→코드→토큰→introspect→refresh→revoke). **Phase 2b(쓰기) 완료** — `POST /api/v1/boards/{slug}/posts`·`/posts/{id}/comments`(board:write), **멱등키**(`Idempotency-Key`·`api_idempotency_keys` 재시도 중복 방지), 작성자 귀속(user 토큰=회원, app 토큰=서비스 회원), write_level 검사. 통합 +1. **Phase 2c(주문) 완료** — `POST /api/v1/shop/orders`·`GET .../orders/{id}`(shop:order), 카트 비침투 **트랜잭션 직접 생성**(재고 FOR UPDATE 차감·배송비·order_items), 멱등키 적용, 주문자 귀속. 옵션 상품은 후속. 통합 +1. **→ Phase 2 전체 완료.** **Phase 3b 완료** — `/api/openapi.json`(OpenAPI 3 스펙: 파라미터·요청본문·응답·태그·스코프 설명까지 채움), `/developer/docs`는 **커스텀 HTML**(좌측 앵커 목차 + 엔드포인트별 [필수·타입·설명 파라미터 표] + curl 요청 예시 + JSON 응답 예시)로 제공 — Redoc 룩이 안 맞아 직접 레이아웃 제어로 전환(`scroll-margin-top`으로 헤더 가림 방지). OpenAPI 스펙은 기계 가독용으로 유지·링크. 개발자 대시보드 앱별 호출·오류 통계(api_request_log 집계). 통합 +1. **Phase 3a(웹훅) 완료** — `api_webhooks`/`api_webhook_deliveries`, 개발자 웹훅 관리(`/developer/apps/{id}/webhooks`, 시크릿 1회 노출), 이벤트 발행(post/comment/order.created), **HMAC-SHA256 서명**(자체 구현)·**전송 워커**(20초 주기, 지수 백오프 재시도, reqwest 런타임 의존성 추가). LIFECYCLE에 워커 반영. 단위 +2(HMAC RFC4231·PKCE RFC7636), 통합 +1. 남음: 샌드박스/테스트 모드(단일 DB라 가치 제한적, 선택).
- **대안**: 단순 API 키(만료·표준성 약함) — 토큰 만료/표준성 위해 OAuth2 채택. 전체 사용자 위임 고정 — 내부 앱엔 과해 클라이언트별 정책으로 유연화([[prefers-bold-clean-design]]).

## D-058: 자동 등업(승급) 시스템

- **날짜**: 2026-06-17
- **배경**: 그누보드식 자동등업처럼, 활동(포인트·글/댓글)과 가입기간이 쌓인 회원을 더 높은 등급으로 자동 승급시키고 싶다. 권한 모델은 이미 D-046(rank 라벨)·D-048(그룹 RBAC)으로 정리돼 있어 그 위에 비파괴로 얹는다. 상세 설계는 [docs/PROMOTION.md](PROMOTION.md).
- **결정**:
  - **등업의 실체 = `user_groups` 행 추가**. rank 비교 로직(D-046)·게시판/위키 접근(D-048)을 한 줄도 바꾸지 않는다. 회원 실효 rank = 보유 그룹 rank 최댓값이므로 더 높은 그룹에 넣으면 접근 등급이 함께 오른다.
  - **규칙 테이블 `promotion_rules`**(그룹당 1개, UNIQUE): `min_points/min_posts/min_comments/min_days` 4조건을 **모두(AND) "이상"** 충족하면 대상 그룹 부여. `auto`(자동/관리자 승인 큐 경유)·`is_active` 토글. 시드: '우수회원'(rank5) = 3000pt/30글/50댓글/14일.
  - **이력 `promotion_history`**(kind: auto|manual|demote) — 감사·통지 근거·중복 방지. 강등 시 **자동부여(auto)분만 회수**, 관리자 수동 임명(manual)은 보호.
  - **순수 판정은 도메인**(`domain/promotion.rs`: `qualifies`/`best_promotion`/`should_demote`, TDD), **오케스트레이션은 응용**(`application/promote_member.rs::evaluate` 단일 진입점 — 포인트의 `points::give`처럼 등업도 한 경로로만). 비용 가드로 다음 단계 미달 시 조기 반환.
  - **트리거**: 글/댓글 작성 직후(handlers/post·comment), 로그인 직후(시간 조건 따라잡기), 관리자 전체 재평가(`/admin/promotions`). 전부 best-effort(실패해도 본 요청 불방해, 로그만).
  - **강등 토글**(`promotion_allow_demote`, 기본 off): 단조 증가가 기본. on이면 재평가 시 조건 미달한 자동부여 그룹 회수(+알림). **축하 포인트**(`promotion_bonus_point`, 기본 0).
  - **UI**: `/admin/promotions`(규칙 CRUD + 승인 큐 + 전체 재평가, `Capability::Members`), 회원 상세(다음 등급 진행 현황 + 수동 승급/강등 + 이력), 프로필 마이페이지("다음 등급까지" 진행 바), 설정(강등 토글·축하 포인트).
- **검증**: 단위 +5(`domain/promotion`: 4조건 경계/다단계 점프/현재이하 무시/비auto 제외/강등 판정). 통합 +5(`tests/promotion.rs`: 글 작성 자동등업, 조건미달 미등업, 규칙페이지 권한 게이트, 수동 승급+강등, 강등토글 on 재평가). 단위 145 + 통합 전 슬라이스 그린.
- **대안**: `users.level` 직접 증가 — D-048에서 "순위는 그룹 배정으로만"으로 일원화했으므로 그룹 부여 방식이 일관(레벨 컬럼 무손). OR 결합·게시판별 조건 — 직관성 위해 AND+전체합만, 후속 옵션으로 문서화. 야간 배치 워커 — 트리거(글/댓글/로그인/수동 재평가)로 충분해 보류(후속).

## D-059: 보안 점검 — 웹훅 SSRF 차단 + 그룹 부여 권한상승 차단

- **날짜**: 2026-06-18
- **배경**: 모의해킹(자체 보안 점검)으로 두 개의 고위험 취약점 발견. (SQLi는 전 쿼리 `$n` 바인딩으로 깨끗, 첨부 경로순회는 UUID 저장명+퍼센트 인코딩으로 안전, OAuth redirect_uri는 정확일치 화이트리스트, `oauth_return`은 `/oauth/authorize` 한정으로 오픈리다이렉트 없음 — 확인 완료.)
- **취약점 ①: 웹훅 SSRF (D-057)** — 개발자가 등록하는 웹훅 URL을 스킴만 검사(http/https)하고 대상 IP를 막지 않아, `http://169.254.169.254`(클라우드 메타데이터)·루프백·사내망으로 서버가 POST하도록 유도 가능. 워커 클라이언트가 리다이렉트도 추종(공인→내부 302 우회).
  - **수정**: `webhook_url_is_safe()` — 호스트의 **모든 해석 IP가 공인**이어야 통과(`is_global_ip`: 사설/루프백/링크로컬/CGNAT/예약/유니크로컬/IPv4-mapped 차단). **등록 시 1차 + 전송 직전 재검증**(DNS 리바인딩 대비, 실패 시 delivery `failed`). 워커 클라이언트는 `redirect(Policy::none())`. 단위 +2(호스트 파싱·내부주소 차단표).
- **취약점 ②: 그룹 부여 권한상승 (D-048/D-058)** — `Capability::Members`만 가진 스태프가 회원 상세의 그룹 배정/수동 등업, 등업 규칙 대상 그룹으로 **임의 그룹(=전체관리자 그룹)을 지정**해 자신/타인을 슈퍼관리자로 격상 가능(가진 적 없는 권한을 부여).
  - **수정**: `actor_may_grant_group()` — 슈퍼관리자가 아니면 **대상 그룹의 모든 capability를 액터도 보유**해야 부여 허용("없는 권한은 못 준다"). 적용: `member_groups_update`(부여 불가 그룹은 기존 배정 보존, 신설·박탈 모두 차단), `grant_group`(수동 등업·승인 큐), `promotion_save`(규칙 대상 그룹), `member_demote`(스코프 밖 박탈 차단). 권한 없는 콘텐츠 그룹은 종전대로 누구나 배정. 통합 +2(스태프의 슈퍼관리자 부여 차단 / 슈퍼관리자 정상 부여).
- **검증**: 단위 147 + 통합 전 슬라이스 그린. 단위 +2, 통합 +2.
- **잔여 권고 처리(후속 커밋)**:
  - **로그인 무차별 대입 완화** — `security::LoginThrottle`(인메모리, AppState 주입): **(IP, 아이디) 쌍**별 실패 5회 누적 시 15분 잠금(올바른 비밀번호여도 거부), 성공 시 즉시 해제. 키를 좁혀 계정 전체 잠금 DoS 회피. WAF 정리 워커가 만료 항목 함께 청소. 단위 +1, 통합 +1.
  - **토큰 평문 보관 제거** — 비밀번호 재설정/이메일 인증 토큰을 **DB에 sha256 해시로 저장**(원본은 메일로만, 조회 시 해시 비교). DB 유출 시 토큰 재사용 차단. (생성은 여전히 UUIDv4 CSPRNG·만료·단회용.)

## D-060: 라우팅 경계 정리 + 친절한 에러 페이지(404/5xx)

- **날짜**: 2026-06-18
- **배경**: 없는 경로(`/ss`)에 접속하면 `{"error":{"code":"invalid_token"...}}` JSON이 떴다. `/api/v1/*`의 `require_api`(Bearer 토큰) 미들웨어를 `.layer()`로 걸어 **매칭 안 된 경로(fallback)까지** 인증을 거친 탓. 또 미존재 페이지·서버 오류에 대한 사용자용 에러 화면이 없었다(평문 응답).
- **결정**:
  - **`route_layer`로 경계 고정**: `api_v1`의 `require_api`를 `.layer()`→`.route_layer()`로 변경 — 미들웨어가 **매칭된 `/api/v1/*` 라우트에만** 적용되고, 매칭 안 된 경로는 통과해 공통 fallback으로 간다. (API 주소에서만 API 인증·동작.)
  - **공통 404 fallback**(`handlers::not_found`): `/api/*`는 JSON(`{"error":{"code":"not_found"...}}`), 그 외는 HTML 에러 페이지.
  - **에러 페이지 미들웨어**(`handlers::error_page`, 라우터/fallback 바로 바깥=최내곽 레이어): 4xx/5xx 응답을 **웹 한정**으로 친절한 HTML 페이지(`templates/error.html`)로 변환. `/api`·`/static`·`/uploads`, 이미 HTML인 응답, `Accept`에 `text/html` 없는 클라이언트는 미변환(스킵). 평문 안전 메시지(AppError가 실은 `message`)를 페이지에 표시.
  - **에러 템플릿은 자기완결**(`base.html` 미상속): 메뉴/테마/세션·DB 컨텍스트 없이 `/static/style.css`만 링크 — 500/503(예: DB 다운)에서도 안전하게 렌더된다. 코드·제목·메시지만 받는 범용 페이지라 404/403/500/503/429 등 모두 처리.
- **검증**: 통합 +2(없는 웹 경로→HTML 404·`invalid_token` 아님 / 없는 API 경로→JSON 404). 기존 `rejects_missing_token`(매칭 라우트의 401)·전 슬라이스 그린(단위 148).
- **대안**: `AppError::into_response`에서 HTML 렌더 — 요청 경로를 몰라 API/웹 분기가 불가(JSON 클라이언트에 HTML이 샘). 미들웨어가 경로·Accept를 보고 분기하는 것이 깔끔. 에러 템플릿을 `base.html` 상속 — DB/세션 의존이라 장애 시 에러 페이지마저 실패할 위험으로 자기완결 채택.

## D-061: 관리자 목록/등록 분리 + 페이지네이션·검색 (점진 적용)

- **날짜**: 2026-06-18
- **배경**: 다수 관리 화면이 "등록 폼 + 리스트 + 인라인 수정"을 한 페이지에 섞어, 데이터가 늘면 무제한 로드·탐색 곤란. D-043(목록 공통화)을 받아 **데이터형 목록**은 리스트↔등록/수정 분리 + 페이지네이션 + 검색으로 개선한다.
- **결정**:
  - **분류**: ① **구조형(인라인 유지)** — 메뉴(트리)·게시판그룹·회원그룹/권한·등업규칙: 소수·관계 편집이 자연스러워 인라인 그대로. ② **데이터형(분리 대상)** — 상품·게시판·페이지·FAQ·설문·팝업배너·API앱: 리스트(페이저+검색) ↔ 등록(`/new`)·수정(`/{id}/edit`) 페이지 분리.
  - **공통 패턴**(회원 목록이 레퍼런스): 리스트 GET은 `paginate()`+`ListQuery`(page/q)+ILIKE `$n` 검색, 템플릿은 `.admin-search`+`partials/pager.html`(`base_url`에 필터 보존) + "+ 새 OO 등록" 버튼. 등록은 별도 `/new`(GET 폼+POST 생성, PRG). 수정은 기존 `/edit` 재사용/신설.
  - **번호 페이지네이션**: `paginate()`가 현재 페이지 중심 **최대 5개 번호 윈도(`pages`)**를 만들고 `partials/pager.html`이 `처음/이전 [1 2 3 4 5] 다음/끝`으로 렌더(현재 쪽은 `.page-num.active`). 전 관리 목록 공통 적용.
  - **B군 전체 완료**: 상품(`/admin/shop/products`, 상품명+카테고리필터)·게시판(이름/slug)·페이지(제목/slug)·FAQ(질문, **수정 페이지 신설**)·설문(질문)·팝업배너(각 제목, 한 페이지 두 리스트라 `pq/pp`·`bq/bp` 독립 검색·페이저)·API앱(이름/client_id). 각 목록은 검색+30/쪽, 등록은 `/new`(또는 팝업/배너는 `/popup/new`·`/banner/new`), 수정은 `/{id}/edit`(상품·게시판·페이지 기존 재사용, FAQ 신설).
- **검증**: 단위 +1(페이저 5개 윈도·슬라이딩). 통합 +2(`admin_lists.rs`: 상품 검색격리·2쪽분할·번호페이저·등록폼 분리 / FAQ 등록→수정 동선). 기존 콘텐츠 생성 테스트(`admin_content`·`shop`)를 `/new` 경로로 갱신. 단위 149 + 전 슬라이스(18 바이너리) 그린.
- **대안**: 전 페이지 일괄 분리 — 구조형(메뉴/그룹/권한)은 인라인이 더 직관적이라 분류해 제외(사용자 합의). 카테고리까지 분리 — 소수·검색 필터원이라 목록에 둠.

## D-062: bcrypt를 블로킹 풀로 격리 (인증 스파이크 응답성)

- **날짜**: 2026-06-18
- **배경**: bcrypt(DEFAULT_COST=12)는 CPU를 ~250ms 점유하는 **동기 작업**인데 async 핸들러에서 직접 호출했다. Tokio 워커 스레드(=코어 수)를 그 시간 동안 묶어, 인증 스파이크(동시 로그인·크리덴셜 스터핑) 시 무관한 읽기 요청까지 정체(이벤트 루프 굶김)된다.
- **결정**: `pwhash` 모듈(`hash`/`verify`)을 만들어 모든 비밀번호 해시/검증을 **`tokio::task::spawn_blocking`(전용 블로킹 스레드 풀)**에서 수행. async 워커는 `.await`로 반납돼 다른 요청을 계속 처리. 적용: 로그인 검증·가입·비번 재설정·프로필 변경·비회원 글/댓글 해시 및 삭제 검증·API 클라이언트 시크릿 발급/검증. **로그인 핫패스**를 위해 포트 트레이트 `MemberAuthRepository`/`MemberAccountRepository`의 `verify_password`를 동기→`async fn`(RPITIT)으로 전환(구현·호출부·가짜 리포지토리 동반 수정). 기동 시드(`db.rs`)의 bcrypt는 1회성·서빙 전이라 동기 유지.
- **효과/한계**: 인증 폭주에도 읽기 응답성 보존(무관한 요청 비차단). bcrypt **자체 속도·총 처리량은 불변**(코어 수에 묶임) — 격리일 뿐 "논블로킹화"가 아님. 트레이드오프: 호출부가 async가 되고 클로저가 입력을 소유.
- **검증**: 전 슬라이스(18 바이너리, 단위 149) 그린 — 로그인/가입/프로필/탈퇴/비회원작성/API 경로 모두 통과. `cargo build --workspace` 클린.
- **대안**: cost 하향(보안 약화로 기각). `#[async_trait]`(매크로) — 네이티브 async fn in trait(이미 사용 중)로 충분해 불필요. 동기 유지+전용 런타임 분리 — 과설계.

## D-063: 디자인 리뉴얼 2 — Editorial(Cohere 가이드 기반)

- **날짜**: 2026-06-19
- **배경**: 사용자가 받아둔 디자인 가이드(`docs/DESIGN.md`, Cohere 분석)가 마음에 들어 그 언어로 재구성. 화이트 캔버스 + 니어블랙/딥그린, 플랫(보더 기반), pill CTA, 디스플레이/본문/모노 타입 분할, 코럴 분류 칩. 평가용 목업(`docs/design-preview/`) 승인 후 마이그레이션.
- **결정(전략)**: **클래스 이름 불변, 토큰값+소수 컴포넌트 규칙만 교체** — 전 화면이 템플릿 수정 없이 전환(D-051 토큰 시스템 활용). D-051을 잇는 디자인 시스템 갱신.
  - **Phase 1(이번, 파운데이션)**: `:root` 토큰 재매핑(캔버스 화이트, primary 니어블랙 `#17171c`, 텍스트 ink, 헤어라인 보더) + 신규 토큰(coral/green/navy/stone/pale-green/blue/form-focus, 라운드 xs/sm/md/lg) + **그림자 토큰→none(플랫)**(드롭다운/모달용 `--shadow-lg`만 유지). 웹폰트(Space Grotesk/Inter/Space Mono) `base.html` 로드 + 폰트 토큰(한글 Pretendard 폴백). 타이포(헤딩=디스플레이·경량 400~500·타이트), 버튼(니어블랙 pill·플랫, danger 아웃라인), 칩·태그·badge(코럴/페일그린), 테이블 헤더(모노 대문자), 입력 포커스(보라 `--c-form-focus`), weight 800 잔재 경량화.
  - **Phase 2(완료)**: 템플릿 손질 — 홈 비로그인 **딥그린 가입 CTA 밴드** + **모노 kicker** 라벨, **다크 푸터 밴드**(전역 CSS, 테마 무관 고정 니어블랙 — dark 테마의 `--c-ink`가 밝아 깨지는 것 회피), `.band`/`.mono-label`/`.btn-on-dark` 클래스 추가. dark/forest 테마는 신규 accent 토큰을 `:root`에서 상속 + 그림자 평면화(`--shadow-sm/--shadow→none`)로 정합.
  - **Phase 3(완료, 일관성+선택분)**: ①검색류 입력 포커스 보라(`--ring-input`) 통일, 공개 `.page` 페이지네이션 pill화, 갤러리 hover 플랫화. ②**테마 완전 통일** — `--c-on-primary` 토큰 도입(primary 채움 위 글자색 토큰화: `.btn-primary`/`.page.current`/`.pager .page-num.active`), `.admin-header` 배경을 테마 무관 `--c-admin-band`(고정 니어블랙)로 분리 → dark 테마는 **니어화이트 CTA + 다크 글자**(editorial dark mode)로 정합, forest는 그린 CTA 유지. ③**상단 announcement bar** — `announce_text`/`announce_link` 설정(`SiteInfo`로 전역 노출), `base.html` 검정 스트립 + 닫기(localStorage, 문구 변경 시 재노출), 관리자 설정 UI. 통합 +1(공지 저장→노출→비우면 숨김).
- **검증**: CSS/폰트 변경이라 로직·템플릿 구조 무변경 → 전 슬라이스(18 바이너리) 그린, `cargo build` 클린. 시각 확인은 `?v=asset_version` 캐시버스트로 즉시 반영.
- **대안**: 새 "editorial" 테마로 비파괴 추가 — 사용자가 이 방향으로 전면 전환 원해 default 자체를 갱신(테마 시스템은 유지). 클래스 리네이밍 — 수십 템플릿 수정 필요해 기각(인플레이스 리스타일).
- **참고/제약**: Cohere 정품 폰트는 번들 불가·한글 미지원 → 폴백(Space Grotesk/Inter/Space Mono)+Pretendard. 마케팅 전용 컴포넌트(히어로/에이전트콘솔/뉴스레터)는 언어만 차용. 웹폰트는 Google Fonts CDN(오프라인 시 시스템 폴백).

## D-064: AI 글쓰기 보조 — PSA 추상화(로컬 LLM 포함) + 묶음 작성기 (구현 완료)

- **날짜**: 2026-06-20
- **배경**: 게시글·위키·상품·메일 작성을 LLM으로 돕고 싶다. 또 "여러 글을 각각 요약 → 묶어서 새 글" (map-reduce) 작성기가 필요. 자가호스팅 스켈레톤(D-026)이라 **로컬 LLM**도 되어야 함.
- **결정(아키텍처)**: 메일(D-034 `Mailer`)과 **동형의 PSA 트레이트** `AiWriter`(`src/ai.rs`) — 박싱 future로 dyn 호환(async-trait 무의존). 구현체: **`OpenAiCompatWriter`(기본, Chat Completions 형식 → 로컬 Ollama/vLLM·OpenAI·호환 게이트웨이 한 경로)** / `AnthropicWriter`(Claude 네이티브) / `DisabledWriter`(키 없으면 off). `AppState.ai`로 주입. 설정은 `ai::from_env`가 직접 읽음(`AI_PROVIDER/AI_API_KEY/AI_MODEL/AI_BASE_URL/AI_DAILY_LIMIT`, .env.example에 로컬·Claude 예시). reqwest는 `json` 피처 없이 serde_json으로 직렬화/파싱.
- **엔드포인트**(Step 0): `POST /ai/assist`(`handlers/ai.rs`) — 로그인 회원 게이트 + 사용자별 **일일 한도**(인메모리, 단일 서버) + CSRF/세션 계층 안. `task`(summarize|synthesize|draft|expand|proofread|title)+context+instruction → 한국어 프롬프트 구성 → 생성 텍스트 JSON. 키 없으면 503, 비로그인 401, 한도 429.
- **묶음 작성기 기획(확정 → 아래 Step 0~3에서 `/admin/compose`로 구현 완료)**: 전용 `/compose`, 소스=붙여넣기+**사내 글(공개) 선택**, **휘발성**(소스/요약은 서버 미저장, 최종은 임시저장 초안으로). 흐름: 소스별 요약(map) → 묶기(reduce, +제목/관점/지시) → 검토·편집 → 게시판/위키 초안. 발행은 **임시저장 초안 생성 후 편집 페이지로**(is_draft 재사용). 출력 `sanitize_html` 통과·자동게시 금지·사내 소스 출처 각주 옵션.
- **단계**: **Step 0·1·2·3 완료**.
  - **Step 3 완료** — ①**말투/길이 프리셋**(`tone`: formal/friendly/concise/blog, `length`: short/medium/long → `style_hint`로 프롬프트 지시 부가, compose UI 셀렉터). ②**2단계 reduce**(`synthesize` 입력 6000자 초과 시 `synthesize_long`: 요약 블록을 글자수 예산으로 그룹핑→그룹별 중간 합성→최종 합성, 토큰 한도 흡수·요청 1회 과금). ③**사용량 표시**(`quota_peek`로 증가 없이 (used,limit) 조회 → compose에 "오늘 N/M회" 배지).
  - **인라인 보조(전 화면 확장) 완료** — 공용 위젯 `static/ai-assist.js`(선언적 `.ai-bar` data 속성: textarea 또는 Toast 에디터 `window.__aiEditor` 대상, csrf는 `<meta csrf-token>`). `page_context`가 `ai_enabled` 공통 주입. 적용: **상품 등록/수정**(상세설명 생성/확장/다듬기 + 한 줄 소개 생성), **관리자 메일**(안내문 작성/확장/다듬기), **게시글 에디터**(초안/이어쓰기/다듬기/제목추천), **위키 에디터**(초안/단락확장/다듬기). 결과 처리: draft/expand=본문 추가, proofread/summarize=확인 후 교체, title=제목칸 채움+후보 안내. 전부 `/ai/assist` 재사용(권한·일일한도 동일).
  - **Step 1 완료** — `GET /compose`(작성기, 쓰기 가능 게시판 목록 + AI 활성 여부), 소스 카드(JS·휘발성: 원문→요약, `/ai/assist` 호출)→묶기(synthesize)→결과. `POST /compose/draft`: 합성/편집 결과를 평문→문단HTML(`sanitize_html`)로 **임시저장 초안 INSERT**(is_draft) 후 `/post/{id}/edit`로(검토·발행, 자동게시 X). 쓰기 권한(write_level/admin) 검사. 마이페이지에 진입 링크.
  - **Step 2 완료** — 사내 글 소스: `GET /compose/search?q=`(공개 게시글 read_level≤1·비밀/임시저장 제외 + 위키, JSON)·`GET /compose/source?type=post|wiki&id=`(본문 `strip_html` 평문 + 출처 URL). 위키 대상: `dest=wiki`면 본문/제목을 `/wiki/new?title=&content=`로 **프리필 이동**(검토 후 저장, 자동생성 X — `wiki::new_form`에 쿼리 프리필 추가). **출처 각주**: 사내 소스 URL을 모아 게시판 초안엔 `<ul>` 링크, 위키엔 "== 출처 ==" 목록으로 본문 끝에 옵션 표기.
  - **UX 개편 + 관리자 전용(2026-06-21)** — 인라인 고정 버튼(초안/확장/다듬기…) 묶음을 **단일 "✨ AI 글쓰기" 버튼 → 드래그 이동·닫기(✕/Esc) 가능한 레이어 팝업**으로 교체(`ai-assist.js` 재작성, `.ai-modal` CSS). 팝업에서 **자유 프롬프트**("니콘 ZR 카메라 설명 150자") 입력→생성→결과를 본문 삽입/교체·제목·한 줄 소개·복사로 적용(프리셋 칩은 입력 보조). 백엔드에 자유 프롬프트용 `prompt` task 추가(instruction=요청, context=선택적 참고 본문). **AI 보조는 관리자 전용으로 제한**: `page_context`의 `ai_enabled = is_enabled() && is_admin`(에디터 인라인 위젯·메뉴 링크 노출의 단일 기준 → 비관리자는 게시판/위키 등에서 버튼 자체가 안 보임), 백엔드도 `/ai/assist`·compose 4종 전부 `is_admin` 게이팅(비관리자 403/홈 리다이렉트). **작성기를 `/compose` → `/admin/compose`로 이동**(관리자 레이아웃 `admin/base.html` 하위, 라우트·폼·fetch·핸들러 리다이렉트 일괄 변경), 관리자 메뉴(운영)에 노출. 마이페이지의 일반회원용 AI 링크는 제거.
  - **묶기=원문 기본 + 길이 연동 토큰(2026-06-24)** — 두 가지 사용자 피드백 반영. ①**묶기는 요약이 아니라 원문을 묶는다**: compose `synthesize()`가 `.src-summary`(요약)만 모으던 것을 **소스별 (요약칸이 있으면 요약, 비어 있으면 원문)** 선택으로 변경 — 요약을 안 누르면 원문 그대로 묶인다. `synthesize` 프롬프트도 "여러 글의 요약 모음" → "여러 글(원문 또는 요약) … 핵심 내용을 빠짐없이 살려"로. 요약(map)은 긴 원문을 줄이는 **선택** 단계로 강등(UI 문구·요약 버튼 "요약(선택)"). ②**긴 글 중간 잘림 해결**: 생성 토큰을 호출부 하드코딩(1200/1400)에서 **길이 프리셋 연동** `max_tokens_for(length)`로(short 800 · 기본/medium 2000 · long 4096). `assist`·`synthesize_long` 최종합성에 적용, 중간합성도 1000→1500. 검증: 단위 +2(`max_tokens_scales_with_length`·`synthesize_prompt_mentions_original_text`).
  - **길이=프리셋+커스텀 토큰 + 검색 UX(2026-06-24)** — ①**길이 UI를 짧게/기본/길게/커스텀 + 토큰 입력박스로**: 프리셋 클릭 시 토큰값 자동 채움(800/2000/4096)·토큰을 직접 바꾸면 **커스텀**으로 전환, 토큰↔글자 추정 힌트 표시. 백엔드 `AssistForm.max_tokens: Option<u32>` 추가 + `effective_max_tokens`(커스텀 우선, `[200,8192]` clamp)로 `assist`·`synthesize_long` 적용. compose만 `max_tokens` 전송(인라인 위젯은 미전송→프리셋 폴백, 호환). ②**사내 글 검색을 Enter→검색 버튼**(`runSearch()`, Enter도 유지). ③**검색 소스는 목록 맨 위에 추가**(`addSource(src, prepend)`·`insertBefore`+`scrollIntoView`)로 스크롤 없이 즉시 확인. 검증: 단위 +1(`custom_max_tokens_overrides_preset_and_clamps`), 실서버 인증 렌더 확인.
- **검증**: 단위 +6(writer enabled/disabled·생성 오류, build_prompt의 prompt arm 본문참고 유무·스타일힌트), 통합 +6(비로그인 401·**비관리자 403**·관리자 미설정 503·compose 초안→편집·사내글 검색/로드·위키 대상 프리필·**비관리자 차단**). 전 슬라이스(19) 그린.
- **대안**: 브라우저에서 직접 LLM 호출 — 키 노출/통제 불가로 기각(서버측). 단일 OpenAI 어댑터만 — Claude 네이티브 품질 위해 둘 다. 작업 세션 DB 보존 — 휘발성으로 단순화(사용자 결정).

## D-065: 게시판 일괄 삭제 + 업로드 파일 비동기 정리(파일 삭제 잡큐)

- **날짜**: 2026-06-21
- **배경**: 관리자 게시판 목록에 일괄 삭제가 없었고, 더 중요하게 **게시판 삭제 시 디스크의 업로드 파일이 고아로 남는 문제**가 있었다. 기존 `board_delete`는 DB만 FK CASCADE로 지우고(`boards`→`posts`→`attachments`/`comments`), `uploads/attach/`·`uploads/editor/`의 실제 파일은 남겼다. 대량 첨부가 있는 게시판은 동기 삭제 시 요청이 오래 막힐 수도 있다.
- **현황 파악(중요)**: 업로드는 **게시판별 폴더가 아니라 용도별 폴더**다 — `attach/`(첨부, `attachments.post_id`로 글과 1:1), `editor/`(에디터 본문 이미지, `editor_images`는 `user_id`만 추적하고 본문 URL 스캔으로 글과 매칭, D-028), `avatar/`(아바타), 상품 이미지(`product.image`). 위키·블로그 본문 이미지도 같은 `/upload/editor-image` → `editor/`. 메일은 평문 textarea라 이미지 업로드 없음. 즉 경로/파일에 board_id가 없어 게시판 단위 정리는 **삭제 전 수집**이 필수.
- **결정**: 파일 물리 삭제를 **잡큐(`file_delete_jobs`) + 백그라운드 워커**로 분리(`mail_queue`·`maintenance`와 동형). 삭제 흐름:
  1. `file_jobs::enqueue_for_boards(pool, &ids)`를 **게시판 삭제 직전** 호출 — 대상 게시판 글들의 첨부 `stored_name`(kind=`attachment`)과 본문에서 참조된 에디터 이미지(kind=`editor`)를 잡큐에 적재(행이 CASCADE로 사라지기 전에 수집).
  2. 게시판을 삭제(DB는 즉시 CASCADE 정리, 응답 빠름).
  3. 워커 `file_jobs::process_queue`(30초 주기, ~~advisory lock `727_004`~~ → **D-180에서 claim 방식 병렬 처리로 전환**)가 배치(200건)로 파일을 지운다. `attachment`는 글과 1:1이라 무조건 삭제, `editor`는 **어떤 본문(글/페이지/팝업)에서도 참조되지 않을 때만** 삭제(복사로 공유된 이미지 보호 — D-028 고아 판정과 동일 기준)하고 `editor_images` 추적행도 정리.
- **적용 범위**: 단건 `board_delete`와 신규 일괄 `boards_bulk_delete`(공용 `IdsForm`, `Capability::Boards`, 체크박스 UI) 둘 다 동일 경로. 게시판그룹(D-043 패턴)·기타 일괄삭제와 UI 일관.
- **업로드 폴더 게시판별 구분(같은 작업)**: 게시글 첨부·에디터 본문 이미지를 **`uploads/<slug>/attach/`·`uploads/<slug>/editor/`** 로 저장하도록 변경(기존 용도별 평면 `attach/`·`editor/`에서). slug는 생성 시 `[a-z0-9-_]`·소문자·**불변**(board_edit이 변경 안 함)이라 폴더명으로 안전하고 경로 조작 불가. 적용: `save_attachments(board_slug)`(글쓰기/수정), 글 **복사**는 대상 게시판 폴더로, `editor_image`는 쿼리 `board` slug가 **DB에 존재할 때만** 그 폴더 사용(`post_form.html`이 전달) — 위키 등 게시판 없는 곳은 기존 `editor/` 유지. `stored_name`이 상대경로 진실원천이라 **기존 평면 파일도 그대로 서빙·삭제 호환**(마이그레이션 불필요). 고아정리(D-028)·파일 잡큐(D-065)는 `stored_name` 부분일치라 경로 형식 무관하게 동작.
- **검증**: 통합 +3 — 게시판그룹 일괄삭제, **게시판 일괄삭제→잡 2건 적재→워커 구동→첨부·미참조 에디터 이미지 물리 삭제·잡 정리**(실제 임시 업로드 디렉터리에 파일 생성해 확인), **첨부 업로드가 `<slug>/attach/`에 저장되는지**(멀티파트 HTTP). 이를 위해 `TestApp`에 `state` 노출(백그라운드 워커 구동용). 전 슬라이스 그린(289).
- **대안**: 동기 삭제(요청 중 파일 정리) — 대량 첨부 시 응답 지연·부분 실패 처리 곤란으로 기각. 에디터 이미지를 기존 D-028 시간기반 고아정리에만 맡기기 — 24h 지연이라 즉시성 부족, 잡큐로 즉시 정리하되 공유 판정은 동일 재사용. 폴더명에 board **id** 대신 slug — 사람이 읽기 쉽고 slug가 불변이라 충돌/깨짐 없음(사용자 요청 형식).

## D-066: 프레젠테이션 시스템 재설계 — 테마/스킨 패키지 + 워드프레스식 공유 + 헤드리스 (P1~P4 구현 완료)

- **날짜**: 2026-06-22
- **배경**: 현재 테마는 색상(CSS 변수)만 바꾸고 레이아웃은 `base.html`에 고정, 게시판 스킨은 `{list,gallery,blog}` 하드코딩(`board.html` 분기 + 핸들러 `if skin`). 사용자는 ①**테마=사이트 크롬(header/footer/aside) 레이아웃+디자인**, ②**스킨=게시판 레이아웃+디자인**으로 구분해 선택하고, ③**워드프레스처럼 디자인/레이아웃을 공유·설치**하며, ④선택 시 **Next/Vue 등 헤드리스**도 지원하길 원함.
- **결정(3계층 모델)**: ①**테마**(사이트 전역: base/header/footer/aside 레이아웃 + 디자인 토큰), ②**스킨**(게시판별: 목록/보기/쓰기 레이아웃 + 디자인), ③**렌더 모드**(`classic` 서버렌더 ↔ `headless` JSON API+외부 프론트, 사이트/게시판별 토글). 코어 템플릿은 항상 **폴백**(테마/스킨이 일부 slot만 채워도 동작 → 점진·비파괴). 베이스 스켈레톤(D-026) 철학과 정합: 파생 사이트는 코어 수정 없이 **패키지 교체**로 차별화.
- **패키지 포맷**: `themes/<id>/`·`skins/<id>/`에 `*.toml` 매니페스트(name/version/author/type=server|headless/slot/토큰) + `templates/`(코어 오버라이드) + `assets/`(=`/themes/<id>/assets/*` 서빙) + `preview`. 설치/활성 상태는 DB(`installed_themes`/`installed_skins` + 활성 플래그, `board.skin`은 패키지 id 참조).
- **워드프레스식 공유(확정: 핫스왑)**: 관리자에서 zip 업로드 설치 → 매니페스트 검증 → 디렉터리 적재 → **`arc-swap`로 Tera 무중단 재빌드·교체**(재시작 불요). export(zip)로 내보내기. 원격 레지스트리는 후순위. **보안 강점**: 테마가 Tera 템플릿(코드 실행 불가)이라 PHP 테마와 달리 RCE 구조적 불가 — 외부 테마 수용에 안전(자산 경로 탈출·용량만 검증).
- **헤드리스(확정: 풀 — 렌더모드 토글 + Next 스타터)**: D-057 확장으로 **완전한 공개 콘텐츠 API**(게시판/글/댓글/페이지/메뉴/디자인토큰/네비) + **CORS** + 공개 읽기. 사이트/게시판 `headless` 모드면 서버 렌더 생략(API only). 발행 시 **기존 웹훅(D-057 3a)으로 Next on-demand revalidate** 호출. **공식 Next 스타터**를 레퍼런스 헤드리스 테마로 동봉.
- **단계 계획**: **P1 ✅(2026-06-22)** — base.html을 partials(header/footer/aside)로 분해, `build_tera` 해석 체인(코어▶사이트▶활성테마▶스킨 네임스페이스), `handlers::skin_template`로 게시판 스킨 패키지 렌더(폴백), `installed_skins`/`installed_themes` + 관리자 선택, 예시 `skins/magazine`(데모용 `themes/editorial`은 default와 사실상 동일해 후속 제거 — 테마 레이아웃 오버라이드는 테스트 픽스처로 검증).
  **P2 ✅(2026-06-22)** — 패키지 자산 서빙(`/themes/<id>/assets`·`/skins/<id>/assets` ServeDir, base.html `theme_css`), **`arc-swap`로 Tera 무중단 핫스왑**(`AppState.tera: Arc<ArcSwap<Tera>>`, `reload_tera`), 관리자 `/admin/appearance`(zip 설치→매니페스트 검증→풀기, 테마 활성, 내보내기 zip, 삭제 — 전부 재시작 없이 즉시 적용; 경로 탈출 차단). 의존성 `arc-swap`/`zip`.
  **P3 ✅(2026-06-22, 핵심)** — 헤드리스 공개 부트스트랩 `GET /api/site`(토큰 불필요, **CORS**, 사이트 메타+네비 메뉴 트리+테마 디자인 토큰+렌더 모드), 관리자 **렌더 모드**(classic|headless) 설정, **공식 Next 스타터** `examples/next-starter/`(토큰→CSS 변수, ISR+온디맨드 revalidate 라우트). 잔여: 발행 시 웹훅→Next revalidate **자동 발행 연동**(현재 스타터에 수신 라우트+문서, Ondol 웹훅 등록으로 수동 연결)과 `/api/v1/*` 콘텐츠 응답 표준화/페이지네이션 확대는 후속.
  **P4 ✅(2026-06-22, URL 설치)** — 원격 공유: `/admin/appearance/install-url`로 공개 URL의 패키지 zip을 받아 설치(SSRF 차단=웹훅과 동일 공개IP 검증·리다이렉트 미추종, 재시작 없이 적용). 버전·업데이트 알림은 후속.
- **기존 자산 이관(2026-06-22)**: 내장 테마(default/dark/forest)를 `themes/<id>/`(theme.toml+assets/style.css) 패키지로, 내장 스킨(gallery/blog)을 `skins/<id>/` 패키지로 이관 — 이제 **모든 테마/스킨이 동일 패키지 구조**. `THEMES` 상수 제거, `installed_themes`/`installed_skins` 단일 기준. 코어 `board.html`은 깔끔한 기본 목록(list)만 남고 공통 툴바/페이저는 partial로 추출. 웹 UI 글 발행도 `emit_event("post.created")` → 헤드리스 revalidate 연동. **P2** — arc-swap Tera 핫스왑 + 관리자 테마/스킨 관리(설치/활성/미리보기) + zip import/export + 테마별 자산 서빙. **P3** — 공개 콘텐츠 API + CORS + 토큰/네비 엔드포인트 + 렌더 모드 토글 + 웹훅 revalidate + Next 스타터. **P4(선택)** — 원격 레지스트리/마켓·버전관리.
- **활성 테마 폴백 자가치유(2026-06-23)**: `site_settings.theme`가 **설치돼 있지 않은 테마**(예: 패키지를 외부에서 제거, 파생 사이트가 DB만 복제)를 가리키면 노출 시점에 `default`로 정규화한다 — 서버 렌더(`page_context`), 외형관리 라벨/드롭다운(`appearance::page`), 헤드리스 `/api/site`(theme·tokens) 모두 적용. UI 삭제(`appearance::delete`)는 이미 활성 테마를 default로 되돌리지만, 파일시스템에서 직접 제거된 경우(editorial 제거 후 잔존하던 `theme=editorial`)를 방어. 회귀 테스트 `missing_active_theme_falls_back_to_default`.
- **상세 설계**: [docs/THEME-SYSTEM.md](THEME-SYSTEM.md).
- **대안**: 테마에 색상만 유지(현행) — 레이아웃 교체 불가로 기각. 디렉터리+재시작 설치 — 단순하나 워드프레스식 미달, 핫스왑 채택(P2). 헤드리스를 공개 API만 — Next 스타터까지 포함이 도입 장벽을 크게 낮춰 풀 채택. 런타임 코드형 테마(플러그인) — Tera 한정으로 보안·단순성 우선.

## D-067: E2E 테스트 자동화 (Playwright) + 그 과정에서 발견한 멀티파트 CSRF 버그 수정

- **날짜**: 2026-06-23
- **배경**: 사용자가 "스크린샷만 찍어 단순 접속 확인 말고, 등록·수정·삭제 등 모든 액션을 실제로 수행하며 검증하고, 그걸 자동화(E2E)하는 매커니즘"을 요구.
- **결정**: `e2e/`에 **Playwright Test** 기반 E2E 스위트를 저장소에 정식 도입. 실제 브라우저로 폼 제출·JS(에디터·AI 모달)까지 포함해 검증한다. cargo 통합 테스트(서버 내부 로직)와 **상보적** — E2E는 렌더된 화면+사용자 액션 관점.
  - **구성**: `playwright.config.ts`(webServer로 `cargo run` 자동 기동/재사용 — 더미 SMTP env 주입으로 메일러 활성화, 순차 실행, 트레이스), `global-setup.ts`(관리자 로그인 storageState 1회 캐시), `helpers.ts`(login/register/captcha/editor/writePost/**adminContext**), 스펙 49개 = **118 테스트**(IMAP 게이트 3건 포함): smoke·auth·board-post·admin-board·admin-menu·wiki·shop·reports-inquiries·ai-gating·appearance·headless + profile(수정·비번변경·탈퇴·아바타)·post-actions(추천 게이팅·스크랩·임시저장·대댓글·복사)·admin-content(그룹·FAQ·페이지·포인트)·messages(2인 쪽지)·polls(설문 투표)·shop-order(체크아웃→주문→취소)·wiki-lock-revert(잠금/되돌리기)·roles(RBAC D-048) + **notifications**(댓글→글쓴이 알림 D-011)·**wiki-approval**(승인 워크플로 D-047)·**promotions**(자동등업 규칙→재평가→등업알림 D-058)·**mail**(발송 큐 적재 D-027, SMTP 미설정 시 skip) + **bulk-delete**(게시판·FAQ 일괄삭제)·**permissions**(쓰기 레벨 게이팅 D-019)·**secret-post**(비밀글 접근제어 — 작성자/관리자만)·**waf**(차단 UA 즉시 403 D-040) + **oauth**(개발자앱→client_credentials 토큰→공개 API D-057)·**seo**(게시글 JSON-LD+OG D-041)·**remember-me**(영속 쿠키 D-017)·**visitor-stats**(통계 차트 D-029)·**promo**(팝업·배너 D-023)·**email-flows**(인증 가입 게이팅+비번찾기 요청)·**email-verify-imap**(실제 인증 메일을 **IMAP**으로 받아 토큰으로 가입 완료 — `imapflow`/`mailparser`, IMAP_* 환경변수 게이트)·**shop-extras**(상품옵션→옵션주문→운송장→구매후기 D-033) + **password-reset-imap**(IMAP 재설정 라운드트립 D-017)·**comments-extra**(비밀댓글 접근제어+댓글 좋아요)·**board-features**(공지고정·카테고리·태그)·**errors**(404 친절페이지 D-060)·**waf**(허니팟 경로 403)·**attachment**(첨부 업로드/다운로드 + 에디터 이미지). **이 과정에서 잡은 실 버그**: 게시판 글 에디터 이미지 업로드가 항상 500(D-065 per-board 폴더 도입 때 `SELECT 1`(INT4)을 `i64`로 디코딩하던 타입 불일치) → `SELECT id`로 수정. **🟡 묶음**: **read-level**(읽기 레벨 게이팅 — 글 보기, D-019)·**guest-cart**(비회원 장바구니 로그인 병합 D-032)·**oauth-advanced**(쓰기 스코프 승인 워크플로 + 토큰 introspect/revoke D-057)·**order-lifecycle**(주문 재고 차감 + 상태전이 결제완료→배송중→배송완료 D-033)·**gallery-skin**(갤러리 스킨 렌더 D-066)·**multi-admin**(게시판 부관리자 읽기레벨 우회 D-049)·**mail-templates**(템플릿 편집 CRUD + IMAP으로 `{{nickname}}` 치환 실증 D-068).
  - **멀티 액터 패턴 + 컨텍스트 오염 주의**: 관리자+신규 회원을 함께 다루는 테스트는 spec의 `test.use`를 **빈 storageState**로 두고, 관리자는 `adminContext()`(테스트 안 새 로그인), 회원은 별도 `newContext`로 만든다. **이유(확정)**: `test.use({ storageState: ADMIN_STATE })`로 두면 `browser.newContext()`가 그 storageState를 **상속**해 회원 컨텍스트에 관리자 쿠키가 섞이고, 그 컨텍스트에서 회원 가입 시 가입 핸들러의 `session.cycle_id()`가 공유된 관리자 세션을 갈아치워 관리자가 로그아웃된 것처럼 보인다. (앞서 "회원 가입이 관리자 세션을 무효화"로 추정→"재현 불가 오진"으로 정정했으나, 최종적으로 **Playwright 테스트의 컨텍스트 storageState 상속 버그**로 규명됨. Ondol 세션 처리 자체는 정상.)
  - **원칙**: ①자기정리(고유 이름 데이터 생성→삭제로 dev DB 오염 최소화) ②순차 실행(공유 DB) ③**단일 컨텍스트 액터** — 한 브라우저에서 두 사용자 동시 로그인은 Playwright 컨텍스트 간 세션 간섭이 있어, 액션 테스트는 관리자 단독으로 수행(사용자 간 흐름은 cargo가 커버).
- **발견·수정한 버그(실 UI)**: 테마/스킨 **zip 설치 폼이 항상 403**. CSRF 미들웨어(D-016)는 **멀티파트 폼은 쿼리스트링의 `csrf_token`만 검사**(본문 미버퍼링)하는데, `admin/appearance.html` 설치 폼만 다른 멀티파트 폼들(post_form·shop_product_new)과 달리 `?csrf_token=` 쿼리가 빠지고 hidden 필드만 있었음(D-066 P2 도입 시 누락). → 폼 action에 `?csrf_token={{ csrf_token }}` 추가. E2E `appearance.spec.ts`가 이 회귀를 영구 차단.
- **대안**: cargo 통합 테스트만 유지 — 렌더/JS/실폼 경로(이번 CSRF 버그)를 못 잡아 기각. Selenium/Cypress — Playwright가 멀티 컨텍스트·트레이스·자동 대기에서 우위. 별도 테스트 DB 분리(D-044) — E2E는 자기정리로 충분, 차후 필요 시 분리.

## D-068: 메일 템플릿 관리 (시나리오별 제목/본문 + 변수 치환)

- **날짜**: 2026-06-24
- **배경**: 가입인증·비밀번호재설정 메일의 제목/본문이 핸들러에 하드코딩돼 있어, 문구 변경에 재컴파일이 필요했다. 관리자가 시나리오별로 제목·본문을 수정하고 이름·아이디 등이 자동 치환되길 원함.
- **결정**: `mail_templates` 테이블(scenario PK, subject, body) + 관리자 편집 UI(`/admin/mail/templates`). 발송 시 `crate::mail::render_template(pool, scenario, vars)`가 DB 템플릿을 읽어 `{{nickname}}`·`{{username}}`·`{{link}}`·`{{site_name}}`을 **단순 치환**(사용자 입력 본문이라 Tera 미사용 — 자동이스케이프/구문오류 회피)한다. 테이블이 비면 코드 기본값으로 폴백. 시나리오 화이트리스트(`MAIL_SCENARIOS`)만 저장 허용.
  - 적용: `handlers::user`의 가입인증·비번재설정이 하드코딩 대신 템플릿 사용. CSRF는 urlencoded 폼(본문 작아 버퍼링 한도 내)이라 hidden 토큰으로 충분.
  - 검증: E2E `mail-templates.spec.ts` — 관리자 편집 CRUD + **IMAP으로 실제 발송 메일의 `{{nickname}}`이 실제 닉네임으로 치환됨을 실증**(env 게이트).
- **대안**: site_settings 키로 저장 — 다행(멀티라인 본문)·시나리오 확장에 테이블이 깔끔해 기각. Tera 렌더 — 본문이 평문 메일이고 사용자 편집이라 단순 치환이 안전·예측가능해 채택.
- **시스템 발송 지점**: 코드에서 메일을 자동 발송하는 곳 — **가입 인증**(`user.rs`)·**비밀번호 재설정**(`user.rs`)·**주문 완료**(`shop.rs`, 아래 참조). 그 외 알림(문의 답변·주문 상태변경·댓글 등)은 전부 **앱 내 알림**(notifications)이라 메일이 아니다. 관리자 회원 메일 발송은 임의 문구라 템플릿 미적용. 새 트랜잭션 메일을 추가하면 `MAIL_SCENARIOS` + 시드 한 줄로 템플릿화한다.
- **관리자 회원 메일 다중 수신자(2026-06-24)**: 발송 폼을 단일 select에서 **전체 체크(all) + 회원 체크박스 다중선택(ids)** 으로 변경. 핸들러는 `axum_extra::extract::Form`으로 `Vec<i64>` 수신(반복 키, D-043 패턴). all 미체크 시 선택 회원에게만, 미선택이면 안내. E2E `mail.spec.ts`(2건 적재 + 미선택 안내).
- **주문 완료 메일(`order_complete`, 2026-06-24)**: 체크아웃 성공 후 구매자 이메일로 주문 완료 메일을 발송한다. 인증/재설정 메일이 **직접 발송**(사용자가 링크를 기다림)인 것과 달리, 주문 완료는 시급하지 않아 **메일 큐(`mail_queue`)에 적재**해 60초 워커가 보내도록 했다(체크아웃 응답성 유지·발송 실패가 주문을 막지 않음). 변수: `{{nickname}}`·`{{order_no}}`·`{{total}}`·`{{link}}`(주문 상세 URL)·`{{site_name}}`. 이메일 미등록 회원은 자동 건너뜀. 검증: 통합테스트 `shop.rs::order_complete_queues_buyer_mail`(주문 후 큐에 주문번호 치환된 메일 적재 확인).
- **E2E 커버리지 확장(2026-06-24)**: 잔여 갭 4종을 채워 **123 테스트(51 스펙)**. `order-mail`(주문→구매자 메일 큐 적재), `webhook-ssrf`(웹훅 등록 시 메타데이터/사설/루프백 IP 차단 + 공인 IP 등록, D-059 실증 — DNS 비의존 IP 리터럴로 결정성 확보), `rss-comment-report`(RSS 피드 item 노출 D-041 + 타인 댓글 신고→관리자 신고목록), `manual-promote`(회원 상세에서 수동 등업/강등 이력 D-058). 댓글 신고 폼은 작성자 본인에게 숨겨지므로(자기 댓글 신고 방지) 멀티 액터로 검증.

## D-069: 관리자 업로드 파일 관리 (갤러리 + 삭제 표기 정책)

- **날짜**: 2026-06-24
- **배경**: 에디터 본문 이미지·게시글 첨부파일을 관리자가 한눈에 보고 검토·삭제할 수단이 없었다. 또 삭제 시 기존 게시물에서 어떻게 보일지(엑박/흔적)에 대한 정책이 필요했다(사용자 요청).
- **결정(UI)**: `/admin/uploads`(콘텐츠 메뉴, `Capability::Boards` 게이트) — **갤러리 그리드** + 탭(에디터 이미지/첨부파일). 각 항목에 썸네일·업로더·일시·**사용처(참조 글) 링크**·검토(원본/다운로드)·삭제. 사용처는 본문 `LIKE` 검색(에디터)·`post_id` 조인(첨부)으로 표기. 페이지네이션(D-043).
- **결정(삭제 표기 — 두 종류가 다름)**:
  - **에디터 이미지** = 파일+추적행(`editor_images`) 삭제. 본문 HTML의 `<img src="/uploads/…">` URL은 **건드리지 않고**, `/uploads` ServeDir에 **`fallback`(주의: `not_found_service` 아님 — 그건 상태코드를 404로 덮어써 이미지가 안 뜸)** 으로 폴백 핸들러를 달아 **이미지 확장자 요청이면 "삭제된 이미지입니다" SVG 플레이스홀더를 200으로** 반환(비이미지는 404). 본문 미수정·되돌리기 용이.
  - **첨부파일** = **소프트 삭제**: 물리 파일만 지우고 `attachments.deleted_at`을 채워 행은 보존. 글 첨부 목록엔 "삭제된 파일입니다"(취소선) 표기, 다운로드는 **410 Gone**(파일 없음에 의한 500 방지). 목록 썸네일 쿼리는 `deleted_at IS NULL`로 제외.
- **대안**: 본문을 텍스트로 치환(영구 변경·복구 불가)·엑박 방치 → 기각. 첨부 하드 삭제(흔적 없음) → 흔적 보존이 운영상 유리해 소프트 채택(사용자 결정).
- **검증**: 통합테스트 `uploads.rs` 4건 — 첨부 소프트삭제(행 보존+파일 삭제+410+본문 표기)·에디터 삭제(행/파일 제거)·플레이스홀더 폴백(이미지 200 SVG/비이미지 404)·비관리자 접근 차단.

## D-070: AI 장편 저작 스튜디오 (설계 확정, 미구현)

- **날짜**: 2026-06-24
- **배경**: 카테고리화된 게시판 글을 로컬 LLM으로 "연관된 다음 글"을 이어 생성해 **책 한 권 분량(한국어 ≈ 10만~14만 자)** 을 만들고 싶다. 그러나 로컬 LLM은 입력 컨텍스트(8K~32K)·출력 토큰(2K~8K)이 작아 책 전체를 한 번에 다룰 수 없다.
- **결정(방향) — 독립 저작 서비스**: 게시판 CRUD와 결합하지 않는 **독립 도메인 'AI 저작 스튜디오'**. 게시판/카테고리/글에 매핑하지 않고 책 자신의 구조(부/장/절)를 가진다. 자체 도메인(`book_*`)·라우트(`/studio`)·권한(`Capability::Studio`). **게시판은 여러 출력처 중 하나**일 뿐 — 발행(export)은 어댑터(마크다운 기본/게시판/위키/향후 EPUB)이고 안 해도 스튜디오 안에서 완결(사용자 명시: "별도 서비스로 이해").
- **결정(전문 저작 = 기획 단계 1급화)**: 본문 품질은 집필 전에 무엇을 정하느냐가 좌우한다. **프리프로덕션**을 1급으로: 작품 메타·로그라인·시놉시스(공통), **캐릭터 시트**(동기/결핍/아크/관계)·세계관/설정·**플롯 구조**(3막/영웅서사 등 비트)(픽션), 논지·개요(논픽션). AI가 초안 제안→사람이 편집·확정→모든 생성의 컨텍스트(바이블)로 주입.
- **파이프라인(4단계+게이트)**: ①기획 ─확정─▶ ②목차 ─확정─▶ ③집필(섹션 1개=생성 1회를 50~100회, 백그라운드 잡, 누적 요약·관련 캐릭터/설정만 주입) ─▶ ④교정·발행.
- **결정(확정된 갈림길, 2026-06-24)**: ①**픽션·논픽션 동시 지원**(1차부터, `kind`로 기획 항목만 분기). ②**발행 = 마크다운+PDF 기본 + 게시판 + 위키(옵션)**. **게시판 발행은 "요약본 본문 + 전문(PDF·마크다운) 첨부"** — 게시글 `TEXT`에 책 1권이 DB상 들어가도 한 페이지 렌더가 브라우저/모바일/에디터에 불리해 UX가 나쁨(사용자 결정). 책 1권=게시글 1개(본문=표지+목차+시놉시스+장별 요약, 첨부=PDF+md, D-069 첨부 재사용), 장별 연재는 2차. ③**전문 용어는 초등학생도 알 수 있는 쉬운 주석을 UI·문서에 필수**(BOOK-STUDIO.md §0 용어표 — 로그라인/시놉시스/캐릭터 아크/플롯 비트/3막·영웅의 여정/바이블 등).
- **기술 모범안(확정 제안, 검토 요망 — 사용자가 best practice 제시 요청)**: 권한=신규 `Capability::Studio`(독립 서비스). 워커=전용 저작 워커(별도 advisory lock·동시성 1, 분 단위로 길어 메일/파일 60초 통합 워커와 분리). RAG=MVP 키워드→2차 pgvector+로컬 임베딩(`nomic-embed-text`). 휴먼인더루프=기획·목차는 사람 확정→본문 자동 일괄→사후 섹션 검토(매 섹션 승인은 비현실적). **PDF 엔진=인쇄 최적화 HTML(브라우저 PDF, 의존성 0)+서버 파일은 Typst CLI(단일 바이너리·한글/이식성, 경로 .env)**, 미설치 시 md+인쇄HTML 폴백. 코드 경계=`ondol-core` 내 독립 모듈(`book/`)로 시작, 게시판 결합 금지, 향후 크레이트 분리 가능.
- **자산 재사용**: `AiWriter`(로컬=`OpenAiCompatWriter`), `synthesize_long`(요약), `max_tokens` 프리셋(D-064), 잡큐 워커 패턴, 첨부 인프라(D-069).
- **UI 목업**: [docs/BOOK-STUDIO-MOCKUP.html](BOOK-STUDIO-MOCKUP.html) — 클릭형 화면 프로토타입(파이프라인·기획·캐릭터·캐논/복선·목차·집필진행·섹션버전·토큰예산 다이얼·컨텍스트 조립·발행, 더미 데이터).
- **상세 설계**: [docs/BOOK-STUDIO.md](BOOK-STUDIO.md) — 용어 쉬운풀이(§0)·데이터 모델(`book_projects`/`book_characters`/`book_lore`/`book_plot_beats`/`book_nodes`/`book_bible_decisions`/`book_jobs`/`book_exports`)·기획 단계·컨텍스트 조립·토큰 예산표·발행 어댑터·UI 플로우·로드맵(MVP→결정누적+키워드RAG+게시판발행→임베딩RAG+위키).
- **설계 검토 보강(2026-06-24, A~E)**: ①**일관성 2층 구조**(§3.5) — 롤링 요약만으론 장편 후반 디테일이 흐려져 캐릭터 변질·복선 미회수가 생긴다. **캐논(불변 정전: 원문 그대로 항상 주입)** + **복선 추적(open threads: 회수까지 유지·발행 전 미회수 경고)** + **연속성 점검**(규칙→LLM)을 롤링 요약 위에 얹는다. ②**모델 설정을 D-064와 완전 분리**(§B) — 프로젝트별 `book_model_config`(provider/model/base_url·role별 planner/writer/summarizer/embedder 분리, 외부+로컬 혼합 가능), API 키는 DB 평문 대신 **env 이름 참조**. 전역 `state.ai`(D-064) 미사용, 프로젝트 설정으로 writer 생성. ③**수정 파급 모범안 + 버전 보관**(§C) — 모든 재생성/편집은 `book_node_revisions`에 스냅샷(되돌리기). N절 수정 시 하류는 `stale` 표시만(본문 보존), 사용자 3택(유지/요약만 갱신/하류 재생성) — **자동 전체 재생성 안 함**. ④발행 PDF는 인쇄HTML 1차/Typst 2차(제안대로). ⑤**운영 모범안**(§E) — 잡 `heartbeat_at` 타임아웃 reclaim으로 중단·재개, `target_chars`를 목차에서 절별 배분(미달 시 이어쓰기 1회), 품질 게이트(길이·중복·주제이탈 규칙 점검→1회 재시도→needs_review).
- **진입점 & 권한 자동 세팅(2026-06-25)**: 진입 링크는 **권한 보유자에게만 조건부 노출**(관리자=관리자 네비, 작가 그룹=공개 헤더 사용자 드롭다운; 템플릿 `"studio" in user.caps or user.is_admin`, D-064 노출 패턴) + **새 탭(`target="_blank" rel="noopener"`)** 으로 풀스크린 워크스페이스 열기(강제 팝업창 미사용). **권한은 DB 재초기화 시 자동 보유**: `Capability::Studio`를 enum+`access::ALL`에 추가만 하면 — `is_admin`→`SuperAdmin` 함의(`Access::build`)·`SuperAdmin`은 모든 cap 통과(`Access::has`) — 새 DB의 기본 관리자(D-027)가 별도 시드 없이 즉시 보유, RBAC UI에도 자동 노출되어 작가 그룹 부여 가능. 수동 권한 세팅 불필요.
- **접근 주체 & 통합 모델 확정(2026-06-25)**: 접근 = **권한 기반**(`Capability::Studio`) — 기본 관리자, RBAC(D-048)로 '작가 그룹' 부여 시 확장. 코드 변경 없이 *관리자만/그룹만/회원 다수* 를 설정으로 커버(뼈대 D-026). 남용 방지로 **사용자별 동시 프로젝트 수 + 일일 생성 할당량**(D-064 daily_limit 확장), 워커 동시성 1 FIFO. 통합 = **독립 도메인 + 공유 셸(B안)**: `base.html` 상속(로그인·세션·디자인토큰 공유) + header 블록을 전용 워크스페이스 셸로 교체(관리자 레이아웃 미편입 — 작가 그룹엔 관리자 헤더 부적합). 디자인은 **Ondol CSS 변수(`--c-*`) 재사용**(사이드바=`--c-admin-band` 다크 밴드, `.btn`/`.card`/`.badge` 재사용). 모바일은 **오프캔버스 햄버거 드로어(D-054 패턴)**. 데이터 결합은 **발행 어댑터만 단방향**(→posts/attachments D-069). (목업의 인디고/다크는 데모용 — 실제는 Ondol 토큰에 매핑.)
- **남은 확인**(BOOK-STUDIO.md §12): 크레이트 분리 시점(지금 vs 규모 후) 정도. 1차 대상·발행·일관성/모델/버전/운영·접근/통합 설계는 확정.
- **구현 진행(2026-06-25)**: ▣1단계 — `Capability::Studio`(관리자 자동·RBAC 부여) + `book_*` 11테이블 + **프로젝트 CRUD·기획**(`handlers/studio.rs`, `/studio` 전용 워크스페이스 셸 `studio/base.html`(반응형 햄버거·Ondol 토큰), 진입점=관리자 네비+공개 헤더 **새 탭**) + 역할별 모델설정 시드(mix/local/api) + 접근격리(본인/관리자). QA `tests/studio.rs` 4건(권한게이트·생성/모델시드·기획저장·격리). ▣2단계 — **목차**: AI 생성(`outline_generate`, planner 모델로 JSON→트리 삽입·`target_chars` 절별 배분·코드펜스 제거)+수동 편집/삭제, **'전역 AI 설정 사용(env)' 프리셋 추가**(이미 설정한 LLM 즉시 활용·기본값). 실서버 검증: 기획→7장14절 목차+brief 생성 확인. QA +3(수동편집 통합·파싱 단위2). ▣3단계 — **집필 엔진**(`book.rs`): 잡 적재(`enqueue_sections`)+전용 백그라운드 워커(10초·advisory lock·heartbeat reclaim·paused 스킵·한 틱 3섹션, `run()` spawn)+컨텍스트 조립(`build_section_prompt`: 캐논 원문+롤링요약(예산 내)+직전 꼬리+brief)+요약 갱신(summarizer)+버전 적재(revisions)+품질 게이트(과소→needs_review). 집필 시작/일시정지·재개 핸들러. **실서버 검증: 12절 중 ~1,500자 본문이 맥락 이어 생성됨**. LIFECYCLE.html 워커 추가. QA +5(워커 단위4·집필시작/일시정지 통합1). ▣4단계 — **검토·버전·파급**: 섹션 본문 보기/직접 수정/AI 재생성(단건 잡)/승인/버전 되돌리기(`book_node_revisions`), 수정·재생성·되돌리기 시 **하류 절 stale 표시**(본문 보존·자동 재생성 안 함 §C), studio/node.html(본문 편집+버전 목록). QA +1 통합(수정→버전·하류 stale·승인·되돌리기). **버그 수정**: 버전 목록 `char_length`(int4)를 i64 디코딩하던 500 → `::bigint` 캐스팅(테스트가 포착). ▣5단계 — **발행**(`book::compile_markdown`/`compile_board_html` + studio 핸들러): 마크다운 전문 다운로드, 인쇄용 HTML(브라우저 PDF), **게시판 발행=요약본 글(초안 is_draft)+전문 md 첨부**(D-069 첨부 재사용)·`book_exports` 기록·status published. studio/publish·print.html. QA +1 통합(md 헤더/본문·인쇄200·게시판 초안+첨부+published). **버그 수정**: `SUM(bigint)`→numeric을 i64 디코딩하던 500 → `::bigint`. **D-070 핵심 사이클(기획→목차→집필→검토→발행) 구현 완료** — 실서버에서 책 자동 생성·발행 동작. ▣**UX 보강(첫 사용 피드백)**: ①풀스크린 레이아웃(`main.container` 14px 상하 패딩 상쇄·`studio-app` 100vh — 목업처럼 꽉 참), ②커스텀 툴팁(`.studio-help:hover::after{content:attr(title)}` — 브라우저 기본 툴팁 지연 회피, 즉시 표시), ③**모델 설정 화면**(`/studio/{id}/settings` — 역할별 provider/model/base_url/api_key_env + context/output 편집, UPSERT; 기존엔 변경 UI가 없어 잘못된 모델 시 손쓸 수 없었음), ④**목차 생성 실패 친절 안내**(`?err=ai/gen/parse`별 메시지 + 모델 설정 링크 — 기존엔 `err=gen`만; 원인은 코드 버그 아닌 로컬 모델(Ollama) 미실행). QA +1(설정 저장). e2e `studio.spec.ts` 3건. ▣e2e 추가(D-070). ▣**AI 타임아웃 수정(2026-06-25)**: 목차 생성이 `error sending request`로 실패하던 진짜 원인은 로컬 Ollama 미실행이 아니라 **HTTP 클라이언트 타임아웃 60초 초과**였다 — 직접 호출 시 6절도 38초, 사용자 분량(50절+)은 60초 훌쩍 넘김(reasoning 모델은 더 느림). `ai::http_client` 타임아웃을 **기본 300초 + `AI_TIMEOUT_SECS` 조절**로 변경(글쓰기 보조는 짧아 영향 없음). 실서버 검증: target 30000(12절) 목차 생성 48초 성공. (.env.example 문서화, outline 안내 "수십 초~수 분".) ▣**목차 생성 옵션 + 연속실패 자동정지(2026-06-25)**: ①`outline_generate`에 **장 수·장당 절 수·절당 글자수** 파라미터(비우면 분량 기준 자동, 기본 절당 2000자) — 프롬프트에 개수 제약 동적 주입, 절당 `target_chars` 반영. 실서버: 장3·절2·1500자 지정 → 정확히 장3/절6/1500자 생성. ②집필 워커가 한 프로젝트에서 **연속 3회 실패 시 자동 일시정지**(`book::AUTO_PAUSE_FAILS`, 모델 오류·로컬 LLM 과열·팬 풀가동 방지) + 대시보드 안내. 실서버: 죽은 주소로 70초 만에 자동정지. QA +1 통합(`auto_pause_on_consecutive_failures`, 워커 직접 호출로 LLM 없이 결정 검증). ▣**장별 절 조절 + 장 단위 집필 + 종료(2026-06-25)**: ①목차 트리에서 **장 추가·장별 절 추가**(`node_add`, order_index 밀어넣기) — 장마다 절 수를 다르게(일괄 sections_per 외에 수동 개별 조절; AI 자율 배분은 sections_per 비우면 됨). ②**장 단위 집필**: `enqueue_sections(chapter_id)` + 각 장 "▶ 이 장 집필" 버튼 → 그 장 절만 큐, 한 장씩 검토하며 진행. **전체 집필** 버튼도 유지(둘 다 제공). ③**종료**(`write/stop`): 대기 잡 제거 + 정지(작성 본문 보존) — 시작/일시정지/재개/종료 완비. QA +1 통합(장별 절 차등·장 단위 큐·종료). D-070 집필 워크플로 사용자 요구 반영 완료. ▣**삭제 플로우(2026-06-25)**: ①절 삭제를 트리 summary에 **바로 노출**(기존엔 펼쳐야 보임), 중첩 폼 정리. ②**목차 전체 삭제**(`outline/clear` — 장·절·본문·잡 제거, 프로젝트는 planning 유지). ③**프로젝트 삭제**(`/studio/{id}/delete` — 책 통째 CASCADE, 내 책 목록 카드에 버튼; 기존엔 책 삭제 수단이 없었음). 모두 confirm. QA +1(목차비우기·프로젝트삭제 CASCADE). studio 통합테스트 `#[serial]` 직렬화(13개로 늘며 공유 DB 병렬 경합 flaky → D-044 기준). ▣**본문 보기 레이어 팝업(2026-06-25)**: 페이지 전환 대신 **드래그 이동·닫기(✕/Esc/배경) 가능한 모달**(사용자 선택, D-064 AI 팝업 패턴). `GET …/node/{nid}/panel`이 base 미상속 **fragment**(`studio/node_panel.html`)를 반환 → 목차의 "본문 보기"(`a.node-open`)가 fetch로 모달에 삽입. 모달 안 폼(편집/승인/재생성/되돌리기)은 **urlencoded fetch로 제출**(CSRF 본문검사 D-016 + `axum::Form` 호환) 후 panel 재fetch로 갱신 — 모달 유지한 채 흐름 안 끊김. 기존 `/node/{nid}` 페이지도 유지(직접 접근). QA +1 통합(panel 200·본문/드래그핸들/버전 포함·셸 미포함) + Playwright 실증(클릭→열림→Esc 닫힘 스크린샷). studio 통합 13건. ▣**레이아웃 버그 3종 수정(2026-06-26)**: ①**가로 스크롤 제거** — `.studio-wrap{width:100vw}`가 세로 스크롤바 폭까지 포함해 항상 스크롤바만큼 넘쳤음(화면 늘려도 안 사라짐). `100vw` 대신 컨테이너 좌우 패딩만큼 음수 마진(`margin:-15px calc(-1*clamp(16px,4vw,48px)) -20px`)+`overflow-x:hidden`으로 풀블리드 유지하며 오버플로 제거. ②**모바일 햄버거 메뉴 작동** — 토글 선택자 `#studio-nav-cb:checked ~ .studio-app …`가 **절대 매칭 안 됨**(체크박스 형제는 `.studio-app`이 아니라 한 단계 바깥 `.studio-wrap`) → `~ .studio-wrap .studio-app .studio-side`로 수정. ③**메인 풀필**(사용자 의견 수용) — `.studio-main{max-width:980px}`→`100%`(워크스페이스 도구라 넓은 화면을 채우는 게 자연스러움; 카드·폼은 자체 폭 유지) + 그리드 자식 `min-width:0`(내용 오버플로 축소 허용). Playwright 실측: 데스크탑 1440 가로스크롤 0·메인 1198px, 모바일 390 햄버거 클릭 시 사이드바 표시·가로스크롤 0. ▣**사이드바 흰 선 수정(2026-06-26)**: 좌우 음수 마진이 `main.container`의 패딩만 빼고 **1px 테두리**를 안 빼 컨테이너 왼쪽 테두리가 다크 사이드바에 흰 선으로 노출 → `calc(... - 1px)`로 테두리까지 상쇄(상하 -15/-20px은 이미 테두리 포함, 좌우만 비대칭이었음). ▣**모달 상태변경 시 목록 동기화(2026-06-26)**: 모달(재생성/수정/승인/되돌리기)이 panel만 재fetch해 모달 배지는 즉시 바뀌나 뒤 목차 트리는 그대로라 "안 바뀐 것"처럼 보였음 → 모달 안에서 변경(POST 성공) 있었으면 닫을 때 `dirty` 플래그로 목록 1회 새로고침. ▣**집필 진행 실시간 표시 + 대기 절 본문보기(2026-06-26)**: ①본문보기 링크를 status가 아닌 **본문 존재(`char_count>0`)** 기준으로 노출 — 대기/생성 중에도 기존 본문(재생성 예약 등) 열람 가능(기존엔 pending이면 링크 사라져 진행을 볼 수 없었음). ②경량 JSON 상태 엔드포인트 `GET /studio/{id}/outline/status`(절별 status/char_count) + outline에서 **대기/생성 중인 절이 있을 때만 4초 폴링**해 배지·본문보기 링크를 **새로고침 없이 제자리 갱신**(완료되면 자동 중지) — 대기→생성 중→완료 실시간 확인. QA +1(`outline_status_json_and_pending_view_link`: JSON 200·pending 포함·대기 절 링크 가시) + Playwright 실측(status JSON·대기 본문보기 노출·폴링 발생·DB 변경 시 새로고침 없이 '완료 4200자' 반영). studio 통합 14건. ▣**WebSocket 전환(2026-06-26)**: 폴링을 **WebSocket 푸시**로 교체(폴링은 폴백으로 유지). 단일 서버 전제이므로 **인프로세스 broadcast 채널**(`AppState.book_progress: tokio::sync::broadcast::Sender<book::ProgressEvent>`) 채택 — Postgres LISTEN/NOTIFY는 다중 인스턴스용이라 과함. 집필 워커가 절 상태 전이 시 이벤트 발신(`emit_node`, DB에서 status/char_count 읽어 단일 진실원 유지): **집필 시작 시 절을 `generating`으로 설정**(지금까지 누락 — pending인 채 돌다 완료로 점프했음)+발신, 완료/검토필요 시 발신. WS 핸들러(`outline_ws`, axum `ws` 기능)는 권한 확인 후 업그레이드, **연결 즉시 현재 스냅샷(배열) 전송 후 단건 이벤트(객체) 스트리밍**(프로젝트별 필터, Lagged 시 스냅샷 재전송). 프런트는 WS 우선·`onclose` 시 폴링 폴백. QA +1(`write_progress_broadcasts_generating_then_review`: 죽은 writer URL로 LLM 없이 generating→needs_review 발신 결정론 검증) + Playwright 실측(WS 연결·스냅샷 수신·배지 동기화, **실 LLM(Ollama)로 라이브 generating 푸시→배지 '생성 중…' 새로고침 없이 갱신**). studio 통합 15건. LIFECYCLE.html 워커 설명 갱신. ▣**이어가기/장 단위 집필 버그 수정(2026-06-26)**: ①**실패(needs_review) 절이 재집필에서 누락**되던 문제 — `enqueue_sections`가 `status IN ('pending','stale')`만 적재해, 한 번 실패한 절은 "이어가기"로도 영원히 안 써져 진행이 멈춤(실서버 project 14: 27개 needs_review가 적재 0). → `IN ('pending','stale','needs_review')`로 확장(워커 generating 전이 조건도 동일 확장). 재시도는 잡당 MAX_ATTEMPTS·중복 잡 가드로 무한루프 방지, 기존 본문은 revision 보존. ②**"이 장 집필" 후 대시보드로 리다이렉트**돼 "전체 집필처럼" 보이던 문제 → `/studio/{id}/outline`로 변경(눌렀던 자리에서 WebSocket 실시간 진행 관찰). 장 스코핑 자체는 정상(실 폼 검증: chapter=55 → 1장 절만 적재). QA +1(`enqueue_includes_needs_review_and_scopes_by_chapter`: needs_review 적재·장 스코핑·중복 제외) + 실 폼 검증(이 장 집필=장만·이어가기=needs_review 27개 전부·재클릭 중복 없음). studio 통합 16건. ▣**라이브 진행 미반영 버그 + 즉시 피드백(2026-06-26)**: 증상 — "이 장 집필" 눌러 Ollama는 도는데 화면 무반응, 완료 후 새로고침해야 표시됨. **근본 원인: WS 스냅샷과 라이브 이벤트의 필드명 불일치** — 연결 스냅샷(`NodeStatus`)은 `id`, 워커 라이브 이벤트(`ProgressEvent`)는 `node_id`인데 프런트 `applyOne`이 `n.id`만 봐서 라이브 이벤트가 `data-node-id="undefined"`를 찾아 배지 갱신 실패(이전 검증이 통과한 건 워커가 연결 *전에* generating을 설정해 스냅샷 경로로만 잡혔기 때문 — 라이브 경로는 깨져 있었음). → `applyOne`이 `n.id ?? n.node_id` 둘 다 수용. 추가로 **클릭 즉시 피드백 배너**: `write_start`가 적재 건수와 함께 `…/outline?started=N`으로 리다이렉트, outline에 "▶ 집필을 시작했습니다 — N개 절 적재, 곧 실시간 표시"(N=0이면 재집필 안내) 배너. 실 버튼 검증: 클릭→`?started=1` 배너 즉시·배지 대기→**생성 중…** 새로고침 없이. studio 통합 16건 유지. ▣**집필 시작을 fetch로(스크롤 점프 제거, 2026-06-26)**: "이 장 집필"/"전체 집필"이 폼 POST→리다이렉트(`?started=N`)라 **전체 페이지 리로드로 스크롤이 상단으로 튀고 URL이 지저분**해짐. → `write_start`가 `X-Requested-With: fetch`면 **JSON `{started:N}` 반환**(아니면 기존 리다이렉트 폴백), 프런트는 폼 제출을 fetch로 가로채 **페이지 이동 없이 토스트**로 알림(적재 0이면 "이미 완료" 안내). 진행은 기존 WebSocket이 그대로 표시. 실 버튼 검증: 클릭 후 URL 불변·리로드 없음(window 표식 생존)·토스트·배지 대기→생성 중…. (검증 중 발견: 강제 종료/겹친 재시작으로 유휴 DB 커넥션이 집필 워커 advisory lock을 잔류시켜 워커가 멈추는 현상 — 정상 SIGTERM 종료는 1초 내 깨끗이 락 해제됨을 실측 확인, 코드 변경 불요. 잔류 시 유휴 커넥션 종료로 복구.) ▣**AI 퇴고 기능(2026-06-26)**: 초고 완성 후 AI가 쓴 글을 다시 읽고 다듬는 "AI 퇴고"(작가의 퇴고). 사용자 결정 — **결과=고친 버전 + 수정 사유 메모**, **관점=일관성·연속성/반복·군더더기/캐릭터 일관성/문체·가독성(4종 모두)**. 구현: ①새 잡 종류 `kind='review'` + `enqueue_reviews`(완료(drafted/approved) 절만, 장 단위/전체) — 집필 워커·advisory lock·WebSocket·버전 인프라 **재사용**. ②워커 `run()`을 kind로 분기(section→`process_one` 집필, review→`process_review` 퇴고). 퇴고는 **기존 본문을 입력**으로 받아(↔재생성은 brief로 새로 씀) 캐논 원문+전체 줄거리 요약+직전 꼬리·직후 머리 컨텍스트로 다듬음. ③결과는 **새 버전(`source='ai_review'`, reason=수정메모)** 으로 보관 + 본문 교체, 노드 상태 `reviewed`(진행 중 `reviewing`). 원문은 직전 `ai` 버전으로 보존 → 모달에서 비교·**채택(승인)/되돌리기**. ④상태 격리: `reviewed`는 "이어가기"(write enqueue: pending/stale/needs_review) 대상에서 제외돼 재집필로 날아가지 않음. 퇴고 실패 시 `drafted` 복귀(원문 보존). ⑤UI: 절별 "🔍 이 장 퇴고" + "④ AI 퇴고" 카드(전체), fetch 제출(스크롤 점프 없음)·토스트, 배지 `퇴고 중…`/`퇴고됨 ✓`, 모달 퇴고본 안내+버전 '퇴고' 라벨. 프롬프트 출력은 `[[수정메모]]` 구분자로 본문/메모 분리(`parse_review`). QA: book 단위 +3(parse_review·head_chars·build_review_prompt), studio 통합 +1(`review_enqueues_completed_only_and_worker_marks_reviewing`: 완료 절만 적재·reviewing 이벤트·실패 시 원문 보존) — studio 17건·book 7건 green. 실 LLM 검증: 1장 퇴고 3절 적재→reviewed, 3135→2575자 다듬어짐, ai_review 버전+수정메모 생성, ai 원본 보존. LIFECYCLE.html 워커 갱신. ▣**중단→재시작 즉시 재개(2026-06-26)**: 집필 중 프로세스를 죽이면 노드 `generating`+잡 `running`이 DB에 고아로 남고, 기존엔 heartbeat **300초 초과 시에만** 회수돼 재시작 후 최대 5분 멈춰 보였음(게다가 "이어가기"는 generating 절을 제외해 수동 재개도 불가). → 워커는 advisory lock으로 **유일 처리자**이므로 `run()` 진입 시 남은 `running` 잡은 모두 죽은 이전 프로세스의 고아 → **즉시 pending으로 회수** + 진행 중이던 노드(`generating`→pending, `reviewing`→drafted)도 복구. 워커는 틱마다 순차 실행이라 진입 시점에 정상 running/generating이 없어 안전. 결과: **재시작만 하면 다음 틱(~10초)에 자동 재개** — 별도 조작 불필요. `RECLAIM_SECS`(300초) 상수 제거. QA +1(`orphaned_inprogress_recovers_on_next_tick`: running/generating 고아가 한 틱에 회수). studio 18건. ▣**퇴고 방향 지시 옵션(2026-06-26)**: 기본 4관점에 더해 작가가 **추가 지시(방향성)**를 줄 수 있게 함(예: "대사 줄이고 묘사 위주로", "더 어둡게", "주인공 내면 강화"). 지시는 클릭 시 입력되나 처리는 워커가 나중에 하므로 **잡에 실어 보존**: `book_jobs.directive TEXT`(ADD COLUMN IF NOT EXISTS, D-004 패턴), `enqueue_reviews(.., directive)`가 각 잡에 저장 → `run()`이 잡에서 읽어 `process_review`→`build_review_prompt`에 주입(시스템·유저 양쪽, "최우선 반영하되 캐논은 불변"). UI: ④ AI 퇴고 카드에 **공유 지시 입력칸 1개**(전체 폼 안 — 무JS 폴백) + fetch 인터셉터가 "🔍 이 장 퇴고"에도 같은 지시 적용(`body.set('directive', …)`), 토스트에 "(작가 지시 반영)" 표기. QA: book 단위 +1(`build_review_prompt_includes_author_directive`) — book 8건. 실서버: 마이그레이션 적용·1장 퇴고 3잡에 지시문 보존 확인. ▣**퇴고 레벨별 지시 + 절별 퇴고(2026-06-26)**: ①퇴고 지시를 **레벨별 입력칸**으로 — 전체(④카드)·**장별(각 장 줄에 자체 입력칸)**·**절별(모달)** 각자 directive를 가짐(공유 박스 주입 로직 제거, 각 폼이 자체 `name=directive` 포함해 FormData로 자연 전달). ②**절별 퇴고** 추가: `enqueue_review_one(node_id, directive)` + 핸들러 `node_review`(POST `/node/{nid}/review`, node_regenerate 패턴) → 모달에 "🔍 이 절 퇴고"(지시칸+버튼). 절별 집필은 기존 "↻ AI 재생성"(brief로 다시 쓰기)이 담당 — 라벨 명확화. 완료(drafted/approved)·본문 있을 때만, 중복 잡 방지. QA +1(`review_one_section_with_directive`: 완성 절만·지시 보존·미완성/중복 제외) — studio 19건. 실 브라우저: 장별 지시칸 13개·1장 퇴고 지시 보존, 모달 절별 퇴고 폼·지시 보존 확인. ▣**본문 모달 스크롤·버전 본문 보기(2026-06-26)**: ①버전 기록이 길어지면 모달이 스크롤 안 되던 문제 — 래퍼 `#node-modal-content`가 플렉스 체인을 끊어 `.np-body`의 `overflow:auto`가 높이를 못 받았음 → `#node-modal-content`를 플렉스 컬럼(`flex:1;min-height:0`)으로, `.np-head` 고정·`.np-body` `flex:1;min-height:0;overflow-y:auto`로 연결(헤더 고정·본문만 스크롤). ②되돌리기만 있고 이전 버전 **내용 확인 불가**였음 → 버전 행마다 **"보기" 토글** + `GET …/node/{nid}/revision/{rev}`(평문, 권한검사, 페이로드 절약 위해 펼칠 때만 fetch)로 그 버전 본문을 인라인 표시(되돌리기 전에 비교). QA +1(`node_panel_fragment_renders` 확장: rev-view 버튼·버전 본문 200/평문·없는 버전 404). 실 브라우저: np-body 실제 스크롤(1247>513)·버전 14개 보기 토글 동작. (※승인 버튼=`status='approved'` — 절을 최종 확정 표시: 완료로 보이고 "이어가기" 재집필 대상에서 제외, 퇴고·발행엔 포함.) ▣**대시보드 절 수 확인 + 복선 기능 + 안전장치 FK(2026-06-26)**: ①사용자 "절 35개인데 38로 나옴" 조사 → DB에 실제 38절(13장: 12장×3절 + 12장 2절), 고아·중복 없음 — 대시보드 `COUNT(kind='section')` 정확, 수동 카운트 착오. ②**복선(threads) 기능 구현**(설계 §3.5, 그동안 미구현): `book_threads` CRUD UI(`/studio/{id}/threads`, nav "🧵 복선 추적") — 라벨+심은 절 등록·회수 처리(회수한 절 지정)/미회수로/삭제. 집필 시 **미회수 복선 라벨을 writer 프롬프트에 매 절 주입**(`SectionInput.open_threads`→`build_section_prompt` "아직 회수 안 된 복선") — 작가가 심은 떡밥을 AI가 잊지 않게. **발행 전 미회수 경고**(publish 배너) + 대시보드 `open_threads` 카운트. ③**안전장치 마이그레이션(사용자 요청)**: `book_threads.planted_node`/`resolved_node`가 FK 없는 BIGINT라 노드 삭제 시 dangling 위험(D-005 위배)이었음 → 멱등 DO 블록으로 **FK `ON DELETE SET NULL` 추가**(복선 행 보존·죽은 절 포인터만 NULL). (조사: 목차 전체 삭제는 현재 고아 안 만듦 — revisions/jobs는 CASCADE, threads는 미사용 빈 테이블이었음. 이번에 채워지므로 FK 선제 적용.) QA: book 단위 +1(`open_threads_injected_into_prompt`)→9건, studio 통합 +1(`threads_crud_and_fk_set_null_on_node_delete`: CRUD·회수·노드삭제 SET NULL)→20건. 실 브라우저: 등록→대시보드 카운트→발행 경고→회수 시 경고 소멸, 실 DB FK 적용 확인. LIFECYCLE 워커 컨텍스트 갱신. ▣**대시보드 진행률 reviewed 포함(2026-06-26)**: done이 drafted/approved만 세 퇴고된(reviewed) 절이 미완료로 잡혀 35/38처럼 보이던 버그 → `IN ('drafted','approved','reviewed')`. QA `dashboard_counts_reviewed_as_done`(studio 21). ▣**미구현 기능 일괄 구현 — "다 만들어줘"(2026-06-27, §12 잔여 전부, 6단계)**: **①작품 바이블**: 캐논·캐릭터·세계관·플롯비트 CRUD(`/studio/{id}/bible`, nav "📖 작품 바이블") — 빈 4테이블 채움. 집필·퇴고 프롬프트에 캐릭터·세계관 주입(`fetch_bible`), 플롯비트는 목차 생성에 주입. **②품질 게이트 확장**(§10): 길이 외 주제이탈(brief 키워드)·직전절 중복(동일문장 3+)→needs_review(`quality_check`). **③키워드 RAG**(§6): brief 키워드로 과거 관련 절 요약 상위 rag_k개 주입(`rag_related`). **④발행 확장**(§8): 장별 연재(장마다 초안 글)·위키 발행(색인+장별, ON CONFLICT 갱신)·Typst PDF(`TYPST_BIN`, 미설치 시 인쇄HTML 폴백)·`book::compile_chapters`. **⑤일관성 리포트**(§10)+**기획 AI 초안**(§1): 캐논·캐릭터·복선·장별요약을 LLM에 줘 모순 점검(`/report`), 제목·장르·아이디어로 로그라인/시놉/톤 초안(`/plan/draft`). **⑥임베딩 RAG**(§6 2차): pgvector+임베더 있으면 코사인 검색, 없으면 키워드 폴백 — db.rs 가드(확장/테이블 생성 오류 무시, 기동 정상), `ai::embed`(OpenAI 호환), `book_embeddings(vector(768))`. **현 환경(postgres:16-alpine)엔 pgvector 미설치라 벡터 경로는 미검증·휴면**(활성화: `pgvector/pgvector:pg16` 이미지 + 임베더 모델 필요). QA: book 단위 +5→13건, studio 통합 +4→24건. 실 브라우저/실DB: 바이블 4테이블 CRUD·기동 안전(pgvector 없이, embeddings 테이블 미생성)·키워드 RAG 폴백 확인. **실측 불가(인프라 충족 시 활성)**: pgvector 벡터 경로·Typst 실제 PDF. **이로써 §12 로드맵 항목 전부 구현**(임베딩/Typst는 가드형 준비). **단문 확장(기사·SNS) 설계 제안: [docs/SHORTFORM-STUDIO.md](SHORTFORM-STUDIO.md)** — 책 파이프라인 미적용·D-064 compose 승격+코어 공유(미확정). ▣**도움말 툴팁 부동(viewport-aware)화(2026-06-27)**: 도움말 `?` 툴팁이 CSS `::after`로 **항상 위(`bottom:150%`)에만** 뜨도록 고정돼, 화면 상단의 `?`(예: 바이블 제목 옆)는 뷰포트 밖으로 잘려 안 보였음(순수 CSS는 가장자리 감지 불가). → `body`에 **단일 부동 툴팁(`#studio-tip`)** 하나를 두고 호버/포커스 시 JS가 트리거 위치를 측정해 **위 공간 부족 시 아래로 뒤집고**(화살표도 전환)·**좌우를 뷰포트 안으로 클램프**. 네이티브 툴팁 중복은 `title`→`data-tip` 전환으로 억제. studio 전 화면 공통. Playwright 실측: 바이블 16개 전부 화면 내·상단 제목은 아래로 뒤집힘. ▣**작품 기획 AI 전체 초안 = 비파괴 미리보기(2026-06-27)**: 기존 `✨ AI 초안`은 로그라인·시놉시스·톤 3개만 만들어 **DB에 바로 덮어쓰고 리다이렉트**해, 다른 칸의 미저장 입력이 날아가고 "기존 보존" 안내와 실제가 달랐음. → ①`build_plan_prompt`를 **9필드**(로그라인·시놉시스·톤·시점·독자층·장르·목표분량) JSON으로 확장. ②`plan/draft`를 **DB 쓰기 대신 JSON 반환**(비파괴)으로 전환, 모델 미설정/호출 실패도 200 JSON(`{"error":…}`)으로 graceful. ③프런트가 fetch로 받아 **폼의 빈 칸만 미리 채우고**(기존 입력·기본 목표분량 보존, 노란 플래시) 사용자가 확인·수정 후 `[기획 저장]`을 눌러야 반영. QA: book +1(프롬프트 9필드), studio 통합 갱신(`report_and_plan_draft_graceful`: 200 JSON·DB 미변경). Playwright: 빈 5칸 채움·기입한 톤/기본 분량 보존·실 fetch CSRF 통과. ▣**새 책 아이디어→기획 시드 자동입력 + 시드 컬럼 영속화(2026-06-27)**: 새 책의 "한 줄 아이디어"(`topic`)가 `synopsis`에 저장돼 정작 시드 박스는 비어 있었고, 시드 박스가 `.studio-form` 밖이라 스타일도 안 먹었음. → ①**`book_projects.seed` 컬럼 신설**(`ADD COLUMN IF NOT EXISTS`, D-004) — 새 책 생성 시 아이디어를 **seed에 저장**(synopsis는 비워 AI가 채움). 기획 페이지 '아이디어 시드' 박스가 `project.seed` 자동 표시. ②시드 박스를 `.studio-form`에 편입(테두리·라운드·패딩 통일) + `name="seed" form="plan-form"`로 `[기획 저장]` 시 영속화 — **시드는 더 이상 임시값이 아님**(직전 세션 결정 번복). QA: studio 통합(`admin_creates_project_with_model_seed`에 idea→seed·synopsis 빈값 단언). Playwright: 자동입력·border 1px/radius 8px/padding 10px·수정 후 저장 영속 확인. ▣**바이블·복선 AI 제안(비파괴 체크리스트, 2026-06-27)**: 기획 초안(칸 채우기)과 달리 바이블/복선은 **항목(리스트) 추가**라 패턴이 다름 → **AI 제안 → 후보 체크리스트 → 선택 추가** 방식. ①단일 엔드포인트 `POST /studio/{id}/suggest`(`target`=canon|character|lore|beat|thread)가 프로젝트 맥락(시드·로그라인·시놉시스·톤·장르 + **해당 카테고리 기존 항목**=중복 회피)으로 후보 3~5개를 **JSON `{items:[…]}` 로 반환만**(DB 미기록·비파괴), 모델 미설정/실패/형식오류는 200 JSON error로 graceful(`book::build_suggest_prompt`, target별 출력 스키마: canon=문자열배열·character/lore/beat/thread=객체배열). ②프런트는 `studio/base.html`에 **공유 오버레이+위임 JS**(`.ai-suggest` 버튼 → 모달에 후보를 체크박스 리스트로, name/role 등 인라인 편집 가능) — 사용자가 고른 항목만 **기존 add 엔드포인트 재사용**(canon_add/character_add/… , urlencoded+CSRF)으로 순차 삽입 후 새로고침. 새 삽입 로직·스키마 변경 없음. QA: book 단위 +1(`suggest_prompt_schema_and_context`)→14건, studio 통합 +1(`bible_suggest_graceful_and_nondestructive`: 200·실패 error·잘못된 target 거부·DB 무변경)→25건. Playwright: 캐릭터 제안 2건 중 1건만 체크→1건만 추가(나머지 제외)·복선 제안 추가·실 모델 실패 시 모달 graceful 안내 확인. ▣**AI 제안 생성 UX 개선(2026-06-27)**: 첫 사용 피드백 — ①제안 후보 입력칸이 `.studio-form` 밖이라 맨 input이었음, ②버튼을 누르면 **즉시 AI 호출**되고 작은 회색 "만드는 중" 한 줄뿐이라 로컬 AI 수십 초 동안 멈춘 듯 보임. → 사용자 선택(생성 버튼 분리안): **모달을 열어도 AI 호출 안 함** → 인트로에 **방향 지시(선택) 입력 + ✨생성 버튼** → 생성 클릭 시 **애니메이션 스피너 '생성 중…'** → 결과 체크리스트. '↻ 다시 생성'으로 재시도(방향 바꿔). 방향 지시는 `SuggestForm.directive`→`SuggestCtx.directive`→프롬프트('작가 지시 최우선'). 제안 입력칸은 `.sg-edit` 스타일(테두리·라운드·패딩·포커스 링)로 폼과 통일. QA: book 단위 `suggest_prompt_schema_and_context`에 directive 주입 단언 추가. Playwright: 모달 오픈 시 AI 미호출·생성 클릭 후 스피너 표시·결과 입력칸 border 1px/radius 7px/padding 10px 확인. ▣**설계 정합성 감사 후 A·B·C 수정(2026-06-27)**: BOOK-STUDIO.md와 구현을 대조해 발견한 갭을 수정. **A-1 컨텍스트 예산 자동 분배(§7)**: `summary_budget`·`rag_k`가 컨텍스트와 무관한 고정값(8000/4)이라 작은 모델(8K)에서 요약만으로 입력 폭주(설계 "8K도 책 한 권"과 어긋남) → `book::budget_for(context_window)`(8K/32K/128K 구간→summary_budget·rag_k·canon_cap·output)로 집필·퇴고 런타임 산정 + 설정 저장 시 컬럼 동기화 + `canon_capped`로 캐논 주입 상한. **A-2 분량 보충(§E)**: 결과가 목표 70% 미만이면 같은 톤으로 **이어쓰기 1회** 후 품질검사(무한 보충 방지). **A-3 게시판 PDF 첨부(§D)**: `render_pdf` 헬퍼 추출, `publish_board`가 Typst 설치 시 PDF도 첨부(없으면 md만 graceful), `export_pdf`도 공용화. **B-1/2/3 일관성 장치(§3.5/§5)**: 집필 후 요약 호출을 **구조화 1회 호출**(`build_postprocess_prompt`→`parse_postprocess`: summary+canon+resolved+contradictions)로 업그레이드 — **캐논 자동 승격**(source='writing', 중복 제외·삭제가능), **복선 자동 회수**(미회수 라벨 강일치 시 resolved+resolved_node), **연속성 점검**(모순 시 needs_review). 파싱 실패 시 요약만 graceful. **버그 발견·수정**: 후처리 max_tokens=600이 작아 **긴 절 입력 시 로컬 모델이 빈 응답(finish=length)** → 요약·캐논 통째 누락 → `scfg.output_tokens.clamp(1000,4096)` 상향. **C 문서 드리프트**: BOOK-STUDIO.md §10 라우트(/characters·/lore·/plot·/canon→/bible 통합, /threads·/report·/suggest 추가)·§4 잡 enum(section|review) 현행화. **검증**: book 단위 +2→16, studio 통합 25 green. 실 LLM(gemma4:e4b) 종단: 2절 집필 후 **캐논 3건 자동 승격 확인**, 복선 회수는 "회수하는 본문"에 대해 gemma가 resolved 라벨 반환+매칭 발동 확인(콘텐츠 드리프트로 실제 회수 안 하면 미발동 — 정상). **한계(정직)**: 캐논 자동 승격은 베스트에포트라 플롯 사건이 섞일 수 있어 사람이 정리 필요(그래서 source='writing'). 이번 실행에선 출력이 충분히 길어 A-2 미발동, Typst 미설치로 PDF 미생성(둘 다 코드/부분 검증). ▣**목차 자동 생성 폼 빈 값 파싱 버그 수정(2026-06-29)**: 사용자 보고 — "장당 글자수 기본 2000인데 디폴트로 목차 생성이 안 됨. 장수·장당 절수를 숫자로 넣으면 됨". 원인: `OutlineGenForm`의 `chapters`/`sections_per`/`chars_per`가 `Option<i64>`인데, HTML number 입력을 비우면 브라우저가 `chapters=`(빈 문자열)로 전송 → serde_urlencoded가 ""를 i64로 파싱하려다 **폼 전체 추출 실패**(`cannot parse integer from empty string`, 422) → 핸들러 진입 전 차단(자동 모드에서만 비는 칸이 생겨 실패, 숫자를 넣으면 통과). → `empty_string_as_none` deserializer(빈 값→None)를 세 필드에 적용. **검증**: 단위 회귀 `outline_form_empty_counts_parse_as_none`(빈 값→None·숫자→그대로·부재→None), 별도 스니펫으로 구버전 ""→Err 재현, lib 177·studio 25 green, 실 서버 종단(curl 로그인+CSRF→자동 목차 생성 303·err 없음→6장 42절 생성). serde_urlencoded dev-dep 추가(이미 lock에 있던 axum 전이 의존). ▣**반복·중복 억제 강화 B-1/B-2/B-4(2026-06-29)**: 발행본(킹왕짱.md, 10.6만 자) 정량 분석에서 동일 문장 42종(44문장 낭비)·과다 어휘("민준은" 250·"있었다" 180·"에너지" 160…)·핵심 컨셉 재설명 76문장·영어 병기 43회·상투 제스처(입술 깨물기 9회) 발견. 원인: **절별 독립 생성**(매 절 컨셉 재설명)·캐논 원문 매 절 주입·품질 게이트가 *직전 절 12자 완전동일 문장*만 검사(비인접·표현·어휘 단조 누락). 수정: **B-1 집필 프롬프트 반복 억제 지시**(`build_section_prompt` system에 "이미 설명한 설정·컨셉 재설명 금지, 직전 문장·표현·끝맺음·상투 동작 반복 회피, 어휘 다양화, 영어 병기 금지"). **B-2 품질 게이트 강화**(`quality_check`에 ④절 내 같은 12자+ 문장 2회+·⑤같은 3어절 5회+ 추가, `process_one`이 **앞선 모든 절의 12자+ 문장 집합과 대조**해 3개+ 재등장 시 needs_review — 공유 헬퍼 `sentences`/`repeated_against_prior`). **B-4 퇴고 관점 강화**(`build_review_prompt` (2)반복·군더더기에 컨셉 재설명 제거·(4)문체에 어휘 다양화·영어 병기 정리 명시). QA: book 단위 +2(`cross_section_repetition_detected`·프롬프트 지시 단언) + `quality_check_rules`에 ④/⑤ 케이스 추가 → book 18·lib 178·studio 25 green. **효과는 다음 집필/퇴고부터 반영**(기존 본문은 'AI 퇴고 전체+지시'로 개선). 정량 리포트 내장(B-3)은 이번 범위 외. ▣**집필 시점 자동 교정 + 프롬프트 강화(2026-06-30)**: 사용자 요청 — needs_review로 넘기기 전에 집필 중에 고치고, 애초에 덜 생기게. 설계 §E의 "품질 게이트 실패 시 **1회 자동 재시도**"가 그간 길이 보충(A-2)만 구현돼 있던 것을 완성. **(a) 교정 재생성**: `process_one`에서 품질 문제(길이·주제이탈·절 내/비인접 반복)를 `issue_of`로 판정해, needs_review 전에 **문제를 지목한 교정 프롬프트로 1회 다시 생성**(예: "'직전 절과 중복 과다' 문제가 있었다 → 앞 절 문장 반복 말고 핵심 「brief」를 다루며 새로 써라"), 후처리·최종 상태는 교정본 기준. 1회 상한(무한 루프·과열 방지), 그래도 남으면 needs_review. **(b1) 집필 프롬프트 강화**: `build_section_prompt`에서 직전 단락 라벨을 "그대로 베껴 쓰지 말고 다음 사건으로 전개"로 바꾸고, 본문 지시에 **"반드시 이 절의 핵심(brief)을 다루고, 앞 절 문장·표현 반복 말고 새 전개로"**를 못박음(주제이탈·중복 예방). (※②주제이탈 체크 완화는 (a)가 같은 케이스를 집필 중 교정하므로 보류 — 오탐 시에도 재생성으로 흡수.) QA: book 18·lib 179·studio 25 green(`prompt_includes_brief_and_target`에 b1 단언 추가). **효과는 다음 집필부터**(돌고 있던 서버는 재시작 필요). 모델 체급(b2)은 사용자 영역이라 권고만. ▣**목차 생성 — 구조화 출력 강제 + 관대한 파서(2026-06-30)**: 내부망 Ollama(0.23.4)의 `gemma4:e4b`가 **추론(reasoning) 변형**이라 목차를 우리 스키마(`chapters→sections→{title,brief}`)가 아닌 자기 식(`structure→part→chapter_number→summary`, `reasoning` 필드 동반)으로 출력 → 엄격 파서가 `duplicate field title`·`EOF`로 거부(글쓰기 보조는 자유 텍스트라 같은 모델로도 정상). 원인 규명: book_model_config(스튜디오)는 .env(글쓰기)와 **독립**이라 비교했더니 프로젝트30은 base_url·model이 .env와 동일(192.168.0.3+gemma4:e4b) → 설정 문제 아님, **모델이 JSON 스키마를 안 지키는 것**이 진짜 원인(curl로 확정). 수정: ①**구조화 출력 강제** — `AiWriter::generate_json(schema)` 추가, OpenAI 호환 구현이 `response_format:{type:json_schema}`를 실어 스키마를 강제(실 curl로 그 모델이 정확히 우리 스키마로 출력 확인). 백엔드가 거부(non-2xx)하면 일반 `generate`로 폴백(기본 구현·타 프로바이더도 폴백) → **로컬에서 잘 되던 케이스 회귀 없음**. ②**관대한 파서** `parse_outline` — 엄격 파싱 우선(정상 출력 그대로 통과) 후 실패 시 변형 키(`structure/parts`·`sections/chapters`·`brief/summary`·`part→장`)를 흡수. `outline_generate`가 둘을 사용. QA: lib +1(`parse_outline_tolerant`: 정상·변형 스키마·실패) → lib 180·studio 25 green. 실 curl 검증: 내부망 gemma4:e4b가 `response_format`으로 6장 18절 정확 스키마 출력. (곁다리: 프로젝트28 킹왕짱은 base_url이 아직 `localhost`라 이 PC에서 재집필하려면 스튜디오 설정에서 내부망으로 바꿔야 함.) **돌던 서버는 재시작 필요.** ▣**Anthropic 구조화 출력 + 삭제 안전장치 + 후처리 신뢰성(2026-06-30)**: ①**Anthropic 강제** — Claude는 `response_format`이 없어 `AnthropicWriter::generate_json`을 **tool-use**로 구현(스키마를 input_schema로 가진 도구 1개 + `tool_choice` 강제 → tool_use input(JSON) 반환, 비2xx/없으면 일반 호출 폴백). GPT·Grok 등은 OpenAI 호환이라 기존 `generate_json` 경로로 이미 커버. ②**삭제 안전장치(사용자 요청)** — 집필/퇴고 진행 중(대기·실행 잡 또는 generating·reviewing 절 존재) 삭제가 그냥 동작해 워커가 사라진 노드를 처리하다 꼬일 위험이 있었음 → `project_busy` 헬퍼로 `outline_clear`·`project_delete`·`node_delete`를 막고 `?err=busy` 안내("종료 후 삭제"). QA studio +1(`delete_blocked_while_busy`: generating 중 목차/프로젝트 삭제 차단·노드/프로젝트 보존, drafted면 허용)→26건. ③**후처리(요약) 신뢰성** — 사용자 보고: "요약(롤링용)"이 **영어/거대 JSON 덩어리**로 저장됨. 원인: 추론형 모델이 한국어 무시·다른 스키마(analysis_summary 등)로 답하면 parse_postprocess가 **raw 전체를 요약으로 덤프**. 수정: 후처리 호출을 `generate_json`(스키마 강제)으로 + 프롬프트에 **한국어 강제·"성장/깨달음은 모순 아님"**(연속성 모순 오탐 완화) 명시 + `parse_postprocess` 재작성(대체 키 `analysis_summary` 흡수, **요약 키 없으면 빈 문자열**—JSON 덩어리 금지) + `clean_list`가 **"없음"/"none" placeholder 제거**(모델이 빈 배열 대신 넣는 자리표시가 contradictions에 들어가 needs_review 오탐 내던 것 차단). 실 curl(내부망 gemma4:e4b): 앱 프롬프트+response_format이면 **정확한 우리 스키마·한국어 요약** 출력 확인. QA: book `postprocess_parse_and_prompt` 확장(대체키·덩어리금지·placeholder·한국어/성장 단언) → book 18·lib 180·studio 26 green. (연속성 모순 needs_review 로그: 성장·각성을 모순으로 오판하던 것 → 프롬프트 엄격화+placeholder 제거로 크게 줄지만, 작은 모델 의미판정은 본질적으로 노이즈가 있어 100%는 아님 — 남으면 사람이 검토.) **돌던 서버는 재시작 필요.** ▣**AI 퇴고 출력 망가짐 수정 — 구조화+가드+정화(2026-06-30)**: 사용자가 신버전 집필 후 퇴고를 돌렸더니 발행본이 망가짐(정량 비교: 20절→**53조각**, 본문 **−20%**, 반복문장 4→9, 영어병기 3→9, 메타 누수 다수). 원인: 추론형 `gemma4:e4b`가 퇴고 출력 계약(다듬은 본문 1개 + `[[수정메모]]`)을 무시하고 **채팅처럼** 답함 — `다음은 …다듬은 **세 가지 버전**입니다. 작가님이 선택하시면…` 머리말 + 여러 버전 + `**제목:**`·`### 버전 1` 헤딩을 본문에 쏟아냈고, `parse_review`가 [[수정메모]] 구분자만 보다 **채팅 전체를 본문으로 저장**. 목차·요약과 동종 문제. 수정: ①**퇴고도 구조화 출력** — `build_review_prompt`를 `{revised,note}` JSON 강제로 바꾸고 `process_review`가 `generate_json(schema)` 사용(단일 본문 강제, 여러 버전·머리말·제목 차단). `parse_review`는 JSON {revised,note}(+대체 키) → [[수정메모]] → 전체 순으로 파싱. ②**정화 안전망** `sanitize_review_body` — 새어든 마크다운 헤딩·`제목:` 라벨·`다음은…버전`·`버전 N`·`작가님/선택하시면` 라인 제거(정상 본문은 보존). ③**과잉삭제 가드** — 퇴고 결과가 **원문 40% 미만이면 거부**(bail→워커가 drafted로 복구, 원문 보존). QA: book +1(`sanitize_review_strips_meta_leak`)·`parse_review`에 JSON 케이스 추가 → book 19·lib 181·studio 26 green. 실 curl(내부망 gemma4:e4b): `{revised,note}`로 **단일 본문·반복 제거·영어병기('빛(Light)'→'빛') 제거** 확인. (이미 망가진 퇴고후 파일은 버리고, 각 절 **버전 기록에서 '집필'본으로 되돌리기**하면 복구됨 — 원문은 보존돼 있음.) **돌던 서버는 재시작 필요.** ▣**퇴고 정화 강화 — 첫 버전만 추출(2026-06-30)**: 위 수정 후에도 사용자 재현 — 모델이 `{revised}` 한 문자열 안에 **여러 버전**을 욱여넣음: `**[핵심 변화]**…/***구분선/버전1 산문/***/[핵심 변화]…/버전2 산문/***/1.[선택지 1]…2.[선택지 2]…/원하시는 톤을…반영해 드리겠습니다!`. 1차 `sanitize_review_body`는 `[핵심 변화]`·`***`·`[선택지`·`원하시는 톤`을 못 걸러 통과시킴. → `sanitize_review_body` 재작성: ①선택지/꼬리 채팅 마커(`[선택지`·`원하시는 톤/방향`·`반영해 드리겠`·`선택하시면 됩니다`·`N 가지 버전`)부터 **그 뒤를 전부 절단**, ②`***/---` 구분선·메타 라벨(`#`·`[핵심 변화]`·`제목:`·`버전 N`)로 블록 분할(그 라인은 버림), ③한국어 20자+ **첫 산문 블록 하나만** 채택(= 첫 완결 버전), 못 찾으면 빈 문자열(→ 거부·원문 보존). QA `sanitize_review_strips_meta_leak`를 실제 망가진 패턴으로 교체(첫 버전만 남고 둘째·선택지·꼬리 제거, 정상 단일 본문은 그대로) → book 19·lib 181·studio 26 green. **한계(정직)**: 이 추론형 모델은 "한 번에 한 버전만"을 잘 안 지켜 정화가 첫 버전을 취하는 식으로 방어하는 것 — 더 잘 따르는(또는 비추론) 모델을 퇴고 role에 쓰면 근본적으로 더 깔끔. **돌던 서버는 재시작 필요.** ▣**절별 퇴고 피드백 + 되돌리기 stale 해제(2026-06-30)**: 사용자 보고 2건. ①**절별 "이 절 퇴고" 후 피드백 없음** — 모달 폼이 fetch로 잡을 적재하고 panel만 재fetch하는데, 잡은 백그라운드라 즉시 변화가 없어 진행 여부 확인 불가. → 모달 폼 제출 핸들러(`studio/base.html`)에 **토스트(`nodeToast`)** 추가: action이 `/review`면 "🔍 이 절 퇴고를 시작했습니다 — 백그라운드 처리 중, 완료 시 배지·버전기록에서 확인", `/regenerate`·`/revert`·`/approve`도 각각 안내. ②**되돌리기 후 하류 절이 재검토(stale)로 남음** — `node_revert`가 `mark_downstream_stale`을 호출해 **복원인데도 하류를 stale로 표시**했음. 되돌리기는 앞선 변경(재생성/수정)을 되돌리는 것이므로 → `node_revert`에서 stale 표시를 제거하고 **하류 `stale`→`drafted`로 해제**(order_index>현재, kind=section, status='stale'만). QA: studio `node_review_edit_stale_approve_revert`에 "되돌리기 후 하류 stale 해제(drafted)" 단언 추가 → lib 181·studio 26 green. **돌던 서버는 재시작 필요.** ▣**퇴고 과잉축약 근본수정(2026-06-30)** — gemma4:e4b(추론형)가 **풍부한 퇴고 프롬프트(시놉시스+캐논35+요약+앞뒤절≈7.5KB)에서 `response_format` 강제를 무시하고 "선택 1/선택 2/선택 가이드" 식 여러 버전 마크다운 채팅**을 뱉어, sanitize가 한 토막(≈300자)만 남기고 40% 가드가 거부 → 퇴고가 반복 실패(node389: 1460→156/120/empty)하던 문제. **curl 재현으로 확정**: 같은 모델이 짧은 프롬프트+본문 667/1460자에는 깨끗한 JSON(804/1534자)을 주지만 7.5KB 프롬프트에선 비-JSON 멀티버전으로 돌변. 조치: ①`build_review_prompt`에 **절당 목표 글자수 명시**("최소 약 N자 이상 유지, 요약·축약 금지" — `ReviewInput.target_chars` 추가, `process_review`가 `book_nodes.target_chars` 로드) ②`process_review` 2단계화 — 1차(풍부 컨텍스트) 결과가 빈값/목표 70% 미만이면 **컨텍스트를 모두 걷어낸 최소 프롬프트(`build_review_prompt_minimal`)로 1회 재시도**(작은 프롬프트에선 같은 모델도 스키마 준수 — 실측 667→1290자 정상), 더 긴 결과 채택 ③40% 과잉삭제 가드는 발행본 보호 백스톱으로 유지 ④**실패 피드백 노출** — `node_panel`이 최신 퇴고 잡이 `failed`면 사유 배너 표시(원문 보존 안내 + 비추론 모델 권고). 모델 권고: 퇴고 역할은 비추론 instruct 모델/외부 API(Anthropic tool-use 엄수)가 안정적. QA: 단위 +2(`build_review_prompt_states_target_length`·`review_minimal_prompt_is_compact_and_keeps_directive`) → lib 183·studio 26 green. **돌던 서버는 재시작 필요.** ▣**일관성 점검 리포트 웹 렌더(2026-06-30)** — `/studio/{id}/report/run` 결과가 마크다운인데 `white-space:pre-wrap` 평문으로만 표기돼 헤더·테이블·수식이 날것으로 보이던 문제. `pulldown-cmark`(순수 Rust, CDN 불필요) 추가 → `book::render_report_html`로 **마크다운→HTML 렌더(GFM 테이블·취소선)** + 간단한 LaTeX(`\propto`·`\times`·`\rightarrow`·`\text{}`·`$…$`)를 유니코드 기호로 정리(`latex_to_unicode`/`unwrap_latex_cmd`) + **ammonia로 XSS 정화**. report.html: 렌더된 HTML 표시(`.report-md` 테이블·헤더 스타일), **원문 마크다운은 `<details>` "펼치기"로 접고 그 옆에 "복사" 버튼**(clipboard API + execCommand 폴백, 펼치기 토글 방지 stopPropagation). 핸들러는 `report`(원문)+`report_html`(렌더) 동시 전달. QA: 단위 +1(`render_report_html_tables_latex_and_sanitizes` — 테이블·헤더·수식기호·$제거·script 정화) → lib 184·studio 26 green. **돌던 서버는 재시작 필요(템플릿+바이너리).** ▣**추론형 모델 빈 응답 진단·견고화(2026-06-30)** — 사용자가 writer 모델을 `qwen3.5:9b`로 바꾼 뒤 일관성 점검·기타 AI 기능이 "조용히 동작 안 함". curl 진단: **qwen3는 사고를 `reasoning` 필드/`<think>`에 쏟는 추론형 모델**이라 `content`가 빈 채 `finish=length`로 끝남. 게다가 이 Ollama에 로드된 qwen3.5:9b의 **num_ctx가 4096**이라 프롬프트(≈2900토큰)+추론(5000자+)이 컨텍스트를 넘겨, max_tokens를 8192로 줘도 total 4096에서 잘려 본문이 빔. 같은 서버의 gemma4:12b·gemma4-book:latest은 추론이 짧아(~1400자) 정상 생성됨. 조치(`ai.rs`): ①`strip_think_tags`로 본문 속 `<think>…</think>` 제거(미닫힘=토큰고갈 시 이후 폐기) ②`extract_openai_content`로 본문이 비고 `reasoning`/`reasoning_content`가 있거나 `finish=length`면 **친절한 에러**("추론형 모델이 사고에만 토큰 소진 — 출력 토큰 늘리거나 비추론 모델 사용")로 표면화(기존엔 빈 문자열 반환→조용한 실패). generate/generate_json 양쪽 적용(구조화는 빈 본문 시 일반 호출 1회 폴백 유지). report_run 토큰 하한 2000으로 상향. 권고: 사고형(qwen3·gemma-reasoning)보다 **비추론 instruct 모델**(서버의 gemma4:12b 등)이 안정적; qwen3을 쓰려면 Ollama에서 num_ctx를 크게(16384+) 재로드해야 함. QA: 단위 +2(`strip_think_removes_reasoning_blocks`·`extract_content_handles_reasoning_starvation`) → lib 186 green. **돌던 서버는 재시작 필요.** ▣**모델 설정 프리셋 UI(2026-06-30)** — 모델을 바꿀 때마다 provider/model/base_url/key/context/output를 매번 손입력해야 해 번거롭던 문제. **전역 재사용 프리셋** 도입: 새 테이블 `book_model_presets`(name UNIQUE+모델 스펙, 프로젝트 무관·모든 작품 공유). 설정 화면(`/studio/{id}/settings`)에 ①"💾 모델 프리셋" 카드(목록+삭제, `<details>` 새 프리셋 추가/덮어쓰기 폼 — writer 현재값으로 프리필) ②각 역할 카드 상단에 "프리셋에서 채우기" **셀렉트박스**(선택 시 JS가 해당 역할 칸을 채움; writer는 컨텍스트·출력도 함께). 라우트 `POST settings/preset`(이름 UPSERT)·`POST settings/preset/{pid}/delete`. 핸들러는 presets + presets_json(JS용) + ?ok/?err 플래시 전달. QA: studio +1(`model_preset_save_list_and_delete` — 저장·목록 노출·삭제) → lib 186·studio 27 green. **돌던 서버는 재시작 필요.** ▣**프리셋 step=1 + 역할 적용 견고화(2026-06-30)** — ①프리셋 추가/메인 폼의 컨텍스트·출력 토큰 input을 step=1·min=1로(자유 조정). ②역할 카드의 "프리셋에서 채우기" 적용이 "안 된다"는 보고 → 통합 테스트로 셀렉트(`preset-pick`)·`presets_json`이 정상 렌더됨을 확인(원인은 서버 미재시작/시각 피드백 부재). JS를 견고화(DOMContentLoaded 바인딩·중복바인딩 방지·`Array.isArray` 가드·메인 폼 한정 조회로 프리셋 추가 폼과 name 겹침 회피) + **적용 시 채워진 칸을 노랗게 깜빡여 피드백**. QA: `model_preset_save_list_and_delete`에 셀렉트·presets_json 렌더 단언 추가 → lib 186·studio 27 green. **돌던 서버는 재시작 필요.** ▣**프리셋 수정 기능(2026-06-30)** — 프리셋이 추가/삭제만 되고 수정이 없던 문제(이름 변경 불가, 같은 이름 재저장으로만 덮어쓰기 가능). 라우트 `POST settings/preset/{pid}/update`(id 기준 UPDATE, 이름 변경 포함; 다른 프리셋과 이름 충돌 시 `?err=preset_dup`)+`preset_update` 핸들러 추가. 설정 화면 목록을 테이블→**항목별 `<details>`**(펼치면 인라인 수정 폼: 이름·제공자·모델·엔드포인트·키·ctx/out 편집 → "변경 저장", 하단 "이 프리셋 삭제")로 변경. 플래시 `ok=preset_updated`·`err=preset_dup` 추가. QA: `model_preset_save_list_and_delete`에 수정(이름·제공자·모델·컨텍스트 변경) 단언 추가 → lib 186·studio 27 green. **돌던 서버는 재시작 필요.** ▣**Ollama num_ctx 자동 전송으로 추론형 모델 구제(2026-06-30)** — 추론형 모델(qwen3 등)이 "본문 빈 결과(finish=length)" 에러를 내는 근본 원인은 Ollama 로드 시 **num_ctx 기본 4096**이라 프롬프트+긴 추론이 컨텍스트를 넘기는 것. curl 확인: `options.num_ctx`를 키우면(16384/32000) qwen3.5:9b가 content를 생성(0→763자+). 조치: `OpenAiCompatWriter`에 `num_ctx` 필드 + `with_context_window(cw)` 빌더 추가 — **base_url이 Ollama(11434/ollama 포함)일 때만** context_window를 `options.num_ctx`로 전송(상한 32768, VRAM 보호). 진짜 OpenAI/게이트웨이는 `options`를 거부하므로 base_url로 판별해 미전송. `writer_from(..., context_window)` 시그니처 확장 + 8개 호출부(book/studio)에서 cfg.context_window 전달. generate·generate_json 양쪽 body에 `options.num_ctx` 주입. 한계: qwen3는 추론이 11000자+로 길어 num_ctx를 키워도 max_tokens(리포트 8192) 안에서 잘릴 수 있음 → **여전히 비추론 instruct 모델(gemma4:12b) 권장**. QA: 단위 +1(`num_ctx_only_for_ollama_endpoints` — Ollama만 적용·32768 상한·OpenAI 미적용) → lib 187·studio 27 green. **돌던 서버는 재시작 필요.** ▣**목차 2단계 생성(2026-07-02)** — 한 번에 큰 목차(예 20장×8절)를 요청하면 로컬/추론형 모델(gemma4-book 등)이 계획은 세우나 실제 JSON은 1장 6절로 축소해 버리던 문제(로그로 확정: reasoning엔 "50절 4장" 계획, content는 1장 6절, finish=stop). outline_generate를 **2단계**로: ①`build_chapters_prompt`로 장 제목 N개만 생성(작은 출력→개수 안정) ②각 장마다 `build_sections_prompt`로 절 S개 생성(전체 장 목록·focus·시놉시스 맥락 주입). 장수/절수 입력 우선, 없으면 총분량(target_chars/chars_per)에서 산정(장 clamp 1~60, 절 1~40). 1단계 성공 후에만 기존 목차 교체(DELETE), 2단계 절 실패 장은 placeholder 1절로 진행(비파괴). `parse_chapters`/`parse_sections` 관대 파서(객체/문자열배열 수용). 각 호출이 작아 **모델 무관**(gemma4:e4b·gemma4-book·외부 API 모두 OK) — 실측 gemma4-book으로 5장×8절 정확 생성 확인. 옛 단일호출 경로(`parse_outline`/`OutlineJson`/`json_str`/`json_arr` + 테스트 2)는 제거. QA: 단위 `outline_two_phase_prompts_and_parsers` → lib 193·studio 25 green. **돌던 서버는 재시작 필요.**

## D-071: AI 모델 설정 재설계 — 프리셋+용도배정 관리자화 / 키 암호화 / 토큰 정상화 (구현 완료)

**날짜**: 2026-06-30~07-01. **상태**: **구현 완료**. `.env` AI 제거는 **(A) 완전 제거(clean cut)** — 업그레이드 후 관리자 ▸ AI 모델 관리(/admin/ai)에서 배정해야 AI가 동작(폴백 없음).

기존 AI 설정의 레거시를 걷어내고 새로 짠다. 사용자와 합의해 확정한 설계:

- **토큰 제어(번복)**: 작업별 출력 캡(8192/4096), 저장 캡(16000), num_ctx 32768 캡, 죽은 `Budget.output`을 **모두 제거** — 유저 입력값을 그대로 신뢰. 출력 길이 제한은 **명시적 `limit_output` 체크박스**로(체크=`max_tokens` 전송[유료 과금 보호], 미체크=생략[로컬 자유생성, num_ctx가 자연 한계]). Anthropic은 max_tokens 필수라 미체크 시 내부 기본값 대체. 토큰 판단을 **writer 한 곳으로 집중**(호출부 clamp 제거, 후처리만 기능 하한).
- **프리셋 중심 + 관리자 용도배정**: 모델 스펙은 재사용 프리셋(`ai_presets`: 이름·provider·model·base_url·암호화키·context_window·limit_output·output_tokens)으로, **용도(`ai_assignments`: studio / admin_assist)에 프리셋을 배정**. 프리셋 UI를 스튜디오에서 **관리자 영역(`관리자 ▸ AI 모델 관리`)으로 승격**. 런타임 조회라 모델 변경 시 **서버 재시작 불필요**.
- **스튜디오 단일 모델(번복, D-070)**: 기존 역할별(planner/writer/summarizer) 3종·프로젝트별 설정을 폐기 → **studio 배정 프리셋 1개로 목차·본문·요약 전부 호출**. `book_model_config` 테이블 제거.
- **D-064 통합**: 일반 글쓰기 보조가 `.env` 직결 → `admin_assist` 배정 프리셋 사용(없으면 폴백).
- **키 .env→DB 암호화(번복, D-026)**: `AI_PROVIDER/AI_MODEL/AI_BASE_URL/AI_API_KEY`를 .env에서 제거하고 **API 키는 관리자 UI 입력→DB에 AES-256-GCM 암호화 저장**. 암호화 키(앱 시크릿)는 표준 관례대로 **`.env`의 `APP_SECRET`** 한 줄(Rails secret_key_base/Django SECRET_KEY 방식). 운영 env(`AI_DAILY_LIMIT`/`AI_TIMEOUT_SECS`)는 키·모델이 아니므로 유지.
  - **D-026 보정**: "외부 키는 전부 .env" 원칙을 AI 키에 한해 번복 — 키는 암호화 DB, .env엔 마스터 시크릿(APP_SECRET)만.
- **임베더/벡터RAG(보존)**: 벡터 RAG는 **미구현이 아니라 구현됐으나 휴면**(코드 완비: `ai::embed`/`book::upsert_embedding`/`vector_search`/`pgvector_ready`/`rag_related` 벡터분기/`book_embeddings` DDL. D-070 §6의 "2차 pgvector+임베딩" 설계 기능). 비활성 원인은 pgvector 확장 미설치 + 임베더 미배정뿐. → **제거하지 않고 보존**: 용도 배정에 `studio`/`admin_assist` 외 **`embedder`(임베딩 전용, 선택)** 슬롯 유지. pgvector 설치+임베더 배정 시 자동 작동(현 동작 보존). 키워드 RAG는 폴백으로 유지. (초기 (A)제거 검토 → (B)보존으로 확정)
- **구현(6단계, 그린 유지하며 단계 커밋)**:
  1. `crypto.rs`(AES-256-GCM, `.env` `APP_SECRET` 파생) + `Config.app_secret` + deps(aes-gcm/base64/rand).
  2. 스키마 `ai_presets`(api_key_enc 암호화·limit_output) / `ai_assignments`(purpose→preset, ON DELETE SET NULL).
  3. `ai.rs`: `Preset`/`writer_from_preset`/`resolve_preset`/`resolve_writer`, `limit_output`로 max_tokens 전송/생략, num_ctx 캡 제거.
  4. 재배선: 저작(book.rs)이 단일 `studio` 배정, D-064가 `admin_assist`, 임베더가 `embedder` 배정 사용. 캡 전부 제거(유저값 신뢰).
  5. 관리자 UI `/admin/ai`(handlers/ai.rs): 프리셋 CRUD(암호화 키·수정 시 비우면 유지)+용도 배정, `Capability::Settings` 게이트, 네비 추가.
  6. 정리: `book_model_config`·`book_model_presets`·`load_model_config`·스튜디오 옛 설정 페이지/프리셋 핸들러/라우트/템플릿·프로젝트 모델 시드·`state.ai`·`from_env`/`writer_from`/`preset_from_env`·`.env`의 `AI_PROVIDER/MODEL/BASE_URL/API_KEY` **전부 제거**. `.env.example`·ARCHITECTURE 갱신. 스튜디오 모든 "모델 설정" 링크 → `/admin/ai`.
- **QA**: 단위(crypto 5·ai 리졸버/토큰) + 통합(tests/ai.rs `admin_ai_models_*` CRUD·배정, 비관리자 차단). lib/ai/studio 그린. (promotion.rs의 전체-재평가 테스트는 공유 DB 병렬 flaky — 본 변경과 무관.)
- **잔존물**: 기존 DB의 `book_model_config`/`book_model_presets` 테이블은 DROP하지 않고 무해한 잔존으로 둔다(새로 만들지 않음). 유료 API 키가 있었다면 `/admin/ai`에서 재입력(암호화 저장).

## D-072: 구조화 로깅 도입 (tracing) — RUST_LOG/LOG_FORMAT (구현 완료)

**날짜**: 2026-07-02.

기능별 boolean(`AI_DEBUG`)은 전역 디버깅에 안 맞아, Rust 표준인 `tracing`으로 통일.
- **의존성**: `tracing` + `tracing-subscriber`(env-filter, json). `run()` 진입에서 `init_logging()` 호출(dotenv 직후, `try_init`으로 재호출 안전).
- **환경변수**: **`RUST_LOG`**(레벨/모듈 필터, 미설정 시 info) — 예 `RUST_LOG=ondol_core::ai=trace`로 AI 요청/응답 전문만, `RUST_LOG=debug`로 전역. **`LOG_FORMAT=json`**이면 JSON 라인(수집·파이프), 미설정이면 사람이 읽기 좋은 형태.
- **AI 와이어 로깅**: 이전 `AI_DEBUG`(eprintln)를 제거하고 `tracing::trace!(target:"ondol_core::ai", request=%body, response=%resp, …)`로 이관. 키는 HTTP 헤더에만 있어 body 로그엔 미노출.
- **이관**: 기존 `eprintln!` 21개(에러/워커/승급/스튜디오 등)를 레벨에 맞춰 `tracing::error!/warn!/info!/debug!`로 전부 교체. 기동 배너(`println!`, admin 초기 비번 등 항상 보여야 하는 것)는 유지.
- 파생 사이트/테스트에서도 `init_logging()` 재사용 가능. 테스트는 subscriber 미초기화 시 이벤트가 no-op(무해).
- **파일 로깅 + 로테이션(winston-daily-rotate 대응)**: `tracing-appender` 추가. 콘솔(stderr)은 항상, `LOG_DIR` 설정 시 **롤링 파일**도 병행(논블로킹 쓰기). `LOG_ROTATION`=daily(기본)/hourly/never, `LOG_KEEP`(기본 14)로 보관 개수 제한(초과분 자동 삭제). `init_logging()`이 `WorkerGuard`를 반환하고 `run()`이 수명 동안 붙잡아 종료 시 flush. `/logs`는 .gitignore. QA +1(`rolling_file_appender_writes_log_line`).
- QA: lib 194 · studio 25 · ai 10 green.

**세부 역할 배정(2026-07-02)**: 저작 스튜디오를 단일 studio에서 **역할별 오버라이드**로 확장(D-071 단일화 부분 완화). 용도에 `studio_planner`(목차·기획·제안·리포트)/`studio_writer`(집필·퇴고)/`studio_summarizer`(요약·후처리) 추가. `studio_preset(state, role)`/`studio_preset_opt(state, role)`가 `studio_{role}` 우선, 없으면 기본 `studio`로 폴백 → 하나만 배정해도 동작하고, 원하면 목차만 다른(더 깔끔한) 모델로 분리 가능. 후처리(요약)는 studio_summarizer, 없으면 집필 프리셋 재사용. 관리자 ▸ AI 모델 관리에 세부 역할 배정 행 3개(└ 들여쓰기, "기본 사용" 기본값) 추가. `ai_assign` 검증에 새 purpose 추가. QA: tests/ai.rs에 studio_writer 배정 단언 추가 → lib 193·studio 25·ai green.

**목차 2단계 생성 번복 → 1단계 복원(2026-07-02)**: 5add4f6의 2단계 목차 생성(장 제목 N회 + 장별 절 N회 = 최대 N+1회 LLM 호출)은 큰 목차에서 **호출 수가 곱해져 너무 느렸다**. 위 세부 역할 배정으로 목차만 깔끔한 모델(studio_planner)로 분리할 수 있게 됐으므로, 안정성 목적의 2단계는 불필요 → **단일 호출 1단계로 복원**(`outline_generate`가 관대 파서 `parse_outline`/`OutlineJson`으로 한 번에 장·절 트리 생성, 프리셋은 studio_planner 유지). book.rs의 `OutlineCtx`/`build_chapters_prompt`/`build_sections_prompt`/`parse_chapters`/`parse_sections` 및 2단계 단위테스트 제거, studio.rs 관대 파서·`parse_outline_json_shape`/`parse_outline_tolerant` 복원. QA: lib 194·studio 25 green. (장·절 수가 부족하면 studio_planner에 더 큰/깔끔한 모델을 배정하는 방향으로 대응.)

**종료 후 삭제 교착 수정(2026-07-02)**: 사용자 보고 — 목차 전체삭제가 "진행 중"으로 막히는데, 대시보드 ‘종료’를 눌러도 여전히 못 지웠다. 원인 ①`write/stop`이 `pending` 잡만 지우고 `running` 잡·`generating`/`reviewing` 절을 남겨 `project_busy`가 계속 true(paused면 워커가 안 돌아 영영 안 풀리는 교착), ②busy 에러 배너 버튼이 안내문("대시보드에서 종료")과 달리 `/admin/ai`(모델 패널)로 감. 수정: ⓐ`project_busy`는 **paused 프로젝트를 not-busy로 판정**(워커가 잡을 안 집으므로 삭제 안전), ⓑ`stop`을 완전 정지로 — 진행·대기 잡 모두 취소 + `generating→pending`·`reviewing→drafted`(워커 기동 시 고아 회수와 동일, 본문 보존), ⓒ배너 버튼을 `err_kind=="busy"`면 대시보드로 분기. QA: tests/studio.rs `stop_unblocks_delete_after_busy` 추가 → lib 194·studio 26 green.

**목차 개수 지시 강화(2026-07-02, 프롬프트만)**: 장/절 수를 명시해도 모델이 힌트로만 받아 개수를 안 지키던 문제 완화. 자르기/채우기·재생성 없이 **프롬프트 지시만 강화** — 시스템 문구에 "개수는 절대 조건", `constraint`에 "반드시 정확히 N개"(둘 다 입력 시 총 N×M 명시), JSON 스키마 뒤에 `[개수 엄수 — 절대 조건] 배열 길이를 정확히 N/M으로, 이야기를 그 안에서 완결되게 배분` 못박음. 개수 100% 보장은 아님(큰/지시 잘 따르는 모델을 studio_planner에 배정 권장). 코드 강제(자르기/채우기)는 스토리 아크 훼손 우려로 채택 안 함.

## D-073: 스키마 마이그레이션 러너 도입 (구현 완료 — D-004 대체)

- **날짜**: 2026-07-02
- **배경**: 스키마가 `db.rs`의 943줄·130개 멱등 DDL 단일 블록으로만 관리돼 **버전/롤백/이력이 없었다**(D-004의 "운영 전 sea-orm-migration" 보류가 부채로 남음). 파생 사이트(D-026)를 배포 후 업그레이드할 때 재작업·사고 위험.
- **결정**: **경량 임베드 마이그레이션 러너**를 도입한다(무거운 sea-orm-migration 대신 — 단일 바이너리 철학·기존 raw-DDL 스타일과 일치).
  - `migrations/NNNN_*.sql` 파일을 `include_dir`로 **바이너리에 임베드**, 기동 시 `db::migrate`가 파일명 오름차순으로 **미적용분만 트랜잭션 단위**로 실행하고 `schema_migrations(version, applied_at)`에 기록.
  - 기존 db.rs DDL 전체(12~755줄)를 `0000_baseline.sql`로 **그대로 동결**. 모든 구문이 `IF NOT EXISTS`라 **기존 배포 DB에 재실행돼도 무해**(no-op 후 v0 마킹) → 별도 흡수 절차 불필요. 신규 변경은 새 번호 파일로만 추가.
  - pgvector(`book_embeddings`)는 확장 미설치 환경에서 실패하므로 **트랜잭션 밖 best-effort**로 db.rs에 유지(기준선에 넣지 않음). 시드(admin/게시판/메뉴/페이지)는 스키마가 아니므로 SeaORM 시드 로직 그대로 유지.
- **대안**: sea-orm-migration(러너·CLI 무겁고 엔티티 결합↑), sqlx migrate(빌드타임 DB 필요). 둘 다 현 스타일과 마찰이 커 미채택.
- **검증**: 빈 DB에 기준선 적용 시 67테이블 생성·재적용 멱등(psql), 기존 test DB 재실행 no-op, 통합 `tests/migrations.rs`(기준선 1회 기록·러너 재실행 멱등). 전체 스위트 그린.

## D-074: 성능 — 측정 우선 + 인프로세스 캐시 (측정 인프라 구현, 캐시는 측정 후)

- **날짜**: 2026-07-02
- **결정(방향)**: 단일 서버 전제(메모리 원칙) 유지 → **Redis 없이** 진행. ①**측정 먼저**, ②`moka`/ArcSwap 인프로세스 캐시(`page_context`의 메뉴/테마/site_settings 등, 쓰기 시 무효화), ③공개 GET에 ETag/Cache-Control. "측정 없는 최적화 금지"(PRINCIPLES) 준수.
- **1단계 구현(측정 인프라)**: 요청 지연 계측 미들웨어 `request_timing`(build_app, error_page 바로 바깥) — target `ondol_core::perf`, 평소 DEBUG·**느린 요청(`SLOW_REQUEST_MS`, 기본 500ms↑)은 WARN 승격**. 부하 스크립트 `scripts/loadtest.sh`(oha) 추가. `.env.example`에 perf 로그/임계값 문서화.
- **보류(의도적)**: `page_context`의 menus·site_settings 쿼리는 초소형 인덱스 테이블(수십 행)이라 **핫 경로로 확인되기 전까진 캐시하지 않는다** — 6+ 쓰기 지점 무효화 결합·테스트 write-then-read 리스크를 감수할 근거가 아직 없음. 위 계측/부하로 병목이 실측되면 그 경로에만 캐시 적용.
- **상태**: 측정 인프라 완료 → **D-083에서 실측 수행**(검색 병목 확인·인덱스로 해소). page_context 캐시는 실측 근거 없음으로 **보류 확정**.

## D-075: i18n 골격 도입 (골격 구현, 문자열 추출은 점진)

- **날짜**: 2026-07-02
- **결정**: 경량 자체 카탈로그 방식 채택(무거운 fluent 대신 — include_dir·단일바이너리 일관성). `i18n/<lang>.json`(플랫 "키":"문자열")을 바이너리 임베드, `i18n::translate(lang,key)` 폴백 체인(요청 lang → 기본 ko → **키 원문**으로 누락 가시화). Tera 함수 `{{ t(key="...", lang=lang) }}` 등록. `page_context`가 `lang`(현재는 `Config.default_lang` = `.env DEFAULT_LANG`, 기본 ko) 주입.
- **범위**: 골격 + ko/en 카탈로그 + 대표 문자열(footer 등) 이관. **문자열 전면 추출은 상시 작업**(빅뱅 금지). 회원별/Accept-Language 언어 결정은 후속.
- **검증**: 단위 `i18n::tests`(폴백 lang→ko→key, 카탈로그 로드) + 렌더 스모크 그린.
- **상태**: 골격 완료 / 문자열 추출 점진, lang 결정 고도화 후속.

## D-076: 편집 UX 현대화 — 아일랜드 방식 (첫 슬라이스 구현, HTMX)

- **날짜**: 2026-07-02
- **배경**: 헤드리스 API는 이미 존재(D-057). 진짜 공백은 관리자/작성 편집 경험.
- **결정**: SSR·SEO 철학을 버리는 **전면 SPA 재작성은 하지 않는다**. 관리자 상호작용을 **HTMX 아일랜드**로 점진 강화(사용자 선택). 라이브러리는 이식성(외부 의존 최소화, CLAUDE.md)을 위해 **로컬 vendor**(`static/vendor/htmx.min.js`, CDN 아님).
- **구현(전 관리자 목록 일괄)**: 처음엔 회원만 fragment 방식으로 했으나(사용자 지적 "왜 회원만"), **모든 관리자 목록에 동일 패턴으로 확대**하며 방식을 통일 — 핸들러 변경 없는 **클라이언트 `hx-select`** 방식으로 표준화(회원의 특수 fragment 핸들러 분기는 되돌림). 규약: 목록 영역을 `<div id="admin-list">`로 감싸고, 검색 폼/페이지 링크(boost)/필터 탭이 `hx-target=#admin-list hx-select=#admin-list hx-swap=outerHTML hx-push-url` 로 **그 영역만 교체**(서버는 전체 페이지 응답, htmx가 영역 추출). 공용 `partials/pager_admin.html`(pager를 boost로 감쌈). 한 페이지 2목록(promo=팝업/배너, uploads=탭)은 고유 id(`admin-list-popup/banner`)로 분리.
- **검색은 버튼/Enter로만**: 즉시검색(keyup 트리거)은 UX상 별로라 제거(사용자 요청).
- **적용 목록**: members·boards·faqs·pages·polls·posts·shop_products·shop_orders·api·promo(2) + 페이저형 inquiries·reports·waf·uploads(탭). 행 내 POST(삭제/토글)는 일반 동작 유지(confirm 보존) — in-place 삭제는 후속.
- **공개 목록 확대**: 같은 hx-select 패턴을 공개 목록에도 — 게시판 글목록(`board_toolbar` 검색폼·카테고리탭 + `board_pager`를 공용 hx화, 각 스킨이 `#board-list`로 감쌈; 코어 list·blog·gallery. magazine은 검색/페이저 미사용이라 제외)·상점 목록(`#shop-list`). SSR 유지라 SEO 무영향(전체 응답 그대로 + htmx가 영역만 교체).
- **상호작용 in-place**: 글보기 댓글 영역(`#comments`) 등록/답글/좋아요/삭제, 추천·스크랩 바(`#vote-bar`), 홈 설문 투표(`#poll-box`)를 부분 갱신 — POST→리다이렉트를 htmx가 따라가 해당 영역만 추출·교체(핸들러 변경 없음). 삭제는 `hx-confirm`(네이티브 onsubmit 대체).
- **제외(의도)**: 상세보기 본문·글쓰기/설정 폼·로그인/가입 등 1회성 페이지는 이득 없어 미적용.
- **에디터 현대화(A안 채택)**: 블록 에디터 교체(B)/경량 WYSIWYG(C) 대신 **Toast UI 유지 + 로컬 vendor + 버전 고정**을 택함 — 진짜 약점은 "낡음"이 아니라 CDN `latest` 의존(이식성·안정성). `static/vendor/toastui-editor(-all).(css|js)`(3.2.2 고정, htmx와 동일 vendoring), 에디터 3곳(post_form·admin/page_edit·wiki/edit)의 CDN → 로컬 경로(`?v=asset_version`). 저장 계약(getHTML→content-field→ammonia)·이미지 업로드 훅·AI훅 **무변경**. 최소 디자인 정합 `static/editor-theme.css`(외곽·글꼴만, 내부 레이아웃 불변). B/C는 저장포맷·정화·업로드·기존글 호환 재작업이 커 트리거 시에만.
- **검증**: `admin_lists_have_htmx_partial_markup`(관리자), `post_view_has_htmx_interaction_markup`(#comments·#vote-bar), `write_editor_uses_local_vendored_toastui`(CDN 제거·로컬 로드) + 공개 목록/댓글 렌더 → 통합 그린.
- **상태**: 관리자·공개 목록 + 핵심 상호작용 + 에디터 vendoring(A) 완료.

## D-077: CI/CD — GitHub Actions + Docker/GHCR 자동 배포 (구현)

- **날짜**: 2026-07-02
- **배경**: 원격이 자체 git뿐이라 GitHub 추가 + Actions로 운영 자동 배포가 필요. 배포 방식 3택(Docker/GHCR·바이너리+systemd·서버빌드) 중 **Docker/GHCR** 채택(사용자 선택) — 이미 docker-compose 사용, 런타임 리소스(templates/static/themes/skins) 번들·glibc 불일치 없음·재현성.
- **결정/구성**:
  - `Dockerfile` 멀티스테이지(rust:1-bookworm 빌더 → debian:bookworm-slim 런타임, glibc 일치). 마이그레이션·i18n은 빌드 시 내장, 템플릿·정적·테마·스킨은 이미지에 복사, uploads/logs는 볼륨. 비루트 실행, `BIND_ADDR=0.0.0.0:3000`.
  - `docker-compose.prod.yml`: 앱(GHCR 이미지)+postgres, `.env` env_file(APP_SECRET/SMTP…), `DATABASE_URL`은 compose가 `postgres` 서비스로 주입, 포트 `127.0.0.1:3000`(nginx 앞단), PG healthcheck.
  - `.github/workflows/ci.yml`: PG 서비스 컨테이너 + `cargo test --workspace --locked`(테스트가 ondol_test 자동 생성, `TEST_DATABASE_URL`).
  - `.github/workflows/deploy.yml`: build-push(GHCR, GHA 캐시) → deploy(appleboy/ssh-action로 `compose pull && up -d`). GHCR 인증은 `GITHUB_TOKEN`으로 처리(별도 PAT 불필요). 시크릿: `DEPLOY_HOST/USER/SSH_KEY`.
  - 스키마 자동 마이그레이션(D-073)이라 배포=이미지 교체+재기동. 시크릿은 서버 `.env`에만.
- **문서**: [DEPLOY-CICD.md](DEPLOY-CICD.md)(신규, 이 경로) + 기존 [DEPLOY.md](DEPLOY.md)(바이너리+systemd 네이티브)에 상호 링크. `.env.example`에 POSTGRES_PASSWORD/APP_IMAGE 추가.
- **대안**: 바이너리+systemd(가볍지만 glibc·다중디렉터리 동기 직접 관리), 서버빌드(운영서버 빌드 부하) — 미채택(문서엔 네이티브 병기 유지).

## D-078: 오픈소스 공개 — MIT 라이선스 (준비)

- **날짜**: 2026-07-02
- **배경**: public 공개(스타·채택 목표) 전 보안·법적 감사. **git 히스토리 감사 결과 시크릿 유출 없음**(.env 미커밋·키/인증서/실 크리덴셜 없음, 210커밋 전량 확인) → 히스토리 재작성 불필요.
- **결정**: **MIT** 라이선스 채택(관대·생태계 표준, 스타/채택 최적; Apache-2.0/AGPL 대비 초기 진입장벽 최소). `LICENSE` 추가, 두 크레이트 `Cargo.toml`에 `license = "MIT"`, README에 라이선스·서드파티(htmx 0BSD·TOAST UI Editor MIT) 표기.
- **정리**: 내부망 IP `192.168.0.3`(ai.rs 단위테스트 리터럴, 런타임 아님 — 실 주소는 DB 프리셋 D-071) → `localhost`로 일반화. README의 낡은 "미구현" 문구(CSRF/세션/마이그레이션)를 실제 구현 상태로 수정.
- **사용자 몫(자동화 불가)**: GitHub repo 생성·push·Public 전환, repo 설명/토픽, (선택) 커밋 author 이메일 정책·스크린샷.
- **브랜드명 = Ondol(온돌)**: 공개용 브랜드로 채택(확인: crates.io 미사용·GitHub 유명 프로젝트 없음). 온돌=집을 데우는 난방 → "커뮤니티가 모여 사는 따뜻한 공간" 서사. README는 **영/일/한 3개 파일**(README.md=영어 기본 + README.ja.md + README.ko.md, 상단 언어 링크바 — GitHub 마크다운은 진짜 탭 미지원이라 파일 분리 방식) + `docs/screenshots/` 자리. 코어 크레이트(`ondol-core`)·바이너리·이미지명 리네이밍은 후속(선택).

- **멀티 DB(SQLite/MySQL)**: D-002(PostgreSQL 확정)와 충돌. `$n` 바인딩·TIMESTAMPTZ·`ON CONFLICT`·advisory lock·pgvector·JSON 연산이 Postgres 특화 → 이식 비용(수천 줄) 대비 단일 서버 대상에선 이득 미미. **미채택**(필요 시 리포지토리 경계에서만 추상화).
- **연합(ActivityPub)**: actor/서명HTTP/inbox·outbox/WebFinger 등 대형 서브시스템. 비공개 다중 서비스 뼈대 성격과 불일치 → **보류**(특정 파생이 요구하면 옵션 feature 크레이트로).

## D-079: 저장소 전체 리네이밍 rBoard → Ondol (완료)

- **날짜**: 2026-07-03
- **배경**: 오픈소스 브랜드(D-078)로 Ondol 확정 → 코드/문서 전반의 `rboard` 정체성을 일괄 전환.
- **결정/실행**: 애플리케이션 정체성 전부 `ondol`로 —
  - 크레이트: `crates/rboard-core` → `crates/ondol-core`(디렉터리 `git mv`), 패키지 `rboard-core`→`ondol-core`, `rboard`(바이너리)→`ondol`. Rust 참조 `rboard_core`→`ondol_core`(311곳).
  - 브랜드/문서: `rBoard`→`Ondol`(전 문서·주석·site_name 기본값), 로그 파일 prefix `rboard`→`ondol`, 임시 디렉터리 prefix.
  - 컨테이너/이미지: docker 이미지 `…/cms`→`…/ondol`, 컨테이너 `rboard-*`→`ondol-*`, 볼륨 `rboard-pgdata`→`ondol-pgdata`, systemd/경로 `/srv|/opt/rboard`→`ondol`.
  - **DB까지 통일(사용자 요청, 데이터 폐기 가능)**: DB 유저/이름/`rboard_test`→`ondol`/`ondol_test`. 개발 볼륨 재생성(down+새 볼륨), CI/compose/.env.example/tests 기본값 갱신.
- **검증**: `cargo build`(ondol-core/ondol) + 새 ondol DB로 전체 스위트 재실행. Cargo.lock 자동 재생성.
- **주의**: `rboard-*` 이름의 기존 개발 볼륨/컨테이너는 폐기. 파생 사이트(있다면)는 `ondol_core::` 참조·이미지명 갱신 필요.

## D-080: 구조 리팩터링 캠페인 — 갓 파일 분해·가드 추출기·라우트 분산 (완료)

- **날짜**: 2026-07-03~04
- **배경**: 코드베이스 부채 감사(2026-07-03) 결과 "구조는 건강하나 핸들러 갓 파일과 반쯤 걸친 계층이 부채". 우선순위 7개를 사용자 승인 후 순차 실행(각 단계 커밋+전체 테스트).
- **실행 내역**:
  1. **갓 파일 분해**: `handlers/admin.rs`(3,861줄)→`admin/{overview,structure,members,content,settings,shop}`, `handlers/api.rs`(2,180줄)→`api/{oauth,public,developer,webhooks}`, `handlers/studio.rs`(2,267줄)→`studio/{projects,outline,bible,publish,nodes}`. 공용 헬퍼는 각 mod.rs + `pub use` 재노출로 외부 참조 무변경.
  2. **일괄 삭제 중복 제거**: 동일 골격 핸들러 9종 → `bulk_delete_handler!` 매크로(admin/mod.rs).
  3. **가드 추출기**: `require_cap`/`require_staff` 검사·리다이렉트 107곳 → 시그니처의 `RequireCap<caps::X>`/`Staff` 추출기(handlers/guard.rs). 인가가 타입으로 강제돼 누락이 컴파일 에러로 드러남(Spring 메서드 시큐리티 대응, AOP D-034).
  4. **DDD 경계 확정(a안)**: post/comment/member의 로직-리치 유스케이스는 이미 4계층(D-036) — 추가 이관은 보일러플레이트만 늘어 **하지 않기로 확정**. 기준을 [DDD-MIGRATION.md](DDD-MIGRATION.md) "경계 확정"에 명문화(규칙 2개+면 4계층, 아니면 직결).
  5. **라우트 분산**: `core_router()` 240개 라우트를 각 핸들러 모듈의 `pub fn routes()`로 이동, core_router는 merge만. 라우트가 핸들러와 같은 파일에 있어 응집도↑, api의 특수 계층 라우터(v1 토큰·oauth·공개 CORS)도 `api::{v1_routes,oauth_endpoints,public_routes}`로 이동. 중복 경로는 axum이 기동/테스트 시 패닉으로 즉시 검출.
  6. **book.rs 분할**: 2,061줄 → `book/{mod(예산·잡 적재·프리셋), worker(잡 처리·품질 게이트·RAG), prompts(프롬프트 조립·파싱 순수 함수), compile(발행 컴파일)}`. `book::*` 경로는 재노출로 유지.
  7. **DTO 중복 제거**: 갓 파일 분해가 파일 간 중복을 이미 해소 → 남은 실중복은 파일 내 이중 정의 2건(GroupOpt·DayCount)뿐이라 모듈 상단 단일 정의로 승격. 파일 간 동형 DTO(BoardOpt 등)는 맥락이 달라 공용화 시 결합만 생겨 **의도적으로 유지**(뷰별 DTO 컨벤션 존속).
- **효과**: 최대 파일 3,861줄→수백 줄대, 인가·라우트가 선언적으로. 동작 변화 없음(전 단계 전체 스위트 그린).

## D-081: 공개 API 폐기(deprecation) 정책 — 한 버전 유예 (명문화)

- **날짜**: 2026-07-04
- **배경**: Phase 8 잔여 과제. 파생 사이트(D-030/D-031)가 `SiteHooks`·`routes()`·재노출 의존성에 의존하므로, 뼈대의 공개 API를 깨는 변경이 머지 시 파생을 조용히 부수는 위험.
- **결정**: ①깨는 변경은 `#[deprecated(note=...)]` 표시 후 **다음 릴리스부터 제거 가능**(한 버전 유예) ②`SiteHooks` 메서드 추가는 기본(no-op) 구현 필수 ③CHANGELOG에 Deprecated/Removed 명시 ④불가피한 즉시 파괴(보안)는 BREAKING 표기 + 파생 사이트 목록 따라 개별 통지. 전문은 [DERIVED-SITES.md §4](DERIVED-SITES.md).
- **적용 범위(공개 API 정의)**: `SiteHooks`, `run()`/`build_app()`, `ondol_core::` 재노출, 핸들러 모듈 `routes()`, `AppState` 공개 필드.

## D-082: PSA 파일 저장소 — FileStore 트레이트 (구현 완료, D-009 추후안 실현)

- **날짜**: 2026-07-04
- **배경**: Phase 8 잔여 과제. 업로드 파일 I/O가 핸들러 곳곳에서 `tokio::fs` + `config.upload_dir` 직접 조작으로 흩어져 있어, S3 등 오브젝트 스토리지 전환 시 호출부 전면 수정이 필요했다.
- **결정**: `src/storage.rs`에 **`FileStore` 트레이트**(save/read/delete/copy — 업로드 루트 기준 상대 경로) + `LocalFileStore` 구현. `AppState.files`로 주입(mail.rs `Mailer`와 동일 패턴: 박싱 future로 dyn 호환, async-trait 의존성 없음 — D-026). 호출부 8곳(post/user/upload/admin shop·content/files/maintenance/file_jobs) 이관.
- **경계**: 경로는 DB `stored_name`과 동일한 상대 경로라 저장소 교체 시 데이터 마이그레이션 불필요. `..`/절대 경로는 방어적으로 거부. **테마·스킨 설치와 발행 임시파일은 제외**(서버 로컬 패키지 관리 — 업로드 저장소가 아님). `/uploads` ServeDir 공개 서빙은 로컬 전용 — 원격 저장소 구현 시 서빙(프리사인 URL 등)도 함께 교체(그때의 과제).
- **동작 계약**: `delete`는 멱등(없으면 Ok — 기존 best-effort `let _ =` 관행 보존), `save`/`copy`는 중간 디렉터리 자동 생성.
- **검증**: storage 단위 4(저장/멱등 삭제/복사/경로 탈출 거부) + posts·shop·admin_content 통합 슬라이스.

## D-083: 성능 실측(D-074 2단계) — 검색 pg_trgm GIN 인덱스, 캐시는 보류 확정

- **날짜**: 2026-07-04
- **측정**(D-074 인프라: release 빌드 + 합성 데이터 글 2만/댓글 3만 + `scripts/loadtest.sh` oha n=1000 c=50, 로컬):
  - `/` 246rps(p50 202ms) · `/board/{slug}` 390rps(127ms) · `/sitemap.xml` 522rps(95ms) · **`/search` 75rps(p50 639ms, 단건 117ms) ← 유일한 병목**
- **원인**: 통합검색·게시판 검색의 `ILIKE '%q%'`가 posts.content 순차 스캔(인덱스 불가 패턴).
- **결정**: `db::init`에 **pg_trgm 확장 + GIN 트라이그램 인덱스 4개**(posts/wiki_pages의 title·content)를 pgvector와 같은 **best-effort 패턴**으로 추가 — contrib 확장이 없는 환경에선 조용히 스킵(검색은 느리지만 동작, 기동 정상). 버전드 마이그레이션이 아닌 이유: 확장 생성 권한이 없는 환경에서 마이그레이션 실패=기동 실패가 되는 것을 피함.
- **효과(재측정)**: `/search` **75→395rps(5.3배), p50 639→126ms, 단건 117→22ms**. 다른 경로는 특정 나쁜 쿼리 없이 DB 풀(기본 10) 대기가 지배 — 인스턴스/풀 증설로 선형 확장되는 정상 패턴.
- **캐시 보류 확정**: 실측 결과 page_context(메뉴/설정)류는 병목이 아님 → D-074의 인프로세스 캐시(무효화 결합 리스크)는 도입하지 않는다. 추후 트래픽 실측에서 핫 경로가 확인되면 그 경로에만.

## D-084: 2차 리팩터링 — 도메인 규칙 단일 경로화 + 잔여 구조 정리 (완료)

- **날짜**: 2026-07-04
- **배경**: D-080 캠페인 후 재감사. 크기 부채보다 **같은 도메인 행위가 두 벌로 구현된 정합성 위험**이 상위로 확인됨.
- **실행 내역**:
  1. **API 주문 → PlaceOrderService 재배선**: api create_order의 자체 재고차감/INSERT/배송비를 제거하고 `place_lines` 유스케이스 + 리포지토리 `place_tx` 공유 트랜잭션으로 통일. API 핸들러엔 읽기 전용 사전 검증과 전송 관심사만 잔류.
  2. **수동 등업/강등 → promote_member 통합**: user_groups+promotion_history+알림 쓰기 묶음을 `apply_grant`(공유)/`grant_manual`/`revoke_manual`로 단일화. 권한상승 차단은 표현 계층 유지.
  3. **post.rs 갓 파일 분해**: 1,477줄 → `post/{list,view,write,attach,actions}` (마지막 갓 파일. attachments는 엔티티명 충돌로 attach).
  4. **Member 추출기**: 로그인 필수 가드 22곳을 `guard::Member`(비로그인→/login)로 승격 — RequireCap(D-080 #3)과 같은 AOP 패턴. 조건 분기 속 리다이렉트(위키 레벨 게이트·비회원 허용 분기·OAuth 동의)는 로직이므로 유지.
  5. **db::init 시드 분리**: seed() 함수로 초기화 흐름 정리.
- **의도적 보류**: book/worker process_one(242줄 — 선형 파이프라인), api/public·prompts 파일 크기(응집), 2곳뿐인 SQL 중복(mail_templates 등).
- **검증**: 각 단계 관련 통합 슬라이스 그린(promotion·rbac·api·shop·posts·comments·auth·extras·migrations·site_settings) + 단위 그린.

## D-085: 3차 리팩터링 — 미들웨어 규칙 캐시 + 잔여 응집도 정리 (완료)

- **날짜**: 2026-07-04
- **핵심(성능)**: 최외곽 미들웨어 waf_guard·ip_guard가 **모든 요청에서 site_settings를 각 1회 조회**하던 것을 `security::RuleCache`(ArcSwapOption) 인프로세스 캐시로 대체. 갱신은 ①관리자 저장(설정/WAF) 시 `invalidate()` 즉시 ②TTL 60초(다중 인스턴스 D-025·직접 SQL 변경 1분 내 수렴). 실패 시 이전 스냅샷 유지(없으면 빈 규칙 fail-open). D-074 "실측된 핫 경로에만 캐시" 기준의 **첫 적용** — 쓰기 지점 2곳뿐이라 D-074가 우려한 무효화 결합이 없음. **효과(release·글 2만·c=50)**: sitemap 522→765rps(+47%), 목록 390→480(+23%), 검색 395→477(+21%). page_context류 캐시는 여전히 보류(홈은 자체 쿼리 지배로 캐시 무관 확인).
- **구조 정리**:
  - `spawn_periodic` 헬퍼 — run()의 워커 4개(interval 루프 골격 복사) 한 줄 선언화.
  - 글 보기 `view()` 235줄 → 단계 헬퍼 5개(bump_hit/load_comments/my_interactions/insert_blog_nav/insert_seo).
  - `handlers/ai.rs` 865줄 → `ai/{assist,compose,models}` (D-064/D-071 관심사 분리).
  - `security.rs` 466줄 → `security/{csrf,captcha,ip,throttle,rules,waf}` (관심사 6개 분리).
- **주의(파생 사이트)**: 보안 규칙(waf_*·banned_ips·admin_ips)을 앱 밖에서 직접 SQL로 바꾸면 반영까지 최대 60초. 즉시 반영이 필요하면 `state.rules_cache.invalidate()` 호출(테스트 하네스 set_setting이 예시).
- **검증**: 각 단계 관련 슬라이스 + 심볼 전수 대조(ai/security 분할) 그린.

## D-086: 4차 스윕 — 삼켜지던 실패 3건 정리 (완료, 리팩터링 캠페인 종료)

- **날짜**: 2026-07-04
- **수정**:
  1. **발행 첨부 FileStore 이관**: 스튜디오 게시판 발행의 전문 md/pdf 첨부가 `tokio::fs` 직접 쓰기로 D-082를 우회(임시파일로 오분류) → `state.files.save()` 경유 + 실패 전파(첨부 없는 발행글이 소리 없이 생기는 것 방지). Typst 렌더용 임시 디렉터리는 업로드가 아니므로 직접 조작 유지.
  2. 가입 시 기본 '회원' 그룹 배정 실패를 무시하던 것 → 베스트에포트 유지 + `warn` 로그(관찰 가능).
  3. 위키 되돌리기가 도메인 검증 결과를 버리던 것 → 실패 시 오류 안내 리다이렉트.
- **스윕 결론**: 4차에서 한계 효용 도달 — `let _ =` 잔여는 전수 확인 결과 모두 의도된 베스트에포트(주석 명시), 테스트/템플릿/정적 자원 건전. **리팩터링 캠페인(D-080·D-084·D-085·D-086) 종료**, 이후는 기능 과제(ROADMAP)로.

## D-087: 소셜 로그인 — 카카오/네이버/구글 OAuth2 (구현 완료, ROADMAP 보류 해소)

- **날짜**: 2026-07-04
- **배경**: ROADMAP Phase 5 보류 항목("앱 키 발급 등 외부 설정 선행"). 키를 .env로 주입하고 미설정 제공자는 노출하지 않는 **선택 기능**으로 구현하면 뼈대(D-026) 원칙과 정합 — 파생 사이트는 키만 넣으면 활성화.
- **구성**:
  - **스키마**: `user_identities`(user_id FK CASCADE, provider+provider_uid UNIQUE, email 참고용) — `migrations/0001_social_login.sql`(D-073 러너).
  - **설정**: `OAUTH_{KAKAO|NAVER|GOOGLE}_CLIENT_ID/SECRET`(.env) → `Config.oauth`. 엔드포인트/스코프는 공개 표준값 상수(handlers/social.rs). 콜백 `{SITE_URL}/auth/{p}/callback`.
  - **흐름**: `/auth/{p}`(세션 state 발급) → 콜백(state 검증→코드 교환→프로필) → ①연결 회원 로그인 ②로그인 중이면 현재 계정에 연결 ③신규면 자동 가입(`RegisterMemberService` 재사용 — 형식/중복/포인트/그룹 규칙 공유, email_verified=true) 후 로그인. 세션 확립은 일반 로그인과 공유(`user::complete_login` — 장바구니 병합·cycle·등업 평가).
  - **도메인**: `evaluate_social_login`(순수) — 비밀번호·이메일 인증 검사 없음(제공자가 본인 인증), **차단은 우회 불가**, 휴면/탈퇴 복원 규칙 동일. `LoginService::authenticate_social` 유스케이스.
- **보안 결정**: ①**이메일로 기존 계정 자동 연결 금지** — 제공자 이메일 신뢰도가 제각각이라 계정 탈취 벡터(연결은 로그인 상태에서만) ②state 토큰 1회용(세션, 사용 즉시 제거) ③제공자 장애/거부는 500이 아니라 로그인 화면 안내로.
- **UX 개선(같은 날 반영)**: ①신규는 즉시 생성하지 않고 **가입 확인 화면**(/auth/confirm — 프로필은 세션 보관, 인가 코드 1회용) ②같은 이메일의 기존 계정이 있으면 확인 화면에서 마스킹된 아이디와 함께 "기존 계정 로그인 후 연결" 안내(자동 병합은 계속 금지) ③프로필에 **연결 목록/해제 UI**(/auth/{p}/unlink) — 이메일 없는 계정의 마지막 연결은 해제 거부(복구 수단 상실 방지).
- **후속**: 소셜 전용 계정의 비밀번호 설정 흐름, 버튼 브랜드 스타일.
- **검증**: 단위 5(도메인 판정 2 + URL 조립·userinfo 파싱 3) + 통합(미설정 미노출·가드) + migrations 0001 적용 확인. auth·shop·rbac 슬라이스 그린.

## D-088: 소셜 중복 계정 대응 — link-on-login(예방) + 관리자 병합(수습)

- **날짜**: 2026-07-05
- **배경**: 연결 안 한 기존 회원이 소셜 버튼으로 별도 계정을 만들 수 있는 문제(D-087의 잔여 리스크). 업계 조사 결과: 예방은 XenForo류 **link-on-login**(소셜 로그인 시 그 자리에서 기존 계정 자격을 받아 연결), 사후 수습은 Discourse류 **관리자 병합**("Transfer & Delete")이 표준. 셀프서비스 전체 병합은 위험 대비 빈도가 낮아 업계에서도 드묾 → 관리자 권한 작업으로 결정.
- **① link-on-login (예방)**: 가입 확인 화면(/auth/confirm)에 "기존 계정에 연결" 폼(아이디/비밀번호) — 인증은 일반 로그인과 같은 유스케이스(차단/이메일 인증/휴면 복원 + 무차별 대입 잠금 D-059)를 지나고, 성공 시 계정 생성 없이 소셜 연결 + 로그인. POST /auth/confirm/link.
- **② 관리자 병합 (수습)**: 회원 상세 → "계정 병합" — `application/merge_member.rs::merge(source→target)` 한 트랜잭션: 소유 이전(글/댓글/알림/쪽지/신고/문의/주문/위키판/스튜디오/API/소셜 연결 등 REFERENCES users 전수) + 유일 제약 테이블(추천/스크랩/댓글좋아요/설문투표/후기/그룹/게시판관리자)은 중복분 버리고 이전 + 포인트 합산(이력에 "계정 병합" 사유 — 트랜잭션 원자성을 위해 points::give 대신 동등 SQL, D-012 예외 명시) + source 삭제(잔여 토큰류는 CASCADE, D-005).
- **안전 규칙**: source=target/본인/미존재 거부. **스태프(관리자·관리 권한 보유) 계정은 병합(삭제) 대상 불가** — 권한 흡수·관리 계정 증발 방지(Discourse도 staff는 UI 병합 불가). target이 스태프인 것은 허용.
- **마감 정리(2026-07-05)**: ①콜백 방침을 순수 함수 `callback_action`으로 — **로그인 중이면 세션 불변** 규칙 명문화(다른 계정에 연결된 소셜로 진입 시 조용히 계정이 전환되던 버그 수정 → "관리자 병합 요청" 안내) ②`link_identity` 단일 경로(3중 INSERT 통합) ③프로필 연결 목록에 제공자 한글 라벨.
- **검증**: merge 통합 2(이관 전수+유일제약 1표+포인트 합산+연결 이전+source 삭제 / 스태프·미존재 거부) + callback_action 단위 5케이스 + auth·rbac·admin_lists·posts 슬라이스 그린.

## D-089: clippy 청소 + CI 린트 게이트 — 리팩터링 스윕의 기계화

- **날짜**: 2026-07-05
- **배경**: 여섯 차례 수동 리팩터링 스윕(D-080~D-088) 후 잔여 확인차 clippy 최초 전수 실행 — 죽은 단언 1건(`assert!(x || true)` — 항상 통과, studio 테스트)과 경고 8건 발견.
- **정리**: 죽은 단언 제거, `Capability` **FromStr 트레이트** 구현(`s.parse()`), `Money` **std::ops::Add** 구현(`a + b`), 관용구/문서 포맷 정리. `require_scope`의 큰 Err(Response)는 API 계층 관례라 `#[allow(result_large_err)]` + 사유 주석.
- **게이트**: ci.yml에 `cargo clippy --workspace --all-targets -- -D warnings` 추가 — **경고 = CI 실패**. 이후 죽은 코드·관용구·논리 버그는 PR마다 기계가 잡는다(수동 스윕 종료).

## D-090: 설계 원칙 문서 보강 (SOLID 전면 기입) + IoC/DI 잔여 위반 백로그

- **날짜**: 2026-07-07
- **배경**: 사용자 요청 — "IoC, DI, POJO, AOP, SOLID 같은 설계원칙을 문서에 기입하고 이 관점에서 리팩터링 필요한 부분을 찾아 수정 제안." D-034가 신설한 DESIGN-PRINCIPLES.md가 그간의 구현(D-080 가드 추출기, D-082 FileStore, D-071 AiWriter 등)을 반영하지 못해 구식이었고, SOLID는 DIP/OCP만 축약 서술돼 있었다.
- **결정 (문서)**:
  - DESIGN-PRINCIPLES.md 현행화 — §2.1 IoC/DI(현 AppState 구성 + **"환경변수는 컴포지션 루트에서만" 규칙 명문화**), §2.3 PSA(메일·파일 저장소·AI 작가·리포지토리 포트로 ✅ 승격), §2.4 AOP(미들웨어 + 가드 추출기 2메커니즘), §2.6(구 require_cap 서술을 D-080 추출기로 교체).
  - **§3.1 SOLID 5원칙 전면 전개** — SRP(D-080 분해·계층 분리)/OCP(SiteHooks·테마/스킨·caps 마커)/LSP(LogMailer·DisabledWriter 등 폴백 구현체의 계약 준수)/ISP(작은 트레이트·SiteHooks 기본 구현·가드 목적별 분리)/DIP(PSA·리포지토리 포트) 각각 Ondol 매핑과 상태 표기.
- **결정 (점검 결과 — §5 백로그)**: 전수 점검에서 POJO(도메인 층 프레임워크 무의존)·AOP·SOLID는 충족. 잔여 위반은 IoC/DI 계열 3건 — ①AI 쿼터 전역 싱글턴(`handlers/ai/mod.rs` `quota_store()` → AppState 주입으로) ②요청 경로 env 직접 읽기(AI_DAILY_LIMIT/AI_TIMEOUT_SECS/TYPST_BIN → Config로) ③`reqwest::Client` 호출 지점마다 생성(social/ai/appearance → `AppState.http` 공유 주입).
- **구현 (같은 날 완료)**:
  - ①`AiQuota` 구조체 승격 + `AppState.ai_quota: Arc<AiQuota>` 주입 — `check_and_count(user, limit)`/`peek(user)`, 한도는 인자로 받음(env 미접근).
  - ②`Config`에 `ai_daily_limit`(기본 50)/`ai_timeout_secs`(기본 300, 0 거부)/`typst_bin`(기본 "typst") 추가 + `Config::ai_timeout()` 헬퍼. `render_pdf`는 `&AppState`를 받아 `config.typst_bin` 사용.
  - ③`AppState.http`(공유 reqwest 클라이언트, `shared_http_client()`) — **리다이렉트 추종 금지 기본**(웹훅/테마 설치의 SSRF 302 방어 요건을 전체 기본값으로 승격; 소셜 OAuth 토큰/프로필 API는 리다이렉트가 없어 무영향). 타임아웃은 클라이언트 전역이 아니라 **요청별 `.timeout()`**(소셜 10s/테마 20s/웹훅 10s/AI는 `ai_timeout()`). AI 작가 생성은 `writer_from_preset(&preset, &http, timeout)`·`resolve_writer(.., &http, timeout)`·`embed(&http, timeout, ..)`로 시그니처 확장, 웹훅 워커도 `state.http` 재사용. 리다이렉트 추종이 필요한 새 용도는 별도 클라이언트를 만든다(AppState 주석에 명시).
  - **검증**: `cargo test --workspace` 408건 전부 통과 + clippy `-D warnings` 그린. LIFECYCLE.html(AppState 조립·웹훅 워커) 동반 갱신.
- **후속 (같은 날, 2차 스윕)**: 재점검에서 위반 0건 확인(format! SQL 5곳은 전부 화이트리스트/숫자 리터럴로 안전, 가변 전역 없음). 소소 3건 정리 —
  ①`AiQuota` 단위 테스트 3건(한도 경계·날짜 리셋·사용자 격리) — 날짜를 인자로 받는 `check_and_count_on/peek_on`으로 분리해 결정적 테스트(주입형 전환의 효과 증명).
  ②D-071 이전 구식 문구 수정 — `DisabledWriter` 에러와 assist 주석의 "AI_API_KEY/.env 폴백" → "관리자 ▸ AI 모델 관리 배정" 안내로.
  ③요청 경로의 동기 fs 제거 — 공개 API `theme_tokens`/테마 존재 확인(`/api/site`)과 관리자 `installed_skins/themes`(공통 골격 `installed_packages`로 통합)를 tokio::fs로 전환.
  ④(보류였다가 사용자 지시로 진행) `SLOW_REQUEST_MS`도 `Config.slow_request_ms`로 이관 — LazyLock 전역 제거, `build_app()`이 값을 캡처해 계측 미들웨어에 넘김. **이로써 env 읽기는 config.rs와 컴포지션 루트에만 존재(예외 0건)**. 테스트 411건 그린.
- **위반 아님으로 판정(재점검 방지 기록)**: merge_member의 포인트 직접 SQL(D-088 명시 예외), 기동 조립 코드의 env 읽기(컴포지션 루트), 대형 관리자 핸들러(D-080 응집 단위), 단순 CRUD 핸들러 직결(D-036 과설계 방지).

## D-091: 캡차 프로바이더 선택제 — 산술/이미지/Turnstile (D-021 미해결 과제 해소)

- **날짜**: 2026-07-07
- **배경**: 산술 캡차는 LLM 봇에 사실상 무방비(D-021 미해결 과제). 사용자 합의 — 이미지 캡차와 Turnstile을 둘 다 구현하고 선택제로.
- **결정 — "키는 .env, 정책은 관리자"**: 프로바이더 선택은 `site_settings.captcha_provider`(관리자 ▸ 환경설정, 재시작 없이 전환 — WAF D-040과 동일 근거), Turnstile 키는 `.env`(`TURNSTILE_SITE_KEY/SECRET_KEY`, D-026). **키가 둘 다 있어야 관리자 선택지에 turnstile 노출**(소셜 로그인 D-087의 가용성 게이팅과 동일). 저장·조회 모두 `normalize_provider`로 화이트리스트 정규화 — 키 없는 turnstile 설정은 arithmetic으로 fail-safe.
- **구현** (`security/captcha.rs` 재작성):
  - 렌더 `captcha_challenge(state, session) → CaptchaView(kind/question/site_key)` + 공용 파셜 `partials/captcha.html`(3분기) — register/post_form/post_view(비회원 댓글)가 include. 검증은 `captcha_verify(state, session, input, turnstile_token)` 단일 경로.
  - **arithmetic**: D-021 원형 유지(기본값 — 기존 동작·테스트·파생 사이트 무설정 보존).
  - **image**: 자가 SVG 왜곡 렌더(`GET /captcha/image`, 글자 회전/지터 + 노이즈 선) — 의존성 0(uuid 기반 난수, rand/이미지 크레이트 미도입). 5자 혼동문자 제외, 대소문자 무시. 포지션은 "가벼운 OCR 봇 필터"(비전 LLM엔 뚫림 — 실질 방어는 turnstile).
  - **turnstile**: 위젯 파셜 렌더(외부 스크립트 — 로컬 vendor 원칙 D-076의 유일 예외, 키 없으면 아예 미노출이라 이식성 유지) + siteverify 서버 검증(`state.http` 공유 클라이언트 D-090, 10초, **fail-closed**). 폼 3곳에 `cf-turnstile-response` 필드 수신(멀티파트 포함).
  - **구 API**: `new_captcha`/`verify_captcha`는 `#[deprecated]` 한 버전 유예(D-081).
- **검증**: 단위 3(정규화 fail-safe/코드 문자집합/SVG 렌더) + 통합 2(이미지 캡차 가입 흐름 — 오답 거부·소문자 정답 성공, 키 없는 turnstile 폴백) — 전체 416 그린. 통합 테스트는 SVG의 `<text>` 글리프를 파싱해 정답을 복원한다.
- **대안**: `captcha` 크레이트(비트맵) — 이미지 스택 의존성 대비 방어력 이득 없어 자가 SVG 채택. reCAPTCHA — 프라이버시/속도에서 Turnstile 우세. env로 프로바이더 선택 — 스팸 급증 시 재시작 없이 격상 불가라 기각.

## D-092: PG 결제수단 추상화 — 선행 설계 (구현은 가맹 키 확보 시)

- **날짜**: 2026-07-07
- **배경**: D-033이 "PG 도입 시 결제수단 추상화부터 설계"를 예고. 가맹점 키 없이도 가능한 설계를 미리 확정해 도입 비용을 낮춘다.
- **결정**: 설계 문서 [docs/PAYMENTS.md](PAYMENTS.md) 확정 — `PaymentGateway` PSA 트레이트(init→PendingDeposit|RedirectToGateway / confirm=서명 검증+금액 대조), `shop_orders.payment_method` 스냅샷 + `shop_payments`(tx_id UNIQUE=멱등) 스키마, paid 전환을 `mark_paid` 유스케이스로 추출해 관리자 입금확인·PG 웹훅이 단일 경로 공유, 보안 5원칙(클라이언트 금액 불신·서명 검증·멱등·공유 http·키는 env/활성화는 관리자).
- **지금 코드로 만들지 않는 이유(중요)**: 구현체가 무통장 하나뿐인 포트는 간접화만 남는다(YAGNI, D-026). 두 번째 구현체(실 PG)가 생기는 시점에 문서 순서대로 추출 — 호출부가 이미 checkout·관리자 입금확인 두 곳뿐이라 추출 비용이 낮음을 확인했다.

## D-093: UI 언어 전환 (한/영/일) — i18n 실전화 (D-075 골격 → 전환 기능 + 추출 규약)

- **날짜**: 2026-07-08
- **배경**: 사용자 요청 — "사이트와 관리자에 한영 전환, 영어·일본어 지원, 얼럿 포함 모든 문구를 한 파일에서 컨트롤(CodeIgniter language 파일처럼)". D-075가 만든 골격(i18n/<lang>.json 임베드 + Tera `t()`)은 있었으나 전환 수단·카탈로그·핸들러 경로가 없었다.
- **결정**:
  - **문구 단일 출처 = `crates/ondol-core/i18n/<lang>.json`** (ko/en/ja, 58키로 시작) — CodeIgniter language 파일 상당. 파일 추가만으로 언어 확장(전환기·검증 자동 반영).
  - **언어 결정 = 세션 단위**: `ui_lang` 세션 키 → 사이트 기본(DEFAULT_LANG). 전환은 `GET /lang/{code}` — 카탈로그 있는 언어만 수락, **Referer의 경로만 취해 복귀**(`safe_back_path` — 절대 URL은 경로 추출, `//host`·스킴 값은 홈으로 → 오픈 리다이렉트 차단, 단위 테스트). Accept-Language 자동 감지는 후속 옵션(page_context 시그니처 불변 우선).
  - **전환기 UI**: 공개 헤더·관리자 헤더에 `KO EN JA` 링크(`langs`=카탈로그 목록을 page_context가 주입, 현재 언어 강조).
  - **핸들러 얼럿 경로**: `handlers::ui_lang(state, session)` 헬퍼 + `i18n::translate(&lang, key)` — 도메인 오류 매핑 함수(reg_error_message→**reg_error_key** 등)를 문구가 아닌 **키 반환**으로 전환.
  - **번역 누락 방지 게이트**: 단위 테스트가 세 카탈로그의 **키 집합 동등성**을 검사 — 한 언어에만 키를 넣으면 빌드가 깨진다.
  - **어순 대응**: `{name}`/`{terms}` 자리표시자 + Tera `replace`(치환값에 링크 등 HTML이면 `| safe` — 카탈로그는 저장소 파일이라 신뢰).
  - **점진 추출**(D-075 방침 유지): 이번에 공통 셸(헤더/푸터/캡차 파셜)·인증 흐름(로그인/가입 템플릿 + user.rs 얼럿 15키) 완료. **나머지 영역은 [I18N.md](I18N.md) 체크리스트**로 관리 — 미추출 문구는 한국어 원문 그대로(회귀 없음). DB 콘텐츠(메뉴명/글)는 번역 대상 아님을 명문화.
- **검증**: 단위(폴백 체인·키 동등성·safe_back_path 오픈 리다이렉트) + 통합 2(en/ja 전환 → UI·얼럿 번역·미지원 코드 무시 / Referer 경로 복귀·차단) — 전체 419 그린. 기존 테스트는 ko 기본이라 무수정 통과.
- **후속 (같은 날)**: 사용자 피드백("홈 커버리지 낮음")으로 **홈(index.html) 전체 + 게시판 목록(board.html/툴바/페이저) + base 공지 바** 추출 — 카탈로그 58→94키. 숫자 결합 문구("N표", "총 N건")는 Tera 숫자 연결의 타입 위험을 피해 **prefix/suffix 분절 키**로 처리(poll.votes_suffix 등). 통합 테스트에 홈 en/ja 검증 추가.
- **후속 (2026-07-08, 전면 추출 캠페인)**: 사용자 지시("모든 기능과 모든 얼럿") — 점진 방침을 **전면 추출**로 전환, 배치 7개로 태스크 관리.
  - **완료 (카탈로그 94→797키 ×3, 테스트 419 그린 유지)**: 공개 사이트 전체(글/댓글/회원 페이지/상점/위키/블로그·갤러리·매거진 스킨/FAQ/문의 — 확인 대화상자·hx-confirm 포함) + **핸들러 얼럿 전환**(user/social/message/post/comment/shop/wiki — 도메인 오류 매핑 함수를 키 반환으로: reg_error_key/login_error_key/profile_error_key/form_error_message(lang)/status_label(lang) 등) + 관리자 25개 화면(네비/대시보드/구조/회원/콘텐츠/메일/WAF/API/접속통계/상점 관리).
  - **기술 규약 추가**: HTML 속성 안 Tera 문자열은 **백틱 리터럴**(이스케이프 `\"` 는 파스 오류), 필터 표현식은 kwarg 안 불가(`{% set %}`로 선행 계산), 치환값 숫자는 `~ ""` 연결로 문자열화.
  - **정책 명문화 (I18N.md)**: 저장 시점 데이터(포인트 사유·알림 메시지 — DB에 발생 시점 문자열로 기록)는 표시 시점 번역 불가 → 키 저장 방식 별도 설계 과제. 메일 템플릿(D-068)의 언어별 시나리오도 별도 설계.
  - **잔여 (태스크 #5~#7)**: 관리자 settings/ai_models/promo/appearance 4화면 + 관리자 핸들러 얼럿, 스튜디오/개발자 콘솔/compose, JS 문자열 + 전 핸들러 잔여 스윕·검증 게이트.
- **완료 (2026-07-09, 캠페인 종료)**: 전 영역 추출 완료 — 카탈로그 **1,556키 × 3개 언어**.
  - 관리자 34화면 + 얼럿, 스튜디오 11화면(인라인 JS), compose, 개발자 콘솔·API 문서(코드블록 지시성 플레이스홀더 포함), OAuth 동의 화면, 에러 페이지(자기완결 유지 — **사이트 기본 언어**로 렌더), Capability/등업 조건 라벨(렌더 시점 번역).
  - **정적 JS**: base.html이 `window.ONDOL_I18N` 전역 맵으로 번역 주입, ai-assist.js는 `tr(key, ko폴백)` — 미주입 시 한국어 폴백으로 단독 동작 보존.
  - **재유입 방지 게이트**: `i18n.rs::templates_have_no_hardcoded_korean` — templates/·skins/ 전 .html에서 주석·`<pre>` 밖 한글 탐지 시 테스트 실패(CI 게이트). 이 게이트가 미추출 화면(OAuth 동의)을 실제로 잡아냄.
  - **정책 예외 확정** ([I18N.md](I18N.md) §3 표): 저장 시점 데이터 / API 오류 message(코드 기반, Accept-Language는 후속) / AI 프롬프트(집필 언어는 제품 기능) / DB 시드 / UA 분류 / 예시 페이로드 / JS ko 폴백.
  - 검증: 420건 그린(게이트 +1) + clippy 통과.
- **후속 (2026-07-09, 핸들러 싱크 스윕)**: 재점검에서 **템플릿 게이트가 `.rs`를 스캔하지 않아** Rust가 직접 내던 문구가 남아 있음을 발견 — 사용자 확인 후 전면 정리.
  - **추가 UI 추출 (카탈로그 1,556→1,599키 ×3)**: AI 모델 관리 플래시(`ai_msg` — 세션에 키 저장 후 렌더 시점 번역), 회원 인증 페이지(비밀번호 변경·이메일 인증 완료/만료), 게시판 접근/업로드 오류, 스튜디오 안내 배너·노드 접근 오류·일관성 리포트, 쪽지 발송 확인, 비밀댓글 자리표시, 에디터 이미지 업로드·첨부 다운로드 오류, AI 보조/작성기 응답, og·JSON-LD 이름(SEO도 UI 언어). 보간은 `{name}`/`{level}`/`{need}` + `replace`. 세션 없는 RSS는 `config.default_lang`.
  - **API는 영어로 고정 (사용자 결정)**: `api/*`의 한국어 오류·응답·OpenAPI 스펙 문구 ~135건을 **영어 리터럴로 전환**(카탈로그 미사용) — API 관례상 영어, `error.code`가 식별자. UI 언어 전환 대상이 아님. handlers/mod.rs의 API 404 message도 영어화.
  - **재유입 방지 게이트 확장**: `i18n.rs::handler_response_sinks_have_no_hardcoded_korean` 신설 — src/handlers/의 .rs에서 응답/플래시 싱크(`.insert(`·`render_box`·`json_error`·`err(`·`StatusCode::`) 줄에 한글 리터럴이 있으면 실패. DB 쓰기·프롬프트·tracing·anyhow·영어 API는 이 토큰과 겹치지 않아 자연 제외(멀티라인 미탐지 휴리스틱 — 주입 테스트로 탐지 동작 확인). 이 게이트가 수동 스캔이 놓친 AI 보조/작성기 응답 13건을 실제로 잡아냄.
  - **정책 예외 보강** (I18N.md §3): 저장 데이터에 되돌리기 코멘트·기본 노드 제목·게스트명 접미 추가, 내부 오류(anyhow/expect)·생성 콘텐츠 서식·소셜 브랜드 라벨 명문화. API 행은 "영어 고정"으로 갱신.
  - 검증: 421건 그린(게이트 +1) + clippy 통과, 카탈로그 1,599키 ×3 동등.
- **후속 (2026-07-09, 저장 데이터·SQL 라벨 스윕)**: 사용자 지시("의도적으로 남긴 예외도 남기지 말고 적용") — 표시 시점 번역 가능한 예외를 전부 처리(카탈로그 1,599→1,632키 ×3).
  - **저장 데이터 = key\u{1f}params 인코딩 + 표시 시점 번역** (`i18n::humanize`, Tera 함수 `humanize(raw, lang)`): 포인트 사유(가입/글·댓글 작성·삭제 회수/등업/첨부 다운로드/관리자 지급·조정/주문 취소 회수/계정 병합)와 알림 메시지(답변글·댓글·답글/주문 상태/등업·강등/1:1 답변)를 domain·application·infrastructure 생성 지점에서 렌더 문장 대신 **키+파라미터**로 저장. `@`접두 파라미터는 중첩 번역(주문 상태 `@shop.status.*`). 레거시(과거 한국어 행)는 원문 폴백. 표시 3곳(profile·member_detail의 `h.reason`, notifications의 `n.message`)만 `humanize`로 감쌈 — 핸들러 미변경.
  - **UA 분류 라벨**: `parse_user_agent`가 한국어 대신 정규 키(`ua.bot/none/other/tablet/mobile/desktop`) 반환 → 표시/차트 시점 번역(고유명 Chrome/Windows는 translate 폴백으로 원문 유지). 차트 라벨은 핸들러가 서버측 번역해 JSON으로 전달.
  - **생성 콘텐츠·기본값 = 생성 시점 UI 언어**: 스튜디오 기본 노드 제목("새 절/장"), compose "출처" 헤딩, publish "목차"·"({n}화)" — 편집 가능한 콘텐츠라 생성 시점 언어로.
  - **SQL 박힘 표시 라벨 = 런타임 `.replace()`**: 게스트 접미 " (손님)"(목록/상세/검색/스크랩/관리 등 8곳 + 즉시표시 2곳)와 미분류 그룹 "기타"(home)를 신뢰 카탈로그 값으로 치환(바인드 재번호·인젝션·중괄호 위험 회피). API(api/*)의 게스트 라벨은 영어 고정.
  - **남은 예외(축소·확정)**: AI 프롬프트(→ **D-094** 집필 언어 설정), 소셜 브랜드명(카카오/네이버/구글, 고유명) 및 그로 생성되는 저장 닉네임, 관리자 감사 노트(promotion_history.note·merge 로그), 위키 자동 되돌리기 코멘트(저장 시점, 사용자 입력 편집요약과 동일 필드), 내부 오류(anyhow/expect — 미노출), tracing/콘솔, DB 시드.
  - 검증: 421건 그린(+humanize 단위테스트) + clippy 통과, 카탈로그 1,632키 ×3 동등.
- **대안**: 쿠키 저장 — 세션이 이미 PostgreSQL 영속(D-017)이라 불필요. fluent/gettext 크레이트 — 복수형·포맷은 현 요구에 과함, 플랫 JSON+폴백으로 충분(필요 시 후속). users 테이블 lang 컬럼 — 세션 30일 유지로 충분해 보류.

## D-094: AI 집필 언어 — UI 언어와 분리된 별도 설정 (미구현, 방향 확정)

- **날짜**: 2026-07-09
- **배경**: D-093 후속에서 "AI 프롬프트도 i18n하라"는 요청. 프롬프트(book/prompts.rs 324줄 + outline/assist 지시문)는 UI 문구가 아니라 **AI가 어느 언어로 글을 쓸지**를 결정한다. UI 헤더의 KO/EN/JA 전환에 프롬프트를 묶으면, 작업 중 UI를 바꾸는 순간 집필 언어가 바뀌어 진행 중 콘텐츠의 일관성이 깨진다.
- **결정 (사용자 선택)**: 프롬프트를 **UI 언어에 연동하지 않는다.** 대신 **프로젝트/사이트별 "집필 언어" 설정**을 도입해 프롬프트를 그 설정으로 선택한다. UI 언어(화면 문구)와 집필 언어(AI 산출 언어)는 독립 축.
  - 프롬프트 카탈로그를 언어별로 두되(예: `book/prompts/<lang>.rs` 또는 프롬프트 i18n 네임스페이스), 선택 키는 `book_projects.writing_lang`(또는 site_settings 기본값).
  - UI의 i18n 카탈로그와 **분리** — 프롬프트는 창작 지시문이라 번역 품질이 산출물 품질에 직결되므로 별도 검수 대상.
- **상태**: **미구현** — 설정 스캐폴드/프롬프트 3언어화는 별도 작업. 현재 프롬프트는 한국어 유지(정책 예외, [I18N.md](I18N.md)).
- **대안**: (a) UI 언어 연동 — 구현은 간단하나 작업 중 전환 시 콘텐츠 언어가 섞임(기각). (b) 계속 한국어 고정 — 다국어 집필 요구를 못 받음(보류가 아닌 미룸).

## D-095: 기본 UI 언어 en 전환 (.env DEFAULT_LANG, 미설정 시 en)

- **날짜**: 2026-07-09
- **배경**: 뼈대(D-026)로서 글로벌 사용자 확보를 우선. i18n 전면화(D-093) 이후 en 카탈로그가 ko와 완전 동등하므로 기본값을 en으로 둬도 손실 없음.
- **결정**: `config.default_lang`의 **미설정 기본값을 `ko`→`en`**으로 변경. 세션에서 언어를 고르지 않은 방문자는 en을 본다. `.env`의 `DEFAULT_LANG`으로 언제든 덮어쓴다(국내향 파생 사이트는 `DEFAULT_LANG=ko`). 지원: ko|en|ja.
  - `i18n::DEFAULT_LANG`(카탈로그 최종 폴백 앵커)은 **`ko` 유지** — ko가 최초 저작 언어(소스 오브 트루스). 파리티 테스트가 세 언어 동등을 강제하므로 앵커가 무엇이든 실사용엔 무영향.
  - 테스트 공용 config는 `default_lang="ko"` 고정이라 기존 통합 테스트 무영향.
- **대안**: Accept-Language 자동 감지 — 후속 옵션(현재는 명시적 .env + 세션 전환으로 충분).

## D-094 구현: 집필 언어 = 프로젝트별 출력 언어 지시 (프롬프트 무번역)

- **날짜**: 2026-07-09 (D-094 방향의 구현)
- **핵심**: 프롬프트 899줄을 3언어로 번역하지 **않는다.** 프롬프트 지시문(메타언어)은 한국어로 두고, 각 프롬프트에 **"출력 언어" 지시**를 주입해 AI가 지정 언어로 쓰게 한다 — 다국어 AI 저작 도구의 표준. 3배 유지보수·번역 품질 위험을 피하고, 새 언어는 언어명 매핑만 추가하면 된다.
- **저장**: `book_projects.writing_lang`(프로젝트별) — 생성 시 사이트 기본(`config.default_lang`)으로 초기화, 스튜디오에서 변경. 책 하나는 한 언어라 프로젝트 단위가 자연스러움.
- **주입 지점**: `build_section_prompt`/`build_review_prompt`(+minimal)/`build_postprocess_prompt`/`build_plan_prompt`/`build_suggest_prompt`/`build_report_prompt` + 목차 생성 — 모두 `lang` 인자를 받아 시스템 프롬프트 말미에 언어 지시 추가. worker·studio 핸들러가 `project.writing_lang`을 전달.
- **후처리 JSON 예외**: `build_postprocess_prompt`처럼 JSON 스키마만 뽑는 프롬프트는 값(요약·상태)이 본문 언어를 따르도록 지시하되 키는 고정.

## D-096: Accept-Language 자동 감지 — 첫 방문 언어 결정 (구현)

- **날짜**: 2026-07-09
- **배경**: D-093/D-095에서 방문자는 처음엔 `.env` 기본 언어(en)를 보고 수동 전환해야 했다. 브라우저 선호 언어로 첫 화면을 자동 결정해 UX·전환율을 높인다(D-093이 후속 옵션으로 남긴 항목).
- **결정**: **세션 레이어 안쪽 미들웨어**(`handlers::detect_lang`)가 세션에 언어 선택이 없는 **첫 방문에만** `Accept-Language`를 파싱해 지원 언어(사이트 기본과 다른)면 **세션에 고정**한다.
  - 우선순위: **세션 선택(`/lang/{code}` 수동)** > **Accept-Language(첫 방문)** > **`.env DEFAULT_LANG`**. `ui_lang` 헬퍼는 세션만 읽으므로 시그니처·호출부 전부 무변경.
  - **캐시 안전**: 감지 결과를 세션에 쓰므로 이후 요청은 세션 쿠키로 구분된다 → nginx/CDN이 언어별 응답을 잘못 공유하지 않음. nginx는 표준 `proxy_pass`가 `Accept-Language`를 그대로 전달하므로 **설정 변경 불필요**(HTML 캐싱을 붙일 때만 `Vary: Accept-Language` 필요 — 현재 미캐싱).
  - **세션 부담 최소화**: 선호 언어가 기본과 **같으면 세션을 쓰지 않는다**(`pick_accept_language`가 None). 정적/헬스/`/lang/`/`/api/` 경로는 건너뜀. 봇은 WAF(D-040)가 대부분 선차단.
  - `en-US` 등 지역 태그는 기본 서브태그(`en`)로 매칭, q 가중치 내림차순.
- **검증**: 단위(`pick_accept_language` 파싱·우선순위·미지원 폴백) + 통합(첫 방문 ja→일본어 / ko→기본 / 수동 en > Accept-Language ja).
- **대안**: 쿠키에 직접 언어 저장 — 세션이 이미 있어 불필요. 매 요청 헤더 재파싱(세션 미기록) — 캐시 키가 흔들려 지양.

## D-097: 스킨 시스템 확장 + photo 스킨(폴라로이드 갤러리)

- **날짜**: 2026-07-09
- **배경**: 사진작가 감각의 갤러리(폴라로이드 메이슨리 + 무한스크롤 + 라이트박스 앨범)를 만들며, 기존 스킨 시스템(D-066)의 확장성 결함 3가지가 드러남.
- **결정**:
  1. **스킨 데이터 공급을 선언적으로 (개방-폐쇄)** — 코어가 `board.skin == "blog"`로 하드코딩해 특정 스킨의 데이터(태그 클라우드·이전/다음·관련 글)를 떠먹이던 것을 제거. 스킨이 `skin.toml`의 `features = [...]`로 필요를 **선언**하고, 코어는 `skin_has(skin, "tag_cloud"|"post_nav")` **기능 플래그**로 분기. `features`는 매니페스트에만 있고 안 쓰이던 유령 필드였음 → 실사용. 새 스킨은 코어 수정 없이 데이터 요청 가능(경로별 프로세스 캐시).
  2. **상세 페이지도 스킨 오버라이드** — 목록은 `skin_template`으로 스킨화됐으나 상세(`post_view.html`)는 코어 하드코딩 + blog 특수처리였음. `skin_template(skin, "post_view.html")`로 일반화(없으면 코어 폴백). 덩달아 **댓글 섹션을 `partials/comments.html`로 추출**해 코어·스킨이 공유(DRY, HTMX 동작 동일).
  3. **게시판별 스킨 옵션** — `boards.skin_opts TEXT`(마이그레이션 0003) 추가. 코어는 **불투명 문자열로 저장·전달만** 하고 스킨이 해석(범용, D-026). 관리자 ▸ 구조에 텍스트 입력.
  - **photo 스킨** (`skins/photo/`, 한 벌·템플릿 2개): `board.html`(고정 크림 폴라로이드 메이슨리 `columns` + IntersectionObserver 무한스크롤 — `/board/{slug}?page=N` HTML을 받아 `.plw-card`만 이어붙임) + `post_view.html`(첨부 이미지 그리드 + 인라인 라이트박스 ←/→/Esc/썸네일 + 댓글 파셜). 자기완결(인라인 CSS/JS).
  - **A/B 톤 = 한 스킨의 모드** (두 벌 아님): 기본(A)은 **사이트 테마 토큰(`--c-*`) 연동** → 크롬과 조화. `skin_opts == "dark"`(B)면 스킨이 그 페이지에서 **`:root` 토큰을 다크로 재정의** → 헤더/푸터 크롬까지 강제 다크룸(테마 무관). 폴라로이드는 물리적 종이라 크림 고정, 바뀌는 건 벽(페이지 배경)뿐.
- **검증**: 통합 테스트(photo.rs — 벽·앨범·이미지필터[비이미지 제외]·라이트박스·댓글공유·A/B 다크옵션) + blog(features 리팩터링 회귀) + 전체 그린 + clippy.
- **대안**: photo용 별도 스킨 2벌(목록/상세) — 게시판당 스킨 1개 모델이라 불가·중복. A/B 스킨 2벌 — 레이아웃 100% 동일한데 토큰 한 블록 차이라 낭비. blog 데이터를 항상 계산 — 불필요 쿼리, 기각.

## D-098: 업로드 초과 시 전역 가드로 안내 (연결 리셋 방지)

- **날짜**: 2026-07-09
- **배경**: photo 갤러리에 사진 3장(합계 `MAX_UPLOAD_MB` 초과) 첨부 후 등록하니 **"사이트에 연결할 수 없음"**. 로그는 `POST .../write → 303 539ms`.
  원인: 총 본문 한도(`DefaultBodyLimit` = `MAX_UPLOAD_MB`)를 초과하면 서버가 본문 읽기를 중단하고 `?error=upload`로 303을 돌려주지만, **클라이언트는 아직 나머지 본문을 업로드 중**이라 서버가 연결을 닫으며 리셋 → 브라우저는 리다이렉트를 못 받고 연결 오류. (업로드 중간 거부 시 연결 리셋되는 HTTP 고유 문제 — 서버가 큰 본문을 다 받기 전엔 응답을 온전히 못 준다.)
- **결정**:
  1. **한도는 `.env`(`MAX_UPLOAD_MB`) 그대로** — 임의로 올리지 않는다(글 본문 + 첨부 총 용량의 상한). 필요하면 운영자가 .env에서 조정.
  2. **전역 업로드 가드 (핵심)** — 폼마다가 아니라 **`base.html`에 전역 계층**으로 둔다: 문서 전체 `submit`을 캡처해 **파일 입력이 있는 어떤 폼이든** 선택 파일 총합이 한도를 넘으면 제출을 막고 폼 상단에 안내를 띄운다. → 글쓰기·아바타·테마/스킨 zip 등 **모든 업로드 상황에 공통 적용**. 큰 본문을 서버로 보내다 리셋되는 상황 자체를 예방. 한도·메시지는 `<body data-upload-max data-upload-msg>`로 주입(`page_context`가 `max_upload_mb`, i18n `post.total_too_big`).
  3. **서버측 전역 가드** (톰캣 `maxSwallowSize`+`@ControllerAdvice` 대응) — 미들웨어 `upload_limit_guard`가 `Content-Length`가 한도를 넘으면 남은 본문을 **한도의 2배까지 삼켜(drain)** 연결을 정상 종료한 뒤 **친절한 413 에러 페이지**(웹) 또는 JSON(`/api`)을 준다 → JS 미동작/API 클라이언트도 **연결 리셋 대신 안내**. `DefaultBodyLimit`을 한도의 2배(드레인 창)로 두되 **실제 허용치는 여전히 `MAX_UPLOAD_MB`**(가드가 그 이상 거부). 2배를 넘는 극단(abuse)만 리셋. 핸들러(write/edit)에 총합 백스톱(무-Content-Length 경로 대비).
- **검증**: 통합 테스트(upload_size — 한도 내 다중 첨부 성공 + 전역 클라 가드 배선 + **25MB 초과 업로드가 리셋 아닌 413**) + 전체 그린 + clippy.
- **한계**: 리셋은 클라이언트가 본문을 스트리밍 중이라 발생하는 HTTP 고유 현상 — 2배(드레인 창)를 넘는 극단은 서버도 온전히 응답 못 주고 리셋(톰캣도 동일). 그래서 클라이언트 가드가 1차, 서버 가드가 backstop.
- **대안**: (기각) 한도를 100MB로 상향 — 임의 상향은 부적절, .env 값을 지켜야 함. (후속 여지) 스트리밍 디스크 직행 업로드 — 큰 개편.

## D-099: 업로드 이미지 정규화 — 클라 축소 + 서버 백스톱 (하이브리드)

- **날짜**: 2026-07-10
- **배경**: photo 갤러리에 폰 사진을 올리니 **원본(4000px+, 3~8MB)이 그대로 저장**됐다. 서버가 이미지를 전혀 손대지 않아 용량이 안 줄고, 픽셀이 커서 상세 페이지 렌더링도 무거웠다. 또 photo 스킨 상세 본문(`.pd-note`)에 이미지 폭 제약이 없어 에디터로 넣은 이미지가 **가로를 넘쳤다**(기본 게시판 `.post-content img`엔 이미 `max-width:100%`가 있었음).
- **결정**: 축소를 **클라이언트+서버 두 계층**으로(하이브리드). 규칙 통일 = **긴 변 2048px, JPEG q82**. 두 업로드 경로(게시글 첨부, 에디터 이미지) 모두 적용.
  1. **클라이언트 1차 축소 (전송량↓)** — `static/upload-optim.js`의 `window.OndolImage.downscale(blobOrFile)`가 브라우저 **Canvas**로 축소·재인코딩(`createImageBitmap({imageOrientation:'from-image'})`로 EXIF 방향 보정). `base.html`에 전역 로드해 ① **모든 `input[type=file]`을 자동 배선**(선택 즉시 교체, `DataTransfer`) ② **에디터 훅**(`post_form.html`·`wiki/edit.html`의 `addImageBlobHook`)이 업로드 전 blob 축소. 전송 바이트 자체가 줄어 **업로드 한도(D-098) 초과도 완화**. GIF·비이미지·`createImageBitmap` 미지원 시 원본 폴백.
  2. **서버 백스톱 (신뢰 경계)** — `crate::media::shrink_to_jpeg`(`image` 크레이트, 순수 Rust)가 디코드→EXIF 방향→긴 변 2048 리사이즈(Lanczos3)→JPEG 재인코딩. 두 저장 지점(`post/write.rs::save_attachments`, `handlers/upload.rs::editor_image`)이 **`spawn_blocking`으로 격리**해 호출(CPU 바운드 — bcrypt D-062 동형). 이미 작으면(≤2048) 또는 디코딩 실패면 `None`→원본 그대로. 재인코딩 시 저장 확장자·표시 파일명을 `.jpg`로 통일. JS 미동작 브라우저·API·붙여넣기 등 클라 축소를 우회한 경로를 보장.
  3. **본문 이미지 오버플로 수정** — photo 스킨 `post_view.html` `.pd-note img{max-width:100%;height:auto}` 추가.
- **검증**: 단위(`media` — 초과→2048/JPEG 축소·용량↓, 작은 이미지 무시, 손상 바이트 None, `is_raster` GIF 제외) + 통합(`upload_size` — 4000×2500 PNG 첨부가 `.jpg`로 축소 저장·용량↓) + 전체 그린 + clippy.
- **한계·대안**: (기각) 서버만 — 전송량이 안 줄어 D-098 리셋 완화 못 함. (기각) 클라만 — JS 미동작/API 경로 미보장. (후속 여지) list/masonry 전용 **썸네일 별도 생성**(현재는 축소된 원본을 그대로 사용) — 갤러리 목록 추가 최적화 시. 서버 백스톱 경로의 EXIF는 `image` 디코더 방향 적용(클라는 Canvas 보정).

## D-100: 공개 API DB 오류 은닉 제거 + build_app 워커 소유를 run()으로 일원화

- **날짜**: 2026-07-10
- **배경**: 외부 리뷰(다른 모델의 리팩토링 후보 제안)를 검증한 결과 4건 중 2건이 타당해 반영. ① `handlers/api/public.rs`가 DB 오류를 `unwrap_or_default()`(→200+빈 목록)·`.ok().flatten()`(→404)으로 삼켜, **클라이언트가 장애와 "데이터 없음"을 구분할 수 없었다**(D-086 "삼켜지던 실패 정리" 캠페인의 누락분). ② `build_app()`이 인프라 워커 3개(만료 세션 정리·WAF 카운터 청소·웹훅 전송)를 수명 관리 없이 spawn해, `build_app`을 매번 호출하는 통합 테스트(30개 파일)에서 워커가 테스트 프로세스에 누적됐다.
- **결정**:
  1. **공개 API 오류 일관화** — `api/mod.rs`에 `ApiResult`(= `Result<Response, Response>`, Err에도 완성된 err_json 응답) + `db_500(e)`(로그 + 일관된 500 JSON `{"error":{"code":"server_error",..}}`) 공통 변환을 두고, public.rs 전 핸들러를 전환. 조회 실패는 500으로 드러내고(빈 목록/404 위장 금지), `fetch_optional`의 Ok(None)만 404. `require_scope(..)?`로 조기 반환도 단순화. **`error_page` 미들웨어는 `/api/*`를 통과시키므로 API 오류 형식은 이 계층이 책임**(AppError `?` 전파는 평문·한국어 500이 나가 부적합).
  2. **워커 소유 일원화** — `build_app()`은 라우터+계층 조립만(세션 테이블 migrate는 세션 레이어 조립에 필요해 유지). 세션 정리(1h)·WAF 청소(60s, `spawn_periodic`)·웹훅 전송(20s, `spawn_periodic`)을 전부 `run()`으로 이동. 테스트는 워커 없는 앱을 받고, 필요 시 큐 처리 함수를 직접 호출(기존 방식 그대로 — 워커 루프에 의존하는 테스트 없음 확인). 취소 토큰 기반 정교한 수명 관리는 단일 서버 전제(운영 = 프로세스 수명)에서 과설계라 채택하지 않음.
- **검증**: `cargo test -p ondol-core` 전체 그린(31 바이너리, api/headless 포함) + clippy 클린. LIFECYCLE.html(기동 시퀀스·워커 표)·ARCHITECTURE.md 동기 갱신.
- **한계·후속**: 같은 스왈로 패턴이 `api/oauth.rs`·`api/webhooks.rs`·`api/developer.rs`에도 남아 있음 — oauth는 인증 플로 특성상(오류를 invalid_grant 등으로 뭉개는 게 의도일 수 있음) 케이스별 판단이 필요해 이번 범위에서 제외, 아래 미해결 과제로 등록. 리뷰 4건 중 나머지 2건은 기각: page_context 캐시(D-083 "측정 후 캐시" 결정 유지 — SLOW 로그로 병목 확인 시 재론. **같은 날 로그 실측으로 재확인**: SLOW는 7/4 검색 부하측정분과 photo 업로드뿐, 일반 SSR 없음), 대형 파일 분리(D-080~086 캠페인 통과분, 이득 대비 churn).
- **후속 완료 (같은 날)**: 잔여 3파일 정리. 분류 기준 = ① 진짜 은닉 → `db_500`/`?` 전파: oauth 토큰 3종 grant·revoke·introspect(RFC 6749/7009/7662상 **무효 토큰의 200/invalid_grant/active:false는 정상 응답이지만 DB 장애까지 그걸로 위장하면** 클라이언트가 재인증 루프·유효 토큰 폐기로 오판 → 500으로 구분), 웹훅 등록/삭제 화면(저장 실패인데 시크릿을 성공 화면으로 노출하던 실버그 수정), developer 목록 2곳. ② 보안 관련: auth code `used=true` 마킹 실패 시 토큰 발급 중단(코드 재사용 창구 차단). ③ **의도된 best-effort는 유지 + 로그**: `emit_event`(웹훅 적재가 본 요청을 막으면 안 됨), 전송 워커의 개별 상태 갱신(배치 계속). 워커 `deliver_pending_webhooks`는 `anyhow::Result` 반환으로 바꿔 spawn_periodic 로깅에 합류. 전체 테스트 그린 + clippy 클린. 복원 절차·보관 주기·SLOW 점검 루틴은 OPERATIONS.md에 추가.

## D-101: 스왈로 3차 스윕 — 파일 삭제 재시도 / 권한 조회 오류 구분 / 스튜디오 후처리 강등

- **날짜**: 2026-07-10
- **배경**: 외부 리뷰(다른 모델) 3건을 검증 — 모두 실코드로 확인돼 반영. D-086/D-100과 같은 원칙("삼켜지던 실패 정리")의 연장.
- **결정**:
  1. **파일 삭제 재시도 보장** — `FileStore::delete`는 NotFound를 이미 성공 처리(D-082)하므로 `Err`는 전부 진짜 실패인데, file_jobs 워커가 실패를 무시하고 잡 행을 지워 일시 오류(디스크/NFS)가 **영구 고아**를 만들었다. 실패 시 로그 + 잡 유지(다음 주기 재시도)로 변경. maintenance의 **탈퇴 회원 첨부는 직접 삭제 대신 file_delete_jobs 적재**로 전환(재시도가 보장되는 단일 삭제 경로 재사용, 회원 CASCADE 전 적재) — 고아 에디터 이미지도 실패 시 추적 행 유지.
  2. **권한 조회 오류 구분** — `current_user()`의 그룹 권한·순위·게시판 관리자 조회가 실패해도 빈 값/0으로 뭉개져(풀 고갈 등에서) **관리자가 조용히 일반 회원으로 강등**되고, guard 추출기(`load_user`)가 오류를 다시 삼켜 DB 장애가 홈/로그인 리다이렉트로 보였다. 하위 조회는 `?` 전파, `load_user`는 `Result<Option<_>, Response>`로 바꿔 "비로그인/권한 부족"(리다이렉트)과 "인프라 오류"(500 + 로그)를 구분.
  3. **스튜디오 후처리 실패 강등** — 집필 후처리(`generate_json`) **호출 실패**를 빈 결과로 뭉개면 요약(후속 절의 연속성 컨텍스트)·캐논 승격·모순 검사가 전부 생략된 채 drafted가 됐다. warn 로그 + `needs_review` 강등(기존 상태 기계 재사용). **요약기 미배정 모드는 의도된 무후처리 운용이라 강등하지 않는다**(구분이 이번 수정의 핵심).
- **검증**: 전체 테스트 그린(31 바이너리) + clippy 클린.
- **한계·대안**: file_jobs에 영구 실패 잡(권한 오류 등)이 쌓이면 배치(오래된 200건)가 그 잡들로 채워질 수 있음 — attempts 컬럼+포기 임계는 실제로 겪으면 도입(YAGNI, 로그가 매 주기 경고하므로 발견은 됨). 후처리 자동 재시도(1회)는 교정 재생성과 달리 미도입 — needs_review에서 사람이 재큐잉하는 기존 흐름으로 충분.

## D-102: 관측성·일관성 마무리 — 워커 tracing 통일 / best-effort 로그 / 블로킹 fs 격리

- **날짜**: 2026-07-10
- **배경**: 전수 리팩토링 검토(D-100/D-101 이후 자체 스캔)에서 남은 중간 우선순위 3건. 새 설계가 아니라 기존 결정(D-072 구조화 로깅, D-090 요청 경로 블로킹 I/O 금지, D-101 스왈로 정책)의 잔여 이행.
- **결정**:
  1. **워커/진단 로그 tracing 통일** — `println!` 잔여 8곳(maintenance·file_jobs·mail LogMailer·lib 템플릿 오버레이)을 `tracing::info/warn`으로. LOG_FORMAT=json 운영에서 워커 로그가 파이프라인에 합류. **의도적 콘솔 출력은 유지**: 관리자 초기 비밀번호(D-027, 로그 설정과 무관하게 보여야 함), 기동/종료 배너, 로깅 초기화 실패 eprintln(로거 준비 전).
  2. **best-effort 스왈로에 로그** — WAF 이벤트 기록, 스튜디오 캐논 승격·복선 회수·임베딩 upsert, 내보내기 이력(`record_export` 헬퍼로 3곳 통합). 동작(요청/집필을 막지 않음)은 유지, 침묵만 제거. 단 **publish_wiki의 위키 본문 upsert는 이력이 아니라 발행 결과물**이라 스왈로 → `?` 전파로 격상(실패 시 챕터가 조용히 누락된 채 published 되던 것).
  3. **appearance.rs 블로킹 fs 격리** — zip 해제(`unpack_blocking`)·압축(export)은 `spawn_blocking`(동기 zip 크레이트, D-062 동형), 패키지 삭제는 `tokio::fs` + NotFound 외 실패 로그. D-090 ③의 누락분 해소 — 요청 경로 동기 fs 잔여 0(프로세스 캐시 1회 읽기인 skin_features 제외).
- **검증**: 전체 테스트 그린(31 바이너리) + clippy 클린.
- **비고**: 이로써 전수 검토의 실행 항목 소진. 남은 것은 전부 조건부 — 본문 LIKE 참조 스캔(데이터 규모↑ 시), page_context 캐시(SLOW 루틴), 조회 리포지터리 규칙(첫 파생 사이트), 대형 파일 분리(해당 파일 대수선 시).

## D-103: 테스트 규율 강화 — TDD 사각지대 보강 + 게이트 확대

- **날짜**: 2026-07-11
- **배경**: "TDD가 주입되지 않는 부분" 전수 점검 결과 네 가지 공백 — ①테스트-먼저를 촉진할 규약이 프로젝트 지침(CLAUDE.md)에 없음 ②Stop 훅이 `.rs`만 감지해 템플릿/i18n/JS 변경 세션은 테스트 스킵 ③보안 미들웨어·워커·merge/promote 서비스의 판단 로직 미테스트 ④E2E(D-067)가 CI에 미연결.
- **결정**:
  1. **규약 명문화**: CLAUDE.md 핵심 규칙에 TDD 규율 추가 — "도메인 규칙(불변식·분기·계산) 2개 이상이면 테스트 먼저, 미들웨어/워커 로직도 순수 함수로 분리해 단위 테스트". D-036 경계 기준(단순 CRUD 제외)은 유지.
  2. **Stop 훅 감지 확대**: `run-tests.sh`의 변경 감지를 `.rs` → `.rs/.json/.html/.js/.css/.sql` × `crates sites templates skins static`으로. i18n 파리티 등 비-Rust 변경에 걸리는 테스트가 스킵되지 않는다(.rs 무변경이면 빌드 캐시로 수 초).
  3. **판단 로직 순수화 + 단위 테스트**(기존 통합 테스트는 안전망 유지):
     - `merge_member::check_preconditions` 추출(동일계정/미존재/스태프 보호, D-088 안전 규칙) — 5건
     - `domain/promotion::next_target/progress_conditions` 추출(다음 목표 선택·조건 진행 계산, 라벨 번역은 표현 계층 잔류) — 3건
     - 보안: `csrf::contains_token`(D-067 버그 영역) 3건, `ip_in_csv`(완전 일치만 인정) 2건, RateLimiter/LoginThrottle에 **시각 주입 내부 진입점**(`*_at(now)`)을 더해 윈도 만료를 대기 없이 검증 — 4건
     - `book/compile`: DB 조회와 순수 렌더 분리(`render_markdown/board_html/chapters`) — XSS 이스케이프·장 묶기·문단 분할 4건
  4. **워커 통합 슬라이스 `tests/workers.rs`**(5건): 휴면 전환, 탈퇴 유예 만료 영구삭제+잡큐 적재(유예 중 보존), 토큰 정리(만료/사용/유효), 고아 이미지 정리(참조본 보존), file_jobs 공유 이미지 보호. 전역 설정은 건드리지 않고 시드 기본값(365일/7일)에 데이터 시점을 맞춰 병렬 안전.
  5. **CI 게이트 확대**: ①E2E 잡 — pgvector 서비스 + `ADMIN_INITIAL_PASSWORD`(D-027)로 시드 고정 + Playwright(126 테스트, IMAP 의존은 자체 skip) + 실패 시 리포트 아티팩트 ②커버리지 하한(래칫) — `cargo llvm-cov --fail-under-lines 70`으로 전체 라인 커버리지가 하한 아래로 내려가면 실패. 실측(2026-07-11) 74.1%에서 환경 편차 여유 4pp를 뺀 값이며, 커버리지가 오르면 하한도 따라 올린다(래칫).
- **이유**: "테스트 먼저"라는 순서 자체는 훅으로 강제 불가(훅은 결과물만 관찰) — 규약(1)이 방향을, 게이트(2·5)가 하한을 잡는 이중 구조. 판단 로직 순수화(3)는 D-035 패턴의 자연 확장이고, 워커(4)는 판단이 SQL WHERE에 있어 순수 추출이 인위적이라 통합 슬라이스가 정직한 커버리지다.
- **대안**: merge/promote 전면 포트화(가짜 리포지토리) — 포트 표면만 커지는 보일러플레이트라 기각(D-036 과설계 방지). PR diff 커버리지(diff-cover) — main 직푸시 워크플로라 부적합, 전체 하한 채택. E2E를 Stop 훅에 — 세션마다 브라우저 스위트는 과중, CI 전용.

## D-104: 대규모 예약·예매 시스템 — Redis 경합 중재 선행 설계

- **날짜**: 2026-07-11
- **배경**: 사용자 요청 — 파생 서비스가 대규모 예약(공연 예매·수강신청 등)을 붙일 수 있도록 Redis(ZSet/ZRANK/ZCARD/ZPOPMIN/ZREM, SET NX, Lua EVAL) 기반 확장 기획. 상세 설계는 [RESERVATIONS.md](RESERVATIONS.md).
- **결정 (요지)**:
  - **역할 분담**: Redis는 경합 중재자(대기열 순번·좌석 선점·재고 원자 차감), PG는 원장 — `bookings UNIQUE(slot_id, seat_no)`가 이중 예매의 최종 방어선(다층 방어). write-behind 금지, 확정은 PG 동기 기록
  - **명령 매핑**: 대기열=ZSet(진입 ZADD NX/순번 ZRANK/인원 ZCARD/입장 ZPOPMIN/이탈 ZREM), 지정석 선점=`SET NX EX`(TTL=자동 좌석 복귀, 청소 워커 불요), 수량 재고·소유 검증 해제/확정=Lua EVALSHA(check-and-del 등 4종 카탈로그)
  - **PSA 포트** `ReservationStore` (Mailer/FileStore/PaymentGateway 동형): InMemory(기본, 의존 0) ↔ Redis(`REDIS_URL` 설정 시, optional feature) — 뼈대 이식성(D-026) 유지
  - **단계 도입**: R1 PG-only(동접 수백, 기본) → R2 Redis 선점/재고(수천~수만) → R3 대기열+admission 워커(오픈런). 핸들러·도메인 불변, 포트/설정만 교체. 전환 판단은 실측(D-074)
  - **기존 패턴 준수**: DDD 4계층+TDD(D-036/D-103), 워커 advisory lock(D-025)·tracing(D-072)·대사 편차 무침묵(D-101), 결제 연동은 PaymentGateway(D-092), 봇 방어는 캡차(D-091)+WAF(D-040)
- **이유**: 오픈런 경합을 PG 행 잠금으로 받으면 커넥션 풀 고갈로 사이트 전체가 죽는다. Redis가 핫 경로의 원자적 선착순 판정을 흡수하되, 정합성의 최종 책임은 원장에 남겨 Redis 장애가 "이중 예매"가 아니라 "일시 판매 중지"로 격리되게 한다.
- **대안**: PG 잠금 단독(풀 고갈, R1 한정 채택) / Kafka·Redis Streams 대기열(순번 조회 ZRANK가 1급 요구라 부적합) / Redlock(단일 Redis+PG 방어로 충분, 과설계) — 상세는 RESERVATIONS.md §13
- **상태**: ~~설계만 확정, 미구현 (D-092와 같은 포지션)~~ → **번복 (2026-07-11, 사용자 결정)**: 뼈대 프로젝트 성격상 **미리 구현해 두고 파생 사이트는 디자인(템플릿)만 교체해 쓴다**. UI 목업: [RESERVATIONS-MOCKUP.html](RESERVATIONS-MOCKUP.html)
- **구현 (2026-07-11 완료, R1~R3 전 단계)**:
  - `migrations/0004_reservations.sql`(slots/seats/bookings + 부분 UNIQUE), `domain/reservation.rs`(판매창·상한·재고 산술·좌석 표시 — 단위 8, 테스트 먼저), `reserve.rs`(ReservationStore 포트 + InMemory 7테스트 + Redis Lua 4종 + admission_tick 워커), `application/reserve_booking.rs`(게이트·선점·확정·취소 오케스트레이션), `handlers/reserve.rs`(공개 5화면 + 관리자 + JSON 폴링), 템플릿 5+1종, i18n 76키(ko/en/ja), `Capability::Reservations`(RBAC 스코프), 메뉴 시드 "예매"
  - Redis는 optional feature(기본 on) — docker-compose `redis:7-alpine`(AOF) + `.env REDIS_URL`. 미설정 시 InMemory로 동작(이식성). REDIS_URL 설정+접속 실패는 기동 실패(조용한 강등 금지, D-101)
  - 검증: 통합 4(선점 1승자·기판매/취소 재판매·정원 소진 정확·대기열 우회 차단→admission 후 입장) + **Redis 계약 테스트**(TEST_REDIS_URL, CI에 redis 서비스 추가) + Redis 모드 실부팅 스모크. e2e smoke에 /reserve 경로 추가

## D-105: 스튜디오 목차·본문 라이프사이클 정비 — 검토 사유 표시·검토 정지·목차 편집 완결

- **날짜**: 2026-07-13
- **배경**: 사용자 실사용 피드백 — ①"검토 필요"가 왜 필요한지 화면에서 알 수 없음(사유가 tracing 로그에만) ②검토 필요 절이 나와도 후속 절이 계속 생성돼 문제 절의 꼬리를 이어받는 연쇄 오염 ③집필이 끝까지 실패한(본문 0자) 절은 "본문 보기"가 숨어 재생성 진입로 자체가 없음 ④목차 삭제가 본문·리비전까지 CASCADE로 지우는데 확인 문구가 가볍고, 삭제만 하류 stale 표시가 없음(수정·재생성과 비일관) ⑤장 없는 목차에선 절 추가 불가, 중간 삽입·순서 이동 부재.
- **결정**:
  1. **검토 사유 저장·표시**: `book_nodes.review_reason`(migrations/0005) — 워커가 needs_review 확정 시 `key␟params`(D-093 humanize 규약, `st.` 네임스페이스 추가)로 저장: 집필 실패 `st.rr.gen_failed␟{err}` / 후처리 실패 `st.rr.pp_failed` / 연속성 모순 `st.rr.contradiction␟{목록}` / 품질 게이트 `st.rr.quality␟@st.rr.q.*`(사유→키 매핑 `quality_reason_key`, 전수 매핑 단위 테스트). 목차 배지 옆·절 화면·패널·outline/status JSON에 표시 언어로 노출. 해소 시(수정/승인/되돌리기/재생성/비우기) 비움. 리비전 reason도 신규 기록부터 `st.rev.*` 키(레거시 원문은 humanize가 통과).
  2. **검토 정지(pause_on_review)**: `book_projects.pause_on_review`(기본 **켬**) — needs_review 발생 즉시 프로젝트 일시정지(연속 실패 3회 대기 없이). 문제 절 위에 다음 절이 이어 쓰이는 연쇄 오염을 사람 검토 시점에 차단. 대시보드 토글(끄면 예전처럼 끝까지 진행) + 자동 정지 안내. 재개는 기존 이어가기/재개/절별 집필이 겸함(enqueue가 paused=false).
  3. **절별 집필/본문 비우기**: 본문 0자 절(미집필·집필 실패)은 목차에 "▶ 집필" 직접 노출(기존 `node_regenerate` 재사용, `from=outline` 복귀 + paused 해제) — ③ 진입로 해소. `node_clear`(본문 비우기) 신설: 리비전 보관→비움→pending→하류 stale. "목차 삭제=구조 삭제, 본문 비우기=내용 삭제"로 역할 분리.
  4. **삭제 정합성**: `node_delete`가 서브트리 최대 order 기준으로 하류 stale 표시. 본문 있는 절/장 삭제 confirm에 "본문·수정 이력 복구 불가" 명시(본문 없으면 기존 문구).
  5. **목차 편집 완결**: `outline/add`에 `after`(이 절 바로 뒤 삽입, parent 승계 — 중간 삽입 + 고아 절 그룹 지원, 절 행별 ＋ 버튼·고아 그룹 푸터 폼) / `outline/node/{id}/move`(↑↓) 신설 — 이동 계획은 순수 함수 `book/outline_ops.rs::plan_move`(절=같은 형제 그룹 내 교환·장 경계 불가, 장=화면 그룹 블록 교환, 테스트 먼저 D-103), 반영은 트랜잭션 전체 renumber + 이동 지점부터 stale, busy 가드.
- **이유**: 사유는 "저장 데이터는 key␟params" 규약(D-093)에 태워 표시 언어 독립성 확보. 정지 기본값은 켬 — 품질 우선이 스튜디오 설계 의도(§C 사람 검토)와 일치하고, 초고 완주를 원하는 사용자는 토글로 끈다(뼈대 범용성, D-026). 이동을 순수 함수로 뺀 것은 D-103 규율(분기 2+ 판단 로직은 테스트 먼저).
- **대안**: needs_review 시 해당 장만 정지(구현 복잡도 대비 이득 불명, 프로젝트 단위 채택) / 삭제 소프트딜리트(리비전 이력과 중복, confirm 강화로 충분) / 드래그앤드롭 정렬(JS 의존 큼, ↑↓로 시작 — 필요 시 후속).
- **검증**: 단위 — outline_ops 4(형제 교환·경계·블록 교환·고아 그룹), quality_reason_key 전수, humanize `st.` 네임스페이스. 통합(tests/studio.rs +6) — 비우기(리비전 보관+하류 stale), 이동(교환+stale+경계 no-op), 중간 삽입+고아 추가, 삭제 파급, 사유 표시(목차/JSON/절 화면)+재생성 해소, 게이트 토글+집필 실패 즉시 정지. i18n 신규 29키×3언어(파리티 게이트).

## D-106: 스튜디오 집필 큐 정합 — 서사 순서 처리·큐 재구성·완료 보존 초기화

- **날짜**: 2026-07-13
- **배경**: 실사용(450절 장편)에서 D-105 직후 드러난 구조 문제 — `book_jobs`가 **등록순(j.id) FIFO**라서 ①비우거나 실패해 재적재된 절이 큐 꼬리로 밀려, 앞 절이 비어 있는데 뒤 절부터 이어 쓰는 연속성 붕괴(실측: 3~30절을 비웠는데 큐 머리는 31절, 재적재분은 #440 이후) ②이어가기를 누를 때마다 잡이 누적돼 안내 숫자("27건 적재")가 남은 절 수(448)와 무관 ③450행 목차에서 지금 어느 절을 쓰는지 찾기 어려움 ④여러 절을 비우고 뒤엉킨 상태를 한 번에 원점으로 되돌릴 수단 부재.
- **결정**:
  1. **워커 서사 순서 처리**: 잡 선택을 `ORDER BY j.id` → `book_nodes` 조인 후 `ORDER BY j.project_id, n.order_index, j.id`로. 큐에 언제 들어왔든 항상 "현재 목차의 앞 절부터" 처리 — 책은 앞→뒤로 이어 써야 한다는 도메인 순서를 큐가 아니라 목차에서 유도. (프로젝트 간 공정성은 id순으로 단순화 — 단일 서버·소수 사용자 전제.)
  2. **이어가기 = 큐 재구성**: `enqueue_sections`가 범위 내 *대기* 집필 잡을 지우고 현재 목차 기준으로 재적재(트랜잭션). 큐는 항상 목차의 거울이고 반환값 = 실제 남은 절 수. 실행 중(running) 잡은 불변, 퇴고 잡은 기존 방식 유지.
  3. **진행 가시성**: 목차 상단 sticky 진행 스트립("✍ 쓰는 중: 「제목」 · 완료 K/N · 남음 R" + 현재 위치로 스크롤) — 절 행의 `data-status`를 WS/폴링이 갱신하고 스트립은 DOM 스캔으로 재계산(별도 상태원 없음). 대시보드에도 "지금 쓰는 중" 절 링크 + 큐 대기 수.
  4. **완료 보존 초기화**(`POST /studio/{id}/reset`): 보존 = **앞에서 끊기지 않고 이어진 완료 구간**(prefix — 책은 사슬이라 중간 완료 섬은 앞이 새로 쓰이면 양방향으로 안 맞음). 계획은 순수 함수 `outline_ops::reset_plan`(테스트 먼저). 리셋 절은 본문·요약·이력 삭제 + pending, **섬은 마지막 본문을 이력 1건(`st.rev.reset_kept`)으로 스냅숏** 후 리셋. 파생 상태도 원점: 임베딩 삭제(best-effort — pgvector 부재 내성), 자동 캐논은 **출처 절 기록**(`book_canon.node_id`, 0006) 기반으로 보존 구간 출처만 잔존(출처 미상 포함 삭제, 수동 `plan` 캐논 불변), 리셋 절이 회수한 복선 재오픈, 잡 큐 전량 삭제. busy 가드, confirm은 서버가 표시 언어로 조립(보존/리셋/섬 수 명시).
  5. **버그 수정**: D-105의 본문 비우기(node_clear)가 임베딩을 남겨 RAG가 지워진 본문을 계속 참조하던 문제 — 함께 삭제(동일한 best-effort+로그 규칙).
- **이유**: 근본 원인은 "큐(파생)와 목차(원본)의 불일치" — 순서는 목차에서 유도(1)하고 재구성으로 동기화(2)하면 큐는 캐시가 된다. 초기화의 prefix 규칙은 리셋 후 상태를 "확정된 앞부분 + 깨끗한 뒷부분" 단일 불변식으로 만들어 (1)과 맞물린다.
- **대안**: 집필 잡 큐 폐지·워커가 목차에서 직접 다음 절 선택("목차가 곧 큐") — 개념상 최선이나 attempts/last_error·테스트가 잡 단위라 churn 과대, 파생 사이트에서 필요 시 재론. 섬 통째 보존 — stale은 재집필 대상이라 보존이 말뿐이 되고, 그대로 두면 모순 텍스트가 확정본 행세를 해 기각(스냅숏 절충).
- **검증**: 단위 — `reset_plan` 4케이스(prefix/섬/전완료/빈목차). 통합(tests/studio.rs +3, 기존 1 갱신) — 역순 등록 잡을 서사 순서로 처리, 이어가기 재호출 시 누적 아닌 교체(잡 id 세대 교체 확인), 초기화 종합(prefix 보존·섬 스냅숏 1건·자동 캐논 출처별 정리·복선 재오픈·큐 비움). i18n 신규 13키×3언어.

## D-107: 장 비평 → 절 정밀 퇴고 + 장별 md 내보내기 + 절 목표 분량 편집

- **날짜**: 2026-07-13
- **배경**: 사용자 요청 — 450절 장편을 사람이 다 읽기 어려우니 "장별로 내보내 챗봇에게 검토시키거나, 장마다 AI 의견을 받아 그 방향으로 퇴고 지시"하고 싶다. 외부 챗봇 첨부는 캐논·바이블·복선 컨텍스트가 없고 루프가 수동이라, 같은 효과를 시스템 안에서 내는 쪽을 본 기능으로 채택. 추가로 + 삽입 절의 목표 분량(2000자 고정)을 수정할 수단이 없었다.
- **결정**:
  1. **장 비평 파이프라인**: ① "이 장 비평" — 장 **전문** + 캐논·인물·미회수 복선을 편집자 페르소나에 주고 구조화(JSON: overall + sections[{no,issue,suggestion}])로 **문제 있는 절만** 지목받아 `book_critiques`(0007)에 저장(절 번호는 저장 시점에 node_id로 굳혀 재정렬에 안전) ② 장 푸터에 최신 비평 표시 ③ **"지적된 절만 퇴고"** — 각 절에 자기 지적만 directive로 `enqueue_review_one`(멀쩡한 절 불변·비용 최소) / **"장 전체 퇴고"** — overall(문체 등 전 절 공통)을 그 장 완료 절 전부에. 형식을 어긴 응답은 전체를 overall로 강등(정보 보존), 범위 밖 절 번호는 환각으로 폐기.
  2. **비평가 역할 분리**: `studio_critic` 프리셋(관리자 ▸ AI 모델 관리, 미배정 시 studio 폴백) — 집필과 **다른 모델**을 배정하면 같은 모델 자기 퇴고의 습관 맹점을 피하는 "다른 시선" 검토가 된다(외부 챗봇 아이디어의 본질을 내재화).
  3. **장별 md 내보내기**: `GET /export/markdown?chapter=id`(compile_chapter_markdown) + 장 헤더 "md" 링크 — 외부 챗봇 검토·백업용. 외부 의견은 기존 "이 장 퇴고" directive 입력칸으로 수동 유입 가능.
  4. **절 목표 분량 편집**: 목차 절 폼에 목표 글자수 입력(node_update, 300~100,000 클램프, 빈값 유지).
- **이유**: 퇴고 실행 단위는 원래 절(장 퇴고 = 전 절 팬아웃 + 동일 directive)이라, 장 단위 지시를 그대로 쓰면 4절 문제 지시가 7절 퇴고에 들어가는 과교정·낭비가 생긴다 — 비평을 구조화해 "장 단위로 읽고 절 단위로 타격"이 설계 요구사항(사용자 질문에서 도출).
- **대안**: 외부 챗봇 전용(수동 루프·컨텍스트 부재로 보조 수단으로만) / 비평을 잡큐로(리포트·목차 생성과 같은 동기 호출 패턴 유지 — 장 1개 분량이라 충분, 필요 시 후속) / 비평 후 자동 퇴고(사람 검토 단계 생략은 §C 철학과 충돌, 기각).
- **검증**: 단위 — 비평 프롬프트 절 번호 부여·파서(정상/코드펜스/무효 항목 필터/평문 강등). 통합(tests/studio.rs +2) — flagged 적용이 지적 절에만 자기 지시문으로 잡 적재, chapter 적용은 전 절에 overall, 빈 장 거부 배너, 목표 분량 수정(클램프·빈값 유지), 장 md 다운로드(내용·404 처리). i18n 신규 15키×3언어.

## D-108: 책 리더(감상 페이지) — 선행 기획 (미구현)

- **날짜**: 2026-07-14
- **배경**: 사용자 요청 — 집필된 책을 감상할 별도 페이지. 현재 읽기 경로는 전부 우회로(md 다운로드/인쇄 HTML/게시판 연재/위키)라 "책답게 읽는 화면"이 없음. 추가 요구: **집필이 완료되지 않아도 읽을 수 있어야** 한다.
- **결정 (요지)**: 상세는 [BOOK-READER.md](BOOK-READER.md).
  - **"연재 따라읽기" 모델** — 집필 중 읽기가 1급 시나리오: 본문 있는 절은 상태 무관 전부 읽기 가능(미완 상태는 띠 표시), 진행 경계 카드, 새 절 완성 시 WS 토스트(기존 book_progress 재사용)
  - 1단계 = 작가 본인용 `/studio/{id}/read`(표지·목차·장 단위 읽기·이어읽기 localStorage·타이포 설정) + **읽다가 손보기**(절 끝 편집/퇴고/재생성, 장 끝 비평 — D-107 연결, 감상 모드 토글)
  - 2단계(공개 `/books/{id}`)는 보류 — 공개 범위·공개분 기준(완료만 vs 스냅숏)·SEO를 실수요 시 결정. 뼈대 관점(D-026)에선 파생 "웹소설 사이트"의 기반 화면
- **대안**: 게시판 연재로 갈음(목차 네비·이어읽기·표지 부재, 읽다-손보기 불가) / 절 단위 페이지(너무 잘게 끊겨 장 단위 채택) / 서버측 읽기 위치 저장(단일 작가 열람엔 과설계 — localStorage).
- **추가 기획 (2026-07-14, 같은 문서 §5~7)**: ①**권(部) 구분** — 스키마에 예약된 `kind='part'`를 최상위 **구분자**(책갈피)로 경량 도입: 소속은 위치가 결정("여기부터 새 권" 버튼, ↑↓=경계 장 단위 이동, 삭제=구분자만 제거), 집필 엔진의 선형 order_index 불변 ②**표지·BGM** — 절 삽화는 하지 않음(사용자 피드백). 표지=책·권·장(이미지 없으면 **글자 표지 자동**), BGM=책·권·장·절 **가까운 조상 상속** 재생(권에 한 곡이면 소속 장 전체 커버). 입력은 권·장 **⚙ 설정 펼침**(장 제목 수정 UI 공백도 해소), 모델은 `book_node_media` 단일 ③순서: 리더 1단계 → 권 → 표지·BGM.
- **v2~v4 수정 (사용자 피드백)**: ②리더에서 작가 도구(편집·퇴고·재생성) **전면 제거** — 순수 감상, 편집은 목차 탭에서(두 탭 병행) ③읽기 단위 **절**(←/→ 절 이동, 장 경계 자동 통과), 상태 띠·자리표시·새 절 알림도 전부 제거(끝 = 다음 버튼 비활성뿐), 표지 목차는 장 아코디언(펼쳐서 절 선택) ④**위치·경로 확정**: 리더는 스튜디오가 아니라 **홈페이지 영역 `/books`**(사이트 공통 헤더·푸터, 상단 메뉴 "서재" 시드) — **서재(책 선택) 화면 신설**, 작가/독자 리더 구분 없음(같은 화면, `readable_sections(project, viewer)`가 범위만 결정 — 1단계 작가는 전부, 2단계 대중은 `published_upto` 공개 경계까지). 이어읽기: 작가=localStorage, 독자(2단계)=서버(book_reads). 목업 v4: [BOOK-READER-MOCKUP.html](BOOK-READER-MOCKUP.html).
- **상태**: ~~기획 확정, 미구현~~ → **1단계(리더: 서재 `/books`·표지·절 읽기) 구현 완료 (2026-07-14)** — `handlers/books.rs` + `templates/books/`(사이트 공통 레이아웃), `readable_sections` 순수 함수 경유(2단계 대비 단일 분기점), `content_html` 공용 추출, 서재 메뉴 1회 시드, 스튜디오 읽기 버튼(새 탭), 이어읽기 localStorage({node,label}). **② 권(部) 구분 구현 완료 (2026-07-14)** — `kind='part'` 구분자(책갈피): 장 머리 "여기부터 새 권"(before 삽입)·↑↓ 경계 장 단위 이동(plan_move 단위 교환 확장)·삭제=구분자만 제거(stale 없음). 파급은 `first_changed_section_pos`로 **절의 상대 순서가 바뀐 경우에만** stale(구분자 이동은 무파급). 3단 그룹핑 `group_outline` 순수 함수를 목차·리더 표지가 공유, md 내보내기 권 헤딩·게시판 발행 목차 반영, AI 목차 생성에 권 수 옵션(모델 스키마 불변 — 생성된 장을 서버가 균등 분할해 구분자 삽입, 제목은 산출물 언어 "{n}권"). **③ 표지·BGM 구현 완료 (2026-07-14)** — `book_node_media`(0008, 노드당 종류별 1개 교체 모델·`UNIQUE NULLS NOT DISTINCT`로 책 레벨 포함), 업로드는 이미지 정규화 백스톱(D-099)·오디오 mp3/ogg 20MB 검증, 교체/삭제/노드·목차·프로젝트 삭제 시 file_delete_jobs(D-065) 정리. 입력 UI: 권·장 **⚙ 설정 펼침**(장 제목 수정 공백도 해소)·절 BGM 오버라이드·기획 화면 책 표지/기본 테마. 리더: 책/권/장 표지 이미지(없으면 글자 표지 유지), BGM은 절→장→권→책 **가까운 조상 상속** 미니 플레이어("(상속)" 출처 표기). ⚠ 멀티파트 CSRF는 쿼리스트링 방식(D-067)임을 테스트가 재확인 — 업로드 폼 전부 `?csrf_token=` 부착. 남은 것: 2단계(대중 공개)만.

## D-109: 목차 AI 생성 비동기화 — 잡 큐(kind='outline')로 이전

- **날짜**: 2026-07-14
- **배경**: 사용자 보고 — 목차 생성이 오래 걸려(책 전체 구조를 만드는 **가장 긴 단일 LLM 호출**, 수 분) HTTP 요청 안에서 기다리다 브라우저/프록시 타임아웃이 날 수 있음. 절 집필·퇴고는 이미 워커(잡 큐)인데 목차만 동기였다.
- **결정**: `book_jobs`에 **처음부터 예약돼 있던 `kind='outline'`**을 실제로 사용. 
  - 핸들러(`outline_generate`)는 잡만 적재하고 즉시 목차로 리다이렉트 — 생성 파라미터(권/장/절 수·절당 분량)는 `directive`에 JSON(`OutlineGenParams` 직렬화). 대기·실행 중이면 중복 적재하지 않고, 새 요청은 지난 잡(done/failed)을 지워 상태 표시가 항상 최근 시도를 가리키게 함. 프리셋 미배정은 적재 전에 즉시 `err=ai` 안내.
  - 워커는 틱마다 목차 잡을 절 잡보다 **먼저** 최대 1건 처리(목차가 있어야 절이 있다) — 재시도·failed·last_error는 절 잡과 동일 규약(MAX_ATTEMPTS=3).
  - 생성 코어(프롬프트 조립·관대한 파싱·노드 교체·권 분할)는 핸들러에서 **`book/outline_gen.rs`로 이동**(`generate_outline`) — 워커·핸들러 공용이 되면서 DDD 방향(D-036)과도 정합. `extract_json`도 함께 이동(핸들러는 재노출로 기존 경로 유지).
  - 프런트: 목차 페이지에 진행 배너(pending/running) + `GET /outline/gen-status` 3초 폴링 → 종결 시 자동 새로고침. 실패는 `last_error`를 실은 배너(다음 생성 때 소거). 생성 버튼은 진행 중 비활성.
- **이유**: 큐·워커·재시도·상태 표시 인프라가 이미 있어(D-070/§E) 잡 종류 하나 얹는 것이 최소 변화이자 기존 규약(고아 회수, paused 스킵, busy 가드)과 자동 정합. 성공 시에만 목차를 교체하므로 실패해도 기존 목차 무손상.
- **대안**: `tokio::spawn` 즉석 백그라운드(재시도·재기동 생존·다중 인스턴스 안전을 새로 만들어야 — 기각) / SSE·WS로 완료 푸시(목차 잡은 노드가 없어 기존 `book_progress` 이벤트 모델과 안 맞음 — 3초 폴링이면 충분) / 타임아웃 연장(원인 미해결 — 기각).
- **검증**: 단위 — `OutlineGenParams` directive 왕복(빈 JSON 포함), 이동한 파서·경계 테스트 유지. 통합(tests/studio.rs +1) — 프리셋 없음=즉시 안내·미적재, 적재=즉시 303+pending+directive 보존, 진행 배너·gen-status, 중복 적재 방지, 닿지 않는 모델로 워커 3회 재시도 후 failed+사유 저장+실패 배너. i18n 배너 2키×3언어. (겸사: D-108의 `NodeKind::from_str` clippy 경고를 `from_db`로 리네임.)

## D-110: GEO(생성형 엔진 최적화) 관리자 — 선행 설계 + sitemap 현행화

- **날짜**: 2026-07-15
- **배경**: SEO(D-041/D-042)는 검색엔진 대응까지만 커버. 생성형 AI(ChatGPT·Perplexity·AI Overviews 등)가 콘텐츠를 학습/인용하는 경로에 대한 통제가 전무하고, robots.txt가 하드코딩이라 파생 사이트(D-026)가 AI 봇 정책을 바꾸려면 코어를 수정해야 했다. 사용자 요청으로 관리자 기능을 설계.
- **결정**: 설계는 [GEO.md](GEO.md), **P1~P3 전 단계 구현 완료 (2026-07-15)**.
  - **P1**: AI 봇 카탈로그(코드 상수: 학습/검색·인용/사용자대행 3분류) + 차단 정책(site_settings `geo_bot_blocked` JSON) → robots.txt를 정책 기반 생성으로 전환. `/llms.txt`(자동 생성 + 관리자 마크다운 편집). `/admin/geo` 독립 페이지(봇 테이블·robots 미리보기·llms 편집기). 강제 차단 옵션은 WAF(D-040) UA 규칙 연동 — robots.txt(표명)+WAF(강제)의 이중 구조(D-016/D-104와 같은 정신).
  - **P2**: Organization `sameAs`(E-E-A-T — `/admin/geo` 줄 단위 입력, http(s)만 수용, 홈 JSON-LD 주입), FAQ `FAQPage` JSON-LD(답변은 태그 제거 평문), 게시물 **TL;DR 전 게시판 확장**(D-037 블로그 전용이던 `posts.summary`를 공통 노출 — **신규 컬럼 불필요**했음, ai-bar `data-ai-summary`로 AI 요약 채움, 상세 상단 `.post-summary` 박스 + og_desc/JSON-LD는 기존 배선 재사용), `/post/{id}.md` 마크다운 뷰.
  - **P3**: 접속자 통계(D-029) 확장 — `classify_ai_agent`(UA)·`ai_referrer`(referrer 호스트 접미 일치, 경로 오탐 방지)로 AI 봇 크롤링·AI 서비스發 유입을 차트 탭("AI 크롤러·유입") + 30일 합계 표 2종으로 분리 집계. **GEO 점검기**: `/admin/geo`에서 글 번호로 AI 감사(6항목 체크리스트 + 개선안 3, UI 언어로 응답) — admin_assist 프리셋(D-071)·일일 쿼터·프리셋 미배정 시 폼 대신 안내.
  - **구조**: 카탈로그는 코드·정책은 DB(신규 테이블 없음, site_settings 6키: `geo_bot_blocked`/`geo_bot_enforce`/`geo_llms_enabled`/`geo_llms_intro`/`geo_llms_extra`/`geo_org_sameas`). 뼈대 기본값은 **전부 허용(중립)** — 정책 선택은 파생/운영 몫.
  - **설계 문서 대비 의식적 변경 2건**: ①점검기는 잡 큐(D-109 패턴) 대신 **동기 호출** — 단일 페이지 감사는 /ai/assist(D-064)와 동급 길이 호출이고, 잡 큐는 책 전용 인프라라 범용화가 과설계. ②`/post/{id}.md`는 HTML→MD 변환 의존성을 추가하지 않고 **블록 경계 보존 평문 추출**(`seo::html_to_plain` 순수 함수 — 목록 `- `·개행 보존·엔티티 복원)로 구현. axum이 `{id}.md` 접미 라우트를 거부해(`matchit`은 지원) `/post/{id}`를 문자열로 받는 `view_dispatch`가 분기.
  - **부수 수정**: 접속자 차트 30일 표본 쿼리에 `ORDER BY id DESC` 추가 — ORDER BY 없는 `LIMIT 20000`은 임의 표본이라 최근 방문이 누락될 수 있었음(기존 5천 표본 쿼리와 방식 통일).
- **P1 구현 상세**:
  - **`domain/geo.rs`(순수, TDD 먼저)**: `BotCategory`(3분류) + `KnownBot`(name·operator·category·`ua_match`) + `CATALOG` 17종 상수(운영사 공식 UA 기준). `BotPolicy`(from_json/from_names/to_json — 카탈로그 밖 이름 필터로 robots.txt 오염 차단). `render_robots`(**빈 정책 = D-041 하드코딩과 바이트 동일** 회귀 방지, 차단 봇은 카탈로그 순서 개별 블록), `enforced_ua_blocks`(robots 지시자 전용 `ua_match=None`은 제외 — Google-Extended/Applebot-Extended), `compose_llms_txt`(H1 1개·섹션 링크·intro↔description 폴백). `classify_ai_agent`/`ai_referrer`는 소비자가 생기는 **P3로 미룸**(YAGNI).
  - **robots/llms (`feed.rs`)**: `robots()`가 `geo_bot_blocked` 1회 조회 후 `render_robots`. `/llms.txt` 신규(공개 게시판·페이지 + 섹션 인덱스 자동 조립, `geo_llms_enabled=0`이면 404). WAF `is_exempt`에 `/llms.txt` 추가.
  - **WAF 연동 (`security/rules.rs`)**: 규칙 캐시(D-085) 로드 시 `geo_bot_enforce=1`이면 `enforced_ua_blocks`를 WAF `ua_block`에 합류 — 강제 차단이 캐시·무효화 경로를 그대로 탐(관리자 저장 시 `rules_cache.invalidate()`).
  - **관리 (`handlers/admin/geo.rs` + `templates/admin/geo.html`)**: `GET /admin/geo`(카탈로그를 분류별 그룹핑·체크박스, 저장 정책 기준 robots.txt 미리보기), `POST .../bots`(정책+강제, `axum_extra::Form`으로 다중 체크박스 수용), `POST .../llms`. 설정 카테고리 nav 링크. i18n 24키×3언어(D-093).
- **sitemap 현행화 (선행 커밋)**: sitemap.xml이 게시판·페이지·게시물·상품·위키 상세 위주라, 그간 추가된 공개 섹션 인덱스 `/faq`(D-020)·`/shop`(D-032)·`/wiki`(D-038)·`/reserve`(D-104)를 추가. `/books`(서재)는 D-108 1단계가 작가/관리자 전용(비공개)이라 제외 — 2단계 대중 공개 시 공개 책과 함께 추가.
- **검증**: 단위 15(`domain::geo` 11 — P1 7종 + UA 분류·referrer 판별 4종 / `seo::html_to_plain` 2 / 점검 프롬프트 2). 통합 geo 11 — P1 5종 + sameAs 홈 주입·비URL 거부, FAQPage 스키마·평문 답변, `.md` 제공·비밀글 404, 요약란 전 게시판 노출·상세 표시, 점검기 모델 미배정 503·비관리자 차단, AI 크롤·유입 통계 표. + sitemap(tests/seo.rs). 전체 532 통과.
- **대안**: 봇 정책을 별도 테이블로 — 카탈로그가 코드 상수라 과설계, site_settings JSON 채택. robots.txt를 관리자 자유 텍스트 편집으로 — 사적 경로 Disallow 누락·오타 위험이 커 구조화 정책 + 미리보기 채택. `/admin/settings` SEO 섹션 확장 — 봇 테이블·미리보기·편집기 규모상 독립 페이지 채택.

## D-111: 파생 사이트 포트폴리오 — 유형별 × (서버 렌더 + 헤드리스) (구현 착수 — 파일럿 진행)

- **날짜**: 2026-07-16
- **배경**: 이 뼈대(D-026)로 **포트폴리오 프로젝트**를 만든다. 사이트 유형 10종(커뮤니티·포럼·쇼핑몰·블로그·매거진·위키·구인구직·부동산·AI 집필/출판·예약/예매)을 **서버 렌더 + 헤드리스 두 방식으로 각각** 제작하고, 데모 껍데기가 아니라 **실제 운영 가능한 프로덕션 수준**이며 각 유형은 **디자인 최고·사용자 최다** 사이트를 벤치마크한다. **다국어(ko·en·ja)는 별도 유형이 아니라 10종 전부의 공통 기능**이다(D-093).
- **결정**: 설계는 [DERIVED-CATALOG.md](DERIVED-CATALOG.md). **계획만 확정, 구현은 별도 승인 후 착수.**
  - **산출물**: 유형 10종 × 2트랙 = 20벌. 백엔드는 유형당 크레이트 1개(`sites/<id>/`)가 **두 얼굴을 공유** — `render_mode=classic`으로 Tera 사이트를 서빙하면서 `/api/*`는 항상 열려(D-066) 같은 데이터를 Next.js 프런트가 소비. 즉 유형당 백엔드 1 + 테마 1(`themes/<id>/`, 트랙 A) + 프런트 1(`fronts/<id>/`, 트랙 B). 코어 무수정.
  - **유형 10종**: community(디시인사이드형 갤러리)·forum(Discourse형 모던 스레드)·shop·blog·magazine·wiki·jobs(구인구직)·realestate(부동산)·studio(AI 집필)·reserve(예약·예매). community/forum, blog/magazine는 게시판을 공유하되 UX·벤치마크가 달라 별개 유형. jobs·realestate는 게시판·회원·검색·업로드 위에 도메인 테이블+필터를 얹은 구조로 뼈대 재사용이 큼 — realestate만 **지도 SDK**(카카오/네이버/Leaflet)가 유일한 외부 의존(키는 .env, 지도 없이 리스트 폴백). 벤치마크는 DERIVED-CATALOG.md §4(디시인사이드/Discourse/Shopify/Ghost/NYT/Notion/잡코리아·원티드·링크드인/직방·다방·Zillow/Substack/인터파크 등).
  - **다국어 = 전 유형 공통**: "글로벌"을 별도 유형으로 두지 않고, 20벌 모두 ko·en·ja 언어 전환 스위처 기본 탑재 + 첫 방문 자동 감지(D-096). 신규 문구는 3언어로 함께 작성/추출(파리티 CI 게이트 D-093).
  - **배치**: 별도 저장소가 아니라 **이 저장소 워크스페이스 안에** — 백엔드는 `members`에 넣되 `default-members` 제외(루트 `cargo run`은 `sites/main`). 트랙 A는 D-066 테마 패키지 인프라(zip 설치·무중단) 재사용, 트랙 B는 pnpm+turbo `fronts/` + 공유 `ui`/`lib`. 승격 시 `sites/<id>`+`themes/<id>`/`fronts/<id>`만 잘라 별도 저장소로 → DERIVED-SITES.md.
  - **프로덕션 기준**: 실데이터 시드·핵심 플로우 완결·결제(PG 추상화 D-092 테스트 게이트웨이)·i18n 파리티(D-093)·SEO/OG/sitemap(D-041/042)·보안(WAF D-040·캡차 D-091·CSRF D-016)·a11y/반응형·E2E(D-067) — DERIVED-CATALOG.md §6.
  - **착수 방식**: 껍데기 20개 동시 X, **한 유형을 A·B 둘 다 프로덕션 수준으로 끝내는 수직 슬라이스** 반복. **파일럿 = `community`(확정)** 로 패턴 확립 후 forum/blog/magazine/wiki → shop/jobs/realestate → studio/reserve 순 복제.
- **블로커**: reserve는 예약 도메인(D-104)이 **선행 설계·미구현** → **확정: D-104 선행 구현 후 포함**(제외 아님, 착수 순서상 후순위). reserve는 실제 서비스 관습(리서치)상 **세 예약 형태**를 지원해야 함 — ①여행형(탭 패키지/항공/호텔 + 검색폼→상품, 하나투어·여기어때·Booking.com) ②숙박/기간형(캘린더+시간, Airbnb·Calendly) ③공연·경기 좌석형(회차→좌석 배치도 등급색·좌석 선점 10분·대기열→결제, 인터파크·티켓링크·Ticketmaster·SeatGeek). ③의 선점 경합·대기열이 D-104의 Redis 경합 중재와 정확히 대응(핵심 난이도). studio는 대중 공개 리더(D-108 2단계) 미완. 다국어는 전 유형 공통이라 각 유형 신규 문구·시드 콘텐츠의 3언어 준비가 필요(D-093 파리티 게이트).
- **미결(구현 착수 전)**: (파일럿·reserve는 확정) 트랙 A Tailwind CLI 도입 여부, 트랙 B 배포/인증 범위(공개 읽기 우선 vs 로그인까지 프런트), 결제 테스트 PG 선택.
- **대안**: 헤드리스만 / 유형 축소 / 유형별 Tera 테마 변주만(D-066 ①) — 사용자가 "모든 유형·두 트랙·프로덕션·벤치마크"를 명시해 전부 기각. 사이트마다 별도 저장소 즉시 분리 — 포트폴리오 단계엔 회귀검증·동시 데모 이점이 큰 모노레포 채택, 분리는 승격 시점으로 유예.
- **구현 진행 (2026-07-16 — 파일럿 골격+백엔드+트랙A)**:
  - 워크스페이스: 루트 `Cargo.toml` `members`에 `sites/community` 추가(default-members 제외). 골격 `scripts/catalog.sh <id>`(DB 생성→`.env.<id>`→`cargo run -p <id>`), `sites/community/.env.community.example`(DB 분리·BIND 3001·`DEFAULT_LANG=ko`).
  - 백엔드 `sites/community`(SiteHooks): `init_db`가 갤러리 그룹 + 게시판 2개(`gd`/`talk`) + 데모 글 4건을 **멱등**(존재검사 가드) 시드, 첫 시드에서 `site_settings.theme='community'` upsert(코어가 먼저 넣는 `default`를 덮어씀). 코어 무수정.
  - 트랙 A 테마 `themes/community`(theme.toml + assets/style.css + **templates/board.html 오버라이드**): 갤러리 배너 + 번호/제목[댓글]/닉/날짜/조회/**추천** 고밀도 리스트 + **개념글(🔥, 추천 10↑) 강조**. 문구는 코어 i18n 키만 사용(개념글은 언어중립 아이콘) — 코어 무수정, `themes/community/templates/board.html`이 코어 board.html(list 폴백)을 같은 이름으로 오버라이드(D-066 build_tera).
  - **트랙 A 검증(end-to-end)**: `cargo build -p community` 통과. 도커 PostgreSQL `ondol_community` 실기동 → 마이그레이션 8개·갤러리 시드, "테마 'community' 템플릿 오버라이드: 1개" 로그, `GET /board/gd`=배너+데모 글+개념글 🔥 3건+추천 열, `GET /post/1`·`GET /`(200) 모두 `themes/community/...style.css` 링크, `site_settings.theme=community` 확정. **언어 스위처(ko·en·ja)는 코어 헤더에 이미 존재**(`/lang/{ko,en,ja}`, KO 활성) — 추가 작업 불필요.
  - **트랙 A(서버 렌더) 파일럿 = 완료.**
  - **트랙 B 콘텐츠 접근 = 결정 C(사용자)**: 코어 `/api/v1/*`는 Bearer 필수(공개는 `/api/site`뿐). 매번 클라이언트 등록이 번거로우니 **고정 데모 OAuth 클라이언트를 시드가 멱등 생성**(`community-headless` + 고정 secret, `board:read`) — init_db가 매 기동 시 존재검사 후 재생성해 **DB를 지워도 프런트 자격이 계속 유효**. 코어 무수정(client_credentials 흐름 그대로 사용). 데모/포트폴리오 전용 자격이며 승격 시 교체.
  - 트랙 B 프런트 `fronts/community`(Next.js 14 App Router·TS·plain CSS·ISR 60s): `lib/api.ts`가 client_credentials 토큰(서버측 캐시)으로 `/api/v1/boards/gd/posts`·`/api/v1/posts/{id}` 읽고, `/api/site` 디자인 토큰을 `:root`로 주입해 **트랙 A와 색 아이덴티티 공유**. 디시형 갤러리 목록 + 상세 페이지 + 언어 스위처(KO·EN·JA) UI.
  - **트랙 B 검증(end-to-end)**: `pnpm build` 통과(정적 4페이지). 실행(:3101)+백엔드(:3001) → 홈이 실 API 글(오늘 작업물 투척한다 등) 갤러리 렌더, `--c-primary:#2f49b0`(백엔드 테마 토큰) 주입 확인, `/post/1`=본문+조회수(1204) 렌더. 토큰 발급→Bearer 읽기 200 라이브 확인.
  - **community 파일럿(트랙 A+B) = 완료·검증.** 코어 무수정, 신규는 전부 파생 영역(`sites/`·`themes/`·`fronts/`·`scripts/`).
  - **forum (2번째 유형) = 완료·검증 (2026-07-16)**: 같은 패턴 복제. 백엔드 `sites/forum`(포럼 게시판 `ask`/`dev` + 데모 스레드 + `theme=forum` + 고정 데모 OAuth `forum-headless` 시드). 트랙 A `themes/forum`(틸 토큰 + `templates/board.html` = **Discourse형 스레드 카드 리스트**: 아바타·카테고리 칩·추천/조회·'해결됨' 채택 ✓ — community의 고밀도 갤러리와 뚜렷이 구분). 트랙 B `fronts/forum`(Next.js, 스레드 리스트). 검증: `cargo build -p forum`·`pnpm build` 통과, 백엔드(:3002) theme=forum·템플릿 오버라이드·OAuth 200, 프런트(:3102)가 실 API 스레드 렌더 + `--c-primary:#0e8a8f` 토큰 공유 + 상세 200.
  - **blog (3번째 유형) + 공유 라이브러리 추출 = 완료·검증 (2026-07-16)**: 백엔드 `sites/blog`(블로그 게시판 `log` + 요약 포함 글 + `theme=blog` + `blog-headless` 시드). 트랙 A `themes/blog`(웜 앰버·세리프 + `templates/board.html` = **요약 발췌가 있는 아티클 리스트**, 코어 list 컨텍스트의 `p.summary`(D-037) 재사용 — 표/스레드와 다른 읽기 중심). 트랙 B `fronts/blog`. **공유 `fronts/lib`(`@ondol/front-lib`) 추출**: pnpm workspace(`fronts/pnpm-workspace.yaml`) + `createOndolClient()`(토큰·API·타입) 1벌을 community·forum·blog 3프런트가 `transpilePackages`로 공유(각 얇은 어댑터만 유지). 검증: `cargo build -p blog`·3프런트 `pnpm build` 통과, blog 백엔드(:3003) theme=blog·템플릿 오버라이드·OAuth 200, blog 프런트(:3103) 아티클+발췌 렌더·`--c-primary:#c4622d`, community(:3101)·forum(:3102) 프런트도 공유 lib로 재검증(갤러리·스레드 실 API 렌더·토큰 정상).
  - **Next fetch 호환 수정**: 공유 lib의 토큰 요청이 Next의 patched fetch에서 `URLSearchParams` 본문 content-type을 놓쳐 401 나던 것을, **명시적 `application/x-www-form-urlencoded` 헤더 + 문자열 본문**으로 교정(Node/undici에선 재현 안 됨 — Next 서버 런타임 전용 이슈).
  - **magazine (4번째 유형) = 완료·검증 (2026-07-16)**: 백엔드 `sites/magazine`(피처 게시판 `feature` + 요약 포함 기사 5건 + `theme=magazine` + `magazine-headless` 시드). 트랙 A `themes/magazine`(레드·세리프 + `templates/board.html` = **마스트헤드 + 커버 스토리 + 카드 그리드** — blog 단일 컬럼과 다른 다저자 편집형). 트랙 B `fronts/magazine`(공유 lib, 커버+그리드). 검증: `cargo build -p magazine`·`pnpm build` 통과, 백엔드(:3004) theme=magazine·템플릿 오버라이드·OAuth 200, 프런트(:3104) 커버+그리드 렌더·`--c-primary:#e10a10`·상세 200.
  - **wiki (5번째 유형) = 완료·검증 (2026-07-16)**: 게시판이 아니라 **위키 컨텍스트(D-038) 재사용**. 백엔드 `sites/wiki`(wiki_pages 4문서 SQL 시드 + `theme=wiki` + `wiki-headless` 시드, 스코프 **`wiki:read`**). 트랙 A `themes/wiki`(인디고 + CSS만으로 기존 위키 마크업을 **좌측 문서 사이드바 + 본문 docs 레이아웃**으로 재구성 — 템플릿 무수정). 트랙 B `fronts/wiki`(사이드바+문서). 공유 lib에 **wiki 메서드(getWikiPages/getWikiPage) + 타입 추가**(스코프 파라미터화). 검증: `cargo build -p wiki`·`pnpm build` 통과, 백엔드(:3005) theme=wiki·wiki_pages 4·`GET /api/v1/wiki/pages`(wiki:read) 200, 프런트(:3105) docs 사이드바+본문 렌더·`--c-primary:#3f5bd8`·문서 페이지 200.
  - **shop (6번째 유형) = 완료·검증 (2026-07-16)**: 상점 컨텍스트(D-032) 재사용. 백엔드 `sites/shop`(shop_products 6개 SQL 시드 + `theme=shop` + `shop-headless`, 스코프 **`shop:read`**). 트랙 A `themes/shop`(니어블랙 미니멀 + CSS로 상품 그리드 `.gallery-*` 재구성, 템플릿 무수정). 트랙 B `fronts/shop`(상품 그리드+상세). 공유 lib에 **shop 메서드(getProducts/getProduct) + 타입 추가**. 검증: `cargo build -p shop`·`pnpm build` 통과, 백엔드(:3006) theme=shop·products 6·`GET /api/v1/shop/products`(shop:read) 200, 프런트(:3106) 그리드+가격·`--c-primary:#111417`·상세(장바구니/재고) 200.
  - **jobs·realestate (7·8번째) = 완료·검증 (2026-07-16)**: 신규 도메인이지만 사이트 크레이트에서 완전 테마 페이지를 렌더하려면 코어 컨텍스트 빌더가 필요해, 세션 진행 효율상 **게시판 인프라로 MVP 구현**(각 글 = 공고/매물, 구조화 필드는 category(직무/거래유형)+summary/본문 규약). jobs `themes/jobs`(블루 공고 카드), realestate `themes/realestate`(오렌지 매물 카드 그리드, **지도 SDK는 후속 심화**). 트랙 B는 board:read + 상세 본문에서 회사/가격 메타 파싱(N+1). 검증: 두 크레이트 `cargo build`·프런트 `pnpm build` 통과, 백엔드(:3007/:3008) 테마·템플릿 오버라이드·OAuth 200, 프런트(:3107 공고카드/:3108 매물그리드) 실 API 렌더·색 토큰 공유·상세 200.
    - **심화 백로그**: jobs(공고/기업/지원 도메인 테이블·직무/지역/경력 필터·이력서 지원 플로우), realestate(매물 도메인 테이블·**지도(카카오/네이버/Leaflet) 연동**·가격/면적/거래유형 필터) — 현재는 게시판 기반 데모.
  - **reserve·studio (9·10번째) = 완료·검증 (2026-07-17)** — 사용자 지시("이미 구현된 기능 재사용 + 필요시 구조 개편")대로 **코어에 공개 읽기 API 추가(D-112)** 후 완성:
    - **reserve**: 예약/예매 컨텍스트(D-104) 재사용. 백엔드 `sites/reserve`(reservation_slots 1 + reservation_seats 24[VIP/R/S×8] + bookings 4 시드 + `theme=reserve` + `reserve-headless` reserve:read). 트랙 A `themes/reserve`(블루, 기존 `/reserve` 좌석/대기열 flow 리스타일). 트랙 B `fronts/reserve`(회차 카드 + **등급색 좌석 배치도**, 예매 트랜잭션은 서버 flow 핸드오프). 검증: `/reserve` theme·`GET /api/v1/reserve/events`(remaining 20/24)·`/events/1/seats`(booked 플래그) 200, 프런트(:3110) 이벤트+좌석맵·`#0a6cff`.
    - **studio**: 책 리더(D-108) 재사용. 백엔드 `sites/studio`(book_projects 1 + book_nodes[2장·3절 본문] 시드 + `theme=studio` + `studio-headless` book:read). 트랙 A `themes/studio`(세피아 세리프, `/books` 서가/표지/본문 리스타일). 트랙 B `fronts/studio`(서가→표지 목차→몰입 리더). **D-108 2단계(공개 리더) 실현**(D-112) — shelf/cover/section이 `status='published'` 책을 비로그인에도 노출(초안은 여전히 비공개). 검증: 익명 `/books`·`/books/1` 200, `GET /api/v1/books`(readable 3/3)·`/books/1` 노드트리·`/books/1/nodes/2` 본문 200, 프런트(:3111) 서가·목차·리더·`#b5651d`.
  - **✅ 10종 전부(community·forum·blog·magazine·wiki·shop·jobs·realestate·reserve·studio) × 2트랙 = 20벌 완료·검증.** 공유 `@ondol/front-lib`(토큰·board/wiki/shop/reserve/book API)를 10개 프런트가 공유. 코어 변경은 D-112(공개 읽기 API·스코프 2종·D-108 2단계)뿐 — 파생 사이트는 코어 무수정.
  - **잔여(누적)**: 트랙 B 공유 `fronts/ui`(디자인 시스템) 추출은 아직(현재 각 프런트 자체 CSS), 리스트 API 추천/조회·요약 필드 확장, 헤드리스 i18n 실배선, 운영 체크리스트(§6) 잔여.

## D-112: 헤드리스 공개 콘텐츠 API 확장 — reserve·books (D-066 P3 실현, D-111 파생 포트폴리오 지원)

- **날짜**: 2026-07-16
- **배경**: D-111 파생 포트폴리오의 마지막 2종(reserve·studio)은 코어에 이미 구현돼 있으나(D-104 예약/예매 flow, D-108 책 리더) **헤드리스(트랙 B)용 읽기 API가 없었다**. 사용자 지시: "api 기능 구현 시 이미 구현된 기능을 재사용하고, 필요하면 구조 개편도 하라." → 사이트별 중복 없이 코어에 공개 읽기 API를 추가(D-066 P3 "공개 콘텐츠 API 확장" 잔여의 실현).
- **결정**: 코어 `/api/v1/*`(Bearer + 스코프)에 reserve·books 읽기 엔드포인트를 추가하고, **기존 애플리케이션/도메인 로직을 재사용**한다(새 SQL 최소화).
  - **스코프 추가**: `READ_SCOPES`에 `reserve:read`·`book:read` 추가(developer.rs). 사이트 크레이트가 해당 스코프로 데모 클라이언트를 시드(shop:read/wiki:read와 동형).
  - **reserve API**: `GET /api/v1/reserve/events`(활성 회차 목록 — **`application::reserve_booking::list_slots` 재사용**, 상태/잔여/총계 포함), `GET /api/v1/reserve/events/{id}/seats`(좌석 목록 + 예매여부 — reservation_seats LEFT JOIN bookings(confirmed), 세션/Redis 홀드 없는 공개 가용성). 예매 트랜잭션(hold/checkout)은 상태 기반이라 트랙 A 서버 플로우(D-104) 유지 — 트랙 B는 **찾아보기(회차·좌석 가용성) + 서버 예매 flow로 핸드오프**.
  - **books API**: `GET /api/v1/books`(공개 서가 — books.rs `shelf` 쿼리 재사용: 읽을 수 있는 절 수 포함), `GET /api/v1/books/{id}`(표지 + 노드 트리 권/장/절), `GET /api/v1/books/{id}/nodes/{node}`(절 본문). 공개 조건은 리더(D-108)와 동일.
  - **재사용 원칙**: reserve는 애플리케이션 계층(`list_slots`/`slot`/`availability`)을 그대로 호출, books는 기존 핸들러의 SELECT를 API 핸들러로 이식(기존 api/public.rs wiki/shop 패턴과 동형) — 서버 렌더와 API가 같은 테이블/도메인을 본다.
- **구조 개편**: 코어 수정이지만 이 저장소가 스켈레톤이므로 정당(파생 사이트는 여전히 코어 무수정). 신규 라우트는 기존 `require_api`(Bearer) 미들웨어 안, `route_layer` 뒤. CORS는 서버-사이드 소비(Next 서버)라 불필요.
- **검증**: 각 사이트(reserve·studio) 트랙 B 프런트가 새 API로 실데이터 렌더 + 트랙 A 기존 flow 동작. (구현/검증은 D-111 진행 로그에 이어서 기록.)
- **후속 수정 (2026-07-17)**: CI clippy 게이트(D-089) 위반 2건 발견·수정 — ①books.rs cover()의 7-튜플(type_complexity)→`CoverProject` 구조체 ②sites/studio `insert_node` 8인자(too_many_arguments)→`NodeSeed` 구조체. `cargo clippy --workspace --all-targets -D warnings` 통과, books 테스트 재통과. `.gitignore` 보강(fronts/ 워크스페이스 node_modules·루트 `.env.<id>` 무시, `.env.example` 예외).
- **잔여 처리 (2026-07-17)**: 검토 리스트 중 즉시 항목 완료 —
  ① ✅ openapi.json에 신규 5 엔드포인트 + `reserve:read`/`book:read` 스코프·설명 반영(라이브 확인).
  ② ✅ sitemap에 `/books` 섹션 + 발행 책 표지 URL 추가(D-110 예약분 이행, seo 테스트 갱신).
  ③ ✅ 통합 테스트 추가 — `tests/api.rs::reserve_and_books_read_endpoints`(회차 상태/잔여·좌석 booked·서가 발행 필터·표지/본문·미발행 404·스코프 격리 403), `tests/books.rs::published_book_is_public_to_guests`(익명 서가/표지/본문). **겸사 정합 버그 수정**: books API 3종이 미발행 책도 노출하던 것을 `status='published'` 필터로 리더와 동일 조건화(D-112 결정문대로).
  ⑤ ✅ `.env.<id>.example` 10종 완비 + `catalog.sh`에 docker(ondol-pg) createdb 폴백.
  ⑥ ✅ ARCHITECTURE.md 디렉터리(sites×10·themes·fronts) 갱신, README 파생 스타터 표, `sites/<id>/docs/SITE.md` ×10 작성.
  ④ **부분 + 정책 결정**: `themes/community` 불필요 한국어 title 속성 제거. **테마 패키지의 데모 문구는 시드 데이터와 동일하게 파생 사이트 소관으로 결정**(국내향 데모 = ko, D-093 게이트는 코어 templates/·skins/·handlers/ 유지 — themes/로 확장하지 않음). 트랙 B 프런트 i18n 실배선(하드코딩 제거·스위처 기능화)은 심화 백로그로.
  ⑦ **심화 백로그(유지)**: 디자인 벤치마크 수준 심화·결제(PG 샌드박스)·E2E(Playwright)·`fronts/ui` 추출(Tailwind/shadcn)·reserve 여행/기간형·jobs/realestate 도메인 테이블·리스트 API 필드 확장(N+1 해소)·포트폴리오 랜딩.
  검증: `cargo clippy --workspace -D warnings` 통과, api 11·books 2·seo 10 테스트 통과, openapi/sitemap 라이브 확인.
- **4차 — 트랙 B i18n 실배선 (2026-07-17, 우선순위 3)**: 쿠키 기반 다국어 — 공유 lib에 `Lang/pickLang/langRedirect`(next 무의존 순수 Web API 응답), `fronts/ui` 스위처 기능화(/lang/{code} 링크·활성 표시), 10개 앱 각각 `/lang/[code]/route.ts`(한 줄 위임) + 앱별 사전(`lib/i18n.ts` ko/en/ja) + authored 문구 전면 사전화(함수형 키로 복수형/보간 처리). 데이터 값(시드 카테고리 '개발'·'전세'·'해결됨' 등)은 유지하고 **라벨만 번역**(필터 값-라벨 분리). `<html lang>` 쿠키 동기. 10프런트 빌드 통과, 라이브(303+Set-Cookie, community 3언어, shop en/ja, reserve ja/en 달력) 확인. 트러블: 일괄 패치 스크립트가 마지막 pair 불일치 시 전체 미적용(assert 선검사로 교정 후 재적용).
- **2차 잔여 처리 (2026-07-17, 커밋 후)**: ①**리스트 API 확장**: `/api/v1/boards/{slug}/posts` 응답에 category/likes/hit/summary 추가(추가 전용 — 기존 소비자 무영향) → blog·magazine·jobs·realestate 트랙 B의 **상세 N+1 제거**(summary/category 직사용), community(조회/추천 열·개념글 🔥)·forum(▲추천/조회·해결됨 ✓) 실데이터화. 라이브 검증(목록 API 필드·blog 발췌)·6프런트 빌드·clippy 통과. ②**포트폴리오 랜딩** `docs/PORTFOLIO.html`(20벌 링크·유형 색·실행법). ③**승격 체크리스트** DERIVED-SITES.md 명문화(저장소 분리·**데모 OAuth 자격 교체 필수**·시드 정리·.env 실값). ④**시드 언어 정책 종결**: 데모 시드는 ko 유지(테마 문구 정책과 동일 — 파생 소관). 남은 백로그는 DERIVED-CATALOG.md §10 — 전부 §9 결정(트랙A Tailwind/트랙B 배포·인증/PG 선택) 선행 필요한 심화 라운드.
- **3차 — 디자인 라운드 (2026-07-17, 사용자 확정: "디자인 심화 + Tailwind/shadcn 전환")**: ①**`fronts/ui` 디자인 시스템 신설** — Tailwind 3 공유 프리셋(색을 CSS 변수로 매핑해 **백엔드 `/api/site` 토큰이 Tailwind 유틸리티를 그대로 구동**, 두 트랙 색 동기 유지) + shadcn 방식(cva/clsx/tailwind-merge) 컴포넌트(Badge/Button/Card/SiteHeader/LangBadges/ErrorNote). ②**10 프런트 전부 Tailwind 전환 + 비주얼 심화 1차** — 스티키 블러 헤더, shop 히어로, community 통계 배너+실시간 개념글 사이드레일, reserve 잔여율 바+등급색 좌석맵, studio 읽기 진행바, 그라디언트 플레이스홀더 아트(커버/상품/매물/로고), hover 리프트·트랜지션, tabular-nums. Turborepo는 보류(빌드 파이프라인 수요 낮음 — 필요 시 추가). ③검증: 10 프런트 `pnpm build` 전부 통과, community(:3101)·shop(:3106)·reserve(:3110)·studio(:3111) 라이브 실데이터 렌더 확인. 트러블: fronts/ui에 react 타입 미해석(HTMLAttributes 붕괴) → ui devDeps에 react/@types/react 추가로 해소. 잔여: 실사진 에셋(2차), 트랙 A 동일 격상(§9-1).

## D-113: 기간형(숙박) 예약 — 예약·예매 3형태 완성 (D-104 확장, D-111 우선순위 1)

- **날짜**: 2026-07-17
- **배경**: 파생 포트폴리오 기획에서 사용자가 명시한 예약 3형태(①여행/정원형 ②숙박 기간형 ③공연 좌석형) 중 **기간형이 코어에 없었다**(D-104는 좌석형+정원형). 잔여 백로그 우선순위 1로 확정(사용자: "우선순위 정해서 진행").
- **결정**: 코어에 기간형 예약을 추가한다 — **반개구간 [check_in, check_out) + overlap 카운트 재고**(날짜별 재고 테이블 없이 단순·정확), 경합은 **slot별 pg_advisory_xact_lock 직렬화**(숙박은 초단위 경합이 드물어 Redis 선점 불요 — D-104 보완, 단일 PG 전제 D-024).
  - **도메인(TDD 먼저)**: `validate_stay`(오늘부터·1박 이상·최대 30박) / `ranges_overlap`(반개구간 — 체크아웃 날 새 체크인 허용 = 백투백) / `stay_has_room`. 단위 3종(경계 포함).
  - **스키마(0009)**: `reservation_slots.kind`('event'|'stay') + `bookings.check_in/check_out` + 부분 인덱스.
  - **애플리케이션**: `Slot.kind/is_stay()`, `book_stay`(검증→락→overlap 카운트→INSERT), `stay_days`(일자별 점유 — 달력용), availability는 stay면 **오늘 빈 객실** 기준. 취소는 overlap에서 즉시 제외(카운터 복원 없음 — stay 가드 추가). `today_kst()`는 고정 +9h(D-006 표시 시간대 정합).
  - **트랙 A**: `enter()`가 stay면 `reserve/stay.html`(체크인/아웃 date 입력 + 60일 점유 그리드 + `?in/out` 프리필) — `POST /reserve/{id}/stay`. **겸사 스왈로 수정**: qty/stay 실패 리다이렉트(?err=rsv.err_*)가 조용히 사라지던 것을 enter가 번역해 표시(qty.html에도 반영). i18n 9키×3언어(파리티 통과).
  - **공개 API(D-112 확장)**: `GET /api/v1/reserve/events/{id}/days?from&to`(≤92일, reserve:read) + openapi 반영. events 응답에 kind 자동 포함(SlotCard flatten).
  - **트랙 B**: 달력 range 선택을 **쿼리 파라미터만으로**(JS 없이 — `?in=날짜` 1클릭 → 체크아웃 클릭 시 서버 flow `/reserve/{id}?in&out` 핸드오프). 이벤트 카드 3종 분기(🏨숙박 ·원/박·빈 객실 / 🚌정원형 잔여바 / 🎻좌석맵).
  - **시드**: sites/reserve에 stay(객실 3, 12만/박)·정원형 투어(20석) 보강(kind별 멱등 가드 — 기존 DB에도 추가됨).
- **검증**: 도메인 단위 3(경계) + 통합 `stay_flow_overlap_capacity_and_cancel`(진입 200·예약 확정·**겹침 만실 거부·백투백 허용·역전 거부·취소 후 재판매**·내 예매 날짜 표기). 라이브: 시드 3종, events kind, days API, 트랙 B 달력 선택→핸드오프 링크·투어·좌석맵. clippy/api/i18n 통과.
- **대안**: 날짜별 재고 테이블(reservation_days) — 조회는 빠르나 쓰기 정합 관리가 늘어 overlap 카운트 채택(수백 객실 규모까지 충분, 인덱스 있음). Redis 선점 재사용 — 숙박 경합 특성상 과설계. 등급별 가격(좌석 VIP/R/S 차등)은 **미구현 백로그**(D-111 §10) — 별도 gradeprice 테이블 설계 필요.

## D-114: jobs·realestate 도메인화 — 사이트 크레이트 확장 패턴 확립 (D-111 우선순위 2)

- **날짜**: 2026-07-17
- **배경**: 두 스타터는 게시판 기반 MVP였다(필터 칩 장식·지원 플로우 없음·지도 없음). 우선순위 2로 도메인화.
- **결정**: **게시판을 콘텐츠 저장소로 유지 + 도메인 확장 테이블/라우트를 SiteHooks로**(코어 무수정 원칙 유지, D-031의 첫 실전 활용). 전면 별도 테이블은 게시판 기능(작성·권한·검색) 중복이라 기각.
  - **코어(최소 추가 2건)**: ①`/api/v1/boards/{slug}/posts`에 `cat`(카테고리 정확 일치) 필터 — 트랙 A는 기존 `?cat=` 재사용 ②`pub use tower_sessions` 재노출 — 파생 사이트 라우트가 `page_context`(세션) 사용 가능(스켈레톤 개선).
  - **jobs**: `job_applications` 테이블(1인 1공고 UNIQUE) + `GET /jobs/{id}`(상세·지원 폼·지원자 수) + `POST /jobs/apply/{id}`(Member 가드, ON CONFLICT로 중복=dup 배너). 상세 템플릿은 **테마 패키지에 동봉**(themes/jobs/templates/jobs_view.html — 사이트=테마 고정이라 SITE_TEMPLATE_DIR 불요). 필터 칩: 트랙 A(테마 board.html, `cat` ctx로 활성 표시) + 트랙 B(?cat= 링크) 모두 동작.
  - **realestate**: `re_geo` 좌표 테이블 + 시드 6건(서울 실좌표) + `GET /re/geo.json`(공개 매물 핀: id/title/deal/price/lat/lng) + **트랙 B Leaflet+OSM 지도**(가격 divIcon 핀·툴팁·클릭→상세, 서버 fetch→props라 CORS 불요). 거래유형 필터 양 트랙 동작(지도 핀도 필터 연동).
- **검증(라이브)**: jobs — `?cat=디자인` 트랙 A/B 모두 디자이너만·활성 칩, `/jobs/1` 200, **로그인 세션으로 지원→접수 배너→재지원 dup→DB 1행**(메시지 저장). realestate — geo.json 핀 6건, `?cat=매매` 양 트랙 매매만, 지도 컨테이너+핀 데이터 렌더. clippy(-D warnings)·api/reservations 테스트 통과. 트러블: 코어 목록 파라미터가 `category`가 아니라 `cat`(칩 링크 수정), jobs split_once clippy.
- **대안**: 완전 독립 도메인 테이블(공고/매물 본체) — 게시판의 작성/권한/검색/알림 중복 구현이라 기각(파생 실서비스 승격 시 선택지로는 유효). react-leaflet — 의존 줄이려 leaflet 직접 사용. 카카오/네이버 지도 — 키 필요해 OSM 채택(파생에서 교체 지점 명확).

## D-115: 파생 포트폴리오 20벌 E2E — 오케스트레이션 + 유형별 핵심 플로우 (D-067 확장, D-111 우선순위 4)

- **날짜**: 2026-07-17
- **배경**: 코어 E2E(D-067)는 레퍼런스 사이트(:3000) 1벌만 검증한다. 파생 포트폴리오는 서버 20개(백엔드 10 + Next 프런트 10)와 사이트별 DB가 필요해 Playwright webServer 자동 기동으로는 감당이 안 된다. 잔여 백로그 4순위.
- **결정**: **오케스트레이션 스크립트 + 별도 스위트**로 분리한다.
  - **`scripts/portfolio-e2e.sh`** (up/down/test/status): 전용 DB `ondol_<id>_e2e`를 매 up마다 **drop/create** → 멱등 시드가 재생성돼 결정적이면서 **사용자 데모 DB(ondol_<id>)는 불침**. 관리자 비밀번호는 `ADMIN_INITIAL_PASSWORD`(D-027)로 고정 주입(쓰기 플로우 로그인용). 백엔드는 데모와 같은 포트(3001~3010) — 프런트 폴백 base URL 재사용, 점유 시 명시적 실패. 프런트는 `next dev`(빌드 불요, 첫 컴파일은 스펙 타임아웃 60s로 흡수). pid/log는 `e2e/.portfolio/`(gitignore).
  - **`e2e/portfolio.config.ts` + `portfolio/<유형>.spec.ts` ×10**: 유형별 1파일(트랙 A + 트랙 B). 사이트별 DB가 분리라 **파일 간 병렬(workers 4)** — 코어 스위트(공유 DB, workers 1)와 다른 지점.
  - **커버리지(44 테스트)**: 유형별 시드 렌더·상세 진입, `?cat=` 칩 필터(community 말머리/forum 해결됨/jobs 직군/realestate 거래유형), **쓰기 플로우** — jobs 가입→지원→중복 차단(UNIQUE), reserve 숙박 예약→내 예약(기간 표기)→취소(D-113)·정원 신청→취소·좌석맵 진입, studio 게스트 공개 서재 열람(D-108 2단계), realestate `/re/geo.json` 계약 + **Leaflet 가격핀 실렌더**(트랙 B 클라이언트 컴포넌트), 데모 OAuth 클라이언트 **API 계약**(board/reserve/book:read 토큰 발급→조회, D-112), 트랙 B 10앱 공통 **언어 전환 계약**(`/lang/en` → 303+Set-Cookie+`<html lang>`, 공용 `langSwitchTest`).
  - **런 간 멱등 원칙**: 스택을 띄워 둔 채 반복 실행해도 그린이어야 한다(개발 루프). 쓰기 플로우는 신규 가입 사용자로(jobs `freshUserContext` — 산술 캡차 자동 풀이), 잔존 행 대비 단언은 first()/개수 증감으로. 실측: 같은 스택 3연속 + 신선 DB 원샷(test 모드) 전부 44/44.
- **검증**: `scripts/portfolio-e2e.sh test` 원샷 — DB 재생성→20서버 기동→44 passed(18.4s)→trap 정리까지 exit 0. 트러블: 트렌딩 사이드바·시드 좌석 예매로 인한 strict mode 중복(first()/행 필터로 해소), studio 절 링크가 접힌 `<details>` 안(장 펼침 선행).
- **대안**: Playwright webServer 배열로 20개 관리 — cargo/next 혼합·DB 재생성 훅이 없어 스크립트 채택. 프런트 `next build+start` — 왕복 10분+라 dev 모드 채택(E2E 목적상 충분). Lighthouse/a11y 점검은 **미포함 백로그 유지**(디자인 2차와 함께가 효율적).

## D-116: 디자인 심화 2차 — 트랙 A Tailwind CLI 정적 빌드 + 실사진 에셋 (§9-1 해소, D-111 우선순위 5)

- **날짜**: 2026-07-17
- **배경**: 트랙 A 테마는 토큰 오버라이드 수준(테마당 CSS 26~105줄)으로 트랙 B(Tailwind 심화)와 격차가 컸고, 양 트랙 모두 그라디언트 플레이스홀더 아트였다. §9-1(트랙 A 빌드)은 사용자 결정 대기였다.
- **결정** (사용자 선택: "Tailwind CLI 정적 빌드" + "무료 스톡 실사진 커밋"):
  - **① 트랙 A Tailwind 정적 빌드 파이프라인**: `themes/package.json` + 공유 `tailwind.config.js` + `build.mjs`. 테마별 `src/input.css`(:root 토큰 + 기존 커스텀 CSS + @tailwind) → **산출 `assets/style.css`를 커밋** — 서버(D-066)·테마 zip 핫스왑은 정적 CSS만 서빙하므로 **런타임 node 불요**, 테마 수정 시에만 재빌드. **preflight OFF**(코어 /static/style.css 위에 얹히는 로딩 순서라 리셋 금지). 색 유틸리티는 전부 코어 CSS 변수(--c-*) 매핑 — 트랙 B(fronts/ui/preset.cjs)와 동일한 "토큰 → 변수 → 유틸리티" 구조로 두 트랙 대칭.
  - **② 실사진 에셋 22장**: Unsplash(키 불요 napi 검색 → 무료 결과만, Unsplash+ 워터마크 제외) → w900~1400 webp(장당 48~280KB, 총 ~2.9MB) → `themes/<id>/assets/photos/`(D-066 자산 라우트로 서빙, **두 트랙이 단일 사본 공유**). 전 장 육안 검수(주제 불일치 2장 교체·중복 1장 교체). 출처는 `docs/ATTRIBUTION.md`(라이선스상 표기 의무 없으나 기록). 승격 시 실서비스 사진 교체 권장(DERIVED-SITES).
  - **③ 사진 배선 = 데이터 우선**: shop은 `shop_products.image`(기존 컬럼) 시드 + 기존 DB 백필(name 기준 멱등), blog·magazine·realestate는 `posts.cover_image`(D-037 기존 컬럼) 백필(title 기준 멱등) — **공개 목록 API에 cover_image 가산 추가**(D-112/D-114 패턴)로 트랙 B도 데이터 구동. reserve(슬롯 이미지 컬럼 없음)·studio(업로드 표지는 book_node_media)는 kind/테마 기반 매핑으로 스키마 무추가.
  - **④ 코어 `img_src` Tera 필터**: 이미지 경로가 '/'·http(s)면 그대로(테마 자산·CDN), 그 외 `/uploads/` — 코어 4개 렌더 지점 일원화. 트랙 B는 클라이언트 `assetUrl()` 동일 규칙.
  - **⑤ 격상 화면**: shop 목록(실사진 히어로+그리드)·reserve 목록(사진 카드+잔여율 바)·studio 서가/표지(사진 표지, 코어 인라인 style 캐스케이드 충돌도 테마 CSS로 이관 정리)·magazine(21:9 커버 아트+카드 사진)·blog(Medium식 우측 썸네일)·realestate(매물 사진 카드) — 트랙 A/B 모두.
- **검증**: 10테마 빌드 통과, cargo clippy -D warnings, 6프런트 빌드 통과, 라이브 렌더·portfolio E2E 44 (아래 진행 기록).
- **대안**: 순수 CSS 심화(빌드 스텝 0) — 권장안이었으나 사용자가 Tailwind 저작성을 선택, 산출물 커밋으로 런타임 영향 0 확보. 자체 SVG 일러스트 — 사용자가 실사진 선택, Unsplash 라이선스로 리스크 낮음. posts.cover_image 대신 템플릿 매핑 — 데이터 우선이 파생 실서비스 전환에 유리해 기각.

## D-117: PG 결제 구현 — 관리자 전환형 게이트웨이 + 토스페이먼츠·포트원 (D-092 실행)

- **날짜**: 2026-07-17
- **배경**: D-092는 "가맹점 키 확보 시 구현"으로 보류돼 있었다. 사용자 지시: **관리자에서 PG를 변경**할 수 있어야 하고, 토스페이먼츠·포트원 외 **추가 확장이 가능**해야 한다.
- **결정**:
  - **포트 (PSA)**: `payments.rs` — `PaymentGateway` 트레이트(id/label/`key_fields`/`ready`/`init`/`order_no_param`/`confirm`, PayFuture 박싱 — Mailer 동형). `registry()`가 전체 구현체를 나열하고, **활성/키는 site_settings**: `pay_enabled` CSV + `pay_<gw>_<field>`(비밀 필드는 `_enc` + D-071 APP_SECRET 암호화). D-092 §5-5의 "키=.env"를 **관리자 관리**로 번복(사용자 요구) — 캡차 Turnstile(D-091)보다 AI 키(D-071) 모델에 정렬.
  - **확장 지점**: 새 PG = 구현체 1개 + registry 등록 + pay.html SDK 분기 1개. 관리자 화면(`/admin/payments`)의 활성 토글·키 입력란은 `key_fields()` 메타데이터로 **자동 생성** — 화면 코드 수정 불요.
  - **어댑터**: ①무통장(현행 무변화) ②**토스페이먼츠** — 결제위젯 v2 결제창 → successUrl → `POST /v1/payments/confirm`(시크릿 Basic, 승인=검증 겸용, 금액은 서버가 주문 총액을 제출) ③**포트원 V2** — 브라우저 SDK → redirectUrl → `GET /payments/{paymentId}`(API Secret, status==PAID) ④**mock**(PAY_MOCK=1 전용, 관리자/기본 비노출) — 통합 테스트가 네트워크 없이 리턴 라우트를 실검증.
  - **흐름**: checkout 수단 라디오(활성 1개면 미노출, **비활성 수단 위조 제출은 무통장 강등 없이 반려** — `domain::payment::resolve_method`) → 주문 생성 + `payment_method` 스냅샷(0010) → `/shop/pay/{id}` 결제창 → `/shop/pay/{gw}/return` → **서버-서버 confirm** → `domain::payment::validate_confirm`(금액 대조·pending 한정, TDD 4케이스) → `shop_payments`(tx_id UNIQUE 멱등) → paid 전환은 **관리자 입금확인과 같은** `ChangeOrderStatusService`(D-036이 이미 추출해 둠 — D-092의 선행 리팩터 불요 확인).
  - **보안 (PAYMENTS.md §5 이행)**: 금액·상태는 PG 서버 응답만 신뢰(리다이렉트 파라미터는 조회 키), 금액 불일치는 paid 금지 + `nt.pay_amount_alert` 관리자 전원 알림 + error 로그, 중복 콜백은 tx_id UNIQUE + WrongState로 무해화, 아웃바운드는 `state.http`(리다이렉트 추종 금지). reqwest에 `json` 피처 추가.
  - **주문 화면**: PG 미결제 pending 주문은 계좌 안내 대신 "결제 계속하기"(/shop/pay/{id}) 노출.
- **검증**: 도메인 단위 4(금액 초과/미달 거부·비pending 거부·비활성 수단 거부) + 통합 2(`tests/payments.rs`: 불일치→pending 유지+관리자 알림 / 정상→paid / 중복 콜백·재승인 멱등(거래 1행) / 비활성 수단 체크아웃 반려·수단 스냅샷·결제 페이지 렌더). clippy -D warnings·i18n 3언어 파리티(pay.* 20키 + nt. 1키) 통과. 실 PG 왕복은 샌드박스 키 입력 후 수동 검증 항목(관리자 → 키 저장 → 체크아웃).
- **대안**: 웹훅 우선 — 리턴+서버 confirm으로도 §5-1이 충족되고 토스 confirm은 승인 자체가 서버 호출이라 리턴 방식 채택(웹훅은 무인 완료 보강용 후속). 포트원 V1(아임포트) — V2가 현행 권장이라 V2. 키를 .env 유지 — 사용자 요구로 기각(단, APP_SECRET 미설정 시 관리자 화면이 경고).

## D-118: reserve 등급별 가격 + 여행형 검색 (D-111 잔여 백로그 종결)

- **날짜**: 2026-07-17
- **배경**: D-113 대안 항목이던 좌석 등급(VIP/R/S) 차등가와, 예약 벤치마크(하나투어형) 기획의 여행형 검색폼(목적지·날짜·인원)이 마지막 기능 백로그였다.
- **결정**:
  - **등급별 가격**: `reservation_grades(slot_id, grade, price)` 테이블(0011) — 등급은 기존 seat_no 접두 규약("VIP-03"→VIP, 트랙 B와 동일 해석) 재사용으로 좌석 스키마 무변경. 도메인 `seat_grade`/`seat_price`(TDD — 미등록 등급·무등급 좌석·등급가 없는 회차는 기본가 폴백 = 하위호환). **가격은 예매 시점 `bookings.price`로 스냅샷**(0011, D-033 스냅샷 원칙 — 이후 가격 개정과 무관, 과거 행은 0→표시 시 회차가 폴백 COALESCE). 좌석형은 등급가, 정원/숙박은 단가를 스냅샷.
  - **노출**: 트랙 A 좌석맵 — 등급가 범례 + 선택 목록 좌석별 가격 + 합계(JS, 서버 주입 grades 맵). 공개 API seats — 좌석별 `price` + `grades`/`base_price` 가산 확장(D-112 패턴). 트랙 B 좌석맵 — 등급 밴드에 가격 표기.
  - **여행형 검색**: `filter_cards` 순수 필터(application, 단위 3) — 목적지(제목/장소 부분일치·대소문자 무시), 출발일(KST 날짜 이후 시작, **숙박은 상시 노출** — 달력에서 날짜를 고르는 형태라 날짜 필터로 숨기지 않음), 인원(잔여 ≥ 인원, 1명 기본은 매진도 표시 유지). 트랙 A `/reserve?q&date&guests` + 코어·테마 목록 검색바, 공개 API `?q&date&guests` 동일 파라미터, 트랙 B 홈 GET 폼(JS 불필요) — **세 표면이 filter_cards 하나를 공유**.
  - **시드**: 여름밤 오케스트라에 VIP 18만/R 12.9만/S 8.9만 (멱등 — 기존 DB 백필 포함).
- **검증**: 도메인 단위 5 + filter 단위 3 + 통합 `grade_prices_snapshot_and_api_exposure`(A-01 등급가 2000·B-01 기본가 1000 스냅샷, 페이지 렌더) 그린. 라이브: 등급가 시드·seats API grades/price·트랙 A q=제주(콘서트 제외)·guests=15(스테이 제외)·트랙 B 검색폼+등급가 렌더. portfolio E2E 44/44·전체 워크스페이스 0 실패·clippy -D warnings·i18n 파리티(rsv 6키).
- **대안**: 좌석 테이블에 가격 컬럼 — 등급 규약이 이미 있어 회차×등급 테이블이 관리 단순(좌석 800석이어도 행 3개). 날짜 필터에서 숙박 제외 — 숙박 UX(달력 선택)와 상충해 상시 노출 채택.

## D-119: Lighthouse/a11y 점검 — 20벌 접근성 100 + SEO·모범사례 결함 수선

- **날짜**: 2026-07-18
- **배경**: 파생 포트폴리오 20벌의 실측 품질을 마지막으로 점검. `scripts/portfolio-e2e.sh`에 프로덕션 서빙 모드(`up start`)를 추가해 `next start` 빌드를 대상으로 Lighthouse(perf/a11y/best-practices/seo)를 일괄 측정.
- **초기 결함(공통)**: 색 대비 미달 17페이지(muted 회색·테마 액센트가 흰 배경/흰 글씨에서 4.5 미만), 콘솔 404 20페이지(favicon 부재), studio 리더 `noindex`(발행작은 공개 콘텐츠인데 크롤 차단)·canonical 홈 지목, reserve 로그인 링크 무명(aria).
- **결정·수선**:
  - **대비(a11y)**: 코어 `--c-muted` #93939f→#6c6c76, `.cat` 칩 텍스트 딥코랄, 채운 배지·칩(realestate `.re-deal`/`.chip.on`·지도 가격핀)은 `primary-dark`로. 테마 프라이머리 중 텍스트로 쓰여 미달인 색(reserve/studio/magazine/forum/blog/realestate)을 4.5+ 로 하향 — **theme.toml + src/input.css 동시 수정**(트랙 A CSS·트랙 B `/api/site` 토큰이 같은 값을 쓰므로 두 트랙 동시 개선). 트랙 B 앱별 `--muted`·`--hot`, 공유 `fronts/ui/preset.cjs` hot 폴백도 하향. **결과: 20벌 전부 접근성 100**.
  - **콘솔 404**: 코어 `base.html`에 인라인 SVG 파비콘(`/static/favicon.svg` — 온돌 아크), 트랙 B는 앱별 `app/icon.svg`(Next 자동 `<link>`). best-practices 96→100.
  - **SEO**: studio 리더(books index/cover/section)의 `noindex` 제거(D-108 2단계로 이미 공개·sitemap 등재분과 일치) + books/reserve 목록에 정리 canonical(`og_url`) 주입. studio SEO 58→100, reserve 92→100.
  - **성능**: shop 히어로 배경 이미지 LCP preload(`{% block head %}`). realestate 지도 이미지 responsive size 경고는 Leaflet divIcon 특성상 잔존(무해).
- **검증**: 20벌 재측정 — a11y 100(전부)·best-practices 100(realestate 96, 지도 경고)·SEO 100(전부)·perf 최저 83/평균 93(서버 렌더 목록은 이미지 다수라 83~92, 헤드리스는 대부분 100). portfolio E2E 44/44·전체 워크스페이스 테스트 0 실패·clippy -D warnings. 잔여(성능 미세·지도 responsive)는 데모 목적상 수용, 승격 시 이미지 최적화 항목으로 문서화.
- **대안**: 대비를 테마별 개별 조정 대신 코어 토큰만 — 테마 고유 아이덴티티(레드/앰버/블루)를 유지해야 해 테마별 하향 채택. perf를 위해 이미지 CDN/next/image — 데모 단일 서버 전제(D-024)라 과설계, preload로 최대 효과 지점만 처리.

## D-120: 헤드리스(트랙 B) 미완 페이지 보강 — 상세 댓글 렌더 + 고아 게시판 도달

- **날짜**: 2026-07-21
- **배경**: 사용자 요청 — 파생 포트폴리오 20벌을 다시 점검해 "미흡한/더 만들어야 하는 페이지"를 찾아 구현. 트랙 A(서버 렌더)는 코어 템플릿을 그대로 써서 댓글·검색·다중 게시판이 이미 완전하지만, **트랙 B(헤드리스 Next.js 프런트)가 얇았다**. 실측으로 두 가지 구멍 확인:
  1. **상세 페이지가 댓글을 버림** — 코어 `GET /api/v1/posts/{id}`가 응답에 `comments`를 포함(public.rs)하고 프런트 타입(`PostDetail.comments`)에도 있는데, 상세 페이지가 `.data`만 destructure하고 `comments`를 렌더하지 않았다. 커뮤니티·포럼(토론형)에서 특히 치명적(포럼의 댓글 = 답변).
  2. **시드된 두 번째 게시판이 도달 불가** — community(`gd`/`talk`)·forum(`ask`/`dev`)가 게시판 2개를 멱등 시드하는데, 홈이 첫 게시판만 렌더하고 나머지로 가는 링크가 없어 `talk`/`dev`가 사실상 죽어 있었다(홈의 탭은 비기능 장식).
- **결정** (코어 무수정 — 전부 파생 영역 `fronts/`·`sites/`):
  1. **댓글 렌더**: community·forum·blog·magazine 4벌 상세에 댓글 섹션 추가 — `getPost`가 이미 받아오는 `comments`(작성자·날짜·본문)를 개수 헤더 + 빈 상태와 함께 표시. 포럼은 "답변(answers)"으로 라벨(Q&A 의미). i18n 키를 각 앱 사전 3언어(ko/en/ja)에 추가(앱별 함수형/객체형 스타일 준수).
  2. **게시판 스위처 + `/board/[slug]`**: community·forum에 공용 `BoardTabs`(현재 게시판 강조, gd/ask=홈`/`·나머지=`/board/{slug}`) + 동적 라우트 `app/board/[slug]/page.tsx`(허용 slug 화이트리스트, 벗어나면 `notFound()`). 포럼은 스레드 카드 마크업을 `ThreadList` 컴포넌트로 추출해 홈·게시판이 공유(중복 제거). 게시판 라벨은 UI 크롬이라 i18n로 번역(시드 데이터 값은 불변 — D-093 파생 정책).
  3. **데모 댓글 시드**: community·forum·blog 백엔드가 첫 시드에서만(기존 posts 시드와 동일 가드) 첫 글에 admin 작성 댓글 2건을 멱등 삽입 — 헤드리스 댓글 섹션이 빈 화면이 아니라 실데이터를 보이게. 코어 `comments` 테이블에 raw SQL INSERT(기존 api_clients 시드와 동형).
- **이유**: 데이터·API·타입은 이미 있었고 렌더 지점만 비어 있었다(가장 값싼 완성). 트랙 A와 대칭을 맞추면 "같은 백엔드 두 얼굴"(D-111)의 헤드리스 쪽이 서버 렌더와 기능 격차 없이 나란히 선다. 시드 콘텐츠(글·게시판명)는 데이터로 두고 UI 라벨만 번역해 D-093 파생 정책 유지.
- **대안**: 통합검색 페이지(`/api/v1/search`) 추가 — 스코프 `search:read`가 데모 OAuth 클라이언트에 없어 시드 자격 확장이 필요해 이번 범위에서 보류(후속). 홈의 기존 필터 탭(개념글/전체/공지)을 게시판 탭으로 전용 — 의미(필터 vs 게시판)가 달라 별도 스위처 신설. 댓글 작성(쓰기) — 헤드리스는 공개 읽기 전용(D-112)이라 표시만, 작성은 트랙 A 서버 플로우.
- **검증**: `cargo clippy -p community -p forum -p blog --all-targets -D warnings` 통과, 4 프런트(`community/forum/blog/magazine`) `pnpm build` 전부 ✓ Compiled + 정적 생성(Next 빌드가 타입 체크 겸함 — 댓글 렌더·새 라우트·i18n 키 정합 컴파일 검증). community/forum 라우트에 `/board/[slug]` 편입. 신규 파일: `fronts/{community,forum}/app/BoardTabs.tsx`·`app/board/[slug]/page.tsx`, `fronts/forum/app/ThreadList.tsx`. (라이브 3언어·시드 댓글 표시 확인은 `scripts/portfolio-e2e.sh` 스택 기동 시 회귀 — E2E 스펙 확장은 후속.)
- **잔여(후속)**: 헤드리스 통합검색 페이지(스코프 시드 확장 필요), blog/magazine 외 나머지 유형의 댓글 시드 다양화(현재 admin 단일 작성자), portfolio E2E에 댓글·게시판 스위처 단언 추가.

## D-121: 헤드리스(트랙 B) 2차 보강 — 상품 후기 + 죽은 액션의 서버 flow 핸드오프

- **날짜**: 2026-07-21
- **배경**: D-120 직후 사용자가 "전부 찾았냐(아닌 것 같다)"고 재점검 요청. 10벌 프런트를 전수 재검토해(홈·상세·레이아웃) 남은 구멍을 확인:
  1. **shop 상세에 후기(별점)가 전무** — 코어에 `shop_reviews`(D-033)가 있고 웹 `/shop/item/{id}`은 별점·후기 목록을 보여주는데, 헤드리스 `GET /api/v1/shop/products/{id}`가 **후기를 응답에 아예 담지 않아** 트랙 B 상세엔 후기 섹션 자체가 없었다(댓글과 같은 "데이터조차 없는" 갭).
  2. **죽은 액션 버튼** — shop "장바구니 담기", jobs "지원하기"가 **비기능 `<span>`**이었다. 두 기능은 서버(트랙 A)에 실제 flow가 있다(shop `/shop/item/{id}` 장바구니, jobs `/jobs/{id}` 지원 — D-114·E2E까지 존재)인데 트랙 B가 도달하지 못했다. reserve는 이미 `bookingUrl()`로 서버 예매 flow에 핸드오프하는 패턴이 있었다.
  3. (재확인·갭 아님) wiki 트랙 B는 `layout.tsx`에 문서 사이드바 네비가 있어 탐색 가능. reserve/studio는 3형태·리더까지 완결. realestate는 목록 지도+필터+상세 완비(상세 미니맵은 enhancement로 유보).
- **결정** (읽기=코어 API 확장, 쓰기=서버 flow 핸드오프 — 트랙 B 읽기 전용 원칙 D-112 유지):
  1. **상품 후기 API**(코어 확장, 스켈레톤이라 정당 — D-112 동형): `product` 핸들러가 `rating`(평균)·`review_count`·`reviews`(작성자·별점·본문·일시, 웹과 동일 쿼리)를 추가 반환(추가 전용 — 기존 `data` 소비자 무영향). `fronts/lib` `ProductDetail` 타입 확장, shop 상세에 ★평균+후기 목록(빈 상태 포함) 렌더. i18n 3언어.
  2. **후기 시드**: `sites/shop`가 후기 0건일 때만 데모 구매자 3명(멱등 `ON CONFLICT`) + 상품별 후기 4건(램프 2·에코백 1·머그 1)을 `INSERT ... SELECT ... ON CONFLICT (product_id,user_id)`로 멱등 시드 — 실서비스의 "구매 확정 회원만" 게이트는 데모 시드에서 SQL 직접 삽입으로 우회(포트폴리오 전용). 램프는 서로 다른 구매자 2명이라 평균 별점이 의미 있게 표시.
  3. **핸드오프**: jobs·shop `lib/api.ts`에 `siteUrl()`(=백엔드 base, reserve `bookingUrl` 패턴) 추가. jobs 상세 "지원하기" → `${siteUrl()}/jobs/{id}`, shop 상세 "장바구니 담기" → `${siteUrl()}/shop/item/{id}`. 위시(♡)·스크랩 등 서버 타깃이 없는 보조 액션은 표시로 유지.
- **이유**: 후기는 커머스의 시그니처 요소라 "데모 껍데기가 아닌 프로덕션 수준"(D-111 §6) 기준에 필수. 서버 flow가 이미 있는 액션을 죽은 채 두는 건 명백한 미완이고, 핸드오프는 "같은 백엔드 두 얼굴"(D-111) 설계에 정확히 부합한다. 코어 변경은 읽기 전용 추가라 파생 사이트 무영향.
- **대안**: 헤드리스에서 후기 작성까지 — 트랙 B 읽기 전용(D-112) 원칙 위반이라 표시만. 상품 옵션(사이즈/색상) 노출 — API가 옵션 주문 미지원(`options_unsupported`)이고 표시 가치 대비 범위 커 유보(백로그). realestate 상세 미니맵 — 목록 지도로 충분, enhancement로 유보.
- **검증**: `cargo clippy -p ondol-core -p shop --all-targets -D warnings` 통과, shop·jobs 프런트 `pnpm build` ✓ Compiled + 정적 생성(Next 타입 체크 겸함 — 후기 렌더·핸드오프·i18n 정합). shop API 응답 변경은 추가 전용이라 기존 통합 테스트(목록 스코프 검증) 무영향. **잔여**: 후기 API 통합 테스트(`tests/api.rs`) + openapi.json 후기 필드 반영은 후속(로컬 DB 필요), 나머지 유형 상세 액션 핸드오프 점검.

## D-122: 프로덕션 하드닝 1차 — 보안 헤더·healthcheck·로그 회전·백업·CVE 스캔

- **날짜**: 2026-07-21
- **배경**: "운영 가능(프로덕션) 수준" 전수 점검(OPERATIONS.md 「프로덕션 준비 갭」)에서 나온 미비점을 우선순위대로 처리. 이미 갖춘 것(CI clippy/test/커버리지·GHCR 자동배포·graceful shutdown·/health·CSRF/WAF·백업 절차 문서)과 대비되는 실제 갭을 코드/설정 근거로 확정 후 착수.
- **결정·구현** (우선순위 1·2 + 3의 저비용분):
  - **보안 응답 헤더**: 최외곽 미들웨어 `security::security_headers`(`security/headers.rs`) — 모든 응답(WAF 차단·정적·에러 포함)에 `X-Content-Type-Options: nosniff`·`X-Frame-Options: SAMEORIGIN`·`Referrer-Policy: strict-origin-when-cross-origin` 항상, `HSTS`는 `SESSION_SECURE=1`일 때, `Content-Security-Policy`는 `SECURITY_CSP`(신규 config/env) 설정 시 그 값으로. **CSP 기본 미강제** — 결제 페이지가 외부 PG SDK(토스/포트원, D-117)를 로드하는 등 사이트별 허용 출처가 달라 강제 시 깨짐(운영자가 지정, DEPLOY.md·.env.example에 시작점 예시).
  - **컨테이너 운영**: compose.prod app에 `/health`(curl) healthcheck + `mem_limit`(APP_MEM_LIMIT) + 도커 json 로그 회전(`max-size=10m`/`max-file=5`, postgres도). 런타임 이미지(slim)에 curl 미포함이라 Dockerfile에 `curl` 추가.
  - **백업 자동화**: `scripts/backup.sh`(컨테이너 `pg_dump` gzip + uploads tar + `KEEP_DAYS` 보존, DATABASE_URL 폴백) + OPERATIONS.md에 cron 등록 안내. (오프사이트 사본은 운영자 몫으로 명시.)
  - **의존성 CVE 스캔**: CI에 `audit` 잡(`rustsec/audit-check`, RUSTSEC) 추가 — 공급망 게이트.
  - **APP_SECRET 경고**: 기동 시 미설정이면 `tracing::warn`(HTTPS 환경이면 강한 경고). **기동을 막지는 않음** — AI/PG 키 암호화를 안 쓰는 배포 호환 유지.
- **정정(오판정)**: 점검 초안의 "로그인 계정 잠금 없음"은 오류 — `LoginThrottle`이 `ip|username` 키로 실패 누적 잠금을 이미 수행(`user.rs`·`social.rs`). "LOG_DIR 파일 로그 무한 증가"도 오류 — `LOG_KEEP`(기본 14) 회전 있음. 두 문서 항목을 사실로 수정.
- **이유**: 우선순위 1(로그 회전·healthcheck·백업)은 장기 무인 운영의 최소 안전선(디스크·자가회복·데이터 보존), 2(보안 헤더·audit)는 저비용 고효과. CSP·APP_SECRET을 강제가 아닌 설정/경고로 둔 것은 뼈대 이식성(D-026)과 기존 배포 호환 때문.
- **대안**: nginx `add_header`로만 보안 헤더 — 정적은 nginx가 직접 서빙하지만 동적 응답은 앱이 확실히 부착하도록 앱 미들웨어 채택(nginx 이중화는 DEPLOY.md에 권장으로). APP_SECRET 미설정 시 기동 실패 — 기존 배포(키 미사용)를 깨서 경고로. `cargo deny`(라이선스/중복까지) — 우선 `audit`(CVE)만, deny는 후속.
- **검증**: `cargo clippy -p ondol-core --all-targets -D warnings` 통과(미들웨어·config 신규 필드·run 경고 컴파일), `docker compose -f docker-compose.prod.yml config` 유효, `bash -n scripts/backup.sh` 통과. Config 리터럴 2곳(`security/mod.rs`·`tests/common`)에 `security_csp` 반영. **라이프사이클 동기화(D-039)**: 미들웨어 계층 추가 → ARCHITECTURE.md 요청 흐름·LIFECYCLE.html(최외곽 레이어 + 최종 갱신일) 갱신.
- **남은 것 (우선순위 3, 문서 백로그)**: `/metrics`(Prometheus) + 에러 알림(Sentry류), 파생 포트폴리오 20벌 프로덕션 배포 경로(Dockerfile/prod compose), (선택) `cargo deny`.

## D-123: 관측성 — Prometheus `/metrics` 엔드포인트 (프로덕션 하드닝 2차)

- **날짜**: 2026-07-21
- **배경**: D-122 후속(우선순위 3). 지금까지 관측은 tracing 로그 + SLOW 경고(D-074)뿐이라 "숫자로 된 현황판"(요청량·지연·에러율)이 없었다. 사용자 결정: **메트릭은 진행**, 파생 20벌 프로덕션 배포(Dockerfile/compose)는 **미진행**(실운영 대상 아님 — 이미 승격 시 배포 가능한 수준, DERIVED-SITES.md).
- **결정·구현**:
  - **프로세스 전역 recorder**: `metrics` + `metrics-exporter-prometheus`(default-features off = 내장 HTTP 리스너 제외, recorder+render만). `observability::init()`가 기동 시 1회 설치(`OnceLock`, best-effort — 실패는 경고 후 무시). AppState 무변경(전역 핸들).
  - **기록**: 기존 `request_timing` 미들웨어가 요청마다 `http_requests_total{method,path,status}`(카운터) + `http_request_duration_seconds{method,path}`(히스토그램) 기록. **라벨 카디널리티**는 `observability::normalize_path`로 제한 — 숫자/긴 16진 세그먼트를 `:id`로(`/post/123`→`/post/:id`). 매치된 라우트 템플릿 대신 정규화를 쓴 이유: 계측이 최외곽 계열이라 `MatchedPath`가 아직 없음.
  - **노출**: `GET /metrics` — **`METRICS_ENABLED=1`일 때만**(기본 404, 안전 기본값). 내부 지표라 켜면 프록시에서 모니터링 호스트만 접근 제한 권장(admin_ips 정신). Prometheus/Grafana·에러 알림은 운영자가 띄우는 외부 도구(문서 안내).
  - **가드 면제**: `/metrics`를 `/health`와 동일하게 WAF `is_exempt`·ip_guard·visitor_track·detect_lang에서 제외(스크레이프를 방문/차단/언어감지 대상에서 뺌).
- **이유**: 큐/워커/재시도처럼 이미 있는 계측 지점(request_timing)에 recorder 하나 얹는 최소 변화. 옵트인 + 정규화로 "기본 안전·저카디널리티"를 확보. 새 의존성 2개는 하드닝 가치 대비 수용.
- **대안**: 내장 HTTP 리스너로 별도 포트 노출 — axum 라우트 재사용이 배포/방화벽 단순, default-features off로 hyper 중복 회피. MatchedPath 라벨 — 최외곽 계층에서 미가용이라 정규화. 항상 노출 — 내부 지표 유출 방지 위해 옵트인.
- **2번(파생 프로덕션 배포)은 의식적 미진행**: 파생 20벌은 포트폴리오(데모)이며 실운영 대상이 아님. 프로덕션 승격 절차(저장소 분리·Dockerfile·데모 자격 교체)는 [DERIVED-SITES.md](DERIVED-SITES.md)에 문서화돼 "필요 시 운영 가능"한 상태 — 지금 배포 자산을 만들 필요 없음(백로그에서 제외).
- **검증**: `cargo clippy -p ondol-core --all-targets -D warnings` + `cargo build --workspace` 통과. 단위 `observability::normalize_path`(숫자/16진/slug/루트). Config 리터럴 2곳에 `metrics_enabled` 반영. (라이브 스크레이프 확인은 `METRICS_ENABLED=1` 기동 후 `GET /metrics` — 미들웨어 계층 추가는 없어 LIFECYCLE 미변경, ARCHITECTURE에 엔드포인트만 명기.)

## D-124: 설치 마법사 — 최초 기동 브라우저 초기 설정 (/setup)

- **날짜**: 2026-07-21
- **배경**: Discuz/워드프레스 대비 첫인상 격차 분석에서 "관리자 UI 성숙도" 개선 항목으로 채택.
  기존 D-027 흐름(콘솔에 랜덤 비밀번호 출력 → 로그인 → /profile에서 변경 → /admin/settings에서 사이트명)은
  안전하지만 단계가 흩어져 있어, 처음 설치하는 운영자의 온보딩 경험이 나빴다.
- **결정·구현**:
  - **발동 조건**: 시드가 admin 비밀번호를 **랜덤 생성한 최초 기동만** `site_settings.setup_pending='1'`.
    `ADMIN_INITIAL_PASSWORD` 명시(CI/E2E/포트폴리오 스크립트/의도적 구성) 시 미발동 — 기존 자동화 무영향.
    기존 설치(키 없음)는 기본값 '0'으로 채워져 업그레이드 시에도 마법사가 뜨지 않는다.
  - **가드**: `setup_guard` 미들웨어(csrf 안쪽) — 대기 중이면 전 요청을 `/setup`으로 303.
    플래그는 `AppState.setup_pending`(Arc\<AtomicBool\>) 인메모리 원자 — `build_app`이 기동 시 1회 DB에서
    로드하고 완료 시 store(false). **요청 경로 DB 재조회 없음**(평상시 0비용).
    면제: `/setup·/static·/uploads·/lang/·/health·/metrics`.
  - **인증**: 제출에 **콘솔 출력 초기 비밀번호** 필요(bcrypt 검증) — 공개 서버에서 제3자가 마법사를
    선점하는 워드프레스식 탈취 창을 막는다(D-027 정신 유지).
  - **폼**: 초기 비밀번호 + 사이트명(필수) + 사이트 소개(선택) + 새 비밀번호/확인.
    검증은 순수 도메인 `domain/setup.rs`(TDD 7케이스): 사이트명 비어있음 / 6자 미만(가입 규칙과 동일) /
    확인 불일치 / **초기 비밀번호 재사용 금지**. 완료 시 admin 비밀번호 교체 + site_name/site_description
    저장 + 플래그 영구 해제 + `complete_login`으로 자동 로그인 → `/admin`.
  - i18n 3개 카탈로그에 `setup.*` 키 추가(오류 2종은 기존 `auth.err.*` 재사용).
- **이유**: site_settings + 미들웨어 한 층으로 끝나는 최소 변화로 Discuz/워드프레스 수준의 설치 경험을
  제공. "랜덤 생성일 때만" 게이트 덕에 테스트 하네스·E2E·파생 20벌 오케스트레이션이 전혀 깨지지 않는다.
- **대안**: 별도 설정 토큰 발급(콘솔 출력) — 이미 출력 중인 초기 비밀번호 재사용이 더 단순해 기각.
  인증 없는 마법사(워드프레스식) — 공개 바인딩 시 선점 탈취 위험으로 기각. 매 요청 DB로 플래그 조회 —
  1회성 상태에 상시 비용이라 기각(인메모리 원자 + 기동 시 1회 로드).
- **검증**: 도메인 단위 7 + 통합 `tests/setup.rs`(가드 리다이렉트/면제, 초기 비밀번호 오류 재렌더,
  도메인 위반 재렌더, 완료 후 플래그·설정·해시 교체·자동 로그인·가드 해제·재방문 홈 유도) 통과.
  `cargo clippy -p ondol-core --all-targets -D warnings` + i18n 파리티/한국어 게이트 + auth 슬라이스 회귀 통과.
  하네스는 부트스트랩에서 `setup_pending='0'`으로 꺼 기존 슬라이스 무영향.
  **라이프사이클 동기화(D-039)**: 미들웨어 계층 추가 → ARCHITECTURE.md 요청 흐름·LIFECYCLE.html 갱신.

## D-125: 헤드리스(트랙 B) 3차 보강 — 동적 SEO 메타·페이지네이션·공용 바운더리

- **날짜**: 2026-07-22
- **배경**: DERIVED-CATALOG §11-A의 구조적 갭 중 "10벌 전체에 일괄 효과"인 3종을 일괄 처리
  (우선순위 제안 1). 상세가 전부 루트 layout의 정적 title을 공유했고, 목록 API의
  `page.total/per_page`를 어느 프런트도 소비하지 않아 첫 20건만 노출됐으며,
  404/loading/error 바운더리가 한 곳도 없었다.
- **결정·구현**:
  - **동적 SEO 메타**: 상세 11페이지(post×5·product·wiki doc·listing·event·book·book node)에
    `generateMetadata` — 제목 + `excerpt()`(front-lib 신설, HTML 제거·160자) 발췌 + OG.
    루트 layout은 `title: { default, template: "%s · <유형>" }`으로 전환(10벌).
    fetch가 ISR 캐시로 중복 제거되므로 본문 렌더와 이중 호출 비용 없음. 실패 시 `{}` 폴백.
  - **페이지네이션**: `@ondol/front-ui`에 `Pager` 신설 — 링크만 쓰는 서버 컴포넌트 안전
    페이저(번호 창 ±2 + prev/next, 한 페이지면 미렌더, 문구 없이 i18n 무의존). front-lib
    `getPosts/getProducts/getWikiPages`에 `page` 파라미터 관통. 소비: community(홈+board)·
    forum(홈+board)·blog·magazine(커버는 1페이지만)·jobs(cat 보존)·shop·realestate(cat 보존,
    지도 핀은 전체 유지) = 7벌 9페이지. wiki(total 미제공·홈이 문서 뷰)·reserve·studio(API 무페이지)는 비대상.
  - **공용 바운더리**: `@ondol/front-ui`에 `NotFoundState/ErrorState/LoadingState`(3언어 내장 —
    바운더리는 앱 사전 컨텍스트 밖에서도 뜸) 신설, 10벌 전부에 `not-found.tsx`(쿠키 lang)·
    `error.tsx`("use client", document.cookie로 lang)·`loading.tsx` 얇은 래퍼 생성.
    페이지 수준 try/catch(백엔드 포트 안내)는 정보성이 있어 유지 — 바운더리는 마지막 안전망.
- **이유**: 코어 무수정(프런트만), 공유 패키지 2곳에 로직을 모아 10벌은 얇은 배선만.
  검색결과·SNS 공유 식별(§11-A 최대 갭)과 "만들다 만" 인상(20건 고정·기본 404)을 일괄 해소.
- **대안**: 페이저를 앱별 구현 — 공유 컴포넌트로 중복 제거. `Pager`에 문구(이전/다음) —
  기호만 써서 10벌 사전 추가 회피. wiki 목록 페이저 — total 미제공 + 홈이 문서 뷰라 보류.
- **검증**: 10벌 전부 `next build` 통과(타입체크 포함). community 스모크(전용 DB에 글 34건):
  홈 페이저 렌더·`?page=2` 소비(10건+시드 4건, aria-current·rel=prev), 상세
  `<title>글제목 · Community</title>`+description(HTML 제거 발췌)+og:title, `/no-such-page` →
  스타일된 404(HTTP 404). 미처리 잔여: 통합검색 페이지(§11-A, `search:read` 스코프 시드 선행).

## D-126: 헤드리스(트랙 B) 통합검색 페이지 — search:read 스코프 + /search (§11-A 종결)

- **날짜**: 2026-07-22
- **배경**: DERIVED-CATALOG §11-A의 마지막 남은 갭. 코어 `/api/v1/search`(D-042/D-057)는
  있었으나 (1) 데모 OAuth 클라이언트에 `search:read` 스코프가 없었고 (2) 프런트에 검색
  페이지가 없었다(community 헤더의 검색창·wiki의 ⌘K 배지는 **비동작 장식**이었다).
- **결정·구현**:
  - **대상 5벌** — `/api/v1/search`가 다루는 **게시글+위키** 콘텐츠형: community·forum·blog·
    magazine(게시글)·wiki(위키). shop(상품검색은 `getProducts?q=` 별도)·reserve·studio·
    jobs·realestate는 비대상(제네릭 글검색 UI 부적합 / 텍스트검색 없음).
  - **스코프**: 5개 사이트 시드의 `api_clients.scopes`에 `search:read` 추가
    (community/forum/blog/magazine=`board:read search:read`, wiki=`wiki:read search:read`).
    **멱등 갱신**: 기존 데모 DB(이미 시드됨)도 반영되도록 `seed_headless_client`의
    "존재 시 early-return"을 "존재 시 scopes UPDATE 후 return"으로 교체.
  - **공유 UI** (`@ondol/front-ui`): `SearchForm`(GET /search, compact=헤더용) +
    `SearchResults`(게시글/위키 섹션, `wikiHref` 제공 시에만 위키 노출 — 게시글 프런트는
    게시글만, wiki는 위키만) + `searchLabel`. 문구 3언어 내장(바운더리 D-125와 동일 정책).
  - **클라이언트** (`@ondol/front-lib`): `OndolClient.search(q)` + `SearchResult` 타입.
    빈 질의는 네트워크 없이 빈 결과. 5개 앱 어댑터에 `scope`(+`search:read`)·`getSearch` 배선.
  - **페이지**: 5벌 `/search`(`?q=` 서버 렌더, `robots:{index:false}`). 헤더 검색 진입점:
    community 비동작 폼 교체·forum/blog/magazine 신규·wiki ⌘K 배지 교체.
- **이유**: 코어 무수정, 공유 패키지 2곳에 집약(D-125 패턴 계승). 비동작 장식을 실제 동작으로
  바꿔 "만들다 만" 인상 해소. §11-A(트랙 B 공통 구조 갭) 완전 종결.
- **대안**: 클라이언트 상세 검색(별도 검색 스코프 없이 목록 API `q=` 활용) — `/api/v1/search`가
  이미 게시글+위키 통합이라 재사용. 전 10벌 검색 — 상품/예매/책은 API·UX가 달라 콘텐츠형 5벌로 한정.
- **검증**: 5벌 `next build` 통과(+/search 라우트), 5개 사이트 크레이트 컴파일 통과.
  community 라이브 스모크: 시드 스코프=`board:read search:read` 확인, OAuth 토큰이 두 스코프
  발급, `/api/v1/search?q=작업`→게시글 히트, 프런트 `/search?q=작업`→히트 링크(/post/1)+제목+
  검색폼, 빈 질의 안내, 결과없음 안내, 헤더 검색폼(action=/search) 확인.

## D-127: 포트폴리오 품질 마감 — shop 후기 테스트·E2E 단언·cargo-deny 게이트

- **날짜**: 2026-07-22
- **배경**: §11-A(트랙 B 공통 구조 갭) 종결 후, 백로그의 저비용 "마감/게이트" 3종을 처리
  ("이미 만든 기능의 미검증 부분"과 "공급망 게이트 확장").
- **결정·구현**:
  - **(1) shop 상품 후기 API 검증**: D-121에서 만든 상품 상세 후기(rating/review_count/reviews[])의
    통합 테스트(`tests/api.rs::product_detail_includes_review_summary`) + openapi
    `/shop/products/{id}` 응답 description에 후기 필드 명기(응답 형태를 description에 적는 search 선례).
    후기 없음(rating null)·2건 평균 3.0·id DESC 정렬·작성자 노출·shop:read 없으면 403 커버.
  - **(2) 포트폴리오 E2E 단언 보강**: D-120/121/125/126 기능을 20벌 E2E가 못박도록 5개 스펙에 추가 —
    community(댓글·스위처·검색·SEO title)·forum(답변·스위처·검색)·shop(후기·장바구니 핸드오프)·
    jobs(지원 핸드오프)·wiki(검색). 페이지네이션은 시드 20건 미만이라 제외(D-125 스모크로 검증).
  - **(3) cargo-deny 게이트**: `deny.toml` + CI `deny` 잡(`cargo-deny-action check licenses bans sources`).
    **역할 분담** — CVE는 기존 `audit` 잡(rustsec)이 담당하므로 cargo-deny는 **라이선스·중복 의존성·
    소스**만 검사(advisories 중복 회피). 라이선스는 배포 가능 permissive만 허용(deny-by-default) —
    현 트리 실측 원자 + MPL-2.0(파일단위 약카피레프트, cssparser 계열 3개). 중복 버전(multiple-versions)·
    wildcards는 `warn`(거대 트리 완전제거 비현실 → 게이트 아닌 신호), 소스는 crates.io 외 `deny`.
- **이유**: 셋 다 코어 무수정에 가깝고 로컬 검증 가능한 마감 작업. MIT 공개(D-078) 저장소라 라이선스
  게이트 실익이 크고, 이미 있는 audit(CVE)와 역할을 나눠 중복을 피한다.
- **대안**: cargo-deny로 advisories까지 검사 — audit 잡과 중복이라 licenses/bans/sources로 한정.
  중복 버전 `deny` — 트랜지티브 파편화(rand/getrandom/uuid 등)로 즉시 실패라 `warn`.
- **검증**: `cargo test -p ondol-core --test api` 12건 통과(후기 테스트 포함).
  `scripts/portfolio-e2e.sh test` 20서버 오케스트레이션 후 5개 사이트 스펙 통과
  (forum 답변 단언은 질문 본문과 겹쳐 strict-mode 위반 → 고유 문구로 조정 후 재통과).
  `cargo deny check licenses bans sources` exit 0(bans/licenses/sources ok, 중복은 warn).

## D-128: jobs·realestate 도메인 심화 1차 — 구조화 테이블 + 고급 필터 (§11-C)

- **날짜**: 2026-07-22
- **배경**: §11-C(D-114 백로그) — jobs·realestate는 게시글(posts)에 회사·지역·경력/가격·면적·지역구를
  **문자열(summary)로 인코딩**했고, 필터는 직무/거래유형(core `cat`)만 가능했다. "전용 도메인 테이블 +
  고급 필터"를 코어 무수정으로 실현한다. 기존 `/re/geo.json`(사이트 JSON 라우트 + E2E 계약) 패턴을 확장.
- **결정·구현**:
  - **구조화 도메인 테이블**(사이트 소유, 멱등): `job_details(post_id, company, location, region, career, salary)`,
    `re_details(post_id, deal, price, area_m2, floor, district)`. 게시글 1:1 보강.
  - **시드 파싱**: 데모 공고/매물의 summary 문자열을 컬럼으로 파싱(제목·post 매칭 멱등, `ON CONFLICT DO UPDATE` —
    구조화 도입 전 기존 DB에도 보강). region 은 지역 문자열에서 파생(판교/서울), career 는 신입가능/경력 정규화,
    area_m2/floor 는 "33㎡"/"12층"에서 수치 파싱.
  - **구조화 검색 엔드포인트**(사이트 라우트, geo.json 패턴): `GET /jobs/search.json?cat&region&career`,
    `GET /re/search.json?deal&area`(area 밴드 small≤40 / medium 40~70 / large>70㎡). 게시글+상세 조인 JSON.
  - **트랙 B 프런트 배선**: jobs 홈에 지역·신입가능 필터 칩, realestate 홈에 면적 밴드 칩(거래유형과 조합,
    현재 필터 보존). 데이터 소스를 구조화 엔드포인트로 전환(카드도 구조화 컬럼 렌더). jobs/realestate 는
    데모가 6건이라 D-125 페이저는 미표출이었으므로 페이저 제거(구조화 검색은 ≤100 반환). i18n 3언어.
- **이유**: 코어 무수정 + 기존 사이트-JSON-라우트+E2E-계약 패턴(realestate geo.json 선례) 재사용. 문자열
  인코딩 → 실제 컬럼으로 옮겨 지역/경력·면적 같은 **새 고급 필터**를 가능케 한다. "1차"인 이유: 전용 지원
  플로우·기업 페이지·가격대 필터 등 전면 도메인화는 실서비스 승격 시점 과제로 남긴다(§11-C 정신).
- **대안**: 코어 헤드리스 목록 API(`/api/v1/boards/{slug}/posts`)에 필터 추가 — 코어 수정이라 배제,
  사이트 소유 엔드포인트로. 면적을 자유 수치 범위 — 데모엔 밴드(소/중/대)가 UX 단순.
- **검증**: `cargo build -p jobs -p realestate` 통과. 라이브 스모크(전용 DB): jobs 전체 6·판교 1·신입가능 1·
  개발+서울 2 / realestate 전체 6·소형 2(23·33㎡)·대형 2·매매+대형 2, 프런트 필터 UI가 목록을 정확히 좁힘.
  트랙 B 빌드(jobs/realestate) 통과. E2E: 구조화 검색 계약 + 필터 UI 좁힘 단언 추가.

## D-129: 트랙 B 유형별 페이지 보강 1차 — realestate 상세 미니맵 (§11-B)

- **날짜**: 2026-07-22
- **배경**: §11-B(유형 정체성 강화, 선택적 폴리시)의 첫 항목. realestate 목록엔 Leaflet 지도(D-114)가
  있으나 **상세 페이지엔 지도가 없었다**. 상세에 단일 매물 위치 미니맵을 더해 부동산 앱의 정체성을 강화.
- **결정·구현**: `ListingMiniMap`(클라이언트 컴포넌트) — 목록의 `ListingsMap`과 같은 Leaflet+OSM 스택
  재사용, 단일 마커 + zoom 15 고정. 상세 서버 컴포넌트가 `/re/geo.json`에서 해당 매물 좌표를 찾아
  props로 전달(좌표 없으면 지도 생략, 본문은 항상 렌더). i18n `location` 키 3언어. E2E: 상세에
  `.leaflet-container` 가시성 단언 추가.
- **이유**: 기존 지도 인프라(Leaflet·re_geo·geo.json) 재사용이라 저비용·고체감. §11-B는 선택적이라
  "1차"로 대표 항목만 — 나머지(shop 카테고리 필터·blog 아카이브·magazine 섹션·community/forum 프로필·
  wiki 최근변경 등)는 시드/도메인 추가가 필요해 유형별로 순차 진행 가능한 백로그로 유지.
- **대안**: 상세에 좌표를 별도 API로 — geo.json 재사용이 단순(이미 전체 핀 반환, id로 필터). 정적 지도
  이미지 — 인터랙티브 Leaflet이 목록과 일관.
- **검증**: `pnpm --filter realestate-front build` 통과, 라이브 스모크(상세에 "매물 위치 지도" 마운트 +
  "위치" 헤딩), portfolio-e2e realestate 스펙 통과.

## D-130: 트랙 B 유형별 페이지 보강 2차 — blog·magazine 카테고리 / wiki 최근변경 (§11-B)

- **날짜**: 2026-07-22
- **배경**: §11-B(선택적 폴리시) 계속 — D-129(realestate 미니맵)에 이어 콘텐츠형 3벌의 정체성 보강.
  코어 API 재사용(신규 시드/도메인 불필요)이라 저비용.
- **결정·구현**:
  - **blog 카테고리 아카이브**: 홈에 카테고리 내비(개발/디자인/회고) + `?cat=` 필터(코어 목록 API `cat`
    재사용). 페이저가 cat 보존. 마스트헤드 부제에 현재 카테고리 표시.
  - **magazine 섹션 페이지**: 홈에 섹션 내비(테크/컬처/인터뷰) + `?cat=`. 섹션 선택 시 커버 스토리 생략하고
    그리드 전체(섹션 뷰), 페이저 cat 보존.
  - **wiki 최근 변경**: `/recent` 페이지 — 문서를 최종수정 최신순(코어 목록 API가 이미 `updated_at DESC`)
    + 수정일 표시. 사이드바에 "최근 변경" 링크.
  - i18n 3언어(all_posts/all_sections/recent). E2E: blog·magazine 섹션 좁힘 + wiki recent 목록/날짜 단언.
- **이유**: 전부 기존 코어 API(`getPosts` cat / `getWikiPages` updated_at 정렬) 재사용 — 시드·스키마
  변경 없이 유형 정체성(아카이브·섹션·최근변경)을 더한다. jobs/realestate에서 확립한 필터 칩 패턴 계승.
- **대안**: 별도 `/category/[cat]` 라우트 — 홈 `?cat=`이 페이저·SEO와 일관되고 단순. wiki 최근변경을 홈에
  통합 — 독립 `/recent`가 사이드바 링크로 발견성이 높음.
- **검증**: blog·magazine·wiki 프런트 빌드 통과, portfolio-e2e 3벌 스펙 통과(섹션 좁힘·recent 목록/날짜).
- **§11-B 잔여**: shop 카테고리 필터(카테고리 시드 선행 필요)·community/forum 회원 프로필(읽기전용
  트랙 B라 사용자 글 API 선행)만 남음 — 각각 인프라 추가가 따르는 독립 작업.

## D-131: 트랙 B 유형별 페이지 보강 3차 — shop 카테고리 필터 (§11-B)

- **날짜**: 2026-07-22
- **배경**: §11-B 계속 — shop은 코어 `shop_categories`/`shop_products.category_id` 스키마는 있으나
  **카테고리를 시드하지 않아** 상품이 전부 미분류였고 필터도 없었다. 카테고리 시드 + 필터를 추가.
- **결정·구현**:
  - **카테고리 시드 + 상품 배정**(shop 사이트, 멱등): 조명/가방/주방/홈데코 4종 + 데모 상품 6개 배정
    (`category_id IS NULL`일 때만 UPDATE — 기존 DB에도 보강). 코어 무수정.
  - **카탈로그 엔드포인트**(사이트 라우트, geo.json 패턴): `GET /shop/catalog.json?category=<id>` →
    `{ categories:[{id,name}], products:[...] }`. 코어 상품 API는 category_id 필터만 지원(이름 미제공)이라
    사이트 엔드포인트가 카테고리 **이름**까지 준다.
  - **트랙 B 프런트**: shop 홈에 카테고리 칩(`?category=<id>`) + 카탈로그 소비. 상품 6건이라 D-125 페이저는
    미표출이었으므로 제거. i18n cat_all 3언어. E2E: 카탈로그 계약(카테고리 4·필터 2) + 필터 UI 좁힘.
- **이유**: jobs/realestate(D-128)에서 확립한 사이트-JSON-엔드포인트 + 필터 칩 패턴을 shop에 적용.
  코어 스키마(category_id)를 실제로 채워 "미분류 상품" 갭을 해소.
- **대안**: 코어 상품 API에 카테고리명 조인 추가 — 코어 수정이라 배제, 사이트 카탈로그로. front-lib
  getProducts에 category 파라미터 추가 — 이름이 없어 칩 렌더 불가라 카탈로그 엔드포인트가 필요.
- **검증**: `cargo build -p shop` 통과, 라이브 스모크(카테고리 4·주방 필터 2건), shop-front 빌드 통과,
  portfolio-e2e shop 스펙 통과.
- **§11-B 잔여**: community/forum 회원 프로필(읽기전용 트랙 B — 사용자별 글 목록 API 선행)만 남음.

## D-132: 트랙 B 회원 프로필 — community·forum 작성자별 글 (§11-B 종결)

- **날짜**: 2026-07-22
- **배경**: §11-B 마지막 항목. 시드 글이 전부 admin 작성이라 프로필이 단일 작성자 데모밖에 안 됐다.
  **작성자 다양화 시드**를 선행해 의미 있는 회원 프로필을 만든다.
- **결정·구현**:
  - **작성자 다양화 시드**: community(디자이너 소연·개발자 민준)·forum(백엔드 지우·데브옵스 하나) 데모
    회원을 멱등 생성하고, 데모 글을 이들에게 배정(전 admin → 작성자 분산). 비관리자·비로그인 계정.
  - **프로필 엔드포인트**(사이트 라우트, geo.json 패턴): `GET /profile.json?nick=<닉네임>` →
    `{ found, nickname, joined_at, post_count, posts:[{id,title,board_slug,category,created_at,likes}] }`.
    닉네임 키(트랙 B는 읽기전용이라 작성자명이 유일한 노출 식별자), 비관리자 회원만.
  - **프로필 페이지 + 작성자 링크**: 트랙 B `/u/[nick]`(아바타·가입일·작성 글 목록, noindex) +
    상세의 작성자명을 `/u/{author}`로 링크. i18n 3언어(profile_*). E2E: 프로필 계약(found·count·없는 회원)
    + 상세→작성자→프로필 이동.
- **이유**: jobs/realestate/shop(D-128/131)에서 확립한 사이트-JSON-엔드포인트 패턴 재사용. 작성자
  다양화가 선행이라 시드부터 손봄(프로필의 실효성 확보). §11-B(유형별 폴리시) 전 항목 종결.
- **대안**: user_id 키 — 트랙 B가 author를 nickname으로만 노출하므로 닉네임 키가 자연스럽다. 코어에
  사용자 글 API 추가 — 코어 무수정 원칙으로 사이트 엔드포인트. 프로필에 댓글/활동 — 데모 범위 밖.
- **검증**: `cargo build -p community -p forum` 통과, 라이브 스모크(소연 2글·민준 1글·목록 API 작성자
  분산 확인, 상세 작성자 링크), 트랙 B 빌드, portfolio-e2e community/forum 스펙 통과.
- **§11-B 종결**: 유형별 페이지 보강(realestate 미니맵 D-129 · blog/magazine/wiki D-130 · shop D-131 ·
  community/forum 프로필 D-132) 전부 완료. §11(트랙 B 인벤토리) 미처리 항목 없음.

## D-133: 공개 회원 프로필 — 파생 기능의 코어 승격 (`/user/{id}`)

- **날짜**: 2026-07-22
- **배경**: 파생사이트(community/forum, D-132)가 만든 "작성자별 공개 글 프로필"을 메인/코어와 대조하니
  코어엔 **본인 설정 `/profile`만 있고 공개 작성자 프로필이 없었다**(작성자명도 평문·비링크). 그누보드
  "회원정보 보기 + 최근 게시물"에 해당하는 일반 기능이라 코어로 승격 — 20벌 전부가 SiteHooks 없이 획득.
- **결정·구현**:
  - **순수 도메인**(TDD, `domain/profile.rs`): `is_public_post(viewer_level, {board_list_level, is_secret,
    is_draft})` — 프로필 글 노출 판정 단일 소스(게시판 목록 노출 규칙 D-019과 동일: 방문자 등급 ≥
    게시판 목록등급, 비밀·임시 제외). 단위 5건.
  - **핸들러** `/user/{id}`(`handlers/user.rs::public_profile`): 대상 회원 + 그의 공개 글(위 규칙을 SQL로
    반영) + 글 수·가입일·등급 라벨(D-046). 없는 회원 404(i18n). 사적 페이지라 noindex(D-042).
  - **템플릿** `profile_public.html`(아바타·닉네임·가입일·작성 글 목록) + CSS(디자인 토큰). i18n 3언어.
  - **작성자 링크**: `board.html`·`post_view.html`의 작성자명을 `/user/{user_id}`로 링크(게스트 글=비링크).
    목록 노출용 `PostRow`/`LIST_SELECT`에 `p.user_id` 추가.
- **이유**: 파생에서 검증된 패턴을 코어로 올려 중복 제거 + 그누보드 패리티. 노출 규칙을 순수 함수로
  단일화(D-103)하고 SQL이 반영, 통합 슬라이스가 end-to-end 검증.
- **대안**: 닉네임 키(`/user/{nick}`) — 닉네임 비유일이라 id 키 채택(파생의 nick 방식은 트랙 B 읽기전용
  한정). 파생 `/profile.json`(D-132)은 트랙 B(헤드리스 JSON)라 유지 — 코어 `/user/{id}`는 서버렌더(트랙 A).
  둘은 상보(추후 파생이 코어 프로필을 링크하도록 정리 여지, 백로그).
- **검증**: 도메인 5 + 통합 2(`tests/extras.rs`: 공개 글 노출·등급제한/비밀/임시 숨김·없는 회원 404) 통과,
  clippy·i18n 게이트·파리티 통과, 코어 유닛 313. 라이브(sites/main): 로그인→글 작성→목록·상세 작성자
  링크→`/user/1` 프로필(글 링크·닉네임 title·noindex)·없는 회원 404 확인.

## D-134: CI 3종 실패 수선 — clippy(사이트)·TL;DR 중복(e2e)·공급망 게이트 통합(audit→deny)

- **날짜**: 2026-07-23
- **배경**: D-133 푸시 후 CI 3잡 실패. 원인은 서로 무관한 3가지였다(2개는 기존 문제).
- **결정·구현**:
  - **(1) Clippy(사이트 크레이트, 내 회귀)**: D-128/D-131에서 추가한 `jobs/realestate/shop`의 `query_as`
    다열 튜플이 `clippy::type-complexity` 위반(로컬은 `-p ondol-core`만 돌려 놓침). 사이트는 `ondol_core::sqlx`
    재노출만 써서 `FromRow` derive가 `sqlx` 크레이트를 못 찾으므로, lint 권고대로 **튜플 타입 별칭**(`type Row = …`)으로 정리.
  - **(2) e2e TL;DR 중복(기존 버그, ~07-15부터)**: 짧은 글은 요약 자동발췌(D-037 `derive_fields`)가 본문
    평문과 동일해져 `post_view.html`의 TL;DR 배지가 본문을 중복 → Playwright strict-mode "2 elements" 위반
    (board-post·read-level·secret-post·multi-admin 4건). **표시 계층 수선**: 뷰 핸들러가
    `show_summary = 요약이 본문 평문과 다를 때만`을 계산해 배지를 조건부 노출. 요약 **저장**(og_desc SEO·목록
    미리보기)은 그대로. 명시적 요약(D-110 P2 geo 테스트)·긴 글 발췌는 여전히 표시.
  - **(3) audit(의존성 권고)**: RustSec DB 갱신으로 5건 노출. ammonia(4.1.2→4.1.4, **우리 HTML 새니타이저**
    mXSS/XSS 실수정)·anyhow·crossbeam-epoch·quinn-proto·spin(yanked) **업데이트로 해소**. rsa(RUSTSEC-2023-0071,
    패치 없음)는 `sqlx-mysql` 경유지만 **postgres-only 빌드라 미컴파일**(`cargo tree -i rsa` 빈 결과) — 오탐.
    **공급망 게이트를 cargo-deny로 통합**(rustsec/audit-check 잡 제거): cargo-deny는 **실제 빌드 그래프** 기준이라
    rsa를 애초에 안 잡는다(Cargo.lock만 스캔하는 audit-check의 한계 해소). deny.toml `[advisories]` — CVE는 deny,
    unmaintained는 워크스페이스 직접 의존만(트랜지티브 정보성 제외), yanked는 warn.
- **이유**: 3원인 각각 최소·정확 수선. 특히 (3)은 단일 도구(cargo-deny)로 CVE+라이선스+중복+소스를 그래프
  기준으로 게이트해 오탐과 잡 중복을 동시에 없앤다(D-127의 역할분담을 통합으로 개정).
- **검증**: `cargo clippy --workspace --all-targets --locked -D warnings` 통과, `cargo deny check advisories
  licenses bans sources` 통과(all ok), `cargo build/test --locked` 통과(posts/geo/permissions/extras 41),
  코어 e2e 4개 실패 스펙 재실행 전부 통과(짧은 글 배지 미노출·명시 요약 표시 확인).

## D-135: coverage 잡 계측 범위를 코어로 한정 + CI 프리플라이트 스크립트 (D-134 후속)

- **날짜**: 2026-07-23
- **배경**: D-134 푸시 후에도 CI `coverage` 잡이 실패. D-134가 손댄 3잡(test/clippy·e2e·deny)과 별개로,
  coverage는 `cargo llvm-cov --workspace`로 코어 + 파생 사이트 크레이트 12벌을 **전부 계측**하다가
  GitHub 러너 디스크(~14GB)를 초과 → `No space left on device`. 로그조차 업로드 못 할 만큼 꽉 차
  잡 로그가 안 남았다(커버리지 수치가 아니라 디스크 고갈). D-114·D-128·D-131로 사이트 크레이트가
  늘면서 계측 아티팩트가 임계치를 넘긴 회귀.
- **결정·구현**:
  - **(1) 계측 범위 한정**: `cargo llvm-cov --workspace` → **`-p ondol-core`**. 래칫의 대상은 테스트
    규율이 있는 코어이고, 사이트 12벌은 자체 단위 테스트가 없어(포트폴리오 E2E가 별도 커버) 계측 시
    수치만 희석하고 디스크만 잡아먹는다. 하한 70%는 유지(코어 단독 실측 73.91%, 로컬 검증).
  - **(2) CI 프리플라이트 스크립트**: `scripts/preflight.sh` 추가 — push 전에 CI 게이트를 로컬에서
    **동일 플래그**(`--workspace`·`--locked`·`-p ondol-core`)로 재현. `--cov`/`--e2e`/`--full` 옵션.
    D-134가 정확히 로컬을 `-p ondol-core`로만 돌려 사이트 clippy를 놓친 사고를 재발 방지한다.
- **이유**: coverage 래칫의 의미(테스트된 코어의 회귀 방지)를 지키면서 디스크 고갈을 구조적으로 제거.
  워크스페이스 전체 계측은 사이트가 늘수록 계속 터질 수밖에 없어 범위 한정이 정답. 프리플라이트는
  "CI 빨간불 전에 로컬에서 잡는다"는 요구를 스크립트로 상설화.
- **검증**: 로컬 `TEST_DATABASE_URL=… cargo llvm-cov -p ondol-core --locked --fail-under-lines 70` → 73.91% 통과(exit 0), 디스크 문제 없음.

## D-136: ML 분류·탐지 — Phase 0 라벨 보존 (조정 이벤트 아카이브 + 신고 처리 라벨)

- **날짜**: 2026-07-24
- **배경**: "이 CMS 데이터를 ML로 학습해 분류·탐지"(스팸·악성글·사전차단·어뷰저·이상주문·자동태깅 6종)를 착수.
  전체 설계는 `docs/ML-CONTENT-CLASSIFICATION.md`(계획서). 실측 결과 **글/댓글은 하드 삭제**
  (`admin/content.rs`·`post/write.rs`·`comment.rs`)라 관리자가 지운 스팸 = **최고 품질 라벨이 매일 증발** 중이었다.
  반면 어뷰저(`users.is_blocked/is_dormant/deleted_at`)·이상주문(`orders.status`)·카테고리 라벨은 이미 보존됨.
  → 즉시 필요한 건 콘텐츠 조정 계열(A·B·C)의 **라벨 보존**뿐.
- **결정·구현 (Phase 0, ML 코드 없음)**:
  - **(1) `moderation_events` 아카이브 테이블**(마이그레이션 `0012`): 삭제 직전 본문 스냅샷 + `action`
    ('admin_delete'|'author_delete'|'report_spam'|'report_dismiss') + actor/board/author 맥락 보존.
    원본이 삭제되므로 `target_id`에 **FK를 걸지 않는다**(보존이 목적).
  - **(2) 3개 삭제 경로에 스냅샷 연결**: 관리자 일괄삭제·게시판관리자 댓글삭제·게스트 본인삭제.
    작성자 본인 삭제는 `author_delete`(스팸 라벨 아님)로 구분 — "삭제=스팸"이 아니라 **누가 지웠나**가 라벨.
  - **(3) `reports.resolution` 컬럼**: 기존 `resolved`(bool, 처리 여부만)를 보강해 'spam'|'dismissed'|'pending'.
    신고 처리 UI를 **"스팸 확정/기각" 2버튼**으로 분리 → 약한 라벨을 강한 라벨로 승격. 스팸 확정 시 대상
    본문을 조정 이벤트로 스냅샷(관리자가 신고 인정 후 글을 안 지울 수도 있어 확정 시점에 라벨 고정).
  - **(4) `moderation.rs` 모듈**: 순수 규칙(`delete_action`·`is_negative_label`·`resolution_value` 등)은
    DB 무의존 단위 테스트(D-035/D-103). 아카이브 쓰기는 best-effort — 실패해도 삭제 흐름 불차단(D-102).
  - **로컬/API 호환(사용자 요구)**: 별도 작업 불필요 — 후속 Phase의 판정/임베딩은 **D-071 프리셋·용도 시스템**
    재사용. `ai_assignments`에 용도만 추가(`embedder`는 이미 존재), 관리자 "AI 모델 관리"에서 로컬(ollama)/API
    프리셋 선택. 새 관리자 UI 불필요.
- **이유**: ML의 병목은 모델이 아니라 라벨. 라벨이 하드 삭제로 증발하는 한 어떤 모델도 학습 못 한다.
  Phase 0은 ML 무의존·저위험이면서 이후 모든 Phase(임베딩 분류기·표형 이상탐지)의 재료를 축적한다.
- **후속**:
  - **Phase 1 완료**: `domain/classify.rs` — `TextClassifier`/`RiskScorer` 트레이트(dyn 호환, AiWriter와 동형)
    + `Disabled`(항상 Uncertain, 뼈대 기본값 D-026) + `RuleBased`(기존 금칙어 위임). 금칙어 매처
    `find_banned_word`를 handlers→domain으로 이전(단일 경로 D-084), handlers는 재수출. 순수 단위 테스트.
    아직 핸들러에 배선하지 않음(자리만 확보) — 배선은 Phase 2.
  - **Phase 2 완료(기록만, 차단 없음)**: 관리자 AI 용도 `classify` 추가(D-071 프리셋 재사용 — 로컬/API
    프리셋 배정, 기본 미배정=OFF). `domain/classify.rs`에 순수 프롬프트(`spam_system_prompt`)+응답 파서
    (`parse_spam_verdict`, "not spam" 오판 방지·애매하면 Uncertain). `moderation::classify_and_record`가
    비배정/오류 시 조용히 skip, 플래그 시에만 `moderation_events(action='llm_spam')` 기록. 글 작성 후
    `tokio::spawn` best-effort(저장 흐름 불차단). LLM은 비동기 I/O라 동기 트레이트에 넣지 않고 서비스 계층에서 호출.
  - **Phase 3 완료(학습 파이프라인 + 로컬 추론)**: 레퍼런스 분류기 = **문자 n-gram 해싱 + 로지스틱 회귀**
    (외부 임베딩/GPU 없이 오프라인·재현). 학습은 Python `scripts/ml/`(numpy/sklearn 없는 순수 파이썬),
    추론은 Rust `domain/classify.rs`(`LinearModel`·`LinearTextClassifier`·`LinearRiskScorer`). **Python↔Rust
    특징이 바이트 단위로 동일**해야 하므로 FNV-1a를 양쪽 동일 구현 + `fnv1a_matches_python_golden` 골든 테스트로 강제.
    모델은 JSON(계수)로 주고받고 Rust는 파일 로드만(학습 안 함). `moderation::classify_and_record`는 로컬 모델
    우선(무료·즉시) → 없으면 Phase 2 LLM 폴백 → 둘 다 없으면 skip. 모델 디렉터리는 `ML_MODEL_DIR`(기본 `models/`,
    미존재 시 OFF). 학습 산출물(`models/`·`scripts/ml/data/`)은 .gitignore(재현 가능, 스크립트만 커밋).
  - **판정 방식 3종 선택제(사용자 결정사항)**: 초기 구현이 해싱 하나로 못박은 것을 바로잡음 —
    정확도·비용·데이터유출 트레이드오프라 **관리자가 고른다**(site_setting `classify_method`, 기본 off,
    캡차 선택제 D-091과 동형). `off | hashing(로컬·무료·오프라인) | embedding(의미벡터·정확도↑, embedder
    프리셋+spam_embed.json) | llm(제로샷·건당과금)`. `classify_and_record`가 설정에 따라 분기, 전제 없으면 skip.
    관리자 ▸ AI 모델 관리에 드롭다운. `LinearModel::score_vector`(임베딩), `train_spam_embed.py`(임베딩 학습) 추가.
  - **표 계열(D 가입위험/E 이상주문)**: 같은 선형모델 메커니즘으로 통일(표준화 mean/std를 모델에 동봉).
    `train_signup.py` + `LinearRiskScorer`. GBDT는 후속 업그레이드로 문서화. 라이브 배선(실 가입/주문 특징 추출)은 후속.
  - **관리자 검토 화면 완료(검토 루프 완성)**: `/admin/moderation` — AI가 플래그한 기록(`ml_spam`/`llm_spam`)
    목록(미검토 우선, 페이지네이션). "스팸 맞음/오탐" 버튼 → `moderation_events.review`('pending'|'confirmed'
    |'rejected', 마이그레이션 0013)에 기록 = **재학습 정답 라벨**. 미검토 AI 플래그는 라벨로 안 씀(순환학습 방지);
    재학습 SQL은 `review IN ('confirmed','rejected')` + 사람 조치만 사용(scripts/ml/README.md). caps::Reports.
  - **댓글 판정 완료**: 댓글 작성도 글과 동일하게 `classify_and_record` best-effort 트리거(스팸 주요 통로).
  - **표 계열 라이브 배선 완료(가입 위험/D)**: 가입 직후 `score_signup_and_record` best-effort 트리거 —
    **가입 시점에 계산 가능한 신원 특징**(이메일 도메인 일회용 여부·숫자비율·길이, 아이디 숫자비율·길이)으로
    `signup_risk.json` 위험 점수. `signup_features`는 Python `gen_dummy.identity_features`와 동일 계산(순수·테스트).
    플래그 시 `moderation_events(target_kind='member', action='ml_risk')` 기록 → 검토 화면에 함께 표시(회원 링크).
    site_setting `risk_scoring`='on' + 모델 있을 때만(기본 off, AI 모델 관리에 통합 on/off 토글).
  - **이상 주문(E) 라이브 배선 완료**: 주문(checkout) 시점 `score_order_and_record` — 주문액·계정나이·품목수·
    이전주문수로 `order_risk.json` 점수(신규계정 고액 무이력 = 사기 신호). 플래그 시 `moderation_events
    (target_kind='order', action='ml_risk')`. 가입·주문 위험은 **하나의 `risk_scoring` 토글**로 통합.
    Python 학습은 공용 `train_tabular.py`(signup/order 공유). 검증: order held-out acc 0.99, Rust 엔드투엔드 확인.
  - **임베딩 실학습·검증 완료(D)**: ollama `nomic-embed-text`(768d)로 `train_spam_embed.py` 학습(held-out 1.00),
    Rust `ai::embed`→`score_vector` 엔드투엔드 확인(스팸 p≈0.95/정상 p≈0.02). 관리자에서 embedder 프리셋 배정 +
    classify_method=embedding으로 동작.
  - **IP 기반 가입 신호(B) 완료**: `users.signup_ip` 컬럼(마이그레이션 0014) — 가입 시 `client_ip` 저장.
    `score_signup_and_record`가 `ip_reuse`(같은 IP 다른 계정 수)를 조회해 특징에 추가(가장 강한 어뷰저 신호).
    signup_risk 모델을 6특징으로 재학습(held-out 1.00). register 핸들러에 ConnectInfo/HeaderMap 추가.
  - **자동 태깅(F) 완료**: `MultiClassTextModel`(one-vs-rest 로지스틱, argmax) — `train_autotag.py`. 글 작성 시
    카테고리 미선택이면 `suggest_tag`로 예측해 채움(게시판 카테고리에 있고 확률 ≥0.5일 때만, 수동 선택은 불침범).
    site_setting `autotag`='on'(기본 off, 토글). 데모 카테고리(질문/후기/공지/잡담)라 실사용 시 사이트 카테고리로 재학습.
  - **미착수**: GBDT, 실데이터 재학습(라벨 축적 후). 상세 `docs/ML-CONTENT-CLASSIFICATION.md`.
- **검증**: `cargo check --workspace`·clippy 클린. 단위 테스트 — `moderation` 4, `classify` 12(FNV-1a 골든 파리티 포함),
  코어 lib 327 전부 통과. **학습 테스트**: 더미 600표본 → held-out 정확도 1.00(spam·signup 각각). **엔드투엔드**:
  학습된 `models/spam.json`을 Rust가 로드해 스팸(변조·영문 포함) p≈1.0 / 정상 p≈0.0 분류 확인. 실 DB 마이그레이션 0012 적용·앱 기동 확인.

## D-137: 모바일 채팅 앱 + 채팅 공개 API (그룹 채팅, 모노레포) — 선행 기획

- **날짜**: 2026-07-25
- **배경**: Ondol API를 백엔드로 쓰는 React Native(Expo) 채팅 앱을 만들기로 결정. 실측 결과 현재 API에는
  채팅 기능이 없다 — 세션 기반 1:1 쪽지(`messages`)만 있고 공개 API 미노출, 채팅용 실시간도 없음(WebSocket
  인프라는 스튜디오 D-070에 존재). 따라서 **백엔드 채팅 API 신설이 앱의 전제**. 전체 기획은 `docs/CHAT-APP-PLAN.md`.
- **결정(사용자 확정)**:
  - **(1) 백엔드 채팅 API를 이 저장소에 구현** — DDD(D-035)·마이그레이션 러너(D-073)·기존 API 규약 준수.
  - **(2) 처음부터 그룹 채팅** — 신규 스키마 `chat_conversations`/`chat_participants`/`chat_messages`
    (1:1은 참여자 2명 대화, direct dedupe). 기존 세션 쪽지와 분리. FK CASCADE(D-005), 안읽음은
    `participants.last_read_message_id` 기준.
  - **(3) OAuth `authorization_code` + PKCE**(공개 클라이언트) + refresh(D-057 재사용) — 모바일 로그인.
  - **(4) 실시간**: `/api/v1/chat/ws`(axum ws, 대화 참여자 브로드캐스트) — 스튜디오 outline WS 패턴 재사용.
    fan-out은 **`RealtimeBus` 트레이트(PSA)로 추상화 — 배포별 선택**(기존 `ReservationStore` D-104와 동일 패턴,
    `REDIS_URL` 재사용): **REDIS_URL 없음 → `PgListenNotifyBus`**(기본, `sqlx::postgres::PgListener`, 새 의존 0),
    **REDIS_URL 있음+feature → `RedisPubSubBus`**(고부하), feature 없이 REDIS_URL이면 기동 실패(fail-fast).
    Redis를 **기본(필수)으로 삼지 않는** 이유: Redis는 선택 feature라 실시간을 묶으면 채팅 쓰는 파생 사이트에서
    필수 의존이 되어 D-026 역행. 원 성능은 Redis 우위이나 채팅(초당 수십~수백)에선 PG로 충분 → 기본 PG, 필요 시
    환경변수로 Redis. WS 루프는 트레이트만 의존(구현 교체 시 불변). 상세 `docs/CHAT-APP-PLAN.md` §5-D.
  - **(5) 스코프** `message:read`/`message:write`. 엔드포인트는 대화(conversation) 중심 `/api/v1/chat/*`.
  - **(6) 문서화**: 채팅 API를 `/developer/docs`(HTML) + `/api/openapi.json`에 **구현과 같은 커밋에서** 반영
    (D-112 때 HTML 문서 누락 재발 방지 — 명시 규약).
  - **(7) 모노레포**: Expo 앱을 `apps/chat/`에 둠. 디자인 = gluestack-ui v2 + nativewind, 채팅 UI = gifted-chat.
    상태관리 = Zustand(클라이언트) + React Query(서버) 분리.
- **이유**: 채팅은 실시간·인증·푸시가 얽혀 백엔드 없이는 성립 불가. 그룹 우선은 1:1을 특수 케이스로 포섭해
  나중 재설계를 피함. 문서 동시 반영은 reserve·books(D-112)에서 HTML 문서를 빠뜨린 실수의 재발 방지.
- **상태**: **기획 확정, 구현 미착수.** 착수 순서·마일스톤(M0~M6)은 `docs/CHAT-APP-PLAN.md` §8.
- **미착수/후속**: 이미지·파일 첨부(FileStore D-082 재사용), 메시지 수정/반응, 공개 채널, 통화/E2E.

## D-138: 14축 전수 점검 후속 수선 — 결제·주문 정합성부터 순차 처리

- **날짜**: 2026-07-26
- **배경**: 14개 축(보안/견고성/문서정합/테스트/아키텍처/i18n·프런트/운영 + DB/API/AI·스튜디오/도메인/관리자UI/테마/런타임)
  병렬 점검을 수행했다. 결론은 **"문서가 부풀려진 저장소가 아니다"** — clippy 클린, 테스트 587 전원 통과,
  미구현 표식 0건, 고아 핸들러 0건, i18n 3언어 파리티 완전 일치가 실측으로 확인됐다.
  다만 **비즈니스 로직 정확성 층**(돈·재고·권한)에서 실질적 결함이 나왔고, 이를 착수 순서대로 수선한다.
  점검 원본은 `.reports/`(gitignore) — `SUMMARY.md`(1차: 구조·프로세스), `SUMMARY-W2.md`(2차: 로직 정확성).
- **수선 순서 원칙**: ① 돈이 새는 곳 → ② 권한 경계 → ③ 정합성·가용성 → ④ 프로세스·문서.
  각 항목은 도메인 규칙이면 **테스트를 먼저 작성**(D-035/D-103)하고, 매 단계 clippy+테스트로 검증한다.

### 수선 1: 아웃바운드 HTTP 기본 타임아웃 (Critical)

- **문제**: `shared_http_client()`가 타임아웃을 설정하지 않고 요청별 `.timeout()`에 의존했는데,
  **결제 승인만 개별 지정을 빠뜨렸다**(AI 300초·소셜/웹훅/캡차 10초·appearance 20초는 전부 지정).
  사용자 요청 경로(`pay_return`)라 PG사가 TCP는 받고 응답을 안 주면 태스크가 무한 누적된다.
- **결정**: 개별 지정을 강제하는 대신 **클라이언트에 바닥(floor)을 깐다** —
  `HTTP_DEFAULT_TIMEOUT`(15초) + `HTTP_CONNECT_TIMEOUT`(5초). 요청별 `.timeout()`이 그대로 우선하므로
  기존 호출은 무영향이고, **새 호출부가 같은 실수를 반복해도 안전**하다. 관례대로 결제 호출부에도 명시.
- **부수 수정**: `.build().unwrap_or_default()` 제거 — 폴백하던 `Client::default()`는
  리다이렉트 추종 금지(SSRF 방어)와 타임아웃을 **둘 다 잃는다**. 컴포지션 루트에서만 호출되므로
  조립 실패는 기동 실패(`expect`)로 다룬다.

### 수선 2: 주문 상태 전이 화이트리스트 + 적립 스냅샷 (Critical)

- **문제 3종** (`domain/order.rs`):
  1. `plan_transition`의 제약이 "취소는 종결"·"동일 상태 금지" **단 2개**뿐이라 나머지 20개 전이가 전부 허용.
     되감기(`paid→pending`)는 부수효과가 0이라 기적립분이 남고, 다시 `→paid` 하면 재적립 →
     **포인트 무한 발행**. 관리자 드롭다운이 5개 상태를 상시 노출해 오조작이 정상 경로다.
  2. 회수액을 `earn_points(..., 현재_적립률)`로 **전이 시점에 재계산** → 적립률이 바뀌면 준 것과 다른 양을 회수.
  3. 회수 여부를 `old != Pending`으로 **추측** → 적립을 건너뛴 경로(`pending→shipping→cancelled`)에서
     준 적 없는 포인트를 빼앗아 **잔액 음수**.
- **결정**:
  - **단방향 생명주기 화이트리스트**: `Pending→Paid→Shipping→Done`, 취소는 종결 전 어느 상태에서든.
    되감기·건너뛰기는 `TransitionError::Invalid`. 되감기를 막는 것은 편의가 아니라 **이중 적립 차단**이고,
    건너뛰기를 막는 것은 적립을 놓친 주문이 회수 기준과 어긋나기 때문이다.
  - **적립 스냅샷**: `shop_orders.points_earned`(마이그레이션 0015) — 실제 지급분을 주문에 누적하고,
    회수는 재계산값이 아니라 이 값만 따른다. 적립은 스냅샷이 있으면 추가 발행하지 않는다(멱등).
  - `earn_points`를 i128 중간계산 + 포화로 바꿔 오버플로(디버그 패닉/릴리스 음수 적립) 차단.
  - 기존 주문은 마이그레이션에서 백필 — 적립이 일어났던 상태(paid/shipping/done)에
    **종전 로직이 회수 시점에 계산했을 값과 같은 기준**(현재 적립률, 미설정 시 코드와 동일한 1%)을 채워
    마이그레이션 전후 동작을 일치시킨다.
- **계층**: 도메인이 규칙(순수), `OrderRepository`에 `add_points_earned` 포트 추가로 영속 분리 (D-036 유지).
- **검증**: 도메인 단위 테스트 6개(되감기 4종·건너뛰기 3종·스냅샷 회수·멱등·포화) +
  유스케이스 테스트 4개(되감기 무효과·미지급분 무회수·스냅샷 회수·지급 기록)를 **구현 전에 작성**.
  워크스페이스 598 전원 통과(기존 587 + 11), clippy 클린.

### 수선 3: 결제 복구 경로 (Critical)

- **문제**: `pay_return`에서 `shop_payments` 삽입과 `paid` 전환이 별개 문장이라, 사이에서 끊기면
  **돈은 빠져나갔는데 주문은 영구 pending**. 게다가 복구가 **구조적으로 막혀** 있었다 —
  새로고침하면 ①의 `gw.confirm`이 "이미 처리됨"으로 실패하거나(토스), 통과해도
  ③의 `inserted == 0` 조기 반환에 걸렸다. 대사(reconciliation) 워커도 없다.
- **결정**: 게이트웨이 독립적인 **복구 경로**를 앞단(⓪)에 둔다 —
  주문이 pending 인데 `shop_payments` 행이 이미 있으면(=PG 승인·금액대조를 통과한 뒤에만 삽입되므로
  직전 시도가 전환 전에 끊긴 것) **확정을 건너뛰고 전환만 재시도**한다.
  `inserted == 0`도 조기 반환 대신 전환을 마저 시도한다(이미 paid면 유스케이스가 NoChange로 무시).
  재적립은 수선 2의 적립 스냅샷이 막으므로 몇 번을 들어와도 안전하다.
- **완전한 원자성**(INSERT+전환 한 트랜잭션)은 `OrderRepository`가 트랜잭션 핸들을 받도록
  포트 시그니처를 바꿔야 해서 **후속 과제**로 남긴다. 다만 PG 승인은 외부 부수효과라 롤백이 불가능하므로,
  로컬 상태를 수렴시키는 멱등 재시도가 결제 도메인에서는 원자성만큼 중요하다.
- **검증**: 통합 테스트 `stuck_pending_order_with_recorded_payment_self_heals` —
  거래 기록만 남기고 pending 으로 둔 상태를 재현해 재진입이 paid 로 복구하는지,
  거래가 중복 기록되지 않는지, 재진입해도 적립이 늘지 않는지 확인.

### 수선 4: 주문 불가 품목 차단 (재고 정합)

- **문제 3종**:
  1. `cart_rows`·`cart_lines`에 `p.is_active`가 없어 **판매중지 상품이 웹 체크아웃으로 팔렸다**
     (외부 API는 막고 있어 **웹/API 규칙이 갈라져** 있었다).
  2. 옵션 없이 담아둔 사이 관리자가 옵션을 추가하면 `option_id`가 NULL 이라
     쓰이지 않는 `shop_products.stock`(유령 컬럼)에서 차감 → **상세는 품절인데 주문이 성립**.
  3. `shop_order_items.option_id`가 ON DELETE SET NULL 이라, 옵션 삭제 후 취소하면
     옵션 재고 대신 유령 컬럼에 복원돼 수치만 부풀었다.
- **결정**:
  - 검증을 **주문 트랜잭션(`place_tx`) 앞단**에 둔다 — 웹·API가 공유하는 단일 경로라 규칙이 갈라지지 않고,
    트랜잭션 안이라 검사와 차감 사이에 상품이 바뀌어도 일관적이다.
    삭제된 상품·판매중지·옵션 미선택(옵션 보유 상품)·타 상품 옵션을 모두 거부.
  - `Placement::Unavailable` / `PlaceFailure::Unavailable`을 추가해 **재고 부족과 구분**한다
    (사용자 안내가 다르다). 웹은 `?error=unavailable`, API는 409 `unavailable`.
    i18n 키 `shop.err.unavailable`을 ko/en/ja 세 카탈로그에 추가.
  - 장바구니 화면은 `unavailable` 플래그를 함께 내려 **담기 시점에 드러낸다**(차단은 트랜잭션이 담당).
  - 복원은 `option_id IS NULL AND option_name = ''`인 품목만 — 주문 시점 `option_name`이 남아 있어
    "옵션 주문이었는데 옵션이 사라진" 품목을 구분할 수 있다. 되돌릴 대상이 없으므로 복원하지 않는 것이 맞고,
    대신 `tracing::warn!`으로 수동 조정 대상임을 남긴다.
- **대안 검토**: FK를 RESTRICT 로 바꿔 주문 이력이 있는 옵션의 삭제를 막는 방법도 있으나,
  운영자의 정리 자유를 뺏고 기존 데이터 마이그레이션이 필요해 채택하지 않았다.
  옵션 소프트삭제(비활성화)가 정공법이며 **후속 과제**로 남긴다.
- **검증**: 통합 테스트 2개(`deactivated_product_cannot_be_ordered_from_cart`,
  `option_added_after_cart_blocks_ghost_stock_deduction`) — 주문 거부·재고 불변·주문 미생성 확인.
  워크스페이스 601 전원 통과.

### 수선 5~9: 권한 경계 5곳 일괄 (High)

- **문제의 성격**: 개별 버그가 아니라 **패턴**이다 — 나중에 추가된 기능(스튜디오 발행, 테마 패키지,
  공개 API)이 **기존 권한 체크를 재사용하지 않고 자기 경로를 새로 팠다**. 같은 저장소 안에
  올바른 구현(`actor_may_grant_group`, 일반 위키 편집, `ai::compose`, `create_post`)이 이미 있는데도.
  그래서 한 건씩이 아니라 다섯 곳을 함께 닫는다.

| 경로 | 우회하던 것 | 수선 |
|---|---|---|
| `admin/members.rs` toggle-admin·member_update | `is_admin`은 모든 Capability 함의 = 슈퍼관리자 | 부여·회수를 `SuperAdmin` 전용으로. 본인 예외(`me.id != id`)는 부계정으로 우회되므로 잠금 방지 용도로만 유효 |
| `admin/members.rs` member_delete | "회원관리" 권한으로 관리자 계정 삭제(권한상승의 반대 방향) | 대상이 관리자면 `SuperAdmin` 필요 |
| `admin/members.rs` write_role_caps | 액터가 갖지 않은 권한을 그룹에 기록(지연된 권한상승) | **보유한 권한만 기록**. 액터가 만질 수 없는 기존 권한은 보존 — 그러지 않으면 좁은 권한자가 저장만으로 상위 권한을 지운다 |
| `studio/publish.rs` publish_wiki | 잠금·레벨·승인(D-047)·금지어·리비전 **5종 전부** | wiki 가드(`may_save`/`approval_required`)를 재사용. 여러 문서를 쓰므로 **하나라도 불가면 전체 중단**(부분 발행 방지). 저장은 위키 저장 유스케이스를 타 리비전을 남긴다 |
| `studio/publish.rs` publish_board·serial | `boards.write_level` | `ai::compose`와 같은 검사 추가 |
| `api/public.rs` create_comment | `create_post`보다 한 겹 약함(`NOT is_draft`만) — 읽을 수 없는 글에 쓰기 | `read_level`+`comment_level` 요구, 비밀글은 작성자만(존재도 숨김: 404) |
| `appearance.rs` 패키지 설치 | 매니페스트 slots 미강제 → `templates/login.html`·`admin/*.html` 전역 덮어쓰기 | **보호 템플릿 차단**(`is_protected_template`) |

- **테마 보호 방식의 선택**: 문서(THEME-SYSTEM.md)는 "선언한 slot 만 오버라이드"라 했지만
  코드가 그 필드를 읽지 않았고 **기존 테마 10벌도 선언 없이 동작**해왔다. 선언을 이제 와서 강제하면
  전부 깨지므로, 매니페스트와 무관하게 **민감 경로(인증·관리자·설치)를 차단**하는 쪽을 택했다.
  테마의 표현 자유는 그대로 두면서 세션 탈취 경로만 닫는다.

### 수선 10: 공개 API 페이지 상한

- `per_page`는 clamp 돼 있는데 `page`는 무제한이라 `?page=i64::MAX`로 `(page-1)*per`가 오버플로 →
  릴리스는 음수 OFFSET 으로 DB 오류 500, 디버그는 패닉. `paging()` 단일 지점이라 여기서 막으면
  전 엔드포인트가 함께 해결된다(`MAX_PAGE = 1_000_000`).

- **검증**: RBAC 4 + 스튜디오 2 + API 3 + 단위 6(페이징 3·보호템플릿 3) 회귀 테스트 추가.
  "슈퍼관리자는 여전히 승격 가능"처럼 **기능 보존도 함께 못박았다**(과잉 차단 방지).
  워크스페이스 616 전원 통과(601 → +15), clippy 클린.

### 수선 11: 정원형 예약 DB 최종 방어선 + 상태값 CHECK

- **문제**: 정원은 카운터(`decr_stock`)만으로 지켰는데, 그 카운터는 배포에 따라 진실이 갈린다 —
  `REDIS_URL` 미설정(기본)이면 **인스턴스마다 InMemory 카운터**라 다중 인스턴스에서 N배 초과 판매.
  좌석형은 `uq_bookings_seat`이 막지만 그 부분 유니크는 `seat_no IS NOT NULL` 조건이라
  **정원형은 DB 방어선이 아예 없었다**. `reserve.rs`의 "PG 원장이 최종 차단" 주석은 좌석형에만 참이었다.
- **결정**: 숙박형(`book_stay`)이 이미 쓰던 **slot 단위 advisory xact lock** 패턴을 정원형에도 적용 —
  확인(SUM(qty))과 기록을 한 트랜잭션으로 원자화한다. 카운터는 빠른 거절용으로 남기고,
  원장이 초과라고 판정하면 카운터를 되돌린 뒤 SoldOut. **카운터 구현과 무관하게 정원이 지켜진다.**
- **상태값 CHECK 제약** (마이그레이션 0016): 저장소 전체에 CHECK 가 0개였고 상태값이 자유 TEXT 였다.
  특히 `bookings.status`는 좌석 유니크 인덱스의 **조건**이라, 오타가 들어가면 그 행이 인덱스 대상에서
  빠져 **좌석 중복 방지가 통째로 무력화**된다. 애플리케이션이 리터럴만 쓰더라도 방어선이 값의
  정확성에 의존하는 이상 DB 가 함께 보증해야 한다. 주문 상태와 `points_earned >= 0`도 함께 건다.
  (예약 `canceled` / 주문 `cancelled` 철자 불일치는 기존 코드가 그렇게 쓰고 있어 그대로 고정 —
  통일은 데이터 마이그레이션이 필요한 별건.)

### 수선 12: 목차 재생성의 데이터 파괴 방지

- **문제**: `outline_generate`는 워커가 `DELETE FROM book_nodes` 후 새 목차를 넣는 **파괴적 조작**인데
  clear/delete/move/reset 6곳과 달리 **혼자 `project_busy` 가드가 없었고** 확인 절차도 없었다.
  리비전도 CASCADE 로 함께 사라져 200절짜리 책이 클릭 한 번에 복구 불가로 소실됐다.
  DELETE+INSERT 도 트랜잭션 밖이라 중간 실패 시 목차가 빈 채 남았다.
- **결정**: 세 겹으로 막는다 —
  1. `project_busy` 가드 추가(다른 파괴적 핸들러와 동일)
  2. 집필된 절(`char_count > 0`)이 있으면 **명시적 확인(`confirm`) 없이는 거부**. 기본은 보호.
     화면에도 삭제될 분량을 적은 확인 체크박스를 노출한다.
  3. 워커의 DELETE~INSERT 전체를 한 트랜잭션으로
- **가드 순서**: 파괴 방지 가드를 **AI 프리셋 검사보다 앞**에 둔다 — 데이터 보호가 설정 상태에
  의존하면 안 되고, 나중에 프리셋 로직이 바뀌어도 보호가 유지된다.
- **검증**: 정원형 카운터 드리프트 회귀 1 + 목차 본문 보호 회귀 1. 워크스페이스 618 통과.

### 수선 13: 인덱스·목록 쿼리 (성능)

- **FK 커버링 인덱스 58개 일괄 추가** (마이그레이션 0017): FK 91개 중 58개에 선행 컬럼 인덱스가 없었다.
  PostgreSQL 은 참조 **대상**에만 인덱스를 요구하고 참조하는 쪽은 만들지 않으므로,
  삭제 정합성을 CASCADE 에 의존하는 이 설계(D-005)에서는 직접 만들어야 한다.
  **회원 1명 삭제 = users 를 참조하는 21개 테이블 순차 스캔**이었고, 탈퇴 유예 워커가 이를 루프로 돈다.
- **게시판 목록 정렬 인덱스**: 목록은 `ORDER BY COALESCE(reply_root, id) DESC, id ASC` 로 스레드 순서를
  만드는데 이 **표현식**을 처리할 인덱스가 없어 매 페이지뷰마다 게시판 전체를 정렬했다
  (기존 `idx_posts_thread(board_id, reply_root, id)`는 형태가 달라 쓰이지 못한다).
  표현식 + 부분(`NOT is_notice AND NOT is_draft`) 인덱스로 대체 — EXPLAIN 상 Sort 노드가 사라지고
  `Index Scan using idx_posts_board_thread` 로 바뀐 것을 확인.
- **목록 쿼리의 빈 검색 제거**: 검색어가 없어도 `%{q}%` = `'%%'` 를 넣어
  `(title ILIKE '%%' OR content ILIKE '%%')` 가 WHERE 에 남았다. 결과에는 영향이 없지만 조건 평가를 위해
  **모든 글 본문을 TOAST 에서 꺼내야** 했고 COUNT 와 목록에서 두 번 반복됐다.
  조건절을 문자열로 조립하고 파라미터도 검색할 때만 바인딩해 플래너가 아예 보지 못하게 한다.
- **중복·미사용 인덱스 4개 제거**: `idx_file_delete_jobs`(pkey 완전중복), `idx_waf_events_id`(pkey 로
  양방향 스캔 가능), `idx_shop_cart_owner`(유니크 인덱스의 접두사), `idx_posts_thread`(위 표현식 인덱스로 대체).
- **CONCURRENTLY 미사용**: 마이그레이션 러너가 트랜잭션 안에서 돌리므로 불가(트랜잭션 내 금지).
  현재 규모에선 즉시 완료되며, 대용량 운영 데이터에 도입할 때는 점검 창 또는 수동 CONCURRENTLY 를 권한다.

### 수선 14: 관리자 감사 로그 (권한·금전)

- **문제**: `is_admin` 변경·강제탈퇴·계정병합·포인트 수동조정·역할 권한 변경은 되돌리기 어렵고
  분쟁 소지가 큰데 **누가 언제 무엇을 했는지 남는 곳이 전혀 없었다**.
  권한 경계 수선(D-138 5~9)이 승격 경로를 막았지만, **방어와 추적은 별개의 층**이다 —
  막았어도 사고가 나면 원인을 규명할 수 있어야 한다.
- **범위 결정(사용자 확정)**: **권한·금전 5종에 한정**한다. 모든 관리자 쓰기를 미들웨어로 기록하는
  안은 커버리지가 넓지만 미들웨어에서는 "무엇을 어떻게 바꿨는지"를 알 수 없어 로그가
  `POST /admin/xxx` 수준에 머물고 테이블만 커진다 — 정작 원인 규명에 쓸 수 없다.
- **구조**: `admin_audit_log` 테이블(마이그레이션 0018) + `src/audit.rs`(`AuditAction` 열거 + `record`).
  - 행위자 계정이 나중에 삭제돼도 기록은 남아야 하므로 `ON DELETE SET NULL` + **이름 스냅샷**.
  - 대상도 지워질 수 있어 FK 를 걸지 않고 kind/id/name 스냅샷으로 둔다.
  - 조작 종류는 **열거로 고정**(DB 저장 키라 오타가 과거 기록의 의미를 바꾼다) — 단위 테스트로 못박음.
- **best-effort 기록**: 감사 실패가 본 작업(권한 회수·환불 등)을 막으면 운영이 마비되므로
  오류를 전파하지 않는다. 다만 **조용히 삼키지 않는다**(D-101/D-102 정신) — `tracing::error!`로 남긴다.
  호출은 **조작이 실제로 일어난 뒤**에만 한다(거부는 이미 `warn!`으로 남으므로 감사 대상이 아니다).
- **열람 화면**: `/admin/audit` — 목록·조작종류 필터·페이지네이션. **기록만 있고 볼 수 없으면 감사가 아니다.**
  열람 권한은 `Roles` — 감사 대상이 권한·금전이므로 `Members` 보다 좁게 잡는다.
- **검증**: 통합 2건(기록 내용·화면 노출 / 열람 권한) + 단위 2건(키 안정성·유일성).
  워크스페이스 622 전원 통과.

### 수선 15~16: ROADMAP single source 복원 + i18n 게이트 확대

- **ROADMAP 정합 (수선 15)**: `ROADMAP.md`가 "기능 백로그 전부 종결, 아래가 현재 열려 있는 전부"라고
  선언하는 동안 **D-136(ML)·D-137(채팅)이 한 번도 등장하지 않았다**(grep 0건).
  세션 시작 시 ROADMAP 을 읽는 워크플로(CLAUDE.md 규약)에서 **채팅 프로젝트가 통째로 보이지 않았다.**
  Phase 15(ML) / Phase 16(채팅, 전량 미착수) / Phase 17(점검 후속)로 편입하고,
  잔여 백로그 머리말에서 "열려 있는 전부"라는 표현을 걷어냈다 — **그 표현이 누락을 만든 원인**이다.

- **i18n 게이트 스캔 루트 확대 (수선 16)**: 한글 게이트가 `src/handlers`만 봐서
  `error.rs`(모든 미처리 `?` 전파) · `security/csrf.rs`(403) · `security/waf.rs`(차단) ·
  `lib.rs`(삭제 이미지 안내)가 **원천적으로 스캔 대상 밖**이었다. 하필 전부 사용자가 매일 보는 경로다.
  루트를 `src` 전체로 넓히자 **보고서에 없던 2건**(`security/ip.rs` IP 차단·관리자 IP 거부)이 즉시 잡혔다 —
  게이트가 못 보는 곳에 결함이 모인다는 증거.
  - 미들웨어·정적 경로는 세션이 없으므로 `i18n::lang_from_headers`(Accept-Language, D-096 재사용)를 쓴다.
    CSRF 는 세션(`lang_detect`가 설정)을 우선 보고 없을 때 헤더로 폴백.
  - `AppError`의 500 기본 메시지는 **비운다** — 요청 컨텍스트가 없어 언어를 알 수 없는데,
    빈 메시지는 `error_page_html`이 지역화된 상태 제목으로 대체하므로 오히려 번역이 붙는다.
  - **`<html lang>` 고정 게이트 추가**: 한글 게이트는 한글 코드포인트만 보므로 ASCII 인 `lang="ko"`를
    못 잡았다. 본문은 번역되는데 lang 속성만 ko 라 **스크린리더가 영어 본문을 한국어로 읽었다**
    (헤드리스 트랙 B 는 이미 동적 — 서버 렌더만 뒤처져 있었다). 템플릿 3개 동적화 + 재유입 게이트.

### 수선 17~19: API 계약 대조 테스트 · CI 확대 · E2E 경쟁조건

- **API 계약 대조 (수선 17)**: D-112(reserve·books)에서 HTML 문서를 빠뜨렸고, 재발 방지를
  명문화(D-137 §6)했음에도 D-121(shop 후기)에서 **또 HTML 만 누락**됐다. 사람의 규율로는 막히지 않는다 —
  **라우트를 추가하고 문서를 하나도 안 고쳐도 CI 가 초록**이었던 것이 구조적 원인이다.
  `tests/api.rs`에 라우터 ↔ `openapi.json` ↔ 개발자 HTML **3자 경로집합 대조**를 추가했다.
  카나리아 라우트를 심어 **실제로 잡는지 확인**하고 원복했다(통과만으로는 테스트가 유효한지 알 수 없다).

- **CI 확대 (수선 18)**:
  - `fronts` 잡 — 10앱+lib+ui 를 보는 잡이 **아예 없어** 무엇이 깨져도 CI 가 초록이었다.
    `next build` 가 타입체크를 포함하므로 빌드 하나로 게이트를 삼는다
    (공유 패키지 lib/ui 는 소스 전용이라 typescript 의존이 없어 별도 `tsc` 실행이 불가).
  - `docker` 잡 — PR 에 이미지 빌드 검증이 없어 Dockerfile 파손이 **main 머지 후**(=배포 파이프라인이
    멈춘 뒤) 드러났다. push 없이 빌드만 검증한다.
  - **포트폴리오 E2E 는 별도 워크플로**(야간 cron + 수동): 백엔드 10 + Next 10 = 서버 20개를
    오케스트레이션해야 해서 PR 게이트로 두면 피드백이 크게 느려지고 기동 경합으로 불안정해진다.
    D-135 가 커버리지를 코어로 좁힌 근거가 "포트폴리오 E2E 가 커버"였는데 그게 CI 에 없어
    `sites/*` 12벌이 **삼중 사각지대**였던 것을 이 워크플로가 메운다.

- **E2E 경쟁조건 (수선 19)**: `Promise.all([page.waitForLoadState('networkidle'), click()])` 은
  **현재 페이지 상태**를 보므로 클릭 시점에 이미 idle 이면 요청이 서버에 닿기도 전에 resolve 한다.
  뒤따르는 단언이 갱신 전 화면을 보고 산발적으로 실패했다 — **CI 초록은 타이밍 운**이었다.
  공용 `submitForm(page, locator)` 도입:
  제출 방식이 두 가지(폼 POST/링크 GET 은 **내비게이션**, htmx 아일랜드 D-076 은 **부분 갱신**)라
  `Promise.any([waitForNavigation, waitForResponse(POST)])` 로 먼저 일어나는 쪽을 기다린다.
  (내비게이션만 기다리면 htmx 댓글이, POST 만 기다리면 GET 로그아웃이 각각 타임아웃된다 — 둘 다 실측으로 확인.)
  **결과: 129개 중 실패 0**(126 통과 + IMAP 3 skip). 기준선은 123 통과 / 3 실패였다.

- **감사 화면 페이저 결함 (수선 14 후속)**: `partials/pager.html` 은 `total_pages > 1` 일 때만
  `base_url` 을 참조하므로 **기록이 한 페이지를 넘기 전까지 누락이 드러나지 않았다**(데이터가 쌓인 뒤 500).
  `base_url` 설정 + htmx 대상 `#admin-list` 래핑 + **페이저가 실제로 그려지는 조건**의 회귀 테스트 추가.

## D-139: PG 환불 경로 — 취소는 환불이 성공해야 성립한다

- **날짜**: 2026-07-26
- **배경**: 14축 점검(D-138)에서 드러난 **가장 큰 결제 공백** — 취소/환불 API 가 `PaymentGateway`
  트레이트에 **아예 없었다**. paid 주문을 취소하면 재고 복원·포인트 회수는 되는데
  **돈은 PG 에 그대로 남는다.** 상점을 실제로 오픈하면 즉시 CS 사고가 되는 상태였다.
  (예약은 결제 연결 자체가 없어 별건 — `bookings.payment_id` 미기록.)
- **결정**:
  - **트레이트 확장은 기본 구현으로**: `supports_cancel()`(기본 false) + `cancel()`(기본 "미지원" 오류).
    파생 사이트의 커스텀 게이트웨이가 그대로 컴파일된다 (공개 API 추가 규약, D-081).
    무통장처럼 PG 취소가 없는 수단도 자연히 false 로 남는다.
  - **취소는 환불이 끝난 뒤에만 성립한다**: `ChangeOrderStatusService` 가 `Cancelled` 전이 **이전에**
    `refund_if_paid` 포트를 호출하고, 실패하면 **전이 자체를 하지 않는다**.
    재고·포인트만 원복되고 돈이 남는 상태를 구조적으로 막는다.
    "환불 불가"는 두 경우 — 수단이 취소 미지원 / PG 호출 실패. 둘 다 `tracing::error!`로 남겨
    운영자가 수동 환불 후 처리하도록 안내한다(삼키지 않음 — D-101/D-102).
  - **판정은 도메인 순수 함수로**: `domain::payment::plan_refund` → `NotNeeded | Required | Unsupported`.
    "결제 기록이 없으면 환불 불필요", "있는데 미지원이면 Unsupported"를 단위 테스트로 못박았다 —
    여기서 `Unsupported`를 `NotNeeded`로 뭉개면 그게 곧 돈이 새는 버그다.
  - **원장 기록**: 환불 성공 시 `shop_payments` 에 취소 행(`status='canceled'`)을 넣고 승인 행도
    `canceled` 로 전환 — **한 트랜잭션**. `tx_id UNIQUE` 를 지키기 위해 PG 의 취소 거래 id 를 쓰고,
    없으면 `{승인id}:cancel` 로 파생한다.
  - **`gateway_with_keys` 신설**: 환불은 과거 결제를 되돌리는 일이라, 그 사이 관리자가 해당 수단을
    **비활성화했더라도 취소는 되어야 한다** — 활성 목록 한정인 `active_gateway`와 구분한다.
  - **리포지토리 시그니처 변경**: `SeaOrmOrderRepository::new(state)` — 환불에 게이트웨이 레지스트리·키·
    공유 HTTP 클라이언트가 필요하다. 호출부 3곳.
- **구현**: 토스 `POST /v1/payments/{key}/cancel`, 포트원 `POST /payments/{id}/cancel`.
  둘 다 요청 경로이므로 `HTTP_DEFAULT_TIMEOUT`(D-138) 명시. mock 게이트웨이는 `nocancel` 이 든 tx_id 로
  **실패 시나리오**를 재현해, "환불 실패 시 취소가 막히는가"를 실 DB 로 검증한다.
- **미구현/후속**: 부분 환불(현재는 전액), 예약 결제 연동, 실 샌드박스 왕복 검증(가맹 키 확보 시 — D-117).
- **검증**: 도메인 3 + 유스케이스 3 + 통합 2. 워크스페이스 633 전원 통과(625 → +8), clippy 클린.

## D-140: 주문 전이의 원자성 — 결정은 도메인, 적용은 영속 계층

- **날짜**: 2026-07-26
- **배경**: 전이·재고복원·포인트지급·적립스냅샷이 **각각 독립 문장**이었다. 중간에 DB 가 순단하면
  주문 상태만 바뀌고 포인트나 재고가 **영구 유실**된다 — 재시도해도 `plan_transition` 이 NoChange 라
  복구 경로가 없다. 환불(D-139)이 붙은 뒤로는 **"환불은 됐는데 주문은 paid"** 라는 더 나쁜 창까지
  생겼다(부수효과가 늘수록 창이 넓어진다).
- **결정 — 트랜잭션 핸들을 트레이트에 흘리지 않는다**:
  포트 메서드마다 `&mut Transaction` 을 넘기는 방식은 수명 표기가 번지고 유스케이스가 영속 세부에
  묶인다. 대신 **전이 1건 + 부수효과를 하나의 명령(`TransitionCommand`)으로 표현**하고,
  포트는 `apply_transition(cmd) -> bool` 하나만 노출한다.
  **결정은 도메인(`TransitionEffect`)이, 적용의 원자성은 영속 계층이** 책임진다 — 역할이 갈리지 않는다.
  - `transition` / `restore_stock` / `give_points` / `add_points_earned` 4개 포트를 이 하나로 대체.
  - 조건부 전이가 0행이면 즉시 롤백하고 `false` — **경합에서 진 쪽은 아무 흔적도 남기지 않는다**.
  - 포인트는 `points::give`(SeaORM)와 동등한 두 문장을 sqlx 로 트랜잭션 안에서 수행한다.
    SeaORM 핸들은 이 트랜잭션에 참여하지 않으므로 섞어 쓰면 원자성이 깨진다(의도적 중복).
- **사용자 취소도 동일**: `cancel_owned_pending` 이 소유·상태 조건부 취소와 재고 복원을
  **같은 트랜잭션**에서 수행한다. 입금대기 주문은 적립도 결제도 없어 포인트·환불 처리가 불필요하다.
- **검증**: 유스케이스 테스트를 새 계약에 맞춰 정리(가짜 리포지토리도 "전이가 걸려야 부수효과가 있다"를
  재현) + 통합 2건 — 취소 시 상태·재고·포인트·스냅샷이 **함께** 반영되는지, 중복 취소가
  **아무것도 적용하지 않는지**. 워크스페이스 635 전원 통과(633 → +2), clippy 클린.
- **남은 후속**: 부분 환불, 옵션 소프트삭제.

## D-141: 상품 옵션 소프트삭제 — 지우지 않고 숨긴다

- **날짜**: 2026-07-26
- **배경**: `shop_order_items.option_id` 가 `ON DELETE SET NULL` 이라, 관리자가 옵션을 지우면
  **과거 주문의 옵션 연결이 끊긴다**. 그러면 취소 시 되돌릴 대상이 사라져 옵션 재고를 복원할 수 없다.
  D-138 에서는 복원 조건을 정확히 해 **유령 컬럼 오염만 막고**(`option_name` 으로 구분) 근본은 남겨뒀다.
- **결정**:
  - `shop_product_options.is_active` 추가(마이그레이션 0019). 판매 목록·상세·장바구니·주문 검증에서는
    빠지되 **행은 남아** 과거 주문의 옵션명과 재고 되돌림 대상이 유지된다.
  - **이력이 있으면 비활성화, 없으면 실제 삭제** — 남길 이유가 없는 옵션까지 잔재로 쌓지 않는다.
  - **재고 복원 쿼리는 일부러 `is_active` 를 보지 않는다** — 비활성 옵션에 되돌리는 것이 목적이다.
    (조회처마다 필터 여부가 다르므로 8곳을 전수 점검했다.)
  - 관리자 편집 화면은 비활성 옵션을 **숨긴다** — 관리자의 심상은 "지웠다"이고, 행은 데이터 정합을
    위해서만 남는다. 기존 UX 를 그대로 유지한다.
  - 소프트삭제 시 **장바구니의 해당 옵션 행은 정리**한다. 주문 시점 차단은 `place_tx` 가 이미 하지만,
    담긴 채로 두면 사용자가 "왜 결제가 안 되는지" 모르는 상태가 된다.
  - 장바구니 표시의 `unavailable` 판정에 "담긴 옵션이 비활성"을 추가(방어적 — 정리 이전 데이터 대비).
- **대안 검토**: FK 를 `RESTRICT` 로 바꿔 주문 이력이 있는 옵션의 삭제를 막는 방법(D-138 때 검토)은
  운영자의 정리 자유를 뺏는다. 소프트삭제는 **운영자에게는 삭제처럼 보이면서** 정합을 지킨다.
- **검증**: 통합 3건 — 이력 있는 옵션 삭제 시 행 유지·주문 연결 유지·**취소 시 옵션 재고 복원**,
  이력 없는 옵션은 실제 삭제, 비활성 옵션은 상세 미노출·담기 거부.
  워크스페이스 638 전원 통과(635 → +3), clippy 클린.
- **남은 후속**: 부분 환불.

## D-142: 1차 점검 미처리분 마감 — 첨부 XSS · 공개 API 비밀댓글 · 데모 자격증명

- **날짜**: 2026-07-26
- **배경**: D-138 수선을 4주차까지 진행했으나, **1차 보안 축이 "가장 먼저 고쳐야 할 3가지"로 꼽은 것 중
  두 개가 빠져 있었다** — H-1(첨부 Stored XSS)과 M-1/M-2(비밀댓글 노출 + 하드코딩 자격증명).
  2주차 계획에 넣어두고 권한 경계 5곳만 처리한 뒤 넘어간 누락이다. 여기서 마감한다.

### H-1: 첨부 Stored XSS (두 겹 방어)

- **문제**: `/uploads` 는 `ServeDir` 로 서빙되고 Content-Type 을 **확장자로** 정한다.
  `is_raster()`(jpg/png/webp)가 아닌 파일은 원본 저장되므로 `.html`·`.svg` 가 그대로
  **우리 출처에서 실행되는 문서**가 된다. `SECURITY_CSP` 는 옵트인이라 기본 배포에는 CSP 도 없다 —
  익명~일반 회원이 첨부만으로 도달하는 임의 스크립트 실행 경로였다.
- **결정**:
  1. **업로드 차단** — `media::is_dangerous_upload_ext`. 화이트리스트가 아니라 **차단 목록**인 이유:
     첨부는 임의 파일(zip·hwp·psd…)을 허용하는 기능이라 화이트리스트는 정상 사용을 계속 막는다.
     실행 위험 유형(문서·스크립트·서버실행·플러그인)만 정확히 걷어낸다. **마지막 확장자**가 기준 —
     서빙 Content-Type 을 정하는 것도 마지막이다(`report.pdf.html` 차단).
     글 첨부와 에디터 업로드 **양쪽**에 적용.
  2. **서빙 헤더** — `/uploads` 응답에 `Content-Disposition` 부여. 인라인이 필요한 미디어(이미지·
     동영상·오디오·pdf)만 `inline`, 나머지는 **`attachment`**. 차단 목록을 우회하는 유형이 나와도
     브라우저가 문서로 렌더하지 못한다.
- **CSP 를 기본값으로 강제하지 않은 이유**: 사이트마다 허용 출처가 달라(결제 SDK 등) 기본값을 넣으면
  파생 배포가 깨진다. 대신 위 두 겹으로 CSP 없이도 안전하게 만들었다.

### M-1: 공개 API 비밀댓글 노출

- 웹 화면은 작성자·관리자에게만 내용을 보여주는데 **공개 API 만 마스킹 없이 반환**했다.
  앱 토큰은 비로그인 주체(`PUBLIC_LEVEL`)라 열람 자격이 성립할 수 없으므로,
  존재만 알리고 내용은 비운다(글 목록에서 비밀글을 제외하는 것과 같은 정책).

### M-2: 데모 자격증명 하드코딩 + 9벌 복붙

- `seed_headless_client` 가 사이트 9벌에 복붙(~300줄)돼 있었고, 그중 **존재 확인 쿼리만**
  파라미터 바인딩 없이 `format!` 로 SQL 을 조립했다(같은 함수의 UPDATE/INSERT 는 정상 바인딩).
  상수라 실 익스플로잇은 없었지만 **새 파생 사이트를 만들 때마다 이 안티패턴이 함께 복사되는 구조**였다.
- `ondol_core::demo::seed_headless_api_client` 로 승격해 10벌이 호출만 하도록 수렴.
  파라미터 바인딩 없는 SQL 조립 **0건**. 시크릿은 `HEADLESS_DEMO_SECRET` 로 재정의 가능하고,
  기본값을 쓰면 기동 시 경고한다 — 소스에 적힌 비밀번호가 그대로 배포본 자격증명이 되는 것을 막는다.
- M-1 + M-2 는 합쳐지면 "소스의 비밀번호로 임의 배포본의 비공개 댓글 열람"이라는 완결된 체인이었다.

### 부수 정리

- `.env.example`: 사문화된 `AI_PROVIDER`/`AI_API_KEY`/`AI_MODEL` 제거(D-071 에서 관리자 프리셋으로
  이전돼 코드가 읽지 않는다), 누락됐던 `REDIS_ENABLED`·`REDISDATA`·`TEST_REDIS_URL` 추가,
  `HEADLESS_DEMO_SECRET` 신설. `REDIS_URL` 중복 정의도 정리.
- `docs/THEME-SYSTEM.md` 헤더가 **"설계 확정, 미구현"** 인 채였다 — 실제로는 `appearance.rs` 343줄로
  전부 구현돼 있다(1차 점검이 지목한 최대 문서-코드 괴리). 구현 완료로 정정.
- **검증**: 단위 4(확장자 판정) + 통합 3(실행 확장자 거부·서빙 헤더·비밀댓글 마스킹).
  워크스페이스 645 전원 통과(638 → +7), clippy 클린.

## D-143: 테스트 사각지대 보강 — 권한 판정 · ML 규칙 · 무단언 테스트

- **날짜**: 2026-07-26
- **배경**: 14축 점검의 테스트 축이 지목한 공백 중 남아 있던 것들. 테스트가 **645개나 통과하는데도**
  하필 권한 판정과 금액 계산에 구멍이 있었다 — 숫자가 많다고 덮이는 게 아니다.
- **`auth.rs` — 이미 순수 함수인데 테스트 0건**(D-103 최명백 위반, 10건 추가):
  - `level_of`: 비로그인이 **0이 아니라 1**이라는 규약을 못박았다. 0이면 게시판 레벨 1("누구나")과의
    비교가 깨져 공개 게시판이 닫힌다.
  - `has_cap`: **`is_admin` 이 모든 Capability 를 함의**한다는 전제를 6개 권한으로 검증.
    이 전제가 깨지면 "is_admin 부여 = 슈퍼관리자 승격"이라는 D-138 방어 논리도 함께 무너진다.
  - `is_board_admin`: 게시판 다중 관리자(D-049)가 **자기 게시판에만** 권한이 있는지.
    여기가 넓어지면 부관리자가 전 게시판을 관리하게 된다.
- **`moderation.rs` — D-136 이 ~380줄 추가하는 동안 테스트 0건**(6건 추가):
  - 자동 태깅 채택 규칙을 순수 함수 `autotag_accepts` 로 **추출**하고 임계값을 상수화.
    "확률 충족 + 게시판이 가진 카테고리" 두 조건이 함께 걸려야 채택된다 —
    느슨해지면 모델이 사용자의 수동 선택을 밀어내거나 없는 카테고리를 저장한다.
  - 라벨 규칙의 **상호 정합**: `delete_action`/`report_resolution_action` 이 만드는 문자열과
    `is_negative_label` 이 판정하는 집합, `resolution_value` 의 방향이 어긋나지 않는지.
    어긋나면 학습 라벨이 조용히 빠지고 검토 화면과 재학습 SQL 이 따로 논다.
- **`place_order.rs` — 무단언 테스트 수선**: `total_passed_to_repository_includes_shipping` 에
  **단언이 하나도 없었다**. `FakeRepo` 가 총액을 기록해두는데 아무도 읽지 않아,
  금액 계산이 어떻게 틀어져도 통과했다 — 이름은 금액 회귀를 막아줄 것 같은데 실제로는
  "패닉만 안 나면 성공"이었다. 실제 단언 + 무료배송 경계 케이스 추가.
  **카나리아 검증**: 총액에서 배송비를 빼자 즉시 실패하는 것을 확인하고 원복했다
  (통과만으로는 테스트가 유효한지 알 수 없다 — D-138 계약 테스트와 같은 절차).
- **검증**: 워크스페이스 662 전원 통과(645 → +17), clippy 클린.

## D-144: 테마/스킨 안전성 — 활성화 검증 · 노출 범위 · 캐시 무효화

- **날짜**: 2026-07-26
- **① 활성화 실패의 "조용한 시한폭탄"**: `activate_theme` 이 `site_settings.theme` 을 **먼저 커밋**하고
  `reload_tera` 를 불렀다. 리로드가 실패해도 살아있는 프로세스는 ArcSwap 덕에 이전 템플릿으로
  무증상 지속하지만, **다음 재시작 때 `build_tera` 가 같은 테마로 실패해 기동 자체가 안 된다** —
  장애가 배포 시점까지 잠복한다.
  → 순서를 뒤집어 **저장 전에 조립을 검증**한다(`try_build_tera`, blocking 풀). 깨진 테마는 활성화 거부.
- **② 패키지 노출 범위**: `/themes`·`/skins` 가 패키지 루트를 통째로 서빙해
  `theme.toml`·`templates/`·`src/`·(개발용) `node_modules/` 까지 받아갈 수 있었다.
  실제 사용처는 전부 `/<id>/assets/**` 하나뿐임을 확인하고(`assets_only` 레이어) 나머지를 404 로 막았다.
- **③ 스킨 기능 캐시 무효화**: `skin_features` 의 프로세스 전역 캐시에 무효화 지점이 없어,
  스킨을 재설치하면 **템플릿은 즉시 갱신되는데 feature 플래그만 재기동 전까지 예전 값**으로 남았다
  (화면 일부가 어긋난 채 동작). `reload_tera` 가 `invalidate_skin_features` 를 함께 부르도록 —
  설치·삭제·핫스왑이 모두 이 경로를 지나므로 한 곳에 걸면 된다.
- **검증**: 통합 2건(자산 외 경로 404 + 자산은 계속 200 / 깨진 테마 활성화 거부 시 설정 불변).
  워크스페이스 664 전원 통과(662 → +2), clippy 클린.

## D-145: API 계약 정본화 — 응답 스키마 + 문서 정정

- **날짜**: 2026-07-26
- **배경**: D-138 에서 라우터↔openapi↔HTML **경로 집합** 대조는 붙였지만, 정작 `openapi.json` 에
  **응답 스키마가 0개**였다(18개 전부 `{"200": {"description": "Success"}}`, `components.schemas` 부재).
  그래서 실질 필드 계약이 `fronts/lib/index.ts`(TS)와 HTML `<pre>` 예시뿐이었고,
  후자는 한글 게이트가 `<pre>` 를 정책 제외해 무검증이라 **이미 틀려 있었다**
  (`days` 응답이 문서 `{date,occupied}` vs 실제 `{day,dnum,booked}` — 3필드 전부 오기).
- **결정 — 공통 구조만 스키마로, 상세는 열어둔다**:
  엔드포인트별 전체 필드를 스펙에 적으면 유지보수 비용이 크고 실제와 어긋나기 쉽다(지금 HTML 이 그렇다).
  대신 **봉투와 공통 오류**를 스키마로 못박고 상세는 `additionalProperties` 로 연다 —
  `Error`(code/message) · `Envelope`(data + page) · `Page` · `CreatedId`.
  모든 성공 응답이 `$ref` 로 이 중 하나를 참조한다.
- **계약 테스트 확장**: 경로 집합 대조에 더해 (a) 공통 스키마 4종 존재, (b) **모든 200/201 응답이
  `content` 를 가질 것**을 강제한다. 설명만 있는 응답이 남으면 계약이 다시 비어버리므로,
  새 엔드포인트를 추가하면서 스키마를 빠뜨리면 CI 가 실패한다.
- **`docs/API.md` 정정** (1차 점검이 지적한 stale 4종):
  - 상태 헤더 "Phase 3 남음" → 실제로는 웹훅·OpenAPI·개발자 문서 모두 구현 완료
  - **reserve·books 6개 엔드포인트 + 스코프 2종**(`reserve:read`/`book:read`) 추가 — D-112 이후 미갱신이었다
  - §4.2 경로 오기 `/api/oauth/authorize` → 실제 `/oauth/authorize`(브라우저 동의 화면, `/api` 접두사 없음)
  - 미구현 3건 정정: cursor 페이지네이션(미구현 명시), `request_id` 는 **본문이 아니라 헤더**,
    `X-RateLimit-Reset`·`idempotency_conflict` 표기 정리. 페이지 상한(D-138)도 반영
  - 문서 머리에 **"엔드포인트의 정본은 `/api/openapi.json`"** 을 명시 — 사람이 읽는 문서와 기계 계약의
    역할을 갈라, 이 문서가 다시 정본 행세를 하다 stale 되는 것을 막는다
- **검증**: 계약 테스트가 스키마 부재를 잡는지 확인. 워크스페이스 664 전원 통과, clippy 클린.

## D-146: 뼈대 이식성 — i18n 오버레이 · 시간대 설정화

- **날짜**: 2026-07-26
- **배경**: 아키텍처 축이 지목한 "복제 시 실제로 겪을 문제". 이 저장소의 존재 이유가
  **파생 서비스의 베이스**(D-026)인데, 정작 파생 사이트가 손댈 수 없는 하드코딩이 남아 있었다.
- **① i18n 오버레이**: 카탈로그가 `include_dir!` 로 바이너리에 박혀 있어
  **파생 사이트가 문자열 하나도 바꿀 수 없었다**(코드 주석이 "후속"이라 자백하고 있었다).
  사이트마다 서비스명·안내 문구가 다른데 뼈대로서 치명적이다.
  - `SITE_I18N_DIR/<lang>.json` 을 **키 단위로** 덮어쓴다(템플릿 오버레이 `SITE_TEMPLATE_DIR` 과 동형).
    전체를 복사할 필요 없이 바꿀 키만 적고, 없는 키는 코어로 폴백한다.
  - 조회 순서: **사이트 오버레이(요청 언어) → 코어(요청 언어) → 사이트 오버레이(기본 언어) → 코어(기본) → 키 원문**.
    오버레이도 언어별로 폴백해, 한 언어만 손봐도 나머지는 코어를 쓴다.
  - 컴포지션 루트(`run`)에서 1회 적재. 파싱 실패는 **조용히 넘기지 않고** 로그를 남긴다 —
    오버레이가 안 먹는 이유를 모른 채 헤매지 않도록.
  - **부수 효과**: 통화 표기(`shop.currency_suffix` = "원")도 이미 i18n 키였으므로,
    이 오버레이만으로 파생 사이트가 통화 문구를 바꿀 수 있게 됐다(별도 설정 불필요).
- **② 시간대 설정화**: KST 가 **표시(템플릿 55곳 리터럴)와 업무일 계산(`today_kst`, `+9h` 고정)**
  양쪽에 박혀 있었다. 표시만이면 미관 문제지만 **업무일 판정이 틀리면 예약 가능일이 하루 밀린다**.
  - `SITE_TIMEZONE`(IANA 이름, 기본 `Asia/Seoul` — 기존 동작 보존). 해석 실패 시 경고 후 서울로 폴백:
    조용히 UTC 로 떨어지면 하루가 밀리므로 **기존 동작으로** 폴백하는 것이 안전하다.
  - 고정 오프셋(+9h)이 아니라 `chrono-tz` 로 계산한다 — DST 가 있는 지역도 맞는다.
    이 크레이트는 Tera 의 `date` 필터가 이미 쓰고 있어 새 의존이 아니다(직접 의존으로 승격 + 재노출).
  - 템플릿 55곳의 `timezone="Asia/Seoul"` → `timezone=tz | default(value="Asia/Seoul")`.
    `default` 를 둔 것은 `page_context` 를 거치지 않는 부분 템플릿에서 렌더가 깨지지 않게 하기 위해서다.
- **남은 뼈대 과제**: 결제 게이트웨이·OAuth 프로바이더·Capability 의 **닫힌 열거 개방**.
  앞의 둘은 `SiteHooks` 로 열 수 있으나, `Capability` 는 enum 이라 확장에 타입 재설계가 필요해
  별도 결정으로 남긴다(반쯤 여는 것이 더 나쁘다).
- **검증**: 단위 3(오버레이 우선순위·시간대 파싱·폴백). 워크스페이스 667 전원 통과(664 → +3), clippy 클린.

## D-147: 잔여 발견 수선 1 — 테스트 silent-green · OAuth 보안 4건

- **날짜**: 2026-07-26
- **배경**: `.reports/STATUS.md` 검수에서 미처리로 확인된 55건 중 위험도 상위부터 처리한다.

### A. 통합 테스트 silent-green (테스트 축 ★ 최중요)

- **문제**: Rust 에는 런타임 skip 이 없어 `TestApp::spawn()` 이 `None` 을 돌려주면 각 테스트가
  그냥 `return` 하고 **passed 로 집계**된다. 로컬에서는 편의(DB 없이 단위만)지만
  **CI 에서는 DB 서비스가 죽으면 통합 254개가 아무것도 검증하지 않고 초록**이 된다.
- **결정**: `TEST_DATABASE_URL` 또는 `CI` 가 설정된 환경에서는 skip 대신 **패닉**.
  두 변수 모두 CI 가 설정하므로, 로컬 편의는 그대로 두면서 CI 의 거짓 초록만 없앤다.
  (실측 확인: 죽은 DSN 을 주면 "DB 가 필요한데 사용할 수 없습니다"로 실패한다.)

### B. OAuth 보안 4건

| 발견 | 수선 |
|---|---|
| M-3 `revoke`/`introspect` 무인증 | 클라이언트 인증(`authenticate_client`) 요구 + **자기 클라이언트 토큰만** 대상. 인증만 하고 대상을 좁히지 않으면 A 앱이 B 앱 토큰을 철회할 수 있다 |
| M-4 refresh 클라이언트 인증·회전 없음 | 기밀 클라이언트(시크릿 보유)는 시크릿 확인(RFC 6749 §6). **refresh 회전** — 쓴 토큰은 즉시 무효화하고 새 것을 발급, 한 트랜잭션으로(옛 것만 죽는 상태 방지). 동시 사용은 한쪽만 성공 |
| M-5 동의 화면 `app_name` 이스케이프 누락 | `| safe` 앞에 `| escape` — 사용자가 정한 앱 이름·닉네임이 그대로 HTML 이 되던 경로. **Tera 는 여러 줄 필터 체인을 파싱하지 못해** `{% set %}` 로 분리(테스트가 잡아냄) |
| M-8 AI 프리셋 `base_url` SSRF | **웹훅과 기준을 달리한다** — AI 프리셋은 로컬 LLM 을 명시적으로 지원(D-064)하므로 사설·루프백이 정상 사용이다. 사설망 전면 차단 대신 비-http 스킴과 **클라우드 메타데이터 엔드포인트**만 거부 |

- **검증**: 통합 3건(인증 없으면 401·토큰 생존 / refresh 회전 + 재사용 거부 / 시크릿 없는 refresh 401)
  + 단위 3건(엔드포인트 가드). 기존 OAuth 흐름 테스트도 새 요구사항에 맞게 갱신 —
  **테스트가 먼저 깨진 것이 변경이 효력을 발휘한다는 증거**다.
  워크스페이스 673 전원 통과(667 → +6), clippy 클린.

### C. 이메일 유일성 (D-147)

- **문제**: `users.email` 에 인덱스도 UNIQUE 도 없었고 **가입 시 중복 확인 코드조차 없었다**.
  이메일은 비밀번호 재설정·알림의 계정 식별자라, 중복되면 재설정 메일이 어느 계정 것인지
  모호해지고 한 사람이 같은 주소로 계정을 무한히 만드는 어뷰징 통로가 된다.
- **결정 — 두 층으로**:
  - 애플리케이션: `MemberRepository::email_taken` 포트 + `RegError::DuplicateEmail`.
    **이메일은 선택 항목이므로 빈 값은 검사하지 않는다** — 여기서 막으면 가입 자체가 불가능해진다.
  - DB: `uq_users_email_ci` **부분 유니크 인덱스**(`lower(email) WHERE email <> ''`).
    대소문자 무시는 사용자가 같은 주소로 인식하기 때문이고, 부분 인덱스는 빈 값 다중 허용을 위해서다.
    기존 중복은 마이그레이션에서 **가장 오래된 계정만 남기고 나머지 이메일을 비운다**(계정은 보존).
- **부수 수선**: 제약을 걸자 **관리자 회원 수정**이 500으로 깨졌다(중복 검사 없이 저장하던 경로).
  같은 기준의 사전 검사 + 안내 메시지로 처리 — 제약만 걸고 호출부를 놓치면 사용자에게
  원인 불명의 500이 나간다. **테스트가 이 회귀를 잡았다.**
- **검증**: 단위 2(중복 거부·빈 값 허용) + 통합 2(대소문자 무시 재가입 거부·빈 이메일 다중 가입).
  워크스페이스 677 전원 통과(673 → +4).

## D-148: 멱등키 선점 — 재시도 중복 실행은 "나중에 기록"으로 막히지 않는다

- 2026-07-26
- **문제**: 공개 API 의 `Idempotency-Key` 는 **작업이 끝난 뒤에** 기록되고 있었다
  (조회 → 실행 → 기록). 조회와 기록 사이가 열려 있어, 클라이언트가 타임아웃으로 같은 키를
  재전송하면 두 요청이 **모두 "기록 없음"** 을 보고 각각 주문을 만든다 — 멱등키가 존재하는
  이유인 바로 그 사고다. 느린 경로(외부 PG 왕복이 낀 주문)일수록 창이 넓다.
- **결정**: 실행 **전에** 키를 선점한다. `api_idempotency_keys.state`(`in_flight`|`done`) 추가.
  - 선점은 `UNIQUE(client_id, endpoint, idem_key)` 위의 INSERT — **DB 가 승자를 하나만 뽑는다**
    (애플리케이션 락이나 조회-후-쓰기 없이 원자적).
  - 성공 시 `done` 으로 확정 + 응답 저장 → 이후 같은 키는 그 응답을 재생한다(기존 동작 유지).
  - 처리 중 재시도는 **409 `idempotency_in_flight`** — 중복 실행 대신 "잠시 후 다시"로 답한다.
  - **실패는 캐시하지 않는다**: 4xx/5xx 면 선점을 해제해, 요청을 고쳐 같은 키로 재시도할 수 있다.
  - 응답 없이 프로세스가 죽어 남은 선점은 **120초 후 인수** 가능 — 되찾을 길이 없으면 그 키는
    영구 409 가 되어 클라이언트가 영영 주문할 수 없다.
- **구조**: 핸들러마다 "조회 → 실행 → 기록"을 손으로 나열하면 한 군데씩 빠지므로,
  `with_idempotency(...)` 하나로 감싸고 본문은 `(상태코드, JSON)` 만 돌려주게 했다.
  세 쓰기 엔드포인트(글·댓글·주문)가 같은 경로를 쓴다.
- **대안**: (a) 애플리케이션 뮤텍스 — 다중 인스턴스에서 무력(D-025). (b) Redis 락 — 주문 경로에
  새 필수 의존을 추가(D-137 에서 Redis 는 **선택**으로 정리). (c) 유니크 제약만으로 중복 삽입 차단 —
  엔드포인트마다 자연키가 달라 일반화 불가. DB 유니크 + 상태 컬럼이 의존 추가 없이 가장 단순하다.
- **검증**: 통합 2 — 처리 중 키 409(+재고 무변화) & 방치된 선점 인수, 실패 후 선점 해제 & 같은 키 재시도 성공.
  카나리로 `InFlight → Claimed` 를 넣어 테스트가 실제로 잡는지 확인 후 되돌렸다.

## D-149: AI 비용 방어와 책 공개 범위 — 세는 단위는 호출, 공개 단위는 완성 구간

- 2026-07-26
- 2차 점검(w2-ai-studio)의 High 2건을 함께 처리한다. 성격은 다르지만 원인이 같다 —
  **"한 번의 클릭이 뒤에서 무엇을 얼마나 하는지"를 세거나 가리지 않았다.**

### A. AI 일일 예산을 DB 카운터 + writer 데코레이터로 (H-2)

- **문제**: `AI_DAILY_LIMIT` 의 실제 강제 지점은 관리자 보조 2곳(`assist`·`geo`)뿐이었다.
  저작 스튜디오(집필·이어쓰기·교정·후처리·퇴고·목차·비평·바이블)는 **전량 쿼터 밖**.
  `Capability::Studio` 는 관리자 전용이 아니라 RBAC '작가 그룹'에 부여되므로,
  일반 회원이 `write_start` 한 번으로 **절 × 최대 4회**(재시도까지 12회)의 유료 호출을
  큐에 넣을 수 있었고 어떤 계층도 이를 세지 않았다.
- **결정 ①: 카운터는 DB로** (`ai_usage_daily(user_id, day, calls)`, 0022).
  인메모리 `AiQuota` 는 워커 재기동으로 리셋되고 다중 인스턴스는 각자 센다 — 비용 방어에 부적합.
  차감은 조건부 UPSERT 한 방(`calls < limit` 일 때만 +1)이라 동시 호출에도 원자적이다.
- **결정 ②: 세는 자리는 핸들러가 아니라 writer**. `MeteredWriter` 데코레이터가
  `generate`/`generate_json` 마다 차감한다. 한 요청의 호출 횟수는 경로마다 다르므로
  (`synthesize_long` = N회, 절 하나 = 최대 4회) **앞단에서 한 번 세면 실제 비용과 어긋난다**.
  이 변경으로 기존 2곳의 과소계상도 함께 고쳐졌다.
- **결정 ③: 예산 소진은 타입으로 구분**(`QuotaExceeded` + `is_quota_exceeded`).
  문자열 매칭은 메시지를 고치는 순간 조용히 깨진다. 핸들러는 429/전용 배너로,
  워커는 **재시도 없이 실패 확정 + 프로젝트 자동 일시정지**로 처리한다 — 예산은 재시도로
  회복되지 않으므로, 멈추지 않으면 남은 절 수백 개가 각각 3번씩 실패할 뿐이다.
- **귀속**: 워커 잡은 사람이 없으므로 **프로젝트 소유자(`created_by`)** 에게 청구한다.
  소유자가 없는(탈퇴) 프로젝트와 시스템 작업(`moderation`)은 계량하지 않는다.
- `AiQuota` 와 `AppState.ai_quota` 는 `#[deprecated]` 로 한 버전 유예(D-081).

### B. 발행 ≠ 원고 전부 공개 (H-5, `published_upto` 구현)

- **문제**: 발행은 `status='published'` 하나만 세웠고, 리더는 발행된 책의 **본문 있는 절 전부**를
  익명 방문자에게 보여줬다 — 품질 게이트 탈락(`needs_review`), 목차 변경으로 어긋난 절(`stale`),
  반만 생성된 절까지. 게시판 발행은 글을 `is_draft=true`("검토 후 발행")로 만드는데
  같은 트랜잭션이 원본 책은 전면 공개하는 모순이었다. 되돌릴 수단도 없었다.
- **결정 — 공개 범위 두 겹** (`readable_for_viewer` 순수 함수 하나):
  - ① **상태 기반**: 공개 독자는 첫 절부터 이어지는 **완성 구간의 접두사**만 본다.
    중간 구멍을 건너뛰고 뒤를 보여주지 않는 이유 — 책은 앞에서 뒤로 읽는 것이라
    앞을 건너뛴 뒷부분은 독자에게 의미가 없다(`reset_plan` 의 "이어진 완료 구간"과 같은 관점).
  - ② **작가 지정**: `book_projects.published_upto`(NULL=제한 없음) — 웹소설 회차 공개 모델.
  - 작가·관리자는 두 겹 모두 무시(집필 중 따라읽기).
- **단일 경로**: 웹 리더(표지·절)와 **헤드리스 API**(`/api/v1/books`, `/books/{id}`,
  `/books/{id}/nodes/{n}`)가 같은 함수를 경유한다. API 는 예전에 "본문 있는 절 수"를
  공개분으로 광고하고 감춘 절의 본문도 내주고 있었다.
- **UI**: `/studio/{id}/publish` 에 "리더 공개" 카드 — 공개 on/off + 연재 경계.
  끄면 다시 비공개가 된다(원고 상태는 보존).
- **검증**: 단위 4(작가 전량·접두사 절단·경계·상태 화이트리스트) + 통합 3
  (리더 감춤/경계/비공개 전환, API 감춤 절 404, 예산 차감·소진 오류).
  API 규칙에 카나리를 넣어 테스트가 실제로 잡는지 확인 후 되돌렸다.
- **시그니처 변경**: `readable_sections(sections, is_author)` 는 상태·경계를 표현할 수 없어
  `readable_for_viewer` 로 대체했다. 구버전은 `#[deprecated]` 로 한 버전 유지(D-081).

## D-150: 워커는 조용히 죽지 않는다 — 패닉 격리 · 데드레터 · 밀린 틱

- 2026-07-27
- 2차 점검(robustness)의 백그라운드 워커 High 2건 + 인접 Medium 2건. 공통점은
  **실패가 로그 없이 영구화되는 구조**였다.

### A. 워커 패닉이 루프를 죽이던 문제

- **문제**: `spawn_periodic` 은 `Err` 만 흡수하고 패닉은 흡수하지 않았다. `JoinHandle` 을
  버리므로 패닉이 나면 루프가 죽고 — **로그 한 줄 없이** — 프로세스 수명 내내 그 워커가
  정지한다. 메일·파일삭제·웹훅·예매 입장·유지보수가 각각 조용히 멈출 수 있었다.
  증상은 "메일이 안 나감"인데 로그에는 아무것도 없어 진단이 사실상 불가능하다.
- **정직한 단서**: 점검 시점에 **도달 가능한 패닉은 발견되지 않았다**(워커 경로의
  `expect/unwrap` 은 전부 직전 검사로 불변식이 증명됨). 즉 지금 터지는 버그가 아니라
  **앞으로 생길 패닉 하나가 영구 장애가 되는 구조**를 고치는 것이다.
- **결정**: 틱 하나를 `tokio::spawn` 으로 격리하고 `JoinError::is_panic()` 을 로그로 남긴 뒤
  다음 틱을 계속한다. `catch_unwind` 대신 spawn 을 쓴 이유는 **새 의존성 없이** 같은 격리를
  얻기 때문(`futures-util` 은 직접 의존이 아니다). 틱 실행부를 `run_tick` 으로 떼어내
  패닉·오류 결말을 단위 테스트로 고정했다.

### B. 파일 삭제 잡큐 데드레터

- **문제**: `ORDER BY id LIMIT 200` 으로 뽑고 실패하면 잡을 남긴 채 넘어갔다. `attempts`
  컬럼은 처음부터 있었지만 **아무도 증가시키지 않았다**. 퍼미션·마운트 문제로 영구 실패하는
  잡 200건이 낮은 id 에 쌓이면 배치 창을 영구 점유해 **이후 모든 파일 삭제가 정지**한다 —
  디스크는 차오르는데 로그는 30초마다 같은 에러만 반복.
- **결정**: 메일 큐·웹훅이 이미 쓰는 패턴을 맞춘다 — 5회 실패 후 `status='failed'`(데드레터),
  대기 조회는 `status='pending'` 만(부분 인덱스). 지우고 잊으면 파일이 영구 고아가 되므로
  잡은 남기되(D-101), 영원히 남기면 뒤의 정상 잡이 굶는다 — 상한이 그 사이의 타협이다.
- 5회 × 30초 ≈ 2분: 마운트 재연결 같은 일시 장애는 넘기고 영구 실패는 창을 비운다.

### C. 밀린 틱 · 세션 정리 루프 (인접 Medium)

- `interval` 기본값 `MissedTickBehavior::Burst` → **`Delay`**. 한 틱이 주기보다 오래 걸렸다고
  밀린 횟수만큼 연속 실행하면(예: 1초 주기 예매 입장이 5초 걸린 뒤 4회 연속), 느려진 원인
  위에 부하를 더 얹는다.
- 만료 세션 정리 `let _ = continuously_delete_expired(..)` → 오류 로그 + 60초 후 재시작.
  이 루프가 조용히 끝나면 세션 테이블이 **영구히** 증가한다.

### 검증

- 단위 2(패닉 격리·오류 보고) + 통합 1(데드레터 전이 + 실패 잡 뒤의 정상 잡 처리).
  데드레터 전이에 카나리를 넣어 테스트가 실제로 잡는지 확인 후 되돌렸다.
- 테스트 중 발견: `file_jobs::run` 을 부르는 테스트가 서로 병렬이면, 업로드 루트가 다른
  인스턴스가 남의 잡을 집어 NotFound(=성공)로 행만 지운다. 파일에 이미 있던 `MAINT_LOCK`
  주석이 정확히 이 조합을 설명하고 있었고, 락 적용 범위를 워커 run 호출 전체로 넓혔다.

## D-151: 트랜잭션 메일 다국어 — 메일은 받는 사람의 언어로

- 2026-07-27
- **문제**: UI 는 ko/en/ja 3언어 완비(D-093)인데, **실제 사용자에게 나가는 메일만 한국어 고정**이었다.
  `render_template`/`default_template` 에 `lang` 인자 자체가 없었고, `mail_templates` 는
  시나리오당 1행이라 언어를 표현할 자리도 없었다. 영어로 가입한 사용자도 한국어 인증 메일을 받는다.
  I18N.md 의 정책 예외표에도 없어 의도인지 누락인지 불명이었다 — **누락**이었다.
- **결정 ①: 메일 언어 = 그 메일을 유발한 사람의 UI 언어**. 회원 테이블에 언어 컬럼을 새로
  만들지 않는다 — 세 시나리오(가입 인증·비밀번호 재설정·주문 완료)는 모두 **그 사람의 요청 안에서**
  발송되므로 세션 언어가 이미 정답이다. 발송 시점이 요청과 분리되는 메일이 생기면 그때
  수신자 선호 언어 저장을 논한다(그전에 컬럼을 만들면 갱신 주체가 없는 죽은 데이터가 된다).
- **결정 ②: 시나리오 × 언어**. `mail_templates` 기본키를 `(scenario)` → `(scenario, lang)`.
  `lang=''` 은 "모든 언어 공통". 조회 폴백은 **요청 언어 → 공통 → 코드 기본값**.
- **결정 ③: 코드 기본값은 i18n 카탈로그로**(`mail.tpl.{scenario}.{subject,body}`).
  문구를 코드에 박아 두면 언어를 늘릴 때마다 코드를 고쳐야 하고 파리티 테스트의 사각지대가 된다 —
  사용자에게 나가는 문구는 다른 모든 문구와 같은 자리에 둔다.
- **기존 행 이관**: 시드값 그대로인 행만 `lang='ko'` 로 옮기고, **관리자가 고친 행은 `''`(공통)로
  남긴다**. 무슨 언어인지 알 수 없는 문구를 추측해 특정 언어에 묶으면 그 관리자의 문구가
  조용히 사라진다.
- **관리 UI**: `/admin/mail/templates` 에 언어 탭(공통/ko/en/ja). 제목·본문을 **둘 다 비워 저장하면
  그 행을 삭제** — 커스텀을 걷어 기본값으로 되돌리는 길을 남긴다(예전에는 되돌릴 수 없었다).
- **검증**: 단위 2(언어별 기본값이 서로 다르고 `{{link}}` 가 보존됨·미지 시나리오 폴백) +
  통합 1(언어 행 → 공통 행 → 기본값 3단 폴백). 폴백 우선순위에 카나리를 넣어 확인 후 되돌렸다.

## D-152: 포인트·비밀번호의 마지막 구멍 — 검사와 쓰기를 한 문장으로

- 2026-07-27
- 2차 점검의 잔여 Medium 중 **돈과 인증**에 닿는 것들. 공통점은 "확인과 반영이 떨어져 있다"였다.

### A. 무차별 대입 방어 (security M-7 — 보안 축 마지막 잔여)

- **문제**: `LoginThrottle` 은 로그인·소셜 로그인에만 걸려 있었다.
  - **설치 마법사**: 대기 중에는 전 요청이 `/setup` 으로 유도되므로, 공개 서버에 최초 기동한
    순간 초기 비밀번호를 무제한 추측할 수 있었다. 통과하면 admin 비밀번호 교체 + 자동 로그인 —
    **사이트를 통째로 넘겨주는 경로**다.
  - **비회원 글 삭제**: `guest_password` 는 최소 4자인데 시도 제한이 없었다.
- **결정**: 같은 `LoginThrottle` 을 재사용한다(5회/15분). 키는 설치 마법사가 `setup|{ip}`,
  비회원 삭제가 `guest-del|{ip}|{글id}` — 한 IP 가 여러 글을 두드려도 각각 막힌다.
  **잠금 검사를 비밀번호 검증보다 앞에** 둬, 잠금 중에는 정답이어도 통과하지 않는다.

### B. 포인트 원장의 원자성 (domain P-4)

- **문제**: `points::give` 는 잔액 UPDATE 와 원장 INSERT 두 문장이 각각 커밋됐다. 사이에서
  실패하면 **잔액은 바뀌었는데 기록이 없다** — 포인트는 사용자와 다투게 되는 값이라
  근거 없는 잔액 변동은 사후 대사를 불가능하게 만든다. 호출처 12곳 전부가 이 위험을 공유했다.
- **결정**: 한 트랜잭션으로. 상위 오케스트레이션(D-140)과 별개 층의 문제였다.

### C. 다운로드 포인트 TOCTOU (domain P-5)

- **문제**: `find_by_id` → `me.point < need` 검사 → `give(-need)`. 첨부 2개를 동시에 받으면
  둘 다 같은 잔액을 보고 통과해 **잔액이 음수가 된 채 파일은 둘 다 나갔다**.
  세션의 중복 다운로드 방어는 첨부 id 가 다르면 무력하다.
- **결정**: `points::spend` 신설 — 검사와 차감을 **한 UPDATE 의 WHERE 로 합쳐** DB 가 승자를
  정한다(`WHERE point >= amount`). 부족하면 아무것도 쓰지 않고 `false`.
  잔액 하한이 여기서 자연히 따라온다.

### D. 콘텐츠 포인트 스냅샷 (domain P-6)

- **문제**: 글/댓글 삭제 시 **현재 게시판 설정값**으로 회수했다. 관리자가 요율을 올리면
  10점 받고 쓴 글을 지울 때 50점이 빠져나가고(사용자 손해), 내리면 차액이 남는다(무상 적립).
  주문 적립을 스냅샷으로 고친 D-140 과 **같은 결함이 콘텐츠 포인트에 남아 있었다**.
- **결정**: `posts.points_earned` / `comments.points_earned` 에 지급액을 스냅샷(0026).
  회수액은 인자로 받지 않는다 — 그때 준 값은 인프라가 안다(`delete_post` 시그니처에서 제거).
  기존 행은 실제 지급액을 알 수 없으므로 **지금까지와 같은 근사**(현재 설정값)로 채워,
  배포 순간 동작이 갑자기 달라지지 않게 했다.

### 검증

- 통합 4: 설치 마법사 5회 실패 후 정답도 거부(admin 비밀번호 보존) / 비회원 삭제 잠금 후 글 보존 /
  동시 다운로드 2건에서 1건만 성공·잔액 0·원장 1건 / 요율 인상 후 삭제해도 지급액만 회수.
- 네 규칙 모두 카나리로 확인 후 되돌렸다(잠금 제거→글 삭제됨, 잔액 조건 제거→둘 다 성공,
  스냅샷 대신 현재값→인상분 회수).
- 테스트 중 발견: 설치 마법사 테스트 2개가 **공유 DB 의 같은 admin 행**을 바꿔 서로 깨뜨린다.
  파일 안 뮤텍스로 직렬화했다(D-044 공유 테스트 DB 의 알려진 상호작용).

## D-153: 상점 정합성 마감 — 병합의 원자성 · 금액의 산술 · 부족 품목의 이름

- 2026-07-27
- 2차 점검(w2-domain)의 장바구니·금액 잔여. 셋 다 "값 객체와 트랜잭션을 도입해 놓고
  **가장자리에서 그 보장이 빠져 있던**" 사례다.

### A. 비회원 장바구니 병합 (C-1)

- **문제**: "회원 장바구니에 합산"(INSERT)과 "게스트 비우기"(DELETE)가 따로 커밋됐다.
  `merge_guest_cart` 는 **매 로그인마다** 호출되고 `visitor_id` 는 세션에 남으므로,
  DELETE 가 실패하면 다시 로그인할 때마다 같은 수량이 합산돼 999(LEAST 상한)까지 불어난다 —
  사용자는 **담은 적 없는 수량을 결제**하게 된다.
- **결정**: CTE 한 문장(`WITH moved AS (DELETE … RETURNING …) INSERT … SELECT FROM moved`).
  DELETE 를 먼저 할 수는 없으므로(데이터가 사라진다) 한 문장으로 묶는 것 외에 답이 없다.
- **부수 발견**: 회원가입은 `complete_login` 을 쓰지 않고 `cycle_id` + `user_id` 를 직접 넣고
  있어 **병합이 아예 일어나지 않았다** — 담아 두고 가입한 사람은 빈 장바구니를 본다.
  가입도 로그인과 같은 경로를 타게 했다(자동 등업 평가도 함께 정상화).

### B. `Money` 산술 (M-1)

- **문제**: `Money::new` 만 음수를 막고 `times`/`Add` 는 **튜플 구조체를 직접 만들어** 검증을
  우회했다. 체크드 산술도 없어 오버플로가 debug 는 패닉(500), release 는 **랩어라운드**(음수 총액).
  값 객체를 둔 이유가 불변식 보장인데 정작 연산에서 빠져 있었다.
  도달 경로: 외부 주문 API 의 `Quantity::new` 가 하한 1만 봐서 `qty: 9e18` 이 들어왔다.
- **결정**: `times`/`checked_add` 는 `Result<Money, OrderError>`. `impl Add` 는 **없앤다** —
  `a + b` 는 실패하지 않는 것처럼 읽히는데 실제로는 실패할 수 있다.
  `Quantity::MAX = 999`(웹 장바구니가 쓰던 상한을 도메인으로 승격) — API 도 같은 규칙을 받는다.
- 합계 폭주는 500이 아니라 `PlaceFailure::AmountTooLarge` → "수량을 줄이세요"로 안내한다.
  사용자가 할 수 있는 일이 있는 상황을 서버 오류로 보내지 않는다.

### C. 재고 부족 품목의 이름 (C-2)

- **문제**: `Placement::OutOfStock` 이 **어느 줄에서 막혔는지 버렸다**. 5줄짜리 장바구니에서
  1줄만 부족해도 사용자는 전부 지우며 범인을 찾아야 했다.
- **결정**: 실패한 줄의 품목명(주문 시점 스냅샷)을 실어 보낸다. 웹은 `?error=stock&item=…` →
  `{item} 재고가 부족합니다`, API 는 `Insufficient stock: {품목}`.

### 검증

- 단위 3(오버플로·수량 상한·부족 품목명 전달) + 통합 2(재로그인해도 수량 불변·게스트 장바구니
  비워짐 / 부족 품목명이 화면에 표시).
- 병합 카나리로 확인 — CTE 를 INSERT 만으로 되돌리면 게스트 장바구니가 남아 테스트가 잡는다.
  (첫 시도에서 카나리 문자열이 안 맞아 "통과"했는데, **적용 여부를 출력해 확인**하지 않았다면
  검증을 했다고 착각할 뻔했다. 카나리는 적용 자체를 확인해야 의미가 있다.)

## D-154: 워커 잠금은 풀 밖에서, 확정은 파생 인덱스까지

- 2026-07-27
- 서로 다른 두 워커/스토어의 잔여 Medium. 공통점은 **"오래 붙잡거나, 일부만 갱신"** 이었다.

### A. 집필 워커의 advisory lock 이 풀 커넥션을 점유 (robustness)

- **문제**: 세션 advisory lock 은 **잠근 커넥션을 붙잡고 있어야** 유지된다. 그런데 이 워커의
  한 틱은 LLM 왕복(`AI_TIMEOUT_SECS` 기본 300초)이 여러 번 들어가 수 분이 걸린다 —
  공유 풀(`DB_MAX_CONNECTIONS` 기본 10) 하나가 그동안 **요청 처리에서 빠진다**.
  단일 서버 소규모에선 감당되지만 풀을 줄이면 그대로 위험이 된다.
- **결정**: 잠금만 **풀 밖 전용 커넥션**으로 잡는다. 대신 커넥션 여는 비용이 생기므로
  **할 일이 있을 때만** 연다 — 대기 잡도 고아 상태도 없는 평시(대부분의 틱)에는 공유 풀로
  짧은 `EXISTS` 조회 한 번이면 끝난다.
- **대안**: (a) `FOR UPDATE SKIP LOCKED` 로 잡을 원자 선점하고 전역 잠금을 없애는 방식 —
  다중 인스턴스에 더 맞지만 고아 회수를 heartbeat 기반으로 재설계해야 하고,
  **실운영이 단일 서버**라는 전제에서 과설계다. (b) 잠금 전용 풀(max=1) — 유휴에도 커넥션을
  물고 있어 지금 문제를 반만 푼다.
- 다른 워커(메일·파일·유지보수·입장)는 틱이 짧아 그대로 둔다 — 같은 처방을 일괄 적용하면
  이득 없는 커넥션 개폐만 늘어난다.

### B. Redis 확정이 파생 인덱스를 갱신하지 않음 (domain R-2)

- **문제**: `LUA_CONFIRM` 이 hold 키의 TTL 만 연장하고, **1인 상한 판정용 `mine`(ZSet score =
  만료시각)** 과 **좌석맵 `helds`(`holder|exp`)** 는 그대로 뒀다. 원래 TTL 이 지나면
  `ZREMRANGEBYSCORE` 가 확정 유예 중인 좌석을 상한 계산에서 지워 **1인 상한을 우회**할 수 있고,
  좌석맵에서도 잠깐 `free` 로 깜빡였다(클릭하면 `Taken` — 안전하지만 혼란).
  인메모리 구현은 만료를 한 자료구조로 관리해 이 문제가 없었다 — **구현 간 동작 불일치**였다.
- **결정**: 확정 시 세 자료구조가 같은 만료시각을 가리키게 한다(EXPIRE + HSET + ZADD).
  `mine` 키 수명은 **가장 늦은 항목 기준**(ZREVRANGE 최상위)으로 잡는다 — 유예(짧음)로
  덮어쓰면 아직 살아 있는 다른 좌석의 상한 기록까지 조기 소멸한다.
- **검증**: 두 구현 대조 테스트(`redis_store_honors_same_contract`)에 확정 이후 구간을 추가 —
  TTL 1초 좌석을 확정(유예 60초)한 뒤 1.5초 기다려도 상한이 유지되고 좌석맵에 남아야 한다.
  카나리로 파생 인덱스 갱신을 지우면 `Acquired` 가 나와 테스트가 잡는 것을 확인했다.

## D-155: 다국어의 사각지대와 라벨의 사각지대

- 2026-07-27
- 2차 점검의 i18n·문서 정합 잔여. 둘 다 **"규칙은 있는데 검사 범위 밖이라 조용히 어긋난"** 경우다.

### A. 게이트가 보지 않던 곳 — `themes/`

- **문제**: 한글 재유입 게이트(D-093)는 `templates/`·`skins/` 만 훑고 **`themes/` 를 건너뛰었다**.
  그래서 `themes/jobs` 상세가 ko 로 굳어 있었다 — 헤더의 언어 스위처는 이 페이지에서도
  동작하는데 본문만 안 바뀌니, "10벌 전부 다국어"(D-111)라는 주장과 어긋난다.
  (같은 파일의 `<html lang>` 게이트는 이미 `themes/` 를 보고 있었다 — 한쪽만 빠져 있었다.)
- **결정**: 게이트 범위에 `themes/` 를 넣고, 드러난 것을 카탈로그 키로 옮겼다
  (jobs 상세 9문구, realestate 지도 안내, forum 채택 배지).
- **`i18n-ok:` 예외 마커 도입**: 시드 데모 데이터와의 **비교**(예: `p.category == '해결됨'`)는
  표시 문구가 아니라 I18N.md 예외표에 해당한다. 사유를 함께 적는 것을 규약으로 한다 —
  마커가 "귀찮으면 붙이는 것"이 되면 게이트가 무의미해진다.
- jobs 문구를 **코어 카탈로그**에 둔 이유: jobs 도메인 자체가 D-114 에서 코어로 올라왔고,
  파생 사이트는 `SITE_I18N_DIR` 오버레이(D-146)로 키 단위 교체가 가능하다.

### B. 시드 법정 페이지가 한국어 고정

- **문제**: `terms`/`privacy` 시드 본문이 하드코딩 한국어였다. `DEFAULT_LANG=en` 으로 띄운
  파생 사이트도 가입 화면의 약관 링크가 한국어 문서로 간다 — 뼈대(D-026/D-095)로서 갭이다.
- **결정**: `db::init(db, default_lang)` 로 **사이트 기본 언어**를 받아 카탈로그(`seed.*`)에서
  시드한다. 시드는 최초 1회뿐이라 이후 언어 변경을 따라가지 않는다(그게 맞다 — 운영자가
  고친 약관을 언어 설정 변경이 덮으면 안 된다).

### C. 글 삭제가 ML 라벨을 버리고 있었다 (D-136 후속)

- **문제**: `POST /post/{id}/delete` 에 `moderation::record` 가 **없었다**. 이 경로는 본인 글뿐
  아니라 **관리자·게시판 부관리자가 남의 글을 지울 때**도 쓰인다(`owned_post` 가 허용).
  D-136 Phase 0 의 존재 이유가 "관리자가 지운 스팸 = 최고 품질 라벨"인데 가장 흔한 경로가 빠져
  매일 증발하고 있었다. **같은 상황의 댓글 경로는 처음부터 본인/관리자를 구분해 기록**하고 있었다 —
  대조군이 바로 옆에 있었다는 뜻이다.
- **결정**: 댓글 경로와 같은 형태로 기록(`delete_action(is_author)` 로 author/admin 구분).

### 검증

- 통합 2(시드 언어가 기본 언어를 따름 / 글 삭제가 author·admin 라벨을 남김) + 게이트 확대.
- 둘 다 카나리 확인(시드 언어를 en 으로 → 기대값 불일치, 라벨 기록 제거 → 조회 실패).

## D-156: 스튜디오 잔여 — 덮어쓰기·조용한 무효화·상한 없는 증폭, 그리고 없는 기능의 서술

- 2026-07-27
- 2차 점검(w2-ai-studio)의 Medium 묶음. 공통점은 **"사용자가 뭘 했는지 모르게 되는 상황"** 이다.

### A. 워커가 쓰는 중인 절을 사람이 편집 (M-2)

- **문제**: `node_edit`·`node_regenerate` 에만 진행 중 가드가 없었다(`node_clear`·`node_delete`·
  `node_move` 는 전부 있다). 워커가 절 X 를 쓰는 중(LLM 대기 최대 300초)에 사람이 본문을 저장하면,
  응답이 도착한 워커가 **사람의 수정을 덮어쓴다**. 리비전으로 복구는 되지만 화면상으론
  "저장했는데 되돌아갔다"이고 아무 안내가 없다. `node_regenerate` 는 반대로 **조용히 무효화**된다 —
  이미 도는 잡 때문에 새 잡이 안 들어가고 상태만 pending 으로 바뀌었다가 drafted 로 끝난다.
- **결정**: **절 단위** `node_busy`(이 절이 generating/reviewing 이거나 이 절의 잡이 running)로 막고
  `?err=busy` 배너로 이유를 알린다. 프로젝트 단위 `project_busy` 를 쓰지 않은 이유 —
  다른 절을 쓰는 중에도 참이라 편집을 과하게 막는다. 막아야 하는 것은 "지금 이 절"뿐이다.

### B. 묶기 입력의 무한 증폭 (M-3)

- **문제**: `synthesize_long` 은 그룹 수만큼 LLM 을 부른다. 예산은 D-149 로 호출 단위 차감이
  됐지만 **그룹 수 자체에 상한이 없어**, 대용량 붙여넣기 한 번이 수천 회 호출로 번져 일일 한도를
  통째로 태우고 프로세스를 몇 시간 점유한다(폼 본문 한도가 기본 40MB).
- **결정**: 그룹 상한 20. 넘으면 **앞부분만 조용히 묶어 돌려주지 않고 시작 전에 413 으로 거절**한다 —
  일부만 처리해 돌려주면 사용자는 나머지가 사라진 줄 모른다.
  검사는 **모델 조회보다 앞에** 둔다: 크기 거절은 모델 설정과 무관하고, 배정이 없을 때
  "AI 미설정(503)"으로 뭉뚱그려지면 원인을 알 수 없다. 분할은 순수 함수(`synthesis_groups`)로 빼
  단위 테스트를 붙였다.

### C. 큰 폼 전송이 "보안 토큰 불일치"로 나오던 문제 (B 작업 중 발견)

- CSRF 미들웨어는 urlencoded 본문을 1MB 까지 버퍼링하는데, 실패 시 **CSRF 불일치와 같은 403** 을
  돌려줬다. "새로고침하세요"라고 안내하지만 새로고침해도 같은 크기면 같은 오류다 —
  원인을 영영 못 찾는다. 한글은 URL 인코딩에서 3배가 되어 체감보다 훨씬 빨리 걸린다(1MB ≈ 한글 11만 자).
- **결정**: 413 + 크기 안내. 그리고 **상한의 2배까지 본문을 삼킨 뒤** 응답한다 —
  넘친 즉시 끊으면 클라이언트가 응답 대신 연결 리셋을 봐서 안내가 전달되지 않는다
  (업로드 가드 D-098과 같은 정책·같은 이유). 테스트가 이 사실을 리셋 오류로 드러냈다.

### D. 없는 기능을 설명하던 문서 (M-1)

- **문제**: `book_jobs.heartbeat_at` 은 스키마 주석·D-070 §E·BOOK-STUDIO.md·테스트 주석이
  "heartbeat 타임아웃 reclaim"이라고 설명하는데 **읽는 코드가 한 줄도 없다**.
  실제 회수는 워커 진입 시 일괄 회수다(advisory lock 이 유일 처리자를 보장).
- **결정**: 구현을 문서에 맞추지 않고 **문서를 구현에 맞춘다**. 단일 처리자 전제에서는 진입 시
  일괄 회수가 더 빠르고(타임아웃 대기 없음) 단순하다 — 없는 메커니즘을 새로 만들 이유가 없다.
  `heartbeat_at` 은 "마지막 시작 시각(관찰용)"으로 성격을 명시했다.

### 검증

- 단위 1(그룹 분할) + 통합 3(진행 중 편집·재집필 거부와 안내 / 묶기 상한 413 / 큰 폼 413).
- 카나리 2건 확인(가드 제거 → 덮어씀, 상한 제거 → 503).
- 테스트 중 발견: 워커 상태를 손으로 심는 테스트는 다른 테스트의 `process_queue` 가
  **전역 고아 회수**로 지워 버린다. 같은 파일의 다른 워커 테스트들은 이미 직렬화돼 있었고,
  새 테스트만 빠져 있었다.

## D-157: 운영 정직성 — 껍데기 설정 정정과 로그 보존정책

- 2026-07-27
- 사용자 결정 2건을 반영했다(2026-07-27 대화): `render_mode` 는 **라벨 정정**,
  보존정책은 **기본 보존기간 + 자동 정리**.

### A. `render_mode` — 하는 일을 그대로 적는다

- **문제**: 관리자 설정에 "렌더 모드 (classic/headless)" 드롭다운이 있고 저장도 되지만
  **서버 동작에 아무 영향이 없다**. 읽는 곳은 `/api/site` 응답 한 곳뿐이다.
  관리자는 이 값을 바꾸면 사이트 렌더링이 바뀐다고 읽는다.
- **결정**: 실제 동작을 붙이지 않고 **이름을 사실에 맞춘다** — "프런트 렌더 신호".
  선택지 문구도 "이 서버가 화면을 그린다 / 외부 Next·Vue 앱이 그린다"로 바꾸고,
  "바꿔도 이 서버의 서버 렌더는 그대로 동작한다"는 주석을 필드 아래 붙였다.
- **왜 동작을 붙이지 않았나**: headless 에서 공개 SSR 을 404 로 만들면 의미는 명확해지지만,
  잘못 누른 관리자가 **자기 사이트 공개 화면을 통째로 끄는** 버튼이 된다. 헤드리스 프런트가
  이미 `/api/site` 로 이 값을 읽어 분기하므로, 신호로서의 쓸모는 그대로 있다.
  (`boards.render_mode` 는 기획 문서에만 있고 마이그레이션에 없다 — THEME-SYSTEM.md 에 명시.)

### B. append-only 8테이블 보존정책

- **문제**: `DELETE` 문이 **한 건도 없는** 테이블이 8개였다(방문·API 요청·WAF·검색 로그,
  멱등키, 조정 이벤트, 웹훅 배달, 메일 큐). 방문·호출마다 한 행씩 영구히 쌓이고,
  공격받을수록 빨리 커지며(`waf_events`), 응답 전문을 통째로 들고 있는 것도 있다
  (`api_idempotency_keys.response_json`, 웹훅 payload).
- **결정**: 유지보수 워커(1시간 주기)가 만료분을 지운다. 기간은 `site_settings` 에서 읽고
  **0이면 그 테이블은 정리하지 않는다**(보존이 필요한 규제 환경의 탈출구).
  - 방문·API 요청·WAF·검색 **90일** — 통계·사고 조사에 쓰는 창. 그 이상은 집계로 충분하다.
  - 멱등키 **7일** — 재시도 창구의 수명. 그보다 오래된 키로 재시도하는 클라이언트는 없다.
  - 발송 완료 메일·**배달 성공** 웹훅 **30일** — 배달 확인용.
    **실패 건은 지우지 않는다** — 원인 추적이 남아야 한다.
  - `moderation_events`·`admin_audit_log` 는 **정리 대상이 아니다**: ML 라벨(D-136)과
    감사 증적(D-138)은 오래될수록 가치가 있고 조용히 사라지면 안 된다.
- **부수**: 관리자 대시보드가 매 로드마다 `SELECT COUNT(*) FROM visitor_log`(무제한 테이블
  전체 스캔)를 하던 것을 `pg_class.reltuples` **추정치**로 바꿨다. 통계 카드 한 칸에
  선형으로 느려지는 비용은 과하다.
- **검증**: 통합 1 — 200일 전 행 정리·최근 행 보존·실패 웹훅 보존·`0` 설정 시 미정리.
  카나리(호출 제거)로 테스트가 실제로 잡는지 확인했다.

## D-158: 모델 유래 텍스트의 신뢰 경계 — 제안은 제안으로, 설정은 승인 후에

- 2026-07-27
- 사용자 결정(2026-07-27): **라벨 + 캐논 승인제**. 2차 점검 w2-ai-studio M-5.
- **문제**: 스튜디오에는 LLM 출력이 다시 프롬프트로 들어가는 경로가 둘 있고, 둘 다 출처 표시가 없었다.
  1. **비평 → 퇴고**: 비평 모델이 만든 지적/제안이 잡의 `directive` 로 저장되고,
     `build_review_prompt` 가 그것을 **system 역할의 "무엇보다 최우선으로 반영하세요"** 로 심었다.
     모델이 지시문처럼 생긴 문장을 뱉으면 다음 호출에서 **system 권한 + 최우선**으로 승격된다.
  2. **캐논 자동 승격**: 후처리 모델이 뽑은 문장이 `book_canon` 에 저장돼, 이후 매 집필·퇴고에
     `[절대 지켜야 할 설정(불변)]` 으로 주입됐다. 사람 검토 단계가 없었다.
- **위험의 성격**: 프로젝트가 소유자 1인 데이터라 지금은 교차 사용자 탈취가 성립하지 않는다.
  실질 위험은 보안이 아니라 **품질 폭주** — 잘못된 설정이 자기강화되고 지시가 누적 왜곡된다.
  다만 파생 사이트가 공동 저작으로 확장하면 즉시 보안 문제가 되므로, 지금 경계를 그어 두는 게 싸다.
- **결정**:
  - `book_jobs.directive_origin`(human|model) 추가. **model 이면 system 승격 금지** —
    user 블록에 `[모델 제안 — 참고(작가 확정 지시 아님)]` 라벨로만 싣는다. 작가 지시는 예전 그대로.
  - `escape_directive`: 프롬프트 구획 구분자(`「」`·줄머리 `[섹션]`·`---`)를 무력화하고 2000자로 자른다.
    **내용을 검열하지는 않는다 — 경계만 지킨다.**
  - `book_canon.status`(approved|pending) 추가. 자동 승격은 **pending** 으로 저장하고,
    주입 쿼리(집필·퇴고·비평·바이블 제안·리포트)는 전부 `status='approved'` 만 본다.
    바이블 화면에 "승인 대기" 배지 + 승인 버튼(대기분을 위로 정렬).
  - 기존 자동 승격분(`source='writing'`)은 마이그레이션에서 pending 으로 내렸다 —
    **사람이 본 적 없는 문장들**이므로 앞으로의 주입은 승인을 거치는 편이 맞다.
- **검증**: 단위 1(모델 지시가 system 에 없고 user 에 라벨로 실리며 구분자가 이스케이프됨 +
  작가 지시는 예전대로 승격) + 통합 1(origin 기록·승인 버튼 노출·승인 전이).
  카나리(출처 분기 제거)로 확인했다.

## D-159: 응용 층을 포트 뒤로 — 유스케이스는 DB를 몰라야 테스트가 붙는다

- 2026-07-27
- 사용자 결정(2026-07-27): **아키텍처 부채 캠페인 지금 진행**(리팩터링 4차). 1단계.
- **문제**: `application/mod.rs` 주석은 *"도메인 포트에만 의존하고 구체 DB는 모른다"* 고 적혀 있는데,
  12개 파일 중 3개가 반례였다 — `reserve_booking.rs`(697줄, sqlx 25) / `promote_member.rs`(302줄, sqlx 13)
  / `merge_member.rs`(233줄, sqlx 12). **1,232줄 = 응용 층의 41.6%.**
  D-090 은 merge/promote 를 "D-088 명시 예외"로 판정했지만, 그 뒤 D-104 의 `reserve_booking.rs` 가
  **같은 패턴으로 새로 들어왔다** — 예외가 규범이 되는 중이었다.
- **비용은 문서 부정합이 아니라 테스트였다**: `AppState` 가 있어야 한 줄도 실행되지 않아,
  재고 보상·강등 분기·가격 스냅샷 같은 **오케스트레이션 규칙**이 전부 실 PostgreSQL 통합 테스트로만
  지켜졌다. 느리고, 실패해도 어디가 틀렸는지 좁혀지지 않는다.
- **결정**: 세 파일을 포트/어댑터로 뒤집는다. 기존 `place_order`/`write_post` 와 **같은 형태**를 쓴다
  (트레이트는 `application/`, 구현은 `infrastructure/`, 조립은 컴포지션 루트).
  - `BookingRepository` + `SqlxBookingRepository` — 트랜잭션·advisory lock 은 어댑터로.
    유스케이스는 "정원을 넘으면 안 된다"만 알고 지키는 수단(잠금)은 모른다.
  - `PromotionRepository` + `SqlxPromotionRepository` — 설정 조회·포인트 지급도 포트 뒤로.
    예전에는 `crate::handlers::setting_value`(**표현 층!**)를 불러 응용 → 표현 역전까지 있었다.
  - `MergeRepository` + `SqlxMergeRepository` — 이관 테이블 목록은 도메인 규칙이 아니라
    스키마의 사실이라 어댑터에 둔다(새 테이블이 생기면 거기만 본다).
  - 조립은 `AppState::bookings()`/`promotions()`/`merges()` — **AppState 가 유일한 접합점**이다.
    핸들러는 `state.bookings().slot(id)` 로 부른다.
  - `Slot`/`StayDay`/`MyBooking` 에서 `sqlx::FromRow` 를 뗐다(행 매핑은 어댑터의 매핑 전용 타입으로).
    `Serialize` 는 남긴다 — 템플릿·JSON 응답이 쓰는 표현 계약이고, 스키마와 달리 이 층의 것이다.
- **덤으로 닫힌 것**: 등업 이력 사유가 한국어 하드코딩이었다(`"자동 등업: {}"`, `'관리자 수동 강등'` —
  응용 층은 D-093 게이트의 사각지대). `ph.*` 네임스페이스로 옮기고 `humanize` 화이트리스트에 추가,
  회원 상세 화면이 **보는 시점 언어**로 렌더한다. 관리자가 직접 쓴 메모는 키가 아니라 원문 유지.
- **검증**: 새 단위 테스트 5건이 **DB·Redis 없이** 돈다 — 카운터 드리프트 보상 / 성공분 미복원 /
  1인 상한 조기 거절 / 취소 복원이 event·stay 로 갈림 / 등급가 스냅샷.
  카나리 3종(보상 제거·stay 분기 제거·등급가 무시)으로 전부 실패를 확인했다.
  `AppError` 에 `Debug` 를 붙였다(테스트가 `unwrap()` 으로 원인을 보게 — 응답 경로는 `IntoResponse` 만 쓴다).
  전체 스위트 714건 통과.
- **미해결로 남긴 것**: `promotion::auto_demote_on_reevaluate_when_toggle_on` 이 **간헐 실패**한다
  (전체 2회 중 1회, 표적 3회 중 1회). 이 변경 이전 HEAD 에서도 재현을 시도했으나 확정하지 못했고,
  `db`/`pool` 이 같은 풀이라(`lib.rs:472`) 풀 이동 가설도 성립하지 않는다 — **원인 미규명**.
  추정 후보를 검증 없이 고치는 대신(advisory lock 을 넣었다가 되돌렸다) 사실만 남긴다.
  확인된 인접 위험 하나는 기록해 뒀다: 관리자 설정 폼 POST 가 **체크박스 미포함 필드를 전부 "0" 으로
  재기록**하므로(`promotion_allow_demote` 포함), 병렬 러너로 바꾸면 즉시 깨진다.
  이 테스트가 92초인 것도 별개 문제다 — 재평가가 공유 테스트 DB 의 **전 회원**을 순회한다.

## D-160: 갓 파일 분해 — 파일이 아니라 **책임**으로 자른다

- 2026-07-27
- 사용자 결정(2026-07-27): 아키텍처 부채 캠페인(리팩터링 4차). 2단계.
- **문제**: 300줄 초과 41개 중 상위 4개가 각각 1,000줄 안팎이었다. 줄 수 자체보다,
  **한 파일 안에서 규칙이 서로 다른데 그게 안 보이는 것**이 문제였다:
  - `handlers/mod.rs`(738) — 미들웨어·렌더·페이저·메뉴·i18n·설정·헬스까지 **6개 책임**.
    하필 파생 사이트가 `handlers::{guard, page_context, render}` 로 임포트하는 지점이라,
    여기가 뚱뚱하면 "코어가 무엇을 제공하는가" 자체가 안 읽힌다.
  - `handlers/api/public.rs`(1,279) — `openapi` 하나가 263줄이고 게시판·상점·예약·책이 섞여
    "이 엔드포인트가 어떤 스코프를 요구하는가"를 보려면 파일 전체를 훑어야 했다.
  - `handlers/admin/members.rs`(1,033) — 계정·RBAC·등업·감사가 **각기 다른 권한 규칙**을 쓰는데
    한 파일이라 그 차이가 드러나지 않았다.
  - `handlers/admin/content.rs`(992) — 공통점이 "관리자가 본다"뿐, 요구 권한이 8종.
- **결정**: 기능 변화 0으로 책임별 분해. 기존 임포트 경로는 **재수출로 전부 보존**한다
  (D-081 — 파생 사이트가 쓰는 경로를 깨지 않는다).
  - `handlers/` → `middleware` / `context` / `render` / `errors` / `pager` / `ops` (mod.rs 738 → 65줄)
  - `api/public.rs` → `content` / `writes` / `shop` / `openapi` / `reserve` / `books` (+ 공용 페이징만 mod.rs)
  - `admin/members.rs` → `accounts` / `roles` / `promotion` / `audit_view`
  - `admin/content.rs` → `pages` / `reports` / `moderation` / `faq` / `inquiry` / `polls` / `promo` / `posts_bulk`
- **분해가 드러낸 것 2가지** (이게 분해의 값이다):
  - `actor_may_grant_group`(권한상승 차단선)이 역할 화면과 등업 화면 **양쪽에서 필요**했다.
    한 파일일 땐 그냥 private 함수였는데, 가르고 나니 "두 화면이 공유하는 보안 판정"임이 드러나
    `pub(super)` + 이유 주석으로 명시했다. 각자 판정하면 한쪽만 느슨해진다.
  - `admin/content.rs` 의 구역 주석 `// ----- WAF 관리 (D-040) -----` 아래에 있던 것은
    **FAQ 관리**였다(WAF 는 `admin/settings.rs`). 주석이 거짓말을 하고 있었다 — 사실로 고쳤다.
- **수치의 정직한 보고**: "300줄 초과 41개"는 **44개로 늘었다**. 1,000줄짜리 4개를 24개로 갈랐고
  그중 몇은 여전히 300줄대이기 때문이다. 줄인 것은 **최대 파일 크기와 응집도**이지 파일 개수가 아니다.
  `book/prompts.rs`(1,144)는 그대로 둔다 — 2차 점검이 "분해 불필요, D-103 모범 사례"로 판정했다.
- **검증**: 순수 이동이라 로직 변경 0. 전체 714건 통과, clippy 클린.

## D-161: 공개 표면을 계약으로 — 컴파일러가 파생 계약을 강제하게

- 2026-07-28
- 사용자 결정(2026-07-27): 아키텍처 부채 캠페인(리팩터링 4차). 3단계.
- **문제**: D-081 은 공개 API 를 좁게 정의했다(`SiteHooks`/`run()`/`build_app()`/재노출/
  `routes()`/`AppState 공개 필드`). 그런데 코어에는 `pub` 이 **892개**, `pub(crate)` 는 60개였다.
  **선언된 계약과 실제 결합면이 어긋나면 유예 정책이 작동할 수 없다** — 무엇을 바꿔도 되는지
  아무도 모르기 때문이다. 파생 사이트가 어디에 붙었는지 추적할 수단도 없었다.
- **먼저 측정했다**: `sites/*` 11벌이 실제로 임포트하는 것은 재노출 크레이트 10종 +
  `AppState`·`SiteHooks`·`DefaultSite`·`run`·`entities`·`handlers::{guard, page_context, render}`·
  `auth::current_user`·`error::Result`·`demo::seed_headless_api_client` — **10여 개**다.
- **결정**:
  1. **`tests/public_contract.rs` 신설이 핵심이다.** 통합 테스트는 코어를 외부 크레이트로
     링크하므로, 거기서 쓸 수 있는 것 = 파생 사이트가 쓸 수 있는 것이다. 11벌이 쓰는 형태를
     그대로 옮겨 놓았다. **이 파일이 깨지면 파생을 깨는 변경**(D-081 유예 절차), 안 깨지면
     좁혀도 되는 내부 구현. 좁히기보다 이 판정 기준을 만든 것이 이 결정의 값이다.
  2. 외부에서 전혀 쓰이지 않는 모듈 10개(`audit`·`crypto`·`infrastructure`·`media`·
     `moderation`·`observability`·`payments`·`permissions`·`points`·`seo`)를 `pub(crate)` 로.
  3. `handlers` 하위 30개 모듈을 `pub(crate)` 로. 파생이 쓰는 것은 재수출(`pub use`)뿐이라
     모듈을 닫아도 `handlers::{page_context, render}` 경로는 그대로 산다. `guard`(추출기)와
     통합 테스트가 경로로 참조하는 `ai`·`api` 만 공개 유지.
  - **`domain` 은 공개로 남긴다.** 순수 계층은 파생 사이트가 재사용하라고 만든 것이라
    (D-035/D-036) 좁히면 설계 의도와 어긋난다. 좁혔더니 dead_code 19건이 드러났는데,
    그건 별도 판단거리이지 표면을 닫을 이유가 아니다.
- **결과**: 밖에서 닿는 `pub` 항목 **1,336 → 743 (-44%)**. 텍스트상 `pub` 개수(892)는
  거의 그대로다 — 항목을 하나씩 고친 게 아니라 **모듈 경계를 닫았기** 때문이고,
  외부 도달 가능성이라는 실제 지표로 재야 의미가 있다.
- **표면이 가리고 있던 것 2건** (이게 좁히기의 부수 소득이다):
  - `moderation::is_negative_label` — 호출부가 없다. D-136 Phase 0(라벨 적재)까지만 구현했고
    추출기는 Phase 3라 **의도된 선행 구현**이다. 지우지 않고 `#[allow(dead_code)]` + 이유를 적었다
    (규칙이 `delete_action` 이 만드는 문자열과 어긋나면 아카이브가 통째로 무의미해진다).
  - `handlers::reserve::MyQuery.err` — 파싱만 하고 **읽는 곳이 없었다**. 예약 실패는 전부
    `/reserve/{id}?err=` 로 돌아가고 내 예매 목록으로는 오지 않는다. 잔재라 제거.
- **검증**: 카나리(`entities` 를 `pub(crate)` 로) → 계약 테스트가 `E0603` 로 실패, 되돌림.
  전체 715건 통과, clippy 클린.

## D-162: 갓 파일 분해 2차 + 품질 판정을 도메인으로

- 2026-07-28
- 사용자 결정(2026-07-27): 아키텍처 부채 캠페인. D-160 후속(잔여 대형 파일).
- **결정**:
  - `handlers/user.rs`(877) → `signup`/`session`/`profile`/`password`/`verify`.
    전부 "회원"이지만 **보안 규칙이 다르다** — 가입은 캡차·중복검사, 로그인은 무차별 대입
    스로틀, 재설정은 토큰 유효기간, 탈퇴는 유예 기간. `complete_login`(세션 고정 방지 +
    자동 로그인 + 장바구니 병합의 단일 경로)은 `session` 소유로 명시.
  - `handlers/shop.rs`(930) → `catalog`/`cart`/`order`/`review`. 넷은 **누가 쓸 수 있는지가
    다르다**(누구나 / 비회원 포함 / 회원 / 구매 확정자). 공유 헬퍼(장바구니 소유키·배송비·
    상태 표시명)만 `mod.rs` 에 남겼다.
  - `book/worker.rs` 는 **파일을 쪼개지 않았다**. 위에서 아래로 한 번 읽히는 단일 파이프라인이라
    나누면 흐름이 끊긴다. 대신 순수 판정만 `domain/writing.rs` 로 이관(1,045 → 890줄).
- **품질 판정을 문자열에서 열거형으로** (이 결정의 실질):
  `quality_check` 는 `"길이 부족"` 같은 **한국어 문자열**을 돌려줬고, 그 문자열이 두 갈래로
  갈렸다 — ① 교정 재생성 **프롬프트에 넣는 지시문** ② 화면 표시용 **i18n 키 매핑**.
  문자열 매칭이라 한쪽만 고치면 조용히 어긋났고, 그래서 "매핑 누락을 잡는 테스트"가 따로
  있어야 했다. `QualityIssue` 열거형으로 바꾸니 **컴파일러가 그 일을 대신한다**(match 누락 =
  컴파일 실패). 역할별로 파생 함수를 갈랐다: `i18n_key()`(도메인) / `quality_issue_phrase()`
  (`book/prompts.rs` — AI 대면 문구라 프롬프트 파일이 제자리다).
  부수 효과로 `domain/` 에 한국어 리터럴을 새로 들이지 않았다 (D-093 사각지대 회피).
  판정 두 갈래(절 내부 규칙 + 앞선 절 반복)도 `assess()` 하나로 합쳐 워커의 두 호출 지점이
  같은 함수를 쓰게 했다.
- **분해가 드러낸 것**: `handlers/shop.rs:104` 의 `/// 주문 상태 알림 (D-033)...` 문서주석이
  **`struct ProductRow` 를 설명하고 있었다** — 설명하던 함수는 D-140 에서 옮겨졌는데 주석만
  남아 엉뚱한 항목에 붙었다. 제거.
- **하지 않은 것**: `process_one`(272줄)의 단계 분리는 **미완**이다. 컨텍스트 수집 블록을 빼면
  15개 남짓한 값을 구조체로 넘겨야 하는데, LLM 오케스트레이션이라 단위 테스트가 없고 통합
  테스트로만 덮여 있다. 이득이 가독성뿐이라 위험 대비 값이 낮다고 판단해 남겼다.
- **검증**: 순수 이동 + 열거형 전환. 전체 716건 통과, clippy 클린.

## D-163: 선택 도메인 feature flag — 뼈대는 "필요한 것만" 가져가야 뼈대다

- 2026-07-28
- 사용자 결정(2026-07-28): 아키텍처 부채 A항목 착수. **개방 구조로**.
- **문제**: 코어 LOC 의 54%, 스키마 76테이블 중 39개(51%)가 **선택 도메인**이었다.
  블로그 하나 만드는 파생 사이트도 `book_plot_beats`·`shop_cart`·`reservation_seats` 를
  강제로 생성하고, 안 쓰는 라우트·관리자 화면·백그라운드 워커를 그대로 짊어졌다.
  D-026("여러 서비스의 뼈대")과 정면으로 어긋난다.
- **측정이 먼저였다**: 코드 결합이 실제로 얕았다 — 전 기능을 끈 빌드에서 컴파일 오류가
  **12개**뿐이었다(studio 는 `lib.rs` 1곳, shop 은 로그인→장바구니 병합 1곳).
  "구조적으로 막힌 게 아니라 그냥 안 한 상태"라는 점검 결론이 맞았다.
- **결정**: Cargo feature `shop`/`studio`/`reserve`/`wiki`. **기본값은 전부 켬**이라
  기존 파생 사이트·배포는 그대로 동작한다(비파괴, D-081).
  - 코드: 모듈 선언·라우터 merge·`AppState` 필드(`book_progress`·`reserve`)·워커 등록·
    관리자 라우트·공개 API 라우트를 `#[cfg]` 로. 체이닝 중간에는 `#[cfg]` 를 못 붙이므로
    라우터 조립을 `let r = ...;` 단계형으로 바꿨다.
  - **스키마까지 갈랐다 — 여기가 진짜 일감이다.** feature flag 만으로는 테이블이 안 준다.
    `0000_baseline.sql`(749줄/67테이블)에서 도메인 테이블을 `0000a_shop`/`0000b_wiki`/
    `0000c_studio` 로 분리하고, 러너에 `required_feature()` 매니페스트를 뒀다.
    꺼진 도메인은 **적용 이력조차 남기지 않는다** — 나중에 켜면 그때 만들어진다
    (건너뛴 게 아니라 아직 안 한 것).
  - `0016`(CHECK 제약)·`0017`(FK 인덱스)은 여러 도메인을 함께 건드려 최소 빌드에서
    없는 테이블에 ALTER 를 걸었다. 도메인별로 갈라 게이트를 붙였다.
  - 파일명은 `0100_` 이 아니라 `0000a_` 다 — 정렬이 곧 실행 순서라 `0100` 은 도메인
    ALTER(0002·0005…)보다 **뒤**에 실행돼 "테이블이 없다"로 깨졌다. 첫 시도에서 잡혔다.
- **검증(실 DB)**:
  - 전부 끔 → **53테이블**(shop 0 · wiki 0 · book 0 · reservation 0)
  - 전부 켬 → **80테이블**(shop 8 · wiki 2 · book 13 · reservation 3)
  - **기존 배포 DB 재현**: 구버전 이력 상태에서 새 러너 적용 → 이력 28→36, 테이블 80 유지
    (분리 파일이 전부 `IF NOT EXISTS`/`DROP … IF EXISTS` 라 no-op) — 흡수 절차 불필요
  - 기능 조합 7종 전부 clippy 클린, 기본 구성 전체 716건 통과
  - `sites/blog` 을 `default-features = false, features = ["redis"]` 로 전환해 실제로 동작 확인
- **주의(정직하게)**: cargo 는 워크스페이스 **한 번의 빌드 안에서 feature 를 합집합**한다
  (resolver 2 도 동일). `cargo build --workspace` 는 전부 켠 코어를 만든다 —
  절감은 `cargo build -p blog` 처럼 **사이트를 단독 빌드할 때** 생긴다(배포가 하는 방식).
- **아직 안 한 것**: 표면이 가리고 있던 dead code 로 드러난 `moderation::score_order_and_record`
  (상점 전용)는 `#[cfg]` 로 묶었을 뿐 호출부는 여전히 없다. `entities/` 는 게이팅하지 않았다 —
  구조체일 뿐이라 컴파일에는 무해하고, 파생 사이트가 참조할 수 있어 열어 둔다.

## D-164: 닫힌 열거 3개를 SiteHooks 로 개방 — D-146 보류 번복

- 2026-07-28
- 사용자 결정(2026-07-28): 아키텍처 부채 A항목 잔여. **D-146 의 ⏸️ 보류를 번복한다.**
- **번복 사유**: D-146 은 *"결제·OAuth 는 SiteHooks 로 가능하나 `Capability` 는 enum 이라
  타입 재설계 필요 — 반쯤 여는 것이 더 나쁨"* 이라고 판단했다. 그 판단의 전제는
  "`Capability` 를 열려면 파싱 경로 전체를 손대야 한다"였는데, 실제로 보니
  **`Access` 가 `HashSet<Capability>` 를 담고 있던 것이 원인**이었다. 판정은 어차피 키 비교라
  `HashSet<String>` 으로 바꾸면 파싱이 아예 필요 없어진다 — 재설계가 아니라 단순화였다.
  세 개를 함께 열 수 있게 되어 "반쯤 여는" 상황이 성립하지 않는다.
- **결정**: `SiteHooks` 에 확장점 3종(기본 구현 제공 → 파괴적 변경 아님, D-081 §2).
  - `payment_gateways()` — 코어(무통장·토스·포트원) 뒤에 사이트 PG 를 이어 붙인다.
  - `oauth_providers()` — 코어(카카오·네이버·구글) 뒤에. **데이터가 아니라 트레이트**인 이유는
    userinfo 응답 형태가 제공자마다 다르기 때문이다(카카오 `kakao_account.profile.nickname` /
    네이버 `response.nickname` / 구글 `name`). 메타데이터만 열면 파싱에서 다시 막힌다.
  - `extra_capabilities()` — `Capability::Site(&'static str)` 변형. 표시명은 사이트 i18n
    오버레이(D-146)의 `cap.<키>` 로 — **이미 있는 메커니즘을 그대로 쓴다**.
  - 세 레지스트리 모두 **기동 시 1회 조립**해 `AppState` 에 싣는다. 같은 id 는 **사이트가 이긴다**
    (코어 구현의 동작만 바꾸고 싶을 때).
- **함께 닫힌 것 3건**:
  - **D-090 회귀**: `registry()` 가 요청마다 `std::env::var("PAY_MOCK")` 를 읽었다. `Config.pay_mock`
    으로 옮겨 기동 시 1회만 읽는다 — "env 는 config 와 컴포지션 루트에만"이 다시 성립한다.
  - **D-093 사각지대**: `domain/access.rs` 의 `label()` 이 **한국어 19개**를 들고 있었다.
    화면은 이미 `cap.<id>` 카탈로그를 쓰고 있어 이건 잔재였다 — 함수를 지우고 `i18n_key()` 로.
  - **`Access` 가 모르는 권한을 버리던 문제**: 사이트 권한이 코어에는 미지의 문자열인데
    파싱 실패로 조용히 사라지면 **그 사이트의 가드가 통째로 무력화**된다. 키를 그대로 보존한다.
- **확장점을 실제로 써 보니 나온 결함**: `PaymentGateway::confirm` 시그니처에 `reqwest::Client`
  가 있는데 **재노출이 없어 파생 사이트가 타입을 이름 지을 수 없었다**. 열려 있다고 적혀 있어도
  구현할 수 없으면 닫힌 것이다 — `pub use reqwest` 추가. 계약 테스트를 실제로 구현해 보지
  않았으면 못 찾았을 종류다.
- **검증**: `tests/public_contract.rs` 에 세 확장점을 **실제로 구현**해 두었다(가짜 PG·제공자·권한).
  이게 컴파일된다 = 파생 사이트가 코어 수정 없이 확장할 수 있다.
  단위 테스트 4건 신설(사이트 권한 합류·미지 키 보존·슈퍼관리자 함의·문자열 왕복),
  카나리(미지 키를 버리는 예전 동작)로 확인. 전체 721건 통과, clippy 클린.
- **남은 한계**: 관리자 네비(`templates/admin/_nav.html`)는 코어 권한 키를 하드코딩해
  분기하므로, 사이트 권한은 **코어 네비에 자동으로 나타나지 않는다**. 사이트는 자기 라우트를
  자기 템플릿에서 렌더하므로 실사용에 막힘은 없지만, 네비의 데이터 주도화는 남은 일이다.

## D-165: 잔여 발견 일괄 수선 — 관리자 UI · DB · API 계약 · 테마 · 런타임

- 2026-07-28
- 사용자 결정(2026-07-28): 점검 잔여의 B묶음(손이 정해진 것) 진행.
- **관리자 UI 4건**
  - `toggle-admin` 에만 확인창이 없었다. 다른 파괴적 버튼엔 전부 있었고, 하필 이건
    **목록의 인라인 버튼**이라 오클릭 여지가 가장 크다(슈퍼관리자 승격/강등이 즉시).
  - `/admin/compose` 링크에 캡 조건이 없어 "FAQ 관리"만 가진 스태프에게도 보였다.
    핸들러는 `is_admin` 만 보므로 눌러도 튕긴다 — 권한상승은 아니지만
    **"보이는 메뉴 = 쓸 수 있는 메뉴"(D-048)가 깨진 유일한 지점**이었다. 노출을 가드에 맞췄다.
  - 예약 회차·위키 승인대기 목록이 `LIMIT 200` 고정이라 **201번째부터 에러도 없이 사라졌다**.
    무페이지네이션보다 나쁜 실패 모드다 — 페이저로 교체.
  - **수정 라우트가 아예 없던 5종**(팝업·배너·설문·상점 카테고리·예약 회차): 오타 하나 고치려면
    지우고 다시 만들어야 했고, 설문은 그 과정에서 **응답(득표)까지 사라졌다**.
    목록 인라인 폼으로 수정 경로를 열었다. 회차 수정에서 `kind`·`capacity`·좌석 구성은
    **일부러 뺐다** — 팔린 회차의 정원을 줄이면 초과 판매가 소급해 생긴다. 그건 새 회차의 일이다.
- **DB 2건** (마이그레이션 `0028`)
  - `moderation_events` 는 인덱스가 3개인데 관리자 목록이 **어느 것도 못 썼다**(선행 컬럼 불일치 +
    정렬 키가 표현식). 정렬 표현식을 그대로 담은 인덱스로 계획과 쿼리를 맞췄다.
  - FK 0개 → `board_id` 만 `ON DELETE SET NULL`. `actor_id`/`author_id` 는 **의도적으로 FK 없음**
    (D-005 의 명시적 예외): 회원이 탈퇴해도 "이 글은 스팸이었다"는 학습 라벨은 남아야 한다.
  - 감사 로그의 `($1='' OR action=$1)` 은 플랜 시점에 값을 몰라 인덱스를 막는다 — 두 갈래로 분기.
    **나머지 12파일의 같은 관용구는 그대로 뒀다**: 설정 테이블(FAQ·페이지·설문 등)은 수백 행이라
    순차 스캔이 정답이고, 인덱스가 오히려 손해다. 커지는 테이블(users·audit_log)만 고쳤다.
- **API 계약 4건**
  - `/api/site` 가 **세 문서 어디에도 없었다** — 프런트 10벌이 매 요청 호출하는 무인증 공개
    엔드포인트인데. openapi(경로 레벨 `servers` 오버라이드)·API.md·개발자 HTML 셋 다 추가.
  - 추출기 rejection(잘못된 쿼리·경로·본문)이 `text/plain` 으로 나가 **JSON 봉투를 우회**했다.
    같은 엔드포인트가 상황에 따라 다른 형태로 실패하면 클라이언트가 오류를 한 방법으로 못 다룬다.
    `api_error_envelope` 미들웨어로 통일.
  - `review_count` 가 총계가 아니라 **`LIMIT 30` 으로 잘린 페이지 길이**였다 → `COUNT(*)`.
  - `/reserve/events` 가 `SlotCard` 를 그대로 직렬화해 `queue_enabled`·`is_active` 까지 나갔다.
    더 나쁜 건 `Slot` 이 **서버 렌더 템플릿과 공유하는 타입**이라 필드를 하나 추가하면 공개 API
    응답이 조용히 바뀐다는 점 — 계약이 타입에 없었다. 전용 DTO 로 좁혔다.
- **테마 2건**: 패키지 zip 의 **전개 후 크기**를 아무도 안 봤다(업로드 상한은 압축 크기만 본다) —
  200MB·5000엔트리 상한을 **풀기 전에** 확인. 정적 자산은 `?v=` 캐시버스팅(D-051)이 있는데
  `Cache-Control` 이 없어 매번 재검증했다 — 캐시버스팅을 해 놓고 캐시를 안 시키면 반쪽이다.
- **런타임 1묶음**: 워커 7종이 **기동 즉시 동시에** 첫 틱을 돌아 재시작마다 커넥션·잠금 경합이
  한 점에 몰렸다. 이름 해시로 `[0, 주기/2)` 안의 **결정적** 지터(무작위가 아니라 재현 가능) +
  워커 시작 로그(관측성 0이던 지점).
- **검증**: 계약 테스트가 경로 레벨 `servers` 를 모르던 것도 함께 고쳤다(테스트의 스펙 이해가
  불완전했다). 단위 1건 신설(지터), 마이그레이션 0028 을 실 DB 로 확인. 전체 722건 통과, clippy 클린.

## D-166: 프런트·테마·문서 잔여 — 린트 게이트가 없으면 "접근성 100"은 스냅샷일 뿐

- 2026-07-28
- 사용자 결정(2026-07-28): 점검 잔여의 C묶음 진행. **이로써 14축 점검의 실행 가능한 항목이 종결된다.**
- **eslint + jsx-a11y 도입** (가장 값이 컸다)
  - `fronts/` 에 eslint 설정도 의존성도 **전무**했다. CI 는 `pnpm -r build`(=타입체크)만 봤는데,
    **접근성 결함은 타입 오류가 아니라서 안 잡힌다**. D-119 의 "접근성 100"은 그래서
    회귀 방지 없는 **스냅샷 시점 값**이었다.
  - 도입하자마자 **진짜 결함 3건**이 걸렸다:
    - `ui/components/button.tsx` — 내용 없는 앵커(`anchor-has-content`). **10벌 전부가 쓰는
      공용 컴포넌트**라 한 곳이 곧 모든 앱의 링크 접근성이었다. `children` 을 타입상 필수로.
    - `community`·`jobs` 의 `href="#"` 앵커 — 스크린리더엔 링크로 알려지는데 어디로도 안 간다.
      **없는 주소를 지어내는 대신** 의미에 맞는 `<button>` 으로 바꿨다(서버 flow 핸드오프가
      붙으면 링크로 되돌린다).
  - `jsx-a11y` 를 warn 이 아니라 **error** 로 둔다 — 경고는 쌓이기만 하고 아무도 안 고친다.
    지금 10벌이 통과하므로 여기서 막으면 새 결함만 걸린다.
- **JSON-LD 0건 → shop·jobs·realestate**: `generateMetadata` 로 OG/description 은 채웠지만
  검색엔진이 **구조화된 개체로 이해하는 경로**는 비어 있었다. 서버 렌더(트랙 A)는 D-041 에서
  이미 넣었으므로 두 트랙의 SEO 수준이 갈려 있었다. 빌더를 `@ondol/front-lib` 에 모았다.
- **`t()` 시그니처 수렴**: 10벌 중 community 만 커링이라 호출 형태가 달랐다. 같은 이름의 함수가
  앱마다 다르게 동작하면 앱을 옮겨 다니며 읽을 때 매번 시그니처를 확인해야 한다.
  `createDict<D>()` 한 벌로 수렴(38개 호출부 변환). 값 타입을 `string` 으로 좁히지 **않는다** —
  일부 사전이 보간 함수를 값으로 갖는다(첫 시도에서 forum 이 이걸로 깨졌다).
- **`themes/wiki` Tailwind 공회전**: `content` 글로브가 **존재하지 않는 디렉터리**를 가리켜
  `@tailwind` 두 줄이 0개 매치로 아무것도 만들지 않았다. 지우고 재빌드해 **출력이 바이트 단위로
  동일**함을 확인했다 — 공회전이라는 진단이 맞았다. 다른 순수 CSS 테마(`dark`·`default`·`forest`)도
  이 지시자가 없다.
- **CI 게이트 2종 추가**
  - `fronts` 잡에 `pnpm lint` — 타입체크로는 안 잡히는 것을 위해.
  - `themes` 잡 신설: 재빌드 후 `git diff --exit-code`. `themes/*/assets/style.css` 는 **빌드
    산출물인데 커밋돼 있고 런타임이 그대로 서빙**한다 — 소스만 고치고 재빌드를 잊으면 화면과
    소스가 갈라진 채 머지된다. 지금 git-clean 이지만 그걸 지킬 장치가 없었다.
- **`OPERATIONS.md` 표기 정정**: CVE 스캔이 `audit` 잡이라 적혀 있었으나 D-134 에서 `cargo-deny`
  로 통합됐다. **잡 이름이 다르면 CI 실패를 문서에서 못 찾는다.**
- **함께 정리**: `sites/jobs` 의 내부 헬퍼 직접 import 는 **D-161 이 이미 해소**했다 —
  그 임포트가 곧 `tests/public_contract.rs` 가 선언한 공개 계약이고, 코어가 시그니처를 바꾸면
  jobs 보다 계약 테스트가 먼저 깨진다.
- **검증**: eslint 통과, 10벌 빌드 통과, 테마 재빌드 diff 없음, Rust 722건 통과.

## D-167: E2E 는 UI 계약이다 — 화면을 바꾸면 같은 커밋에서 스펙도 바꾼다

- 2026-07-28
- **계기**: D-166 push 후 CI `e2e` 잡 7건 실패. Rust 722건·clippy·fronts·themes 는 전부 초록이었다 —
  **브라우저에서만 보이는 계약**이 깨진 것이라 다른 게이트가 하나도 못 잡았다.
- **원인은 3건, 나머지 4건은 그 파급**이었다:
  - **D-165 인라인 수정 폼**: 팝업·배너·설문의 제목 칸이 텍스트에서 `<input value=...>` 로 바뀌었다.
    `tr:has-text("제목")`·`getByText(제목)` 는 **input 의 value 를 텍스트로 보지 않는다** → 행을 못 찾아
    생성 확인과 삭제가 실패. 스펙을 `tr:has(input[value="..."])` 로 옮겼다.
  - **D-147 클라이언트 인증**: `introspect`·`revoke` 가 `client_id/secret` 을 요구하게 됐는데
    스펙은 여전히 토큰만 보냈다 → 401 의 `{error:...}` 를 `.active` 로 읽어 `undefined`.
    인증을 붙이고, **인증 없는 호출이 401 인지도 함께 단언**한다(그 보안 결정 자체가 회귀 대상이다).
  - **D-151 메일 템플릿**: 제목·본문이 **둘 다** 있어야 저장된다. 스펙은 제목만 채워 저장했다.
- **파급 4건이 더 중요하다**: 설문·팝업이 삭제되지 않고 **DB 에 남아** 뒤 테스트의 홈 화면을 오염시켰다.
  남은 팝업 레이어(`position:fixed; inset:0`)가 헤더 로그아웃 클릭을 **가로채** remember-me 가 죽고,
  남은 설문 박스의 로그인 링크가 profile 의 `a[href="/login"]` 을 **strict mode 위반**으로 만들었다.
  워커 1·순차 실행이라 **한 스펙의 정리 실패가 그대로 다음 스펙의 실패**가 된다 —
  E2E 실패 목록은 원인 수보다 항상 길게 보인다. 실패를 셀 게 아니라 **먼저 깨진 것**을 찾아야 한다.
  profile 의 단언은 의도가 "헤더에 로그인 링크"였으므로 `header` 로 한정했다(홈 본문 위젯과 무관해진다).
- **함께 고친 서버 결함 1건**: 메일 템플릿 저장이 **한쪽만 채워지면 아무것도 안 하면서
  "저장했습니다"** 를 띄웠다. 관리자는 반영된 줄 알고 화면을 떠난다 — D-101 이 정리한
  "삼켜지는 실패"와 같은 부류다. 이제 저장·삭제일 때만 성공을 말하고, 반쪽 입력은
  `adm.msg.tpl_need_both` 로 거절 사유를 밝힌다(카탈로그 3종 + `.error` 렌더).
- **규율**: 관리자 목록의 표시 방식을 바꾸는 커밋은 **같은 커밋에서 e2e 스펙을 함께 고친다.**
  로컬 검증은 dev DB 가 아니라 **신선 DB + `ADMIN_INITIAL_PASSWORD=admin123`** 로 해야 CI 와 같아진다
  (dev DB 로 돌리면 관리자 로그인부터 어긋나 실패 양상이 CI 와 달라진다).
- **검증**: 신선 DB 로 전체 129건 — 126 통과 / 3 skip(IMAP 미설정) / 0 실패. Rust 전체 통과, clippy 클린,
  `scripts/preflight.sh` 통과.

## D-168: 게이트는 자기 일로만 실패해야 한다 — cargo-deny 를 Docker 액션에서 바이너리 설치로

- 2026-07-28
- **계기**: D-167 push 후 `deny` 잡 실패. 정책 위반은 **0건**이었고, 실패 지점은 검사가 아니라
  `Build EmbarkStudios/cargo-deny-action@v2` — 액션이 매 실행마다 Docker Hub 에서 베이스 이미지
  (`rust:1.85.0-alpine3.20`)를 당겨 컨테이너를 빌드하는데 그 요청이 i/o timeout 났다(재시도도 실패).
  같은 커밋을 재실행하니 그대로 통과했다 — **공급망 상태가 아니라 Docker Hub 상태를 본 것**이다.
- **결정**: `taiki-e/install-action@cargo-deny` 로 미리 빌드된 바이너리를 받아 `cargo deny check` 를
  직접 실행한다. 검사 자체는 로컬 계산이므로 컨테이너 빌드라는 **일과 무관한 실패 경로**를 없앤다.
  `coverage` 잡이 `cargo-llvm-cov` 를 받는 방식과도 같아져 워크플로 안에서 설치 방식이 하나가 된다.
- **왜 중요한가**: 게이트가 자기 일과 무관한 이유로 빨개지면 **빨간 CI 를 무시하는 습관**이 든다.
  그 습관은 진짜 위반이 섞여 들어오는 날 정확히 같은 모양으로 나타난다.
  재실행으로 넘어가는 건 그 순간을 넘길 뿐 원인을 남긴다.
- **검증**: 로컬에서 동일 명령(`cargo deny check advisories licenses bans sources`) 통과 —
  `advisories ok, bans ok, licenses ok, sources ok` (cargo-deny 0.20.2). 실패했던 잡 재실행도 통과.

## D-169: 채팅 백엔드 — 그룹이 기본이고, 1:1 은 참여자 2명인 대화다

- 2026-07-28
- **계기**: Phase 16(D-137) 착수. 기존 쪽지(`messages`)는 `sender_id`/`receiver_id` 고정 1:1 이라
  참여자가 셋이 되는 순간 구조가 깨진다 — 그래서 확장이 아니라 **신규 스키마**로 갔다
  (`chat_conversations`/`chat_participants`/`chat_messages`/`chat_push_tokens`, feature `chat`).
- **1:1 은 특수 케이스다**: `direct_key = 'min:max'` UNIQUE 가 같은 두 사람의 대화를 하나로 묶는다.
  응용에서 "있으면 재사용"을 먼저 확인해도 **동시에 누른 두 사람**은 응용으로 못 막는다 —
  `ON CONFLICT DO NOTHING` + 재조회로 DB 가 승부를 낸다(D-138 의 "DB 방어선"과 같은 자리).
- **도메인으로 끌어올린 규칙 6가지** (핸들러 if 문으로 흩어지면 경로마다 답이 달라진다, D-084):
  참여자 정규화(나 포함·중복 제거·상한 100) / 초대·내보내기 권한(그룹 방장만, direct 는 참여자 고정) /
  **방장 승계**(방장이 나가면 가장 먼저 들어온 남은 참여자, 아무도 없으면 대화 정리) /
  읽음 커서 단조 증가 / **커서 상한**(존재하는 마지막 메시지) / 안읽음 판정.
- **읽음 커서에 상한을 둔 이유**: 클라이언트가 보낸 `up_to_message_id` 를 그대로 믿으면
  `i64::MAX` 한 번으로 **앞으로 올 메시지까지 미리 읽음** 처리된다 — 그 대화는 영영 배지가 안 뜬다.
  후퇴 금지는 도메인 규칙이지만 동시 요청이 순서를 뒤집을 수 있어 **쓰기 SQL 에도 `GREATEST`** 를
  건다(검사와 쓰기를 한 문장으로 — D-152).
- **실시간은 PSA 포트**(`RealtimeBus`): 기본 `PgListenNotifyBus`(LISTEN/NOTIFY, `sqlx` 에 이미 있어
  **새 의존 0**), `REDIS_URL` 이 있으면 `RedisPubSubBus`, 있는데 feature 가 없으면 **기동 실패**
  (조용한 강등 금지 — `reserve::from_config` 와 같은 정책). 실시간을 Redis 에 묶으면 채팅을 쓰는
  파생 사이트마다 Redis 가 필수가 되어 뼈대 성격(D-026)에 역행한다. PG 도 Redis 도 발행자 자신에게
  되돌려주므로 봉투에 `origin` 을 실어 **자기 메아리를 버린다**(없으면 같은 메시지가 두 번 뜬다).
- **WS 는 읽기 전용**이다. 소켓으로 쓰기를 허용하면 스코프·감사 로그·멱등을 지나지 않는
  **두 번째 쓰기 경로**가 생긴다. 전송·읽음은 REST 만 받는다. 참여 여부는 이벤트마다 DB 를 치는
  대신 30초 캐시 — 매번 치면 그룹 하나가 참여자 수만큼 쿼리를 만들고, 캐시만 믿으면 내보내진
  사람이 계속 받는다.
- **채팅은 사용자 위임 토큰 전용**(`403 user_token_required`). 앱 토큰(client_credentials)에는
  "나"가 없어, `actor_user_id` 로 서비스 회원을 대신 세우면 **서비스 계정이 남의 대화에 글을 쓴다**.
  스코프는 `message:read`(읽기) / `message:write`(승인 필요한 쓰기 스코프와 동급).
- **PKCE 는 이미 있었다** — D-147 이 `client_type='public'` 처리를 넣어 M1 백엔드 몫은 확인으로 끝났다.
- **문서는 같은 커밋에서**(D-137 §6): `openapi.json` 10경로 + `templates/developer/docs.html` 블록 +
  i18n 40키(ko/en/ja). 계약 테스트가 라우터↔명세↔HTML 을 대조하므로 빠뜨리면 CI 가 잡는다.
  이때 `openapi` 의 단일 `json!` 이 매크로 재귀 한도(128)에 걸려 `recursion_limit = "512"` 로 올렸다.
- **검증**: 도메인 단위 16건 + 통합 12건 신규, 워크스페이스 전체 통과(도메인 430건 포함),
  clippy 클린(`--workspace --all-targets -D warnings`), `--no-default-features --features blog`
  (채팅 없는 파생)와 `--features chat` 양쪽 빌드 확인.
- **남은 것**: 푸시 발송 워커(M5)와 Expo 앱(M0/M2~M6). 앱은 **서버 연결 없이 화면부터** 만든 뒤
  API 를 붙인다(사용자 지시) — 화면 계약이 먼저 서면 붙이는 일이 단순해진다.

## D-170: 채팅 앱은 화면부터 — 서버 없이 도는 화면이 계약을 먼저 세운다

- 2026-07-28
- **계기**: D-169 로 백엔드가 서자마자 앱(M0)을 시작했는데, 사용자 지시는 "우선 서버랑 연결하지 말고
  프런트 화면부터"였다. 이 순서에는 실익이 있다 — **화면이 무엇을 필요로 하는지 먼저 드러나야**
  API 를 붙이는 일이 단순해지고, 붙이기 전에는 로그인·토큰·네트워크 오류에 발이 묶이지 않는다.
- **경계는 한 겹**: `src/data/chatClient.ts` 가 화면과 서버 사이의 유일한 통로다. 목업(`mockDb.ts`)이
  **서버 DTO 그대로**(`src/api/types.ts` = 백엔드 응답 계약) 만들어 내므로, 연결 시 바뀌는 것은
  이 파일 하나이고 화면·훅은 손대지 않는다. 목업도 서버와 **같은 규칙**을 흉내 낸다
  (direct 중복 없음·읽음 커서 단조·방장 승계) — 화면이 "서버가 붙으면 달라지는 동작"에 기대지 않게.
- **gluestack-ui v2 를 지금 쓰지 않는다** (D-137 #3 유보): 그 라이브러리는 CLI 가 컴포넌트를 프로젝트로
  복사해 넣는 방식이라 화면부터 보려는 단계에서 설치 자체가 관문이 된다. 대신 nativewind +
  `src/ui/` 얇은 래퍼로 간다 — 전부 한 파일이라 나중에 갈아끼워도 화면 코드는 그대로다.
- **gifted-chat 도 지금은 아니다**: `react-native-keyboard-controller`(네이티브 모듈)를 끌어와
  **dev build 가 있어야 돈다**. 지금 목적은 Expo Go·웹에서 즉시 보는 것이라 뒤집힌 FlatList 로
  직접 그렸다(말풍선 레이아웃은 대화방 파일 하나에 있다). 성능·기능이 필요해지면 그때 교체한다.
- **앱에도 i18n 규약을 적용한다** (D-093): 화면에 한국어를 직접 쓰지 않고 ko/en/ja 카탈로그 키로
  쓴다. 라이브러리 없이 타입으로 키 파리티를 강제했다 — 카탈로그가 하나라도 빠지면 컴파일 실패.
- **~~데이터 소스를 설정 화면에 밝힌다~~ → 번복 (2026-07-28, 사용자 결정)**: 화면에서 "목업"
  표기를 전부 뺐다(로그인 안내문·설정의 "데이터 소스" 절). 근거: **화면 검토가 목적이면 화면은
  실제 제품과 같아야 한다** — 검토자가 보는 것이 최종 제품의 모습이어야 판단이 성립한다.
  D-157(껍데기 금지)은 **운영 중인 시스템이 사용자에게 거짓을 말하지 않는다**는 규칙이지,
  개발 단계의 화면에 개발 상태를 새기라는 요구가 아니다. 지금이 목업이라는 사실은
  `apps/chat/README.md` 첫 줄과 `chatClient.IS_MOCK` 에 남아 있고, **서버를 붙이기 전에는
  아무에게도 배포되지 않는다**. 실사용자에게 나갈 때는 목업이 아니라 실제 API 가 물려 있다.
- **CI 게이트를 같이 넣었다**(`chat-app` 잡, `tsc --noEmit`): 앱이 목업 단계여도 `src/api/types.ts` 가
  서버와 어긋나는 것은 게이트가 없으면 아무도 모른다. fronts 잡을 늦게 만든 실수(D-138)를 반복하지 않는다.
- **검증**: `npx tsc --noEmit` 통과, `npx expo export --platform web` 번들 성공(CSS 11KB + JS),
  브라우저로 6화면 전부 확인 — 로그인 → 목록(안읽음 배지 2·2, 탭 배지 4) → 대화방(날짜 구분선·
  말풍선·전송 반영) → 대화 정보(멤버라서 초대 불가 안내) → 새 대화(검색·선택 칩) → 설정(언어 즉시 전환).
- **후속 수정 — RN 의 flexShrink 기본값은 0 이다**: 긴 메시지가 `max-w-[78%]` 를 무시하고 한 줄로
  뻗어 화면 밖으로 잘렸다(실기기 iOS·Android 양쪽). 웹 CSS 는 flex item 이 `flex-shrink:1` 이라
  같은 코드가 브라우저 감각으로는 맞아 보이지만, RN 은 **0** 이라 말풍선이 줄어들지 않는다 —
  줄어들 수 있어야 비로소 안쪽 Text 가 줄바꿈한다. 말풍선에 `shrink`, 옆의 시각 라벨에 `shrink-0`
  (없으면 시각이 "오후 / 07:06" 으로 접힌다). 같은 부류로 multiline 입력창에 `max-h-32` 를 걸었다 —
  상한이 없으면 긴 초안이 화면을 통째로 먹어 메시지가 안 보인다.
- **후속 수정 — iOS 전용 결함 2건**: (1) 대화방의 뒤로가기 라벨이 `(tabs)` 로 나왔다.
  iOS 네이티브 스택은 **이전 화면의 title** 을 back 라벨로 쓰는데 탭 그룹에 title 이 없어
  세그먼트 이름이 그대로 샜다 — `headerBackTitle` 을 언어별 문구(`nav.back_to_list`)로 못박았다.
  (2) 입력바가 화면 맨 아래에 붙어 홈 인디케이터·곡률에 잘렸다. 네이티브 스택은 **상단만**
  안전영역을 처리하고 하단은 화면 몫이다 — `useSafeAreaInsets().bottom` 을 입력바(와 대화 정보
  목록 끝)에 더한다. `Math.max(inset, 8)` 이라 안전영역이 0 인 기기(Android)는 기존 여백 그대로다.
  키보드가 올라오면 그 자리를 키보드가 덮으므로 안전영역을 빼야 빈 띠가 안 생긴다(키보드 리스너).
  **둘 다 웹으로는 검증할 수 없는 수정이다** — 웹 헤더는 back 라벨을 아예 그리지 않고, 데스크톱 웹은
  안전영역이 항상 0 이라 그 코드 경로가 타지 않는다. 그래서 **실기기 확인을 사용자에게 맡겼고,
  iOS 에서 두 건 모두 정상 동작을 확인받았다**(2026-07-28). 웹으로 닫히지 않는 검증은
  "아마 될 것"으로 남기지 말고 누가 어디서 확인했는지까지 적는다.
- **남은 것**: PKCE 로그인 연결 · `httpClient` 작성 · WS 구독 · 푸시(M5). README 에 순서를 적어 뒀다.

## D-171: 채팅 Phase 2 — 메신저가 되려면 대화만으로는 모자라다

- 2026-07-28
- **계기**: D-169·D-170 으로 "대화를 주고받는다"까지는 됐는데, 그것만으로는 아무도 쓸 수 없다는
  판단이 섰다. 상대를 **찾을 방법**(친구), 당했을 때 **막을 방법**(신고·차단), 지울 방법, 사진 보낼 방법이
  없다. 범위를 Phase 2 로 묶어 스펙을 확정했다 — 전체 명세는 `docs/CHAT-APP-PLAN.md` §11.
- **순서를 뒤집는다: 화면 전량 완성 → 그 다음 연결** (사용자 결정). D-170 의 근거가 그대로 확장된다 —
  화면이 무엇을 필요로 하는지 먼저 드러나야 붙이는 일이 단순해진다. 대가는 **목업 드리프트**이므로
  네 겹으로 막는다: (1) 스키마·API 를 화면보다 먼저 문서로 확정(§11 이 그 확정본이고 목업은 그것을
  구현한다), (2) 화면은 `src/api/types.ts` 외 타입 금지, (3) 목업의 도메인 규칙을 서버 `domain/chat.rs` 와
  **같은 함수명**으로 `src/data/rules.ts` 에 둬 대조 가능하게, (4) CI `tsc` 게이트 유지.
- **로그인은 앱 안에서 받되 ROPC 는 쓰지 않는다**: 브라우저 왕복(RFC 8252)의 이점은 *서드파티에
  비밀번호를 주지 않는 것*인데 이 앱은 **1st-party** 라 그 이점이 성립하지 않는다 — 남는 건 왕복 비용뿐.
  그렇다고 OAuth 2.1 이 폐기한 `grant_type=password` 를 뼈대에 심으면 파생 사이트가 전부 물려받으므로,
  **1st-party 전용 `POST /api/v1/auth/login`** 을 따로 둔다. 자격은 `api_clients.first_party` 새 컬럼으로
  판정한다 — `client_type`(confidential|public)은 **시크릿 보유 여부**의 축이고 신뢰 여부와 직교하므로
  거기에 값을 더하지 않는다. **소셜(D-087)은 계속 브라우저 왕복** — 우리가 만질 수 없는 비밀번호다.
- **Apple 로그인은 기능이 아니라 심사 통과 조건이다**: App Store 가이드라인 **4.8** 은 소셜 로그인을
  제공하는 앱에 동등한 프라이버시 보호 수단을 함께 요구한다 — 카카오·네이버·구글을 넣는 순간 걸리고,
  **없으면 리젝된다**. 함께 걸리는 **5.1.1(v)**(앱 내 계정 삭제) 때문에 탈퇴 화면도 필요하다 —
  현재 탈퇴는 웹에만 있다(§11-4 2-12 신설). 기술적으로 Apple 은 **기존 `OauthProvider` 트레이트에 안 맞는다**:
  `client_secret` 이 정적 문자열이 아니라 개인키로 서명한 **ES256 JWT**(6개월 만료)이고, **userinfo
  엔드포인트가 없어** id_token 클레임에서 뽑아야 하며, scope 요청 시 콜백이 **form_post(POST)** 로 온다.
  → 공용 트레이트를 넓히지 않고 **Apple 만 별도 핸들러**로 둔다(하나뿐인 예외를 위해 트레이트를 넓히면
  나머지 셋이 쓰지 않는 구멍이 계약에 남는다 — D-161). 앱은 네이티브 시트의 `identity_token` 을
  `POST /api/v1/auth/social/apple` 로 보내고 서버가 **JWKS 서명 검증**을 한다 — 디코드만 하고 믿으면
  누구나 남의 계정으로 로그인한다. 계정 매칭은 이메일이 아니라 **`sub` 기준**이다(Private Relay 주소는
  이메일 병합의 근거가 될 수 없다 — D-087 의 "이메일은 표시용" 정책이 여기서 필수가 된다).
  **이름·이메일은 최초 1회만 오므로** 그 응답의 저장 실패를 삼키면 영영 못 받는다.
- **Apple 에서 D-170 의 "네이티브 모듈 없음"이 처음 무너진다**: `expo-apple-authentication` 은 Expo Go 에서
  돌지 않고 dev build 를 요구한다. 그래서 **M7 에서는 버튼 자리와 흐름만 목업으로 두고 실제 연동은
  M9(연결) + dev build 부터** 한다 — 화면 단계의 "즉시 확인 가능"을 Apple 하나 때문에 통째로 포기하지 않는다.
- **친구는 승인제(요청→수락)**: 즉시 추가(카톡식)는 전화번호부처럼 *이미 아는 사이*라는 외부 근거가
  있을 때 성립하는 모델인데 여기엔 그 근거가 없다 — 아이디 검색만으로 일방 연결이 되면 스팸의 입구가
  그대로 열린다. 관계는 **행 하나**(`pair_key` UNIQUE, D-169 `direct_key` 와 같은 DB 방어선)로 두고
  방향은 `requester_id` 가 갖는다. 양방향 미러링은 읽기가 빠르지만 두 행이 갈라지면 어느 쪽이
  진실인지 코드가 답하지 못한다. **교차 요청은 즉시 성립**(서로 요청해 놓고 둘 다 기다리면 안 된다),
  **거절은 행을 남긴다**(지우면 즉시 재요청이 가능해 거절이 무의미해진다).
- **신고와 차단은 짝이다**: 신고만 있으면 처리될 때까지 계속 당하고, 차단만 있으면 가해자가 다음
  사람에게 간다. 신고의 핵심은 **스냅샷**이다 — Phase 2 에서 메시지 삭제가 생기므로 신고 직후 지우면
  증거가 사라진다. 신고 시점 본문 ±5건을 JSONB 로 박제하고 `message_id` 에 **FK 를 걸지 않는다**
  (원본 삭제가 신고를 지우면 안 된다). 동시에 이것이 **프라이버시 경계**다 — 관리자는 사적 대화
  전체가 아니라 신고된 구간만 본다. 기존 `reports` 테이블은 `post_id`/`comment_id` 전용이라 재사용하지
  않는다(컬럼을 더 붙이면 게시판 신고와 채팅 신고가 섞여 어느 쪽 규칙도 흐려진다).
  **차단은 상대에게 알리지 않는다** — 알리면 우회 계정을 만들라는 신호가 된다.
- **초대 링크의 만료는 필수다**(`expires_at NOT NULL`, 기본 7일): 무기한 링크는 유출됐을 때 회수 수단이
  링크 폐기밖에 없다. 사용 횟수 상한·폐기·사용 기록(`chat_invite_uses`)을 함께 둔다.
- **공개 채널이 열람 범위 결정을 강제했다**: 지금은 초대된 사람이 가입 전 대화를 **전부** 본다. 사적
  그룹은 그게 자연스럽지만 공개 채널에선 곤란하다 → `history_visibility('all'|'since_join')`,
  기본은 direct·group `all` / channel `since_join`.
- **보존 정책의 기본값은 "아무것도 지우지 않는다"**(`chat_retention_days=0`): 뼈대가 파생 사이트의
  데이터를 임의로 지우면 안 된다. 대화별 설정은 **전역보다 짧게만** 가능하다 — 운영자가 정한 상한을
  방장이 개별적으로 뚫으면 정책이 정책이 아니다. **신고 스냅샷은 보존 기간의 예외**(증거)이되 영구는
  아니고 별도 기간(기본 365일)을 따른다. 보존이 켜진 대화는 **"N일 후 삭제됩니다"를 항상 표시**한다 —
  지워지는데 알리지 않으면 사용자는 그것을 사고로 여긴다(D-157). 읽음 커서가 삭제된 메시지를 가리켜도
  무해하다(정수 비교라 대상 행의 존재를 요구하지 않는다 — D-169 의 단조·상한 규칙 그대로 성립).
- **전송 멱등키를 지금 넣는다**(`client_message_id` + `UNIQUE(conversation_id, client_message_id)`):
  오프라인 재시도 큐를 붙이는 순간 중복 전송이 생기고, 그때 넣으면 이미 쌓인 메시지가 있다(D-148 선점).
- **Tier 2 전량 착수 + 그 과정에서 드러난 API 공백**: 그룹 **제목 변경 엔드포인트가 없다**(생성 시에만
  title 지정). 라우트 12개 전수 확인으로 발견 — `PATCH /chat/conversations/{id}` 를 신설한다.
- **문서 수선 1건**: `apps/chat/README.md` 가 D-170 **번복 이전** 문장("설정 화면이 목업이라고 밝히므로")을
  그대로 두고 있었다. 코드는 번복을 반영했는데 문서만 옛 사실을 말하고 있었다 — 정정.
- **마일스톤**: M7 화면(목업) → M8 백엔드(병행 가능) → **M9 연결(M7 완료 후)** → M10 배포.
- **계정 삭제는 웹 탈퇴와 같은 동작이다**(소프트 삭제 + 유예, `withdraw_grace_days=0` 이면 즉시 하드).
  앱만 다르게 두면 어느 쪽이 회사의 정책인지 답할 수 없게 되므로 `WithdrawService` 를 그대로 쓴다.
  그 과정에서 **심사를 막는 결함**을 찾았다 — `withdraw()` 가 비밀번호 검증을 요구하는데 소셜 가입
  회원은 무작위 UUID 비밀번호가 들어가므로(`social.rs`) **탈퇴가 아예 불가능하다**. Apple 로그인을
  넣는 순간 그 사용자가 생기고 5.1.1(v)는 정확히 그 사용자에게 삭제 수단을 요구한다. 웹에도 있는
  결함이라 앱만 고치면 정책이 또 갈라진다 → 재인증을 비밀번호/소셜 재인증/최근 로그인 중 하나로
  일반화한다(§11-4-A). 더불어 **유예 중 로그인의 조용한 철회**는 앱에서 명시적 확인으로 바꾼다 —
  로그인이 곧 복구 동의는 아니고, 심사에서 "삭제가 아니라 비활성화"로 읽힐 여지가 있다.
- **남은 것**: 구현 전량. 이 결정은 스펙 확정까지이며 코드는 아직 없다.

## D-172: 가입 경로와 디바이스 — 기록하지 않은 것은 나중에 복원할 수 없다

- 2026-07-28
- **계기**: D-171 로 앱 로그인·Apple 을 설계하다 보니 두 공백이 드러났다. (1) `users` 에는 `signup_ip`
  뿐이라 **웹 가입과 앱 가입이 구분되지 않고**, 소셜은 `user_identities` 로 짐작할 수 있지만
  제공자를 나중에 추가 연결하면 최초 경로를 알 수 없다. (2) 앱은 **기기가 여럿**인데 기기라는 개념이
  아예 없어서 "폰을 잃어버렸으니 그 기기만 끊는다"가 불가능하다.
- **§11(채팅 Phase 2)보다 먼저 한다**: 가입 경로는 **소급이 안 되는 데이터**다. 나중에 붙이면 그때까지
  가입한 회원의 경로는 영영 알 수 없다. 스키마를 먼저 세우는 편이 싸다.
- **채널은 닫고 제공자는 연다**: `signup_channel` 은 CHECK 로 다섯 값에 가둔다(오타 하나가 통계를
  망친다). `signup_provider` 는 닫지 않는다 — 파생 사이트가 `SiteHooks::oauth_providers()` 로 제공자를
  더하므로(D-164) 닫힌 열거가 그 확장을 그대로 막는다. **같은 테이블의 두 컬럼이 반대 정책을 갖는
  이유는 확장 지점이 한쪽에만 있기 때문**이다.
- **백필은 짐작이 아니라 근거로**: `user_identities.created_at` 이 가장 이른 행의 제공자를 가입 제공자로
  본다(최초 연결 = 가입 경로인 경우가 대부분). identity 가 없으면 `local`, 채널은 전부 `web` —
  앱이 없던 시절이므로 이건 짐작이 아니라 사실이다.
- **`user_devices` PK 를 `(user_id, device_id)` 로 둔다**: `device_id` 는 **클라이언트가 주장하는 값**이다.
  전역 UNIQUE 로 두면 남의 device_id 를 주장해 그 행을 건드릴 수 있다. 회원 스코프에 가두면 주장으로
  벌어질 최악이 "내 목록에 이상한 줄 하나"로 끝난다.
- **기기 폐기는 토큰 폐기까지 같은 트랜잭션에서** 한다. 목록의 "로그아웃"이 실제로 끊지 못하면 그
  화면은 거짓말이다(D-157). 그래서 `api_tokens.device_id` 를 연결고리로 둔다.
- **푸시 토큰과 합치지 않는다**: `chat_push_tokens` 는 feature `chat` 뒤(D-163)이고 `user_devices` 는
  코어다 — 채팅을 안 쓰는 파생도 기기 관리는 필요하다. 통합 대신 `device_id` 로 잇는다.
- **웹 세션은 1차에서 뺀다**: `tower_sessions` 의 PostgresStore 가 소유하는 불투명 테이블이라 기기
  정보를 얹으려면 **남의 스키마를 건드려야 한다**. `platform` 에 `'web'` 을 열어두되 채우지 않는다.
- **`last_seen_at` 은 15분 스로틀**: 매 요청 갱신하면 읽기 위주 테이블이 쓰기 폭증한다.
- **남은 것**: 구현 전량. 스펙은 `CHAT-APP-PLAN.md` §12, 구현 후 구조 설명은 ARCHITECTURE.md 로 옮긴다.

## D-173: 업로드 오브젝트 스토리지 — 저장을 옮기면 서빙도 함께 옮겨간다

- 2026-07-28
- **계기**: Phase 18-A. `FileStore` 트레이트(D-082)는 있는데 구현이 `LocalFileStore` 하나뿐이라
  다중 인스턴스 배포가 **NFS 공유 마운트를 강제**받았다 — 마운트가 까다롭거나 불가한 런타임은
  배포 선택지에서 아예 빠진다.
- **`object_store` 크레이트를 고른 이유**: 특정 클라우드에 묶이지 않기 위해서다(사용자 방침).
  `aws` feature 하나로 S3 와 **S3 호환 전부**(R2·MinIO·Wasabi·Ceph·GCS interop)를 덮고,
  네이티브 GCS/Azure 가 필요해지면 크레이트 feature 만 더하면 `ObjectFileStore` 코드는 그대로다.
  `aws-sdk-s3` 는 공식이지만 AWS 에 묶이고 의존 그래프가 훨씬 무겁다.
- **feature `objectstore` 는 기본값에 넣지 않았다**: 단일 서버는 로컬 디스크로 충분하고, 게시판만
  쓰는 파생 사이트가 클라우드 SDK 를 떠안을 이유가 없다(D-163). 기존 배포는 아무 설정 없이 그대로 돈다.
- **`STORAGE_BACKEND=s3` 인데 feature 가 없으면 기동 실패**(`realtime`/`reserve`의 `from_config` 와
  같은 정책): 조용히 로컬로 강등하면 운영자는 S3 에 저장되는 줄 알지만 실제로는 인스턴스 로컬
  디스크에 쌓이고, **다중 인스턴스에서는 방금 올린 파일이 다음 요청에서 사라진다.** 발견이 늦을수록
  잃는 파일이 많다 — 조용한 강등은 여기서 가장 비싸다.
- **저장만 옮기면 화면이 깨진다**: `/uploads` 는 `ServeDir` 가 **로컬 디스크에서** 서빙하고 있었다.
  그래서 트레이트에 `public_url` 을 더해 라우터를 두 모양으로 갈랐다 — 공개 base URL 이 있으면
  **302 리다이렉트**(앱 대역폭 절약), 없으면 **앱이 읽어 스트리밍**(비공개 버킷의 기본값).
  분기는 요청마다가 아니라 **조립 시 한 번** 한다: 저장 백엔드는 배포의 모양이지 요청의 성질이 아니다.
- **프리사인 URL 을 만들지 않는다**: `/uploads` 는 원래 인증 없는 공개 정적 경로라 서명이 보태는
  보호가 없고, 만료 관리라는 운영 부담만 늘어난다. 비공개 버킷은 앱 스트리밍으로 덮인다.
- **`public_url` 의 기본 구현은 `None`**: 서빙 방식을 모르는 구현체가 주소를 지어내는 것보다 앱이
  읽어 내보내는 쪽이 항상 옳다(느릴 뿐 틀리지 않는다). 경로 검증에 실패해도 `None` 이다 —
  주소를 만들면 버킷 밖을 가리키는 링크가 나간다.
- **경로 규칙을 한 곳으로**(`checked_rel`): 로컬과 원격이 **같은 규칙**으로 `..`/절대 경로를 거부한다.
  저장소를 바꿨더니 경로 규칙이 달라지는 일이 없어야 한다.
- **`Content-Type` 을 우리가 정해야 한다**(`media::content_type_for`): 로컬은 `ServeDir` 가 해 주던
  일이다. 안 정하면 브라우저가 스니핑하고, `nosniff` 를 켠 배포에서는 이미지가 아예 안 뜬다.
  **모르는 확장자는 `application/octet-stream`** — 추측해서 `text/html` 을 돌려주는 순간
  Stored XSS 방어(D-142)가 뚫린다. `Content-Disposition`(D-142)과 삭제 플레이스홀더(D-069)는
  원격 경로에도 그대로 적용된다: 저장소를 바꿨다고 방어나 안내가 사라지면 안 된다.
- **검증**: 단위 11건(경로 왕복·멱등 삭제·복사·traversal·공개 URL 조립 — `InMemory` 백엔드라
  네트워크·자격증명 없이 전 경로를 검증) + `media` 2건 신규. `--features objectstore` /
  기본 / `--no-default-features --features blog` 3형태 빌드 확인, 워크스페이스 clippy 클린,
  코어 단위 439건 통과.
- **남은 것**: 실제 S3·MinIO 대상 수동 확인(자격증명 필요 — 자동 테스트로 닫히지 않는 구간이다).
  네이티브 GCS/Azure feature 는 필요해질 때.

## D-174: 설정 전파 — 한 대에서 바꾼 것을 나머지가 따라오게

- 2026-07-29
- **계기**: Phase 18-B. 관리자가 테마를 바꾸면 `reload_tera`(D-066 P2)가 **그 요청을 받은
  인스턴스의** Tera 만 교체했다. 나머지는 재시작 전까지 옛 테마로 응답한다 — 같은 사이트인데
  새로고침할 때마다 화면이 달라진다. 보안 규칙 캐시(D-085)는 TTL 60초라 알아서 수렴하지만
  **테마·스킨 캐시는 수렴하는 장치가 없어 영영 어긋난 채 남는다.**
- **채팅 버스(`realtime`)를 재사용하지 않는다**: 그것은 feature `chat` 뒤에 있고 `ChatEvent` 에
  묶여 있는데, 설정 전파는 **코어 관심사**라 채팅을 안 쓰는 파생에서도 돌아야 한다. 전송 방식
  (PG LISTEN/NOTIFY)만 빌리고 구현은 `cluster` 모듈로 따로 뒀다 — 대신 여기엔 Redis 분기가
  없다(설정 변경은 하루 몇 번이라 PG 로 넘친다). 계획 단계에서는 "포트 재사용"으로 적었으나
  **feature 경계가 그걸 막는다**는 것이 코드를 열어 보고 드러났다.
- **NOTIFY 하나로는 부족하다 — 버전 + 폴링 백스톱**: `pg_notify` 는 전달 미보장이다. 채팅은
  유실돼도 사용자가 재조회하면 메워지지만 **설정은 다시 조회하는 사람이 없다** — 알림 한 번을
  놓친 인스턴스는 영영 낡은 상태로 남는다. 그래서 `site_settings.config_version` 을 올려 그 번호를
  NOTIFY 하고(즉시), 30초마다 DB 번호를 확인한다(백스톱). 판단이 **번호 비교**라 중복 수신·재전송이
  전부 멱등이고, 발행자 자신의 알림도 이미 그 번호를 적용했으므로 자연히 걸러진다 —
  `realtime` 의 `origin` 봉투 같은 장치가 필요 없다.
- **알림을 호출부가 아니라 `reload_tera` 안에 넣었다**: D-144 의 교훈 그대로다 — 무효화 지점이
  흩어지면 언젠가 하나가 빠진다. 여기 두면 지금의 4개 호출부와 **앞으로 생길 모든 호출부**가
  자동으로 전파된다. 대신 수신 측이 `reload_tera` 를 부르면 알림이 다시 나가 인스턴스끼리
  신호를 주고받는 무한 루프가 되므로 `reload_tera_local`(crate 내부)로 갈랐다.
- **i18n 오버레이는 이 문제가 아니었다**: 계획에는 전파 대상으로 넣었으나, `load_site_overlay` 는
  **디스크 파일**을 기동 시 1회 읽고 테마 패키지에는 i18n 이 없다 — 파일이 바뀌는 것은 배포 시점이고
  그때는 전 인스턴스가 재기동한다. 없는 문제에 기전을 붙이지 않는다.
- **단일 인스턴스에서도 켜 둔다**: 비용은 LISTEN 커넥션 하나와 30초마다 정수 1건 조회다.
  배포가 한 대에서 두 대로 늘어나는 날 아무것도 안 해도 되는 편이 낫다.
- **검증**: 단위 1건(번호 비교의 멱등·역행 금지) + **통합 1건** — 별도 커넥션의 `PgListener` 를
  "다른 인스턴스"로 세워 `reload_tera` 가 실제로 통지하는지 본다(LISTEN/NOTIFY 가 커넥션 경계를
  넘는지는 실제 DB 가 있어야 검증된다). 그 통합 테스트가 **정말 회귀를 잡는지** bump 를 빼고
  돌려 실패를 확인했다(D-147 silent-green 방지). 워크스페이스 clippy 클린, 코어 760건 통과.
- **남은 것**: 실제 2인스턴스 배포에서의 육안 확인(자동 테스트로 닫히지 않는 구간).
  보안 카운터 공유(Phase 18-C)와 잡 큐 병렬화(18-D)는 별건이다.

## D-175: 탈퇴의 두 결함 — 소셜 회원은 나갈 수 없었고, 로그인은 조용히 되살렸다

- 2026-07-29
- **계기**: D-171 에서 앱 계정 삭제(App Store 5.1.1(v))를 설계하다 웹에 이미 있던 결함 둘을 찾았다.
  앱만 고치면 정책이 갈라지므로 **웹부터** 고친다.
- **결함 1 — 소셜 가입 회원은 탈퇴가 불가능했다**: `WithdrawService::withdraw` 가 비밀번호를
  요구하는데, 소셜 가입 경로는 **무작위 UUID 를 비밀번호로** 넣는다(`social.rs` — 로컬 로그인을
  막으려고). 그래서 그들에게 이 관문은 **영원히 통과할 수 없는 문**이었다. Apple 로그인이 들어오면
  바로 그 사용자들이 생기고, 5.1.1(v)는 정확히 그들에게 삭제 수단을 요구한다.
- **해시의 존재로는 알 수 없다** → `users.password_set_at`(NULL = 로컬 비밀번호 없음)을 신설했다.
  **백필은 보수적으로**(기존 전원 "비밀번호 있음"): 소셜 전용인지 판별할 이력이 없기 때문이다.
  이 선택으로도 결함은 해소된다 — 기존 소셜 회원은 비밀번호 칸을 보긴 하나 소셜 재인증 버튼이
  함께 뜬다. 반대로 "소셜 연결이 있으면 비밀번호 없음"으로 추정했다면 **소셜과 로컬을 둘 다 쓰는
  회원의 멀쩡한 수단을 빼앗는다** — 틀렸을 때 더 비싼 쪽이다.
- **재인증을 도메인 개념으로 올렸다**(`ReauthMethods`/`ReauthProof`/`check_reauth`): 규칙은 하나 —
  **계정이 갖지 않은 수단으로는 재인증할 수 없다.** 소셜 증빙은 `AllreadyMine`(로그인한 사람이 그
  identity 의 주인)을 확인한 소셜 콜백만 만들 수 있다. 소유 확인을 빠뜨리면 **아무 소셜 계정으로
  로그인해 남의 계정을 지운다.** 표식은 세션에 담고 **1회용·10분**이다 — 한 번의 재인증으로 여러 번의
  되돌릴 수 없는 행위를 하게 두면 재인증의 의미가 옅어진다.
- **"최근 로그인 확인"은 채택하지 않았다**(D-171 에서 선택지로 적었으나 설계 중 철회): 도입하면
  "언제까지가 최근인가"라는 설정이 하나 더 생기고, **되돌릴 수 없는 행위에 약한 증빙**을 허용하게
  된다. 비밀번호와 소셜 재인증 둘이면 모든 계정이 덮인다.
- **수단이 없는 계정에는 다른 말을 한다**(`AccountError::NoReauthMethod`): "비밀번호가 틀렸다"고 하면
  사용자는 **있지도 않은 비밀번호를 계속 찾는다.** 비밀번호 설정이라는 다음 행동을 안내해야 한다.
- **결함 2 — 유예 중 로그인이 조용히 철회시켰다**: `record_login` 이 마지막 로그인을 기록하는 김에
  `deleted_at = NULL` 을 함께 썼다. 사용자가 "삭제"를 눌렀는데 로그인 한 번으로 되살아나는 것은
  의도로 봐도 맞지 않고(로그인이 곧 복구 동의는 아니다), 심사에서 "삭제가 아니라 비활성화"로 읽힌다.
  → `LoginOutcome::WithdrawalPending` 신설, 로그인시키지 않고 `/account/restore` 에서 **영구 삭제
  예정일과 함께** 묻는다. `record_login` 에서 `deleted_at` 을 건드리는 코드 자체를 없애 **로그인
  경로로는 복원이 불가능**하게 했다(복원은 `restore_withdrawal` 한 곳).
- **휴면은 그대로 자동 복원한다**: 휴면은 *시스템이* 재운 상태라 로그인이 곧 "쓰겠다"는 의사표시로
  충분하지만, 탈퇴는 *사용자가 명시적으로 요청한 것*이라 되돌리는 것도 명시적이어야 한다.
  이 구분이 설계의 핵심이고, 소셜 로그인도 같은 답을 낸다(갈라놓으면 정책 분열).
- **`evaluate_login`/`evaluate_social_login` 의 반환 타입이 바뀐다**(`LoginGrant` → `LoginOutcome`).
  공개 도메인 함수라 D-081(한 버전 유예)의 대상이지만, **옛 동작 자체가 결함**이라 유예 없이 바꿨다 —
  호출부는 컴파일러가 전부 짚어 주고(4곳), 파생 사이트도 같은 방식으로 드러난다.
- **검증**: 도메인 단위 6 + 응용 4 + 통합 2 신규(소셜 전용 회원이 비밀번호 칸 대신 재인증 버튼을
  보고, 소유 확인 없는 소셜 증빙으로는 계정이 지워지지 않는다 / 유예 중 로그인이 `/account/restore`
  로 가고 묻기 전에는 `deleted_at` 이 남아 있다). **사보타주로 회귀 검출을 확인**했다 —
  옛 동작으로 되돌리자 3건이 실패(D-147). i18n 3언어 파리티·한국어 하드코딩 게이트 통과,
  워크스페이스 clippy 클린, 코어 **773건 통과**.
- **남은 것**: 앱(M7~M9)에서 같은 유스케이스를 쓰는 일 — 정책은 이제 하나다.

## D-176: 재인증 표식의 유효성은 세션이 아니라 서버 상태가 정한다

- 2026-07-29
- **계기**: D-175 로 소셜 재인증을 넣자마자 사용자가 세 가지를 점검하라고 했다 — 1회용 소비,
  소비 시점의 연결 상태 재검증, 자격 변경 시 무효화. 확인해 보니 **1번만 되어 있었다.**
- **무엇이 부족했나**: 표식이 `(user_id, 발급시각)` 이라 **어느 제공자로 확인했는지가 없었다.**
  판정은 "이 회원에게 소셜 연결이 하나라도 있는가"였으므로, 카카오로 확인한 표식이 그 뒤 카카오를
  끊고 구글을 붙인 상태에서도 통과한다. 그리고 `unlink` 는 `_session`(미사용)이라 표식을 건드리지
  않았고, 비밀번호 변경도 마찬가지였다.
- **표식에 제공자를 담는다**(`ReauthTicket { user_id, provider, issued_at }`): 재인증은 "누가"뿐
  아니라 **"무엇으로"** 까지 붙잡아야 한다.
- **판정 근거를 세션에서 DB 로 옮겼다**: 표식은 세션에 담기지만, 유효성은 **소비하는 그 순간의
  서버 상태**(`user_identities` 에 그 제공자가 남아 있는가 / `password_set_at` 이 발급 이후인가)로
  정한다. 세션만 믿으면 **다른 기기에서 벌어진 변경이 이 세션에 닿지 않는다** — 이미 근거가 사라진
  확인으로 계정을 지울 수 있게 된다. 규칙 4가지는 순수 함수(`reauth_ticket_valid`)에 모았다:
  주인 일치 · 신선함(미래 발급도 거부 — 시계 역행이 유효기간을 무한히 늘리는 통로다) ·
  제공자 여전히 연결됨 · 발급 이후 비밀번호 변경 없음(**같은 초의 변경도 이후로** 본다).
- **적극적 무효화도 함께 둔다**(`drop_reauth`): `unlink` 와 비밀번호 변경이 같은 세션의 표식을 즉시
  버린다. DB 재검증이 같은 사건을 이미 잡지만, **화면이 "본인 확인됨"을 계속 보여주다 제출 순간
  거부되는 것보다 바뀐 즉시 다시 확인하라고 하는 쪽이 정직하다**(D-157 의 결).
- **1회용은 원래 맞았다**: 소비는 `session.remove` 라 **실패해도 태운다** — 재시도로 표식을
  재사용할 수 없다. 유효기간 10분도 같은 취지다(한 번의 확인으로 오래 여러 일을 하게 두지 않는다).
- **검증**: 도메인 단위 6 신규(주인 불일치·만료·미래 발급·연결 해제·발급 후 비밀번호 변경·경계) +
  통합 1(연결을 끊은 뒤 소셜 증빙으로 탈퇴가 통하지 않는다). **사보타주로 두 검사가 실제로
  일하는지 확인**했다 — 연결 재검증과 비밀번호 무효화를 각각 빼자 해당 테스트가 실패(D-147).
  워크스페이스 clippy 클린, 코어 **779건 통과**.

## D-177: 표식은 "그 제공자"가 아니라 "그 연결"에 묶인다 — 그리고 silent-green 하나

- 2026-07-29
- **계기**: D-176 직후 사용자가 한 겹 더 물었다 — "provider 만 비교하는가, 아니면 실제 연결된
  identity(OAuth subject)까지 확인하는가?" 확인해 보니 **provider 만 비교하고 있었다.**
- **남아 있던 구멍**: 카카오 계정 A 로 재인증 → A 를 끊고 **카카오 계정 B** 를 붙임 → 낡은 A 표식이
  통과한다. D-176 이 "아무 소셜이든" → "그 제공자면"으로 한 겹 좁혔는데, 열쇠가 여전히 헐거워
  같은 종류의 구멍이 한 겹 아래 남아 있었다. **열쇠를 느슨하게 잡으면 구멍은 매번 한 겹씩 남는다.**
- **표식을 `(user_id, provider, provider_uid, issued_at)` 로**: 콜백은 `AlreadyMine` 시점에 이미
  제공자에게서 계정 식별자를 받아 두고도 버리고 있었다. 그 값을 담아 소비 시점에 **그 행**을 찾는다.
  재인증이 붙잡아야 하는 것은 "누가·무엇으로"가 아니라 **"누가·정확히 어느 계정으로"** 다.
- **unlink → 같은 계정 relink 는 통과해도 된다**: 다시 붙이는 것 자체가 그 제공자 인증을 한 번 더
  지나는 일이라 근거가 되살아난다. 그래서 행의 PK 가 아니라 `(provider, provider_uid)` 로 묶는다.
- **부끄러운 발견 — 내가 먼저 쓴 통합 테스트가 silent-green 이었다**: 표식을 실제로 발급하지 않고
  DB 만 조작한 뒤 "탈퇴가 안 됐다"를 확인했는데, 표식이 없으니 **어떤 구현이든 통과**한다.
  사보타주(느슨한 열쇠로 되돌리기)를 걸었더니 그대로 초록이었다 — D-147 이 경고한 그 모양이다.
  **테스트를 고치기 전에 테스트가 무엇을 증명하는지 먼저 물어야 한다.**
- **조회를 영속 계층으로 내려 테스트가 붙게 했다**(`MemberAccountRepository::reauth_state`):
  "그 연결이 아직 있는가"는 영속 계층에 묻는 질문이고, 핸들러의 raw SQL 로 두면 검증할 자리가 없다
  (D-159 의 결). 구체 타입은 여전히 비공개이고(D-161), 대신 **포트의 표준 구현을 얻는 공개 팩터리**
  (`account_repository`)를 뒀다 — 파생 사이트에도 정당한 DI 배선 지점이다.
- **검증**: 도메인 단위 8(계정 식별자 보유·연결 상실·만료·미래 발급·비밀번호 변경 경계 등) +
  통합 2 신규(**같은 제공자의 다른 계정으로 갈아끼우면 `identity_still_linked=false`** /
  비밀번호 변경 시각 보고). **사보타주로 검증** — 느슨한 열쇠(`provider` 만 비교)로 되돌리자
  통합 테스트가 실패했다(이번에는 진짜로). clippy 클린, 코어 **782건 통과**.

## D-178: 가입 경로·디바이스 구현 (D-172 실행) — 기록은 지금, 기기 API 는 부를 사람이 생길 때

- 2026-07-29
- **계기**: D-172 로 확정한 스펙(`CHAT-APP-PLAN.md` §12)의 구현. 채팅 Phase 2 보다 먼저 온 이유는
  **가입 경로가 소급이 안 되는 데이터**이기 때문이다.
- **가입 경로는 전량 구현했다**: `signup_channel`(CHECK 로 닫음) · `signup_provider`(열어 둠) ·
  `signup_client_id` · `signup_user_agent`. 웹 가입은 `signup.rs` 가, 소셜 가입은 `social.rs` 가
  **자기 값을 자기가** 남긴다 — 만든 쪽이 사실을 기록한다.
- **백필은 근거로**: `user_identities` 에서 `DISTINCT ON (user_id) … ORDER BY created_at, id` 로
  **가장 이른 연결**의 제공자를 가입 제공자로 본다. 채널은 전부 `web` — 앱이 없던 시절이므로
  짐작이 아니라 사실이다.
- **관리자 화면까지 해야 끝난다**: 회원 목록에 가입 경로 열 + 채널·제공자 필터를 넣었다.
  기록만 하고 볼 수 없으면 없는 것과 같다. **필터 선택지는 실제로 존재하는 값**을 DB 에서 뽑는다 —
  파생 사이트가 제공자를 더하면(D-164) 코드 수정 없이 목록에 나타난다.
- **디바이스는 스키마와 규칙까지**: `user_devices`(PK `(user_id, device_id)` — 주장 값의 사정거리를
  회원 안에 가둔다) · `api_tokens.device_id` · `chat_push_tokens.device_id`(chat 게이트).
  도메인 규칙은 순수 함수로 8건 테스트: `device_id` 형식(목록·로그를 더럽히는 값 거부) ·
  플랫폼 닫힌 집합 · 자유 입력 길이 상한 · **상한 초과 시 가장 오래 미사용 기기부터 폐기**
  (최근 것을 끊으면 지금 쓰던 사람이 튕긴다) · 재등록은 자리를 차지하지 않음(아니면 앱을 켤 때마다
  남의 기기가 끊긴다) · 동점 시 결정적 · `last_seen` 15분 스로틀.
- **기기 REST 3종은 아직 만들지 않았다**: 유일한 호출자가 앱 로그인(`POST /api/v1/auth/login`,
  §11-1)인데 그게 아직 없다. **부를 사람이 없는 엔드포인트를 먼저 세우면 검증되지 않은 코드가
  쌓인다** — 스키마와 규칙을 먼저 두고(소급 불가 데이터와 달리 API 는 언제 붙여도 같다),
  API 는 앱 로그인과 **같은 커밋에서** 붙인다.
- **테스트에서 두 번 헛디뎠고 둘 다 기록해 둔다**: (1) reqwest 는 기본 User-Agent 를 보내지
  않는다 — "UA 가 비어 있지 않다"는 단언이 코드가 아니라 **테스트 전제** 때문에 실패했다.
  UA 를 실제로 실어 보내 서버가 읽는지 보도록 고쳤다. (2) 관리자 목록은 **검색어를 입력창에
  그대로 되비춘다** — 아이디 문자열의 존재가 "목록에 있다"는 뜻이 아니다. 회원 **상세 링크**로
  판정하도록 바꿨다. 두 번 다 사보타주(필터 제거)로 검출을 확인했다(D-147).
- **검증**: 도메인 8 + 통합 2 신규, i18n 8키×3언어, clippy 클린, 코어 **792건 통과**,
  3형태 빌드(기본 / `blog` 최소 / `objectstore`) 확인.

## D-179: 두 카운터는 성격이 달라 저장소도 다르다 — 로그인 잠금만 공유한다

- 2026-07-29
- **계기**: Phase 18-C. `LoginThrottle`(로그인 실패)과 `RateLimiter`(WAF)가 둘 다 인메모리라
  다중 인스턴스에서 임계가 실질 N 배로 완화된다. 로드맵에는 "둘을 공유 저장소로"라고 적었는데,
  구현하려고 보니 **둘을 같게 다루면 안 된다**는 것이 분명해졌다.
- **성격이 다르다**:

  | | 세는 시점 | 빈도 | 틀렸을 때 | 결론 |
  |---|---|---|---|---|
  | `RateLimiter`(WAF) | **모든 요청** | 초당 수백~수천 | 봇이 조금 더 통과 | **인메모리 유지** |
  | `LoginThrottle` | 로그인 실패 시 | 초당 수십 | **계정 탈취** | **PG 공유** |

  WAF 카운터를 PG 로 옮기면 **요청마다 쓰기가 한 번씩 늘어난다** — 방어하려다 서비스를 느리게
  만드는 거래다. 임계가 N 배가 되는 것은 **임계값을 N 으로 나눠** 운영으로 흡수할 수 있고,
  정밀한 차단이 필요하면 외부 WAF 를 앞에 둔다(모델 A, D-040). 반면 로그인 잠금은 계정 탈취로
  직결되므로 **배포 형태 때문에 약해지면 안 된다.**
- **판정은 도메인으로**(`domain::throttle`): 저장소를 바꿨더니 잠기는 조건이 달라지면 안 된다.
  임계·창·"창이 지나면 1부터 다시"(드문드문 실패한 정상 사용자가 어느 날 갑자기 잠기지 않게)·
  "임계 도달 시점부터 15분"·**시계 역행에도 풀리지 않음**을 순수 함수 4건으로 고정했다.
- **기록은 단일 UPSERT**(D-152 "검사와 쓰기를 한 문장으로"): 읽고 계산해 쓰면 동시 시도가
  서로의 증가를 덮어써서 **병렬로 때리는 공격자가 임계에 늦게 닿는다.** 창 리셋과 임계 시점
  갱신을 `CASE` 로 한 문장에 넣었다.
- **DB 오류는 fail-open**(잠그지 않음): 이 쿼리 하나의 실패가 전 사용자의 로그인을 막으면
  방어가 곧 장애가 된다 — WAF 와 같은 정책. 다만 **삼키지 않고 로그로 드러낸다**(D-102).
- **키는 `(IP, 아이디)` 그대로**: 아이디만이면 남의 계정을 잠그는 DoS 가 되고, IP 만이면 공유 IP
  뒤의 무고한 사용자가 함께 잠긴다.
- **검증**: 도메인 4 + 통합 2 신규 — 통합은 **같은 풀 위에 스로틀을 둘 만들어** 서로 다른
  인스턴스를 흉내 내고, 실패를 번갈아 넣어도 양쪽에서 잠기는지 본다. 사보타주(키에 프로세스
  식별자를 섞어 공유를 깨기)로 검출을 확인했다(D-147). clippy 클린, 코어 **795건 통과**.
- **후속(같은 날 발견) — 잠금이 durable 해지면 테스트도 durable 하게 오염된다**: 설치 마법사
  스로틀 키는 `setup|{ip}` 로 **IP 만으로 정해진다**(회원 계정이 아직 없는 단계라 그렇다).
  무차별 대입 테스트가 일부러 만든 잠금이 예전에는 그 프로세스의 메모리와 함께 사라졌는데,
  PG 로 옮기고 나니 **15분간 DB 에 남아** 같은 키를 쓰는 마법사 전체 플로우 테스트를 —
  다음 실행에서도, 다른 프로세스에서도 — 막았다. 테스트를 고쳤다: 각자 시작할 때 카운터를
  리셋하고, 일부러 잠그는 쪽은 **치우고 나가며**, 프로세스 밖까지 advisory lock(729002)으로
  직렬화한다. 운영에는 없는 문제다(잠금이 15분 뒤 풀리는 것이 바로 의도한 동작).
  같은 대역의 다른 키들(`{ip}|{username}`)은 테스트마다 아이디가 달라 저절로 격리된다.

## D-180: 잡 큐는 나눠 먹는다 — 잠그는 건 "고르는 순간"뿐

- 2026-07-29
- **계기**: Phase 18-D. 메일 큐(D-027)와 파일 삭제 큐(D-065)가 advisory lock 으로 **한 대만**
  일했다. 중복 실행은 확실히 막지만, 인스턴스를 늘려도 메일은 60초에 20건에서 멈춘다 —
  **안전하되 확장되지 않는** 구조다.
- **결정**: `FOR UPDATE SKIP LOCKED` 로 **집으면서 상태를 바꾼다**(claim).
  ```sql
  UPDATE mail_queue SET status = 'sending', claimed_at = now()
   WHERE id IN (SELECT id FROM mail_queue WHERE status = 'pending'
                 ORDER BY id LIMIT $1 FOR UPDATE SKIP LOCKED)
  RETURNING ...
  ```
  다른 인스턴스가 보고 있는 행은 **기다리지 않고 건너뛴다**. 잠금이 살아 있는 시간은
  "고르는 한 문장" 뿐이고, 실제 처리(SMTP 왕복은 초 단위, 원격 스토리지 삭제는 네트워크 왕복)는
  트랜잭션 **밖에서** 한다. 처리 내내 잠금을 쥐면 커넥션과 락이 오래 묶여, 병렬화하려다
  풀을 말리는 거래가 된다.
- **대가는 고아 claim**: 처리 중 프로세스가 죽으면 그 행은 `sending`/`deleting` 에 갇혀
  **아무도 다시 집지 않는다**. → `claimed_at` 을 두고 오래된 claim 을 되돌린다(메일 600초,
  파일 300초). 기동 시점에도 마이그레이션이 한 번 쓸어 담는다(멱등).
  이미 스튜디오 워커가 쓰는 방식이다(D-070/D-154).
- **회수는 SMTP 설정과 무관하게 돈다**: `reclaim_stale` 을 `is_enabled()` 검사 **앞에** 두었다.
  "보낼 수 있는가"와 "죽은 프로세스가 쥔 잡을 놓아주는가"는 별개의 일이고, 뒤에 두면 SMTP 를
  잠깐 끈 사이에 갇힌 메일이 영영 안 나간다.
- **타임아웃을 짧게 잡지 않는다**: 짧으면 **아직 발송 중인 메일을 다른 인스턴스가 다시 집어**
  같은 메일이 두 번 나간다. 늦게 나가는 것보다 두 번 나가는 것이 나쁘다.
- **전부 병렬화하지는 않았다** — 큐마다 성격이 다르다:

  | 큐 | 전환 | 이유 |
  |---|---|---|
  | 메일 · 파일 삭제 | **병렬** | 잡끼리 서로를 모른다. 순서가 결과를 바꾸지 않는다 |
  | 스튜디오 집필(book) | **유지(직렬)** | 앞 절을 읽어 뒤 절을 쓴다 — **서사 순서**가 곧 정합성(D-106) |
  | 유지보수(maintenance) | **유지(1대)** | 전역 청소(휴면·만료·통계). 나눌 일이 아니라 한 번만 할 일 |

  advisory lock 727002(유지보수)는 그대로 남고, 727003(메일)·727004(파일)만 사라졌다.
- **덤으로 발견한 결함 — 키가 겹쳐 있었다**: 남은 키를 정리하다 보니 집필 워커(`book::worker`)와
  예매 입장 워커(`reserve::admission_tick`)가 **둘 다 `727_005`** 를 쓰고 있었다. advisory lock 키는
  DB 전역 네임스페이스라, 집필 틱(LLM 왕복 때문에 **수 분**) 동안 대기열 입장이 통째로 멈춘다.
  둘 다 try-lock 이라 **로그도 없이 조용히 빈손으로 돌아온다** — 증상만 보면 "대기열이 가끔 안 빠진다".
  입장 워커를 `727_006` 으로 옮겼다(집필 쪽을 옮기면 롤링 배포 중 두 집필 워커가 겹칠 수 있는데,
  입장은 ZPOPMIN 이 원자적이라 겹쳐도 같은 사람이 두 번 들어가지 않는다).
  재발 방지로 **소스에서 `727*` 상수를 긁어 유일성을 고정하는 테스트**를 넣었다 — 사람이 눈으로
  세는 종류의 실수였다.
- **테스트 하네스도 따라 바뀌었다**: 큐가 claim 방식이 되자 **동시에 도는 다른 테스트 프로세스**
  (Stop 훅의 `cargo test`, `scripts/preflight.sh`)의 워커가 내 잡을 아예 가져가 버린다 —
  `TestApp` 마다 업로드 루트가 달라, 남이 집으면 그쪽엔 파일이 없어(NotFound=성공)
  **행만 지우고 내 파일은 남는다.** 예전(단순 SELECT)에는 둘 다 처리해 무해했다.
  운영에는 없는 조합이므로(업로드 루트는 하나) 방어를 테스트에 두었다 —
  인프로세스 뮤텍스를 **DB advisory lock**(`common::lock_worker_queue`, 키 729001)으로 올렸다.
  두 바이너리를 4회 동시 실행해 잠금 없이는 재현되고 있으면 안 나는 것을 확인했다.
- **검증**: 통합 2건 + 키 유일성 1건 신규 — ① 같은 풀 위 두 워커가 동시에 큐를 집을 때 **겹치지 않고 합이 전체**
  ② `claimed_at` 을 과거로 밀어 넣으면 다음 틱이 되돌려 처리한다(실제 `mail::process_queue` 호출).
  사보타주(`reclaim_stale` 제거)로 ②가 실패하는 것을 확인했다(D-147). clippy 클린, 코어 **797건 통과**.

## D-181: 진행률도 인스턴스를 넘는다 — 팬아웃을 타입으로 열어둔다

- 2026-07-29
- **계기**: Phase 18-E, `AppState` 인프로세스 상태의 마지막 항목. 스튜디오 집필 진행
  (`book_progress`)이 프로세스 안 `broadcast` 라, **집필하는 인스턴스와 화면이 붙은 인스턴스가
  다르면** 진행이 실시간으로 오지 않았다. 폴링 폴백이 있어 기능은 살아 있었지만, 3초마다
  깜빡이며 따라오는 것과 즉시 갱신되는 것은 다른 경험이다.
- **결정**: `cluster::Fanout<T>` — **타입이 열린** PG LISTEN/NOTIFY 팬아웃을 코어에 두고
  `book_progress` 를 그 위에 얹었다. `Fanout::local(n)`(프로세스 안 전달, 테스트·단일 인스턴스)과
  `Fanout::start(pool, channel, n)`(리스너 포함) 두 생성자를 둔다.
- **왜 세 번째 구현인가**: 채팅 버스(`realtime`, D-169)와 설정 전파(`cluster` 1부, D-174)가
  이미 같은 전송을 쓴다. 그런데 셋의 **요구가 다르다**:

  | | 유실되면 | 회복 | 결과 |
  |---|---|---|---|
  | 설정(D-174) | 영영 낡은 채 남는다 | 재조회하는 사람이 없다 | **버전 + 30초 백스톱** |
  | 채팅(D-169) | 메시지 한 건이 늦는다 | 재연결 후 재조회 | 봉투 + Redis 분기 |
  | 진행률(여기) | 화면이 잠깐 안 움직인다 | **폴링 폴백** | 봉투만, 백스톱 불필요 |

  채팅 버스는 feature `chat` 뒤에 있고 `ChatEvent` 에 묶여 재사용이 불가능하다(D-174 에서 이미
  확인). 그래서 이번엔 **타입을 열어** 만들었다 — studio 뿐 아니라 파생 도메인이 그대로 쓴다.
  채팅을 여기로 통합하지는 않았다: Redis 분기와 참여자 필터가 얹혀 있어, 합치면 양쪽 다
  복잡해진다.
- **`origin` 봉투는 필수다**: PG 는 발행자에게도 알림을 되돌려준다. 로컬 전달 한 번 + 리스너
  한 번 = **같은 진행이 두 번** 도착해 화면이 깜빡인다. 설정 전파(1부)는 판단이 번호 비교라
  봉투가 필요 없었지만, 이벤트는 그렇지 않다.
- **NOTIFY 상한(8000바이트)**: 봉투가 상한을 넘으면 NOTIFY 가 **통째로 실패**한다 —
  보내지 않고 로그만 남긴다(수신 측은 폴링으로 메운다). 진행 이벤트는 정수 3 + 짧은 문자열이라
  실제로 닿을 일이 없지만, 같은 팬아웃을 쓸 다음 도메인을 위해 막아둔다.
- **검증**: 통합 2건 신규 — ① 같은 풀 위 팬아웃 둘로 인스턴스를 흉내 내 **한쪽 발행 → 다른 쪽 수신**
  ② **발행자는 자기 메아리를 듣지 않는다**. 사보타주 2종(원격 발행 제거 / `origin` 필터 제거)으로
  각각이 실패하는 것을 확인했다(D-147).
- **이로써 Phase 18 종료** — `AppState` 인프로세스 상태 중 남은 것은 `waf_rate` 하나이고,
  그것은 의도적 선택이다(D-179).

## D-182: 테스트 격리는 바이너리에서 끝나지 않는다 — 전역 상태에는 공용 advisory lock

- 2026-07-29
- **계기**: D-180/D-181 검증 중 같은 물음이 세 번 반복됐다 — "이 실패는 이번 변경 때문인가,
  아니면 `cargo test` 두 벌이 겹쳐서인가?" 세 번 다 판별하는 데 시간이 들었고, 두 번은 노이즈,
  한 번은 진짜였다. 판별 비용 자체가 문제다.
- **원인**: 대부분의 테스트는 `uniq()` 로 이름을 갈라 병렬 안전한데, **고정 키를 가진 전역 상태**는
  가를 수가 없다 — 활성 테마(`site_settings.theme`), 결제 설정(`pay_*`), AI 용도 배정
  (`ai_assignments.purpose`), 설치 스로틀(`setup|{ip}`), 파일삭제 잡큐. 이런 자리는 파일마다
  제각각인 인프로세스 뮤텍스(`serial_test::serial`, `SETTINGS_LOCK`, `MAINT_LOCK`, `SETUP_LOCK`)로
  막고 있었는데, 그건 **한 바이너리 안에서만** 통한다. Stop 훅의 `cargo test` 와
  `scripts/preflight.sh` 가 겹치는 순간 전부 무력하다.
- **결정**: 방식을 **DB advisory lock 하나로 통일**한다 — `common::lock_shared(LOCK_*)`,
  키는 729xxx 대역(운영 키 727xxx 와 분리). 잠금은 풀 밖 전용 커넥션이 쥐고, 가드가 떨어지면
  커넥션이 닫히며 자동으로 풀린다(패닉한 테스트도 새지 않는다). 커넥션이 곧 세션이라
  **같은 프로세스 안의 두 테스트 사이에서도 상호배제가 성립**한다 — 인프로세스 뮤텍스를
  겹쳐 둘 필요가 없어 넷 다 걷어냈다.
- **"지금은 노이즈" 로 남기지 않는 이유**: 몇 달 뒤 같은 실패를 본 사람은 **이번 커밋을 의심한다.**
  원인을 이미 아는 취약점을 방치하면, 비용은 사라지는 게 아니라 미래의 오진으로 이연될 뿐이다.
  게다가 같은 패턴을 두 곳에 이미 썼으니, 세 번째를 남겨두는 것은 일관성이 아니라 **예외**다.
- **범위는 전역 상태로 한정**: 모든 테스트를 직렬화하면 병렬성을 잃는다. `uniq()` 로 갈리는
  것은 그대로 두고, **고정 키를 쓰는 자리에만** 건다. 새 테스트가 전역 행을 만지면 같은 규약을
  따른다(ARCHITECTURE.md 테스트 절에 명문화).
- **검증**: 6개 테스트 바이너리를 **2벌씩 동시 실행(12 인스턴스)** 해 전부 통과.
  사보타주(`ai.rs` 잠금 제거)로 4회 중 3회 실패를 재현해 검출력을 확인했다(D-147).

## D-183: 목업의 규칙에도 테스트를 붙인다 — 타입이 맞아도 답은 틀릴 수 있다

- 2026-07-29
- **계기**: M7 착수. §11-0 은 목업 드리프트를 네 겹으로 막는다고 적었는데, 그중 3번
  (`src/data/rules.ts` 로 서버 규칙을 미러링)에는 **검증 장치가 없었다.** 4번(`tsc --noEmit`)이
  잡는 것은 **모양**이지 **판정**이 아니다 — 친구 교차 요청이 즉시 성립하는지, 대화별 보존 기간이
  전역을 넘지 못하는지는 타입이 전부 맞아도 틀릴 수 있다. 그리고 그 종류의 오류는 M9(연결)에서
  화면이 "서버에 없는 동작"에 기대고 있었다는 형태로 드러난다 — 가장 늦고 가장 비싼 시점이다.
- **결정**: 앱에 **vitest** 를 넣고 `rules.ts` 를 단위 테스트한다(39건). CI `chat-app` 잡에
  `npm test` 단계를 더해 게이트로 삼는다.
- **왜 vitest 인가**: `rules.ts` 는 RN 을 임포트하지 않는 순수 TS라 렌더러가 필요 없다.
  jest-expo + 렌더러를 들이면 설치와 설정이 무거워지는데, **지금 지켜야 하는 것은 판정이지
  렌더 결과가 아니다**(화면은 사람이 보고, 규칙은 기계가 본다). 화면 테스트가 필요해지는 시점은
  M9 이후이고 그때 다시 고른다.
- **범위를 명시한다**(`vitest.config.ts` 의 `include`): 모노레포라 범위를 정하지 않으면 러너가
  `fronts/`·`e2e/` 까지 긁어 남의 테스트로 빨간불이 난다(실제로 62개가 딸려 왔다).
- **테스트는 판정의 이유를 문장으로 적는다**: M8 에서 서버 `domain/chat.rs` 를 TDD 로 쓸 때 같은 표를
  그대로 옮겨 쓸 수 있어야 한다. 두 구현이 갈라지면 **어느 쪽이 틀렸는지 그 문장이 답한다.**
- **대조 규약은 `@server` 주석으로**: §11-0 은 "함수명을 1:1 로 맞추라"고 했지만, TS 에 snake_case 를
  들이는 대신 각 함수에 `@server domain::chat::<fn>` 을 적었다. grep 한 번이면 대조가 끝나고
  언어 관용은 지킨다. **M8 은 `rules.ts` 를 먼저 읽고 구현한다.**
- **계약 타입을 먼저 확정**(`src/api/types.ts`): Phase 2 DTO 는 서버가 아직 없으므로 이 파일이
  선행 계약이다. 확장 즉시 `tsc` 가 목업의 미충족 필드 16곳을 짚었다 — 방어 4가 실제로 작동한다.
- **검증**: 39건 통과. 사보타주 2종(교차 요청 규칙 뒤집기 / 보존 기간 min→max)으로 각각
  해당 테스트가 실패하는 것을 확인했다(D-147).

## D-184: 화면에는 제품만 — 개발 사정은 문서에, 설정은 .env 에

- 2026-07-29
- **계기**: M7 묶음 1(로그인 화면) 검토에서 사용자 지적 3건. 셋 다 같은 뿌리였다 —
  **만드는 사람의 사정이 화면과 소스에 새어 나온 것.**

### 1. 화면에 개발 상태 문구를 두지 않는다

Apple 버튼 아래에 "개발 빌드에서 동작합니다 (연동 예정)"를 적었다. 지워야 한다.

- 이 규칙은 **이미 있었다** — `settings.tsx` 주석의 D-170 번복("목업이라도 실제 제품과 같은 화면이어야
  화면 검토가 제대로 된다")이 같은 말인데, 문서로 명문화돼 있지 않아 내가 그대로 어겼다.
  → `apps/chat/README.md` 최상단 규칙으로 올렸다.
- **왜 나쁜가**: 검토자가 매번 "이게 최종 화면인가"를 되물어야 하고, 지우는 것을 잊으면 그대로 출시된다.
- **대신 어디에 적는가**: 아직 안 되는 것은 **대화로 알리고 문서에 적는다.** Apple 이 dev build 를
  요구한다는 사실은 CHAT-APP-PLAN §11-1 에 이미 있다 — 화면에 중복해 적을 이유가 없다.

### 2. 캡차는 **문제를 함께** 줘야 한다 (§11-1 계약 보완)

입력칸만 만들어 두고 "보안 문자를 입력하세요"라고 했다. **무엇을 보고 답하는지가 화면에 없었다.**

- 웹은 문제와 정답을 세션에 둔다(`security::captcha::CAPTCHA_KEY`). **앱에는 세션이 없다** —
  Bearer 토큰으로 다니므로 챌린지를 `id` 로 묶어야 한다.
- → `403 captcha_required` 응답에 `challenge { id, kind, question, image_url, site_key }` 를 싣고,
  재시도는 `captcha { id, answer }` 로 보낸다. `kind` 3종은 D-091 프로바이더와 같다.
- **챌린지는 1회용이고 틀리면 새 문제를 낸다** — 같은 문제를 다시 주면 사용자가 답을 고쳤는지
  화면이 알 수 없고, 정답을 반복 제출하는 경로도 열린다.
- 목업도 실제로 채점한다. 아무 값이나 받으면 **캡차 화면을 검증할 수 없다** — 목업의 존재 이유가
  실패 경로를 화면에서 걸어 보는 것인데, 그 경로가 가짜면 목업이 아니라 장식이다.

### 3. 앱 설정도 `.env` 로 (D-026 을 앱에 적용)

웹 링크 도메인을 `https://example.com` 으로 소스에 박아 뒀다. 서버가 호스트·키를 `.env` 로 받는 것과
같은 이유로 앱도 그래야 한다 — **파생 서비스가 코드를 고치지 않고 자기 서버를 가리킬 수 있어야 한다.**
값이 소스에 박히면 파생마다 코드가 갈라지고, 그 갈래는 되돌아오지 않는다.

- `EXPO_PUBLIC_API_BASE` · `EXPO_PUBLIC_WEB_ORIGIN` · `EXPO_PUBLIC_CLIENT_ID`,
  읽는 곳은 `src/config.ts` 한 곳. M9 의 API base 도 같은 자리를 쓴다.
- **`EXPO_PUBLIC_` 이 붙은 값은 전부 공개값**이다(번들에 인라인된다) — 비밀은 두지 않는다.
  채팅 앱이 `client_type='public'` + PKCE 인 것이 이것과 같은 이유다.
- `WEB_ORIGIN` 을 `API_BASE` 와 분리한 이유: 헤드리스 구성(D-111 트랙 B)에서는 사람이 보는 사이트와
  API 호스트가 다르다.

### 4. 곁들여 — 오류 코드 매핑을 컴파일러에 맡긴다

`Record<AuthErrorCode, MessageKey>` 로 두면 서버가 오류 코드를 추가할 때 **문구를 만들지 않은 채로는
빌드가 되지 않는다.** 앱(TypeScript) 쪽 장치이며, i18n 카탈로그 파리티 테스트(D-093)가 서버에서
하는 일을 앱에서는 타입이 한다. 화면이 알 수 없는 코드를 받아 빈 문자열을 그리는 사고를 막는다.

## D-185: 탭은 머무는 곳, 헤더는 하는 일 — 그리고 헤더는 nativewind 가 칠하지 못한다

> ⚠️ **탭 구성은 D-219에서 번복됨** — `친구/대화/설정` → **`방 찾기/내 대화/사람/설정`**(아이콘 전용,
> 초기 화면은 방 찾기). 친구를 입구에 둔 것이 "아이디를 모르면 아무것도 시작되지 않는" 앱을
>만들었다. 아래의 **"탭은 머무는 곳, 헤더 버튼은 하는 일"이라는 규칙 자체는 유효하며**,
> D-219의 재편도 그 규칙을 따른다(방 만들기는 탭이 아니라 헤더 버튼). 친구 기능 자체도 그대로 유지된다.

- 2026-07-29
- **계기**: M7 묶음 2(친구 + 탭 재편).
- **탭 재편**: `대화 / 새 대화 / 설정` → **`친구 / 대화 / 설정`**. "새 대화"는 하루에 몇 번 쓰지 않는
  **행동**인데 탭 한 칸을 차지했고, 정작 매일 여는 **친구**가 없었다. 새 대화는 대화 탭 우상단
  버튼으로 옮겼다 — **탭은 머무는 곳, 헤더 버튼은 하는 일**이라는 구분을 규칙으로 삼는다.
- **요청함은 목록 위 한 줄 + 배지**: 별도 탭으로 빼면 평소에 아무 일도 없는 칸이 하나 더 생긴다.
  처리할 것이 있다는 사실은 **배지**가 알리고, 없으면 조용히 있는 것이 맞다.
- **받은 요청과 보낸 요청을 한 목록에 섞지 않는다**: 할 수 있는 일이 다르다(수락·거절 / 취소뿐).
  섞으면 버튼이 행마다 달라져 목록이 읽히지 않는다.
- **요청 결과는 오류가 아니라 안내로**: 교차 요청으로 즉시 친구가 되거나, 이미 친구이거나,
  거절 유예 중이거나 — 전부 규칙이 정한 정상 흐름이다. 빨간 배너로 띄우면 사용자는 자기가
  뭘 잘못했다고 읽는다. 매핑은 `Record<FriendRequestOutcome, MessageKey>`(D-184 와 같은 장치).
- **판정은 목업이 하지 않는다**: `mockFriends.request` 가 `rules.friendRequestOutcome` 을 부른다.
  목업이 자기 규칙을 따로 쓰면 화면이 서버와 다른 답에 익숙해진다 (§11-0 방어 3).

### 곁들여 발견한 결함 — 헤더·탭바가 다크모드를 따라가지 않았다

스크린샷을 찍어 보니 **본문만 어둡고 헤더는 흰색**이었다. 원인은 경계다: 화면 본문은
nativewind 의 `dark:` 클래스로 칠하는데, expo-router 의 헤더·탭바는 **React Navigation 이 그린다** —
클래스가 닿지 않는다. 색을 `src/ui/theme.ts` 한 곳에 두고 `screenOptions` 로 넘겨 해소했다.
값은 `tailwind.config.js` 팔레트와 같은 것을 쓴다 — 두 곳에서 색이 갈라지면 그 경계가 화면에 드러난다.

**교훈**: 스타일 시스템이 닿지 않는 표면이 있다. 브라우저로 실제로 그려 보지 않았으면
"클래스를 붙였으니 됐다"고 넘어갔을 자리다 — M7 의 나머지 묶음도 같은 방식으로 확인한다.

### 후속 — iOS 뒤로가기 라벨에 "(tabs)" 가 나왔다 (사용자 실기기 제보)

iOS 는 뒤로가기 버튼 라벨로 **이전 화면의 title** 을 쓴다. 탭 그룹에는 title 이 없어 세그먼트
이름인 `(tabs)` 가 그대로 노출된다. 이 함정은 이미 알고 있었고 `chat/[id]` 에는 대비해 뒀는데,
이번에 추가한 세 화면(`chat/new`·`friends/requests`·`friends/add`)에서 그대로 재발했다 —
**화면마다 기억해야 하는 규칙은 언젠가 잊힌다.**

→ 화면별 지정에 더해 **`screenOptions` 에 기본값**(`headerBackTitle: t('common.back')`)을 뒀다.
앞으로 추가하는 화면은 잊어도 `(tabs)` 대신 언어에 맞는 "뒤로"가 나온다. 어디서 왔는지가
분명한 화면에는 그 이름(친구·대화)을 얹어 한 걸음 더 친절하게 둔다.

**웹으로는 검증되지 않는 종류다**: `headerBackTitle` 은 iOS 네이티브 스택 옵션이라
브라우저 확인으로는 드러나지 않는다 — 실기기 제보가 유일한 검출 경로였다.

## D-186: 확인 대화는 우리가 그린다 — `Alert` 는 웹에서 조용히 사라진다

- 2026-07-29
- **계기**: M7 묶음 3(신고·차단). 되돌리기 어려운 동작(차단·친구 끊기) 앞에 `Alert.alert` 로
  확인을 세웠는데, 브라우저에서 눌러 보니 **아무 일도 일어나지 않았다** —
  시트만 닫히고 확인창도, 차단도 없었다.
- **원인**: `react-native-web` 에서 `Alert.alert` 은 **무동작 스텁**이다. 네이티브에서는 뜨고
  웹에서는 조용히 사라진다. 더 나쁜 것은 **두 사실이 다 틀리게 보인다**는 점이다 —
  웹으로 화면을 검토하면 "확인 없이 바로 실행되는 것"처럼 보이지만 실제로는 **아무것도 실행되지 않는다.**
  타입 검사도, 번들도 통과한다. 브라우저에서 실제로 눌러 봐야만 드러난다.
- **결정**: 확인 대화를 `Alert` 이 아니라 **우리 `Sheet` 위에 세운다**(`ConfirmSheet`).
  같은 이유로 `ActionSheetIOS` 도 쓰지 않는다(iOS 전용). 세 플랫폼에서 **같은 화면**을 그리는 것이
  뼈대의 기본값이어야 한다 — 플랫폼마다 다른 것을 쓰면 검토가 한쪽에서만 유효해진다.
- **닫기는 항상 취소**: 배경을 눌러 시트를 닫는 것이 무언가를 실행하면, 되돌리기 어려운 동작에서
  사고가 난다.

### 묶음 3 의 나머지 판단 (§11-3)

- **신고와 차단은 같은 시트에서 함께 제안한다** — 짝으로 가는 기능이다. 신고만 있으면 처리될
  때까지 계속 당하고, 차단만 있으면 가해자가 다음 사람에게 간다.
- **차단한 사람의 메시지는 지우지 않고 접는다**("차단한 사용자의 메시지 · 보기"). 지우면 대화
  맥락에 구멍이 생겨 남은 사람들의 대화가 읽히지 않는다. 펼쳐 볼 수는 있다.
- **차단 해제는 설정에만 둔다**: 차단하면 그 사람의 메시지가 접히므로 대화방에서는 해제 버튼을
  찾을 수가 없다. 되돌릴 수 없어 보이는 동작은 사용자가 쓰기를 주저한다.
- **신고 전에 무엇이 함께 전달되는지 알린다**("앞뒤 5개가 함께 전달됩니다"). 신고는 사적 대화를
  여는 행위다 — 여는 범위를 모르고 누르게 하면 안 된다.
- **차단 사실은 상대에게 알리지 않는다** — 알리면 우회 계정을 만드는 신호가 된다.
- **삭제된 메시지도 신고할 수 있다**(`rules.canReportMessage`): 지우고 도망가는 것을 막는 것이
  신고 스냅샷의 목적이다.

## D-187: 대화방 기능 — 되돌릴 수단이 있으면 단계를 늘리지 않는다

- 2026-07-30
- **계기**: M7 묶음 4a (§11-4 의 대화방 쪽: 첨부 2-1 · 메시지 삭제 2-2 · 제목 변경 2-3 · 검색 2-7).
- **사진은 고른 즉시 보낸다**: 미리보기 후 "보내기"를 한 번 더 누르게 하지 않는다.
  사진은 **고르는 순간 의도가 끝나고**, 잘못 보냈으면 지울 수 있다(2-2). 되돌릴 수단이 있으니
  단계를 늘리지 않는다 — 반대로 되돌릴 수 없는 동작(차단·삭제·나가기)에는 확인을 붙인다.
- **업로드와 전송은 두 단계**(`uploadAttachment` → `sendWithAttachments`): 전송이 실패해
  재시도할 때 **파일을 다시 올리지 않기 위해서**다. 그래서 첨부 전송에는 낙관적 갱신을 하지 않는다 —
  업로드가 끝나야 무엇을 보냈는지 알 수 있고, 그 전에 말풍선을 그리면 되돌릴 것이 늘어난다.
- **삭제는 자리를 남긴다**("삭제된 메시지입니다"): 흔적 없이 사라지면 남은 대화가 어긋난 것처럼
  읽힌다. 본문·첨부는 비우고 표식만 남긴다 — 서버도 삭제된 메시지의 `content` 를 빈 값으로 준다
  (삭제 후에도 본문이 흘러가지 않게). **신고 스냅샷은 영향받지 않는다** (§11-3).
- **검색은 삭제된 메시지를 제외하고, 열람 범위를 그대로 지킨다**: 검색이 `history_visibility` 의
  뒷문이 되면 "가입 전 대화는 안 보인다"는 약속이 검색 한 번으로 무너진다.
- **`expo-image-picker` 는 예외적으로 허용**: D-170 은 네이티브 모듈을 피했지만 이것은
  **Expo Go 에 이미 들어 있고 웹에서는 파일 입력으로 떨어진다** — dev build 를 요구하지 않으므로
  "화면을 바로 볼 수 있다"는 전제를 깨지 않는다.
- **`Alert` 잔여 제거**: `info.tsx` 의 나가기 확인이 아직 `Alert` 이었다(D-186 에서 두 곳만 고쳤다).
  앱 전체에 `Alert` 호출이 0이 됐다 — 남겨 두면 "웹에서만 조용히 안 되는 화면"이 계속 생긴다.

### 후속 — "그룹 제목 변경은 어떻게 해?" (사용자 제보)

기능은 있었는데 **찾지 못했다.** 물어봤다는 것 자체가 발견 실패의 증거다. 원인 둘:

1. 링크 문구가 **"대화 이름"** — 명사라 **라벨처럼** 읽힌다. 누를 것으로 보이지 않는다.
2. 정작 누르고 싶은 **제목 자체가 눌리지 않았다.**

→ 문구를 **동작으로**(`이름 변경` / Rename / 名前を変更) 바꾸고, **제목을 눌러도** 편집에 들어가게
하며 옆에 연필 아이콘을 붙였다. 둘 다 두는 이유: 아이콘을 못 본 사람과 아래 링크를 못 본 사람이
갈리므로, 하나만 두면 한쪽은 계속 못 찾는다.

**규칙으로 남긴다**: 화면 안에서 무언가를 바꾸는 진입점은 **동사로 쓰고, 바꿀 대상 자체를 누를 수
있게** 한다. 명사 라벨은 상태를 알리는 자리에만 쓴다.

## D-188: 무효화는 화면에 떠 있는 쿼리만 다시 묻는다 — 네이티브에서 그것이 낡은 화면이 된다

- 2026-07-30
- **계기**: 사용자 제보 — "대화 제목을 바꾸고 목록으로 가면 옛 이름이 나온다. **실 데이터 연동하면
  개선되나?**" **아니다.** 서버가 아니라 앱 캐시 문제라 API 를 붙여도 그대로다.
- **원인**: React Query 의 `invalidateQueries` 는 기본값이 `refetchType: 'active'` 다 —
  **지금 화면에 떠 있는 쿼리만** 다시 가져오고 나머지는 "낡음" 표시만 붙인다. 표시된 쿼리는
  다음에 마운트될 때 다시 가져오는데, **네이티브에서는 스택이 위로 올라가도 아래 화면이
  unmount 되지 않는다**(react-native-screens 가 freeze 한다). 그래서 돌아와도 `refetchOnMount`
  가 걸리지 않고 옛 값이 그대로 남는다.
- **웹에서는 재현되지 않는다**: 탭 화면이 계속 살아 있어 쿼리가 active 라 즉시 갱신된다.
  → **이번 세션의 네 번째 "플랫폼 경계" 결함**이다(nativewind 가 안 닿는 헤더 → iOS 뒤로가기
  라벨 → 웹 `Alert` 무동작 → 여기). 공통점: **타입도 빌드도 통과하고, 한쪽 플랫폼에서만 틀린다.**
- **결정**: 앱의 모든 무효화를 `hooks/invalidate.ts` 한 곳으로 모으고 **`refetchType: 'all'`** 을 쓴다.
  inactive 쿼리도 즉시 다시 가져오므로 화면이 freeze 돼 있든 아니든 옳은 값이 들어온다.
  과한 재조회가 걱정될 수 있으나 무효화는 **사용자가 무언가를 바꾼 직후에만** 일어나 빈도가 낮다 —
  틀린 화면을 보여주는 비용이 훨씬 크다.
- **결과를 이미 아는 변경은 캐시를 먼저 고친다**: 제목 변경은 `setQueryData` 로 목록의 그 줄을
  즉시 바꾸고, 재조회가 그 위에 서버의 최종값을 덮는다. 재조회가 늦거나 실패해도 화면은 옳다.

## D-189: 스피너는 사용자가 당겼을 때만 — 배경 재조회를 화면에 그리지 않는다

- 2026-07-30
- **계기**: D-188 수정 직후 사용자 제보 — 아이폰에서 제목을 바꾸고 목록으로 가면 **스피너가 뜬 채
  사라지지 않고**, 아래로 한 번 당겨야 정상으로 돌아온다. **내가 만든 회귀다.**
- **원인**: 목록의 `RefreshControl` 이 React Query 의 `isRefetching` 에 그대로 물려 있었다.
  D-188 이전에는 무효화가 inactive 쿼리를 건너뛰어(그게 그때의 버그였다) 재조회가 없었는데,
  `refetchType: 'all'` 로 바꾸자 **화면이 뜨는 바로 그 순간** 재조회가 시작되며 `refreshing=true`
  로 붙는다. iOS 의 `UIRefreshControl` 은 그렇게 붙으면 **스스로 사라지지 않는다.**
- **결정**: **배경 재조회와 사용자의 당김을 나눈다** (`usePullToRefresh`).
  - 배경 재조회 → 화면에 아무 표시도 하지 않는다(값이 조용히 최신이 된다)
  - 사용자가 당김 → **그 동작에 대한 응답으로만** 스피너를 돌린다
  실패해도 반드시 내린다 — 스피너가 남으면 화면이 멈춘 것처럼 보인다.
- **일반화**: 로딩 표시는 **"데이터가 갱신 중"이 아니라 "당신의 동작을 처리 중"** 일 때 띄운다.
  사용자가 시키지 않은 일을 화면에 그리면, 그것이 오래 걸릴 때 사용자는 자기가 뭔가 잘못했다고
  읽는다.
- **한 수정이 다음 결함을 낳았다**: D-188 은 옳은 수정이었지만 그 부작용을 화면에서 확인하지
  않았다. 웹에서는 `RefreshControl` 이 사실상 없어 재현되지 않는다 —
  **이번 세션 다섯 번째 플랫폼 경계 결함**이고, 다섯 중 셋은 실기기 제보로만 드러났다.

## D-190: 대화별 설정과 계정 삭제 — 그리고 대상을 렌더에 묶지 않는다

- 2026-07-30
- **계기**: M7 묶음 4b (§11-4 2-6 알림/고정/숨김 · 2-12 계정 삭제).

### 대화별 설정 (2-6)

- **알림 끄기는 기간을 고른다**(1시간·8시간·1주일·해제할 때까지). `muted_until` 이 불리언이 아니라
  **시각**인 이유가 이것이다 — 켜고 끄는 두 상태로는 "잠깐만 조용히"가 표현되지 않는다.
  지난 시각은 자동으로 풀린다(켜는 동작을 따로 요구하지 않는다).
- **숨김은 나가기가 아니다**: 목록에서 잠시 치우는 것이고 **새 메시지가 오면 돌아온다.**
  그래서 판정이 "숨겼는가"가 아니라 **"숨긴 뒤로 새 메시지가 없었는가"** 다(`isHiddenFromList`).
  그 사실을 **누르기 전에** 시트에 적는다 — 나가는 줄 알고 누르면 안 된다.
- **고정·알림 끔은 아이콘으로만** 알린다. 글자를 넣으면 제목이 밀린다.
- 정렬(고정 먼저, 고정끼리는 나중에 고정한 것이 위)과 필터는 전부 `rules.ts` 에 두고 9건을 고정했다.

### 계정 삭제 (2-12 · 11-4-A) — App Store 5.1.1(v)

- **웹 탈퇴와 정확히 같은 동작**이다(서버가 `WithdrawService` 재사용). 웹은 유예, 앱은 즉시처럼
  갈라지면 **어느 쪽이 회사의 정책인지 아무도 답하지 못하게 된다.**
- **유예 일수를 서버가 알려준다**(`WithdrawalOptions.grace_days`): "며칠 뒤 영구 삭제"를
  **누르기 전에** 보여야 삭제인지 비활성인지가 분명하다.
- **재인증 수단도 서버가 정해 준다**: 소셜 전용 회원은 비밀번호를 알 수 없으므로(가입 시 무작위 UUID)
  비밀번호 칸만 그리면 **그 사람은 계정을 지울 수 없다** — 5.1.1(v)가 요구하는 바로 그 사용자다.
- **삭제 후 결과 화면을 한 번 거친다**: 바로 로그아웃하면 무슨 일이 일어났는지 읽을 새가 없다.
  확인을 누르면 그때 세션을 비운다(서버가 토큰을 폐기했으므로 앱도 비워야 401 로 튕기지 않는다).

### 곁들여 잡은 결함 — 대상을 렌더 시점에 묶으면 조용히 실패한다

처음에는 `useConversationSettings(target?.id ?? 0)` 처럼 **훅 호출 시점에 대상 id 를 묶었다.**
시트를 닫으면서 호출하는 구조라(`setTarget(null)` → `mutate()`) 대상이 사라진 뒤에 부르게 되고,
`id=0` 으로 없는 대화를 고치려다 **예외가 나고 아무 일도 일어나지 않았다** — 화면에는 시트가
닫히는 것만 보였다. 눌렀는데 아무 변화가 없는, 가장 나쁜 종류의 실패다.

→ **대상은 mutate 의 인자로 넘긴다**(`mutate({ id, patch })`). 렌더 시점의 상태에 기대지 않으므로
   호출 순서가 어떻든 옳은 대상에 간다. 화면 쪽도 **대상을 먼저 집고 그다음 시트를 닫는다.**

**일반화**: 변경 대상은 **호출 시점에 인자로** 정한다. 렌더 상태에 묶으면, 그 상태를 지우는 코드와
같은 함수 안에 있을 때 조용히 빗나간다.

## D-191: 초대 링크·공개 채널 — 모으는 두 가지 방법, 그리고 열거값을 늘리면 분기가 샌다

- 2026-07-30
- **계기**: M7 묶음 5 (§11-5). 지금은 방장이 **아이디를 알아야** 부를 수 있어, 모르는 사람을
  모을 방법이 없다. 두 답을 함께 넣는다 — 링크는 **데려오고**, 공개 채널은 **찾아오게 둔다.**
- **만료를 화면에 적는다**(「링크는 7일 뒤 만료됩니다」): 만료가 필수인 이유는 무기한 링크가
  유출됐을 때 회수 수단이 폐기밖에 없어서인데, 그 사실을 만들기 전에 알려야 기대가 어긋나지 않는다.
- **미리보기는 내용을 주지 않는다**: 대화명과 인원수까지다. 링크를 주운 사람에게 대화를 보여주면
  **유출이 곧 열람**이 된다. 사용 가능 여부(`usable`)도 **서버가 판정해서** 준다 —
  화면이 다시 계산하면 두 곳의 답이 언젠가 갈린다.
- **참여 후에는 `replace` 로 갈아탄다**: 뒤로가기가 초대 화면으로 돌아오면 이미 참여한 링크를
  다시 수락하려는 화면이 나온다.
- **공개 채널 진입점은 "새 대화" 안에** 뒀다. 둘 다 *대화를 시작하는* 행동이라 같은 자리가 맞고,
  별도 탭으로 빼면 하루에 몇 번 쓰지 않는 칸이 하나 더 생긴다(D-185 와 같은 판단).
- **공지 채널(read_only)에서는 입력바 대신 안내를 둔다**: 입력바를 두면 눌러 보고 나서야 못 쓰는
  곳임을 안다. 채널 목록에서도 📢 아이콘으로 **들어가기 전에** 알린다.

### 곁들여 잡은 결함 — `kind` 에 값을 더하면 기존 분기가 조용히 틀린다

`ConversationKind` 에 `'channel'` 을 더했더니, `kind === 'group'` 으로 갈라 두었던 자리들이
채널을 **1:1 로 취급**하기 시작했다:

- `displayTitle` — 채널 제목 자리에 **방장 이름**이 나왔다("온돌 공지" → "김온돌")
- 목록의 참여자 수 — 채널에는 표시되지 않았다
- `info.tsx` 의 관리 권한 — 채널 방장이 초대 링크를 만들 수 없었다

전부 `kind === 'group'`(포함 조건)으로 쓴 탓이다. **`kind !== 'direct'`(제외 조건)로 뒤집으면**
새 종류가 들어와도 기본 동작이 "여럿이 있는 대화"가 된다 — 1:1 만이 진짜 예외이기 때문이다.

**규칙**: 열거값을 늘릴 때는 **그 값을 쓰는 분기를 전수로 찾는다.** 그리고 분기는 가능하면
**예외를 제외**하는 형태로 쓴다 — 포함 조건은 값이 늘 때마다 손봐야 하지만, 제외 조건은
새 값을 기본 동작으로 받아들인다.

---

## D-192: 미룬 것은 목록에, 빠뜨린 것은 원인까지 (2026-07-30)

**결정**: 작업을 미루거나 빠뜨린 것을 발견하면, **대화나 커밋 메시지로 끝내지 않고** 다음 세 곳에
남긴다. 미룬 이유가 없으면 다음 사람이 "빠뜨린 것"으로 읽고, 원인이 없으면 같은 일이 반복된다.

| 어디 | 무엇 | 없으면 |
|---|---|---|
| `ROADMAP.md` 해당 마일스톤 | 체크박스 한 줄 | 목록에 없는 일은 끝나지 않는다 |
| 계획 문서(§) | **왜** 미뤘는지 | 다음 사람이 누락으로 읽고 판단을 되풀이한다 |
| 코드 | `TODO(마일스톤)` + 문서 링크 | 그 화면을 여는 사람이 못 본다 |

**이유**: 미룬 판단 자체는 대개 옳다 — M7 에서 딥링크 복귀를 못 닫은 건 "목업에는 진짜 로그인이
없다"는 사실 때문이었다. 문제는 **그 판단이 커밋 메시지에만 남으면 아무도 찾지 못한다**는 것이다.
커밋 메시지는 그 커밋을 찾는 사람만 읽는다. 반대로 ROADMAP 에만 적으면 이유를 몰라 재검토가 반복된다.

**넓게 적는다**: 수선 범위를 좁게 적으면 좁게 고친다. 초대 딥링크 복귀를 "초대 복귀"로 적으면
푸시 알림 진입은 그대로 남는다 — 그래서 **"목적지 보존"**으로 적었다.

### 곁들여 — 틀린 주석은 없는 주석보다 나쁘다

이 점검에서 나온 4건 중 하나(**아바타 표시 §11-4 2-9**)는 미룬 것이 아니라 **빠뜨린 것**이었다.
`types.ts` 계약에 `avatar` 가 5곳 있는데도 화면 9곳 전부 이름 첫 글자만 그렸다.

원인이 코드에 있었다. `Avatar` 컴포넌트 주석이 **"아직 프로필 이미지가 계약에 없다"**고 적혀
있었다 — D-183 에서 계약을 먼저 확정할 때 넣었으므로 **사실과 다르다**. 주석만 옛말로 남은 것이다.
화면을 짜는 동안 그 주석을 읽고 없는 줄 알았다. 주석이 **확인을 대신해 버렸다.**

**규칙**: "아직 없다 / 지원하지 않는다"처럼 **다른 파일의 상태를 단정하는 주석**은, 그 파일이
바뀌면 거짓이 된다. 이런 주석은 (a) 쓰지 않거나 (b) 대상 파일을 바꾸는 커밋에서 함께 고친다.
없는 주석은 확인을 유도하지만, 틀린 주석은 확인을 막는다.

---

## D-193: 보존 안내와 아바타 — 알리는 문구는 실제로 벌어지는 일과 같아야 한다 (2026-07-30)

M7 마지막 묶음. §11-6 보존 안내와, D-192 점검에서 누락으로 드러난 §11-4 2-9 아바타를 함께 닫았다.

### 안내 문구는 **삭제 방식에 따라 갈린다**

보존 정책에는 축이 둘 있다 — 며칠이냐(`retention_days`)와 어떻게 지우냐(`retention_mode`).
`hard` 는 행을 없애고 `anonymize` 는 본문만 비우고 시각·발신자를 남긴다. 그런데 안내를
"삭제됩니다" 한 문장으로 두면, `anonymize` 인 사이트에서 **화면이 거짓을 말한다**:
사용자는 남아 있는 시각·발신자를 보고 시스템이 잘못 지웠다고 여긴다. 그래서 문구를 두 벌 둔다.

닫기 버튼도 두지 않는다. 한 번 닫으면 몇 달 뒤 메시지가 사라질 때 **아무 예고도 없었던 것**이
되기 때문이다 (D-157: 운영 중인 시스템은 사용자에게 거짓을 말하지 않는다).

`shouldShowRetentionNotice` 가 무제한일 때 안내를 **감추는** 것도 같은 이유다 — 일어나지 않는 일을
경고하면 그 다음 경고도 함께 무시된다.

### 전역 정책은 대화 응답에 섞지 않는다 (`GET /chat/policy`)

`ChatPolicy` 를 따로 받는다. 대화마다 실어 보내면 같은 값이 N벌 오고, 관리자가 바꿨을 때
무엇을 무효화해야 하는지도 흐려진다. 두 축의 합성은 `effectiveRetentionDays` **한 곳**이 하고,
화면(배너·정보 화면)은 그 결과만 그린다 — 두 곳에서 계산하면 언젠가 답이 갈린다.

### 아바타 — 대체 표시는 **사람마다 달라야** 쓸모가 있다

프로필 사진은 대부분의 회원에게 없다. 빈 자리를 두면 목록이 정렬을 잃고, 회색 사람 아이콘으로
채우면 전부 같은 얼굴이 되어 오히려 구분이 안 된다. **이름 첫 글자**는 사람마다 다르므로
사진이 없어도 줄을 식별할 수 있다. 이미지 로드가 실패하면 첫 글자로 되돌아간다 —
깨진 이미지 아이콘은 정보가 아니다.

**`displayAvatar` 는 `displayTitle` 과 같은 예외를 써야 한다**(`kind !== 'direct'`). 1:1 은
대화 자신의 아바타가 없어 상대의 것을 쓴다. 제목만 상대 이름으로 바꾸고 아바타는 대화 것을 쓰면
**이름은 상대인데 사진은 빈 줄**이 된다. 두 함수를 나란히 두고 테스트로 짝을 고정했다(D-191 의 연장).

### 곁들여 — `absoluteUrl` 이 `data:` 를 망가뜨리고 있었다

`http(s):` 만 통과시키고 나머지에 호스트를 붙이던 탓에, 이미지를 인라인으로 실어 보내는 응답
(캡차가 그렇다)이 오면 **주소가 망가진 채 조용히 깨진 이미지**가 됐다. `data:` 도 통과시킨다.

---

## D-194: 앱 로그인 — 우리 앱 하나에만 열린 문, 그리고 세션 없는 캡차 (2026-07-30)

M8 첫 슬라이스. `POST /api/v1/auth/login` — 앱이 아이디·비밀번호로 사용자 위임 토큰을 받는 경로.

### 이것은 ROPC 가 아니다 — `api_clients.first_party`

아이디와 비밀번호를 받는 문을 아무 등록 앱에나 열어 주면 **서드파티가 우리 회원의 비밀번호를
직접 받게 되고**, OAuth 를 둔 이유가 정면으로 무너진다. 그래서 `first_party` 플래그가 세워진
클라이언트만 통과한다. 기본값이 FALSE 인 것이 요점이다 — 기존·향후 서드파티는 전부 막힌 상태로
시작하고, 여는 것은 명시적 행위여야 한다.

**판정 순서가 규칙이다**: 클라이언트 검증을 자격 검증보다 **먼저** 한다. 뒤집으면 서드파티 앱이
이 경로로 아이디·비밀번호 조합의 유효성을 확인할 수 있어, 문을 닫아 둔 뜻이 없어진다.

**없는 client_id 와 서드파티는 같은 코드로 답한다** — 구분하면 `client_id` 를 하나씩 넣어 보며
등록된 앱 목록을 알아낼 수 있다. 반면 **정지된 1st-party 앱은 `client_disabled`** 로 구분해
답한다: 운영자에게 `not_first_party` 를 주면 "왜 우리 앱이 서드파티냐"를 쫓느라 정지 사실을
못 본다. 원인과 다른 증상을 보이면 안 된다.

### 웹과 판정을 공유한다

자격 검증·차단·이메일 미인증·휴면·탈퇴 유예는 `LoginService`(D-036) 가 정하고 앱도 **그것을
그대로 쓴다**. 실패 카운터도 웹과 **같은 `(IP, 아이디)` 키**를 쓴다 — 축이 갈리면 한쪽 문으로
무제한 시도할 수 있다.

**계획서와 어긋난 지점 하나를 서버 쪽으로 정리했다.** §11-1 은 "휴면 계정은 토큰을 발급하지 않고
해제 안내를 준다"고 적었지만, 서버는 이미 **휴면이면 로그인이 성립하고 그 자리에서 복원**한다
(`domain::member::evaluate_login`). 앱만 거부하면 정책이 둘로 갈리므로(D-175 의 교훈) 서버 정책을
따랐다. 앱의 `dormant_account` 코드는 **남겨 둔다** — 파생 사이트가 정책을 바꿀 수 있는 지점이고,
서버가 보내면 앱이 문구를 갖고 있어야 한다. 그 사실을 `types.ts` 에 적었다(D-192 의 규칙).

### 세션 없는 캡차 — `captcha_challenges` 테이블

웹은 문제와 정답을 세션에 둔다(`CAPTCHA_KEY`). **앱에는 세션이 없다** — Bearer 토큰으로 다니기
때문이다. 정답을 앱에 내려보내는 것은 캡차를 없애는 것과 같으므로, 서버가 보관하고 `id` 로 묶는다.

- **인메모리가 아니라 PG**: 발급한 인스턴스와 검증하는 인스턴스가 다르면 정답이 없다고 나온다
  (D-179 와 같은 함정). 로그인 시도할 때만 닿는 경로라 왕복은 bcrypt 옆에서 무시할 수준이다.
- **정답은 평문**: 캡차 정답은 비밀이 아니다. 이 값을 읽을 수 있는 상대는 이미 DB 를 읽고 있고,
  그 상황에서 지켜야 할 것은 캡차가 아니다. 해시로 두면 수 비교(산술)와 대소문자 무시 비교
  (이미지)를 할 수 없어 판정이 오히려 나빠진다.
- **한 번 쓰면 끝 — 틀려도 끝**: 틀린 답에 같은 문제를 다시 주면 산술은 후보가 18개뿐이라
  전수로 뚫린다. 소진 표시를 판정 **전에** `UPDATE ... WHERE NOT used` 한 문장으로 한다 —
  순서를 뒤집으면 같은 id 로 병렬 요청을 던져 같은 결과를 얻는다(D-152 의 규칙).
- **이미지 조회는 소진시키지 않는다**: 새로고침·화면 회전은 답하는 행위가 아니다. 여기서
  소진시키면 이미지를 두 번 본 사용자가 답할 기회를 잃는다.

**캡차는 잠금 앞에 두는 완충**이다. `CAPTCHA_AFTER_FAILS`(2) < `MAX_FAILS`(5) 를 단위 테스트가
강제한다 — 같거나 크면 사람은 캡차를 볼 기회 없이 잠기고 이유도 모른 채 15분을 기다린다.
그리고 자격 검증 **앞에** 둔다: 캡차의 목적이 bcrypt 를 돌리지 않는 것이다.

### 시드가 없으면 기능이 닿을 수 없다

`first_party` 기본값이 FALSE 이므로, 시드가 없으면 **엔드포인트는 존재하지만 통과할 수 있는
클라이언트가 하나도 없다.** 파생 사이트마다 손으로 SQL 을 넣게 만들면 뼈대가 아니다(D-026).
그래서 `db::seed` 가 `ondol-chat-app`(= `APP_CLIENT_ID` 상수, 앱의 `EXPO_PUBLIC_CLIENT_ID`
기본값과 같은 문자열)을 `client_type='public'` · `first_party=TRUE` 로 한 번 심는다.
시크릿은 두지 않는다 — 앱 번들은 뜯어볼 수 있어 숨길 곳이 없고, 신뢰는 플래그가 판정한다.

문자열이 어긋나면 `client_not_first_party` 로 막히는데 그 증상만으로 원인을 찾기 어렵다 —
그래서 서버 상수 하나로 고정하고 시드가 그것을 쓴다. 통합 테스트가 시드의 존재까지 확인한다.

---

## D-195: 앱 내 계정 삭제 — 정책은 웹과 하나, 증빙은 확인된 것만 (2026-07-30)

M8 두 번째 슬라이스. `DELETE /api/v1/auth/account` + `GET /auth/withdrawal-options` +
`POST /auth/restore`. App Store 5.1.1(v) — 계정을 만들 수 있는 앱은 앱 안에서 지울 수 있어야 한다.

### 웹 탈퇴와 정확히 같은 동작

같은 `WithdrawService`(D-175)를 쓰고 유예 일수도 **같은 `withdraw_grace_days` 설정**에서 읽는다.
웹은 유예, 앱은 즉시처럼 갈라지면 어느 쪽이 회사의 정책인지 아무도 답하지 못하게 된다.
유예가 있으면 소프트 삭제 + `purge_at`, 0이면 즉시 삭제 + `purge_at: null` — 앱이 그 값으로 문구를 가른다.

### 성공하면 그 계정의 토큰을 전량 폐기한다

아니면 다음 요청이 401 로 튕기고 사용자는 **"지웠는데 아직 로그인돼 있다"**를 본다.
유예 삭제에서도 폐기한다 — 유예는 "되돌릴 수 있다"는 뜻이지 "계속 쓴다"는 뜻이 아니다.

폐기 실패로 200 을 뒤집지는 않는다(삭제는 이미 끝났고, 뒤집으면 사용자가 지워진 계정을 다시
지우려 한다). 대신 `error!` 로 남긴다 — 남은 토큰은 보안 사건이므로 삼키지 않는다(D-102).

### 소셜 증빙은 **거부하는 것이 정직하다**

`WithdrawProof::Social` 은 "소셜 콜백이 그 identity 가 이 회원의 것임을 확인한 뒤에만" 만들어야
한다(D-177). 확인 없이 받으면 **아무 소셜 계정으로 남의 계정을 지울 수 있다.** 그 확인 경로는
앱 소셜 로그인(`POST /auth/social/*`, 다음 슬라이스)과 함께 온다 — 운반체보다 여정이 먼저다.

그래서 `withdrawal_options.social_providers` 를 **지금은 비워 보낸다.** 실제 연결 목록을 주면
앱이 **누르면 실패하는 버튼**을 그린다 — 없는 것보다 나쁘다. 대신 수단이 하나도 없는 계정에는
앱이 "앱에서 본인 확인을 할 수 없다 + 웹에서 탈퇴하기"를 띄운다. 버튼도 설명도 없는 빈 화면은
"고장났나?"로 읽히므로, **할 수 있는 일을 알려 주는 것**이 막다른 화면보다 낫다.

> 오늘 이 상태에 닿는 실사용자는 없다 — 소셜 전용 회원은 앱에 로그인할 방법 자체가 아직 없다.
> 그 문이 열리는 슬라이스에서 티켓 경로도 함께 열린다.

### 복구도 같은 관문을 지난다

`POST /auth/restore` 는 로그인과 **같은 `first_party_or_reject`** 를 쓴다. 관문이 둘이면 한쪽에만
방어를 붙이는 실수가 언젠가 난다 — 그러면 복구 경로가 "비밀번호를 받는 두 번째 열린 문"이 된다.

자격을 다시 검증하는 이유: `withdrawal_pending` 응답만으로는 이 요청을 보낸 사람이 본인인지 알 수
없고, 앱에는 세션이 없어 "방금 비밀번호를 맞혔다"를 담아 둘 곳도 없다.

유예 중이 아닌 계정에는 **409 `not_withdrawing`** 이다 — 토큰을 주면 이 경로가 두 번째 로그인 문이 된다.

### 곁들여 — 상수 불변식은 컴파일 타임에

`CAPTCHA_AFTER_FAILS < MAX_FAILS`(D-194) 를 테스트가 아니라 `const _: () = assert!(...)` 로 옮겼다.
clippy 의 `assertions_on_constants` 가 알려준 것을 **개선으로 받았다** — 두 값이 상수이므로 어긋난
설정이 빌드를 통과할 이유가 없다. 테스트로 두면 테스트를 돌리기 전까지 잘못된 바이너리가 존재한다.

### 곁들여 — `openWeb` 을 `config.ts` 로

로그인 화면의 지역 함수였는데 탈퇴 화면도 같은 것이 필요해졌다. `absoluteUrl`(API_BASE)과
**출처가 다르다**: 사람이 읽는 사이트는 `WEB_ORIGIN` 이다. 헤드리스 구성(D-111 트랙 B)에서는
그 둘이 다른 호스트라, 섞으면 "회원가입" 링크가 API 호스트로 간다.

---

## D-196: Apple 로그인 — 서명은 라이브러리가, 판정은 우리가 (2026-07-30)

M8 세 번째 슬라이스. `POST /api/v1/auth/social/apple` — 네이티브 시트의 `identityToken` 을
사용자 위임 토큰으로 바꾼다. **App Store 4.8**: 소셜 로그인을 제공하면 동등한 프라이버시 보호
수단이 필요하고, 실무상 그것을 만족시키는 것이 Sign in with Apple 이다 — 없으면 리젝된다.

### 별도 핸들러 — 공용 트레이트를 넓히지 않는다

`OauthProvider` 는 `authorize → token → userinfo` 3단을 전제하는데 Apple 은 셋 다 어긋난다:
`client_secret` 이 정적 문자열이 아니라 **서명된 ES256 JWT** 이고, **userinfo 엔드포인트가 없어**
정보를 `id_token` 클레임에서 뽑고, 콜백이 GET 이 아니라 **POST**(form_post)로 온다.
하나뿐인 예외를 위해 트레이트를 넓히면 나머지 셋이 쓰지 않는 구멍이 계약에 남는다(D-161).

### 검증에서 우리가 정하는 것과 맡기는 것

RSA 서명 검증을 손으로 쓰면 취약점을 손으로 쓰는 것이다 — `jsonwebtoken` 이 한다.
**우리 일은 그것을 올바르게 부르는 것**이고, 규칙 셋이 그 안에 있다:

1. **알고리즘을 우리가 지정한다.** 토큰의 `alg` 를 믿으면 `alg: none` 우회가 열린다.
2. **`kid` 가 가리키는 키만 쓴다.** 모든 키로 차례로 시도하는 구현을 흔히 보는데, 그러면 Apple 이
   키를 회전하는 동안 옛 키로 서명된 토큰이 계속 통과한다 — 회전의 뜻이 없어진다.
3. **클레임 판정은 도메인이 한다**(`accept_claims`). 만료·발급자·`aud` 를 라이브러리에도 맡기면
   판정 규칙이 두 곳에 있게 되고, 언젠가 갈린다.

**`aud` 후보가 둘이다**: 웹 OIDC 는 **서비스 id**, 앱 네이티브 시트는 **번들 id** 를 `aud` 로
받는다. 하나만 허용하면 두 경로 중 하나가 반드시 막힌다 — 그래서 `AppleCfg::audiences()` 다.
서명이 맞다고 우리 토큰인 것은 아니다: Apple 이 **다른 앱에** 발급한 토큰도 서명은 맞으므로,
`aud` 를 보지 않으면 남의 앱 토큰으로 우리 서비스에 로그인할 수 있다.

### 순수 함수로 둔 이유 — 실 키 없이 검증되어야 한다

`verify_id_token` 과 `client_secret_jwt` 는 **네트워크를 타지 않는다**(JWKS·개인키를 인자로 받는다).
테스트가 자기 키쌍으로 토큰을 서명하고 그 키로 만든 JWKS 를 넘겨 **검증기를 실제로 돌린다** —
다른 키·`alg:none`·만료·`aud` 위조·키 회전·빈 JWKS 까지 11건.

경계를 두지 않으면 "실 키가 생길 때까지 확인 불가"인 코드가 되고, **그런 코드는 실 키가 생기는
날 처음 실행된다.** 남는 미검증 구간은 Apple 호스트와의 실제 왕복 하나이고, ROADMAP 에 수동
확인 항목으로 적었다(D-117 PG 샌드박스와 같은 취급).

### 계정 생성은 웹과 **같은 함수**를 쓴다

`create_social_account` 를 `social.rs` 에서 공유로 뽑았다. 이 함수가 하는 세 가지
(`password_set_at = NULL` · `signup_provider` 기록 · `link_identity`)를 **한 곳이라도 빠뜨리면
그 계정은 탈퇴조차 할 수 없게 된다** — D-175 가 정확히 그 사고였다. 경로마다 다시 쓰면 언젠가
하나가 빠진다.

### 이메일이 겹치면 만들지도, 잇지도 않는다

자동 병합은 금지다(D-088): 이메일이 같다는 것만으로 계정을 잇게 두면 남의 이메일을 쓰는 소셜
계정으로 그 계정을 가져갈 수 있다. 그렇다고 두 번째 계정을 조용히 만들면 사용자는 자기 글이
사라진 것처럼 느낀다 — 그래서 **409 `social_email_taken` 으로 알려 주고 멈춘다.**
확인되지 않은 이메일은 애초에 쓰지 않는다(그 주소로 보내는 메일이 남에게 갈 수 있다).

### 없는 기능은 없다고 답한다

자격증명이 없으면 **501 `provider_disabled`** 다 — 켜지지 않은 기능을 500 으로 알리지 않는다.
파생 사이트는 Apple 없이도 돌아야 한다(D-026). 관문 순서도 규칙이다: **1st-party 판정이
가장 먼저**다. 뒤에 두면 서드파티가 이 경로로 토큰 검증 서비스를 공짜로 쓰고, Apple 설정 여부까지
알아낼 수 있다.

### JWKS 캐시는 인스턴스마다 따로

**공개키 캐시**이므로 인스턴스가 각자 들고 있어도 답이 달라지지 않는다 — 로그인 잠금 카운터와
성격이 다르다(D-179 의 구분). 갱신 실패 시 **낡은 캐시를 쓴다**: Apple 이 잠깐 안 될 때 전
사용자의 로그인을 막는 것보다 조금 오래된 공개키로 검증을 계속하는 편이 안전하다(서명이 맞지
않으면 어차피 거부된다). 다만 **빈 목록으로 캐시를 덮지 않는다** — 덮으면 그 순간부터 모든
로그인이 막히고 원인이 우리 캐시에 있게 된다.

---

## D-197: 친구는 행 하나 — 방향은 요청자가 갖는다 (2026-07-30)

M8 네 번째 슬라이스. `chat_friends` + 친구 API 5개. 앱 `rules.ts::friendRequestOutcome` 이 이미
계약이었으므로 그 표를 그대로 서버 도메인으로 옮겼다(§11-0 드리프트 방어 3 의 실현).

### 관계는 **행 하나**다 — 양방향 미러링을 하지 않는다

두 행으로 두면 수락·거절·차단이 두 곳을 고쳐야 하고, **한쪽만 고쳐지는 순간 "나는 친구인데
상대는 아니다"** 가 생긴다. 방향은 `requester_id` 가 갖고, 조회하는 쪽이 자기 기준으로
`outgoing` 을 계산한다. 그 계산이 **SQL 한 곳에만** 있어야 목록·요청함·배지가 같은 답을 낸다.

`pair_key`('min:max')에 UNIQUE 를 걸었다. 응용이 먼저 확인해도 **동시 요청은 DB 가 막는다**
(D-138 의 원칙) — 특히 교차 요청은 두 사람이 같은 순간에 누르는 흐름이라 경합이 이론이 아니라
일상이다. 자기 자신 관계도 CHECK 로 막는다: 도메인이 막지만 경로가 늘어도 유지되어야 한다.

### 결과는 **오류가 아니라 값**이다

교차 성립·이미 친구·유예 중은 전부 정상 흐름이고 화면이 각각 다른 문구를 보여줘야 한다.
HTTP 오류로 던지면 그 구분이 상태코드로 뭉개진다 — `200 { outcome }` 으로 돌려준다.

`already_friends` 와 `accepted` 를 나눈 이유도 같다: 둘 다 성공이지만 **방금** 친구가 된 것과
원래 친구였던 것은 다른 말이다.

### 판정 순서가 규칙이다

**자기 자신 → 차단 → 기존 관계 → 상한.** 차단을 상한보다 뒤에 두면 "친구가 꽉 찼습니다"가
**차단 사실을 흘린다** — 차단은 상대가 알아서는 안 되는 정보다(알면 우회 계정을 만드는 신호).

기존 관계를 상한보다 먼저 보는 것도 필요하다: 아니면 상한에 닿은 사용자가 **이미 친구인
사람**에게 "꽉 찼다"는 답을 받는다.

**없는 회원은 차단된 회원과 똑같이** 답한다 — 구분하면 id 를 하나씩 넣어 보며 회원의 존재
여부를 알아낼 수 있다.

### 경합 뒤에는 다시 판정한다

삽입이 UNIQUE 로 실패하면 두 경우다: ① 내가 두 번 눌렀다, ② 상대가 같은 순간에 요청했다.
거기서 성공으로 끝내면 ②에서 **두 사람이 서로 pending 으로 남는다**(둘 다 상대의 수락을
기다린다). 그래서 충돌 뒤 관계를 다시 읽어 교차 성립이면 수락으로 바꾼다.

### 거절은 남기고, 친구 끊기는 지운다

거절 행을 지우면 즉시 재요청이 가능해 **거절이 무의미해진다** — 7일 유예의 기준점이 그 행의
`responded_at` 이다. 반면 친구 끊기는 내 쪽 정리이고 다시 친구가 되는 것을 막을 이유가 없어
행을 지운다. 그리고 **멱등**이다: 이미 끊긴 관계를 지워도 성공이다 — 404 를 주면 화면이 "실패"를
그리는데 실제로는 이미 친구가 아니다.

유예가 지난 재요청은 거절 행을 **pending 으로 되돌리면서 `responded_at` 을 비운다.** 비우지
않으면 새 요청이 옛 응답 시각을 기준으로 판정되고, 되돌리지 않으면 "요청됨"이라고 답하고
아무 일도 일어나지 않는다(사용자는 영원히 기다린다).

### 포트를 따로 둔 이유 (D-160)

대화는 "누가 참여하는가"의 문제이고 친구는 "누가 서로를 아는가"의 문제다. 한 트레이트에 밀어
넣으면 대화를 고칠 때 친구 리포지토리까지 다시 구현해야 한다 — `FriendRepository` 를 따로 뒀다.

곁들여 `actor`·`infra_500` 을 `api/public/mod.rs` 로 올렸다. 채팅과 친구가 함께 쓰므로 —
각자 두면 한쪽만 로그 형식이나 오류 코드를 고치는 일이 생긴다.

---

## D-198: 스냅샷은 원본보다 오래 살아야 한다 (2026-07-30)

M8 다섯 번째 슬라이스. `chat_reports`(스냅샷 JSONB) + 신고·차단 API 4개.

### 이 기능의 존재 이유가 스냅샷이다

신고 직후 가해자가 메시지를 지우면 **증거가 사라진다**(§11-4 2-2 로 삭제가 가능해진다).
신고 시점에 본문을 박제하면 두 가지를 동시에 얻는다:

1. 원본이 지워져도 판단할 수 있다
2. 관리자가 **대화 전체를 열람하지 않아도 된다** — 열람 범위를 신고된 구간으로 좁히는 것이
   프라이버시 경계다. `REPORT_SNAPSHOT_CONTEXT`(5)가 그 경계의 크기다: 크면 사적 대화를
   넓게 읽고, 0 이면 맥락 없이 한 줄로 판단해야 한다.

**`message_id` 에 FK 를 걸지 않는다.** 걸면 원본 삭제가 신고를 함께 지우고, 그러면 지우고
도망가는 것이 통한다. 스냅샷도 **값으로** 저장한다 — 참조면 원본이 지워질 때 함께 빈다.

기존 `reports` 테이블을 쓰지 않은 이유: 그건 `post_id`/`comment_id` 전용이라 대상을 표현할 수
없고, 컬럼을 더 붙이면 게시판 신고와 채팅 신고가 섞여 어느 쪽 규칙도 명확하지 않게 된다.

### 대상은 **서버가** 정한다

클라이언트가 보낸 `reported_user_id` 를 믿으면 **남을 지목해 신고할 수 있다.** 계약 호환을
위해 받되 무시하고, 메시지에서 실제 작성자를 읽는다.

**참여자만 신고할 수 있다.** 남의 대화를 신고하면 그 대화의 사본이 관리자에게 전달되므로,
참여 확인 없이 열어 두면 그것이 곧 열람 수단이 된다. 참여자가 아니면 **403 이 아니라 404** 다 —
403 은 "그 대화가 존재한다"를 알려 주는 답이다.

**모르는 사유는 거부한다**(`other` 로 바꾸지 않는다). 바꾸면 사유 통계가 조용히 오염되고,
나중에 라벨로 쓸 때(D-136) 그 오염을 되돌릴 수 없다. 도메인이 막고 DB CHECK 도 막는다.

**중복은 오류로 알린다**: 조용히 성공시키면 사용자는 두 번째 신고가 접수된 줄 알고 관리자
큐에는 하나만 있다. 중복 판정 단위는 `(신고자, 메시지)` 다 — 메시지 단위로 막으면 여러
피해자의 신고가 하나로 뭉개진다.

### 차단은 친구 관계를 해제한다

남겨 두면 **"친구인데 메시지가 안 보이는"** 상태가 되고, 친구 목록에는 있는데 대화는 막힌
모순이 화면에 남는다. 애그리게이트를 넘는 효과라 **유스케이스가 조율한다** — 리포지토리 한쪽에
숨기면 다른 경로로 차단할 때 빠진다. 차단을 **먼저** 쓴다: 뒤집으면 친구만 끊긴 채 차단이
실패하는 창이 생기고, 그건 사용자가 의도한 것과 다른 상태다.

**해제는 친구 관계를 되살리지 않는다** — 의도하지 않은 관계 부활이 "다시 요청하면 된다"보다 나쁘다.

### 차단 사실은 어느 쪽으로도 새지 않는다

- 상대에게 **알리지 않는다**(알림·이벤트 없음) — 알리면 우회 계정을 만드는 신호가 된다
- 목록은 **내가 차단한 사람만** 준다. 나를 차단한 사람을 보여주면 그쪽의 차단이 내 화면에 드러난다
- 같은 그룹에 있는 사람을 차단해도 **내보내지 않는다** — 그룹 소속은 방장의 몫이고,
  내보내면 차단 사실이 그쪽에 드러난다. 나는 메시지만 안 보면 된다

차단된 메시지는 **서버가 목록에서 빼지 않는다.** 접는 것은 화면의 일이다 — 서버가 빼면
"펼쳐 보기"가 불가능해지고, 대화 맥락에 구멍이 생겨 남은 사람들의 대화가 읽히지 않는다.

### 곁들여 — `SELECT 1` 은 PG 에서 `int4` 다

존재 확인 쿼리를 `SELECT 1` + `Option<(i64,)>` 로 쓰면 **타입 불일치로 500** 이 된다.
통합 테스트 7건이 한꺼번에 깨져서 잡혔다(단위 테스트는 가짜 리포지토리라 못 잡는다).
실제 컬럼을 고르는 편이 안전하다.

---

## D-199: 재시도는 선점으로만 막힌다, 삭제는 자리를 남긴다 (2026-07-30)

M8 여섯 번째 슬라이스 — 대화방 기능의 **메시지 쪽**(§11-4 2-1/2-2/2-4/2-8/2-11).

### 멱등키는 **선점**이어야 한다 (2-8)

"보내기 전에 같은 키가 있는지 확인"으로는 막히지 않는다: 두 요청이 동시에 오면 **둘 다
"없다"를 보고 둘 다 쓴다.** `ON CONFLICT DO NOTHING` 이 그 경쟁을 한 문장으로 끝낸다(D-148).

충돌했을 때 **기존 메시지를 그대로 돌려준다.** 오류를 주면 앱이 다시 재시도하고, 새로 만들면
같은 말이 두 번 남는다. 상태코드는 가른다 — 새로 만들면 **201**, 재시도면 **200** 이라
앱이 "이미 보냈다"를 구분할 수 있다. 그리고 **재시도는 다시 팬아웃하지 않는다**:
같은 메시지가 두 번 도착하면 화면에 두 줄이 뜬다.

### 레이트리밋의 카운터는 **메시지 그 자체**다 (2-4)

별도 저장소를 두지 않았다 — 메시지가 이미 테이블에 있으므로 창 안의 건수를 세면 그것이 정확한
카운터이고, **인스턴스가 늘어도 답이 갈리지 않는다**(D-179 의 함정을 애초에 만들지 않는다).
`(sender_id, created_at DESC)` 인덱스가 그 조회를 받친다.

**창을 둘 둔다**: 짧은 창만 있으면 10초마다 19건씩 영원히 보낼 수 있고, 긴 창만 있으면 1분
안의 60건을 1초에 쏟아부을 수 있다. 두 창의 관계를 컴파일 타임 단언으로 고정했는데
**부등호를 처음에 거꾸로 써서 빌드가 막혔다** — 상수 단언(D-195)을 둔 이유가 이것이다.

**재시도는 창에 세지 않는다.** 멱등키가 있으면 이미 보낸 것을 다시 받는 것일 수 있고, 그것을
도배로 세면 재시도가 잠금을 유발한다 — 네트워크가 나쁜 사용자를 벌주는 셈이 된다.

### 삭제는 자리를 남기고, 본문은 한 곳에서 비운다 (2-2)

행을 지우면 대화 맥락에 구멍이 생기고, 신고 스냅샷(§11-3)이 가리키던 원본이 사라진다.
그래서 소프트 삭제다.

**본문 비우기를 `From<MessageRow>` 한 곳에 둔다.** 핸들러마다 지우면 언젠가 한 경로가 빠지고,
그 경로로 삭제된 본문이 새어 나간다. 목록 미리보기(`last_message`)도 같은 규칙을 따른다.

`WHERE deleted_at IS NULL` 이 조건이자 경합 방어다: 두 사람이 동시에 지워도 `deleted_by` 는
먼저 도달한 쪽으로 남는다. 두 번째 삭제를 허용하면 **"누가 지웠는가"의 기록이 덮인다.**

참여하지 않은 대화의 메시지는 **404** 다(403 아님) — 403 은 "그 메시지가 있다"를 알려 주는 답이고,
id 를 넣어 보며 존재를 알아낼 수 있게 된다.

### 첨부는 2단계, 그리고 조건을 좁혀서 붙인다 (2-1)

업로드와 전송을 나눈 이유는 **전송 재시도 때 파일을 다시 올리지 않기 위해서**다.

붙일 때 `uploader_id = 나 AND message_id IS NULL` 로 좁힌다. 조건이 없으면 **남이 올린 파일을
내 이름으로 보낼 수 있고**(업로더가 지웠다고 믿는 파일이 다른 대화에 나타난다), 이미 보낸
첨부를 재사용해 삭제 범위를 흐릴 수 있다. 응답의 첨부는 **DB 에서 다시 읽는다** — 요청이 보낸
id 를 되돌려주면 걸러진 것까지 붙은 것처럼 보인다.

업로드 엔드포인트를 **대화 경로 아래**에 둔 것도 판단이다: 대화와 무관한 업로드 창구를 열면
토큰 하나로 우리 저장소에 파일을 쌓을 수 있다. 상한(10MB)과 실행 확장자 거부(D-142)는
에디터 업로드와 **같은 값**을 쓴다 — 갈리면 "웹에서는 올라가는데 앱에서는 안 되는" 파일이 생긴다.

### 열람 범위는 SQL 이 아니라 도메인이 자른다 (2-11)

조건을 SQL 에 심으면 판정 규칙이 두 곳에 살게 된다. 페이지가 짧아지는 것은 감수한다 —
이 정책이 켜진 대화는 공개 채널이고, 거기서는 가입 이전이 애초에 페이지에 잡히지 않는다.

경계는 **포함**이다(들어온 그 순간의 메시지는 보인다): 초대되자마자 온 메시지가 안 보이면
사용자는 대화가 비어 있다고 여긴다. 모르는 정책 값은 **좁은 쪽**으로 본다 — 열람 정책에서
모호함은 넓게 열지 말고 좁게 닫아야 한다.

참여 기록이 없으면(경합으로 방금 나갔다) 아무것도 보여주지 않는다.

---

## D-200: 시각은 불리언보다 많은 것을 말한다 (2026-07-30)

M8 일곱 번째 슬라이스 — 대화방 기능의 **참여자 쪽**(§11-4 2-3/2-6/2-7).

### 설정은 참여자 행에 산다

사람마다 다른 값이다. 대화 행에 두면 **한 사람이 고정하면 모두에게 고정되고, 한 사람이
알림을 끄면 모두가 못 받는다.** 통합 테스트가 그것을 확인한다(상대 목록에는 고정이 없어야 한다).

### 세 값 모두 **시각**이다 — 불리언이 아니다

- `muted_until`: "1시간만 끄기"가 표현되어야 하고, 그러려면 켜고 끄는 두 상태로는 안 된다.
  **시각 비교라 스스로 풀린다** — 워커가 값을 비우는 방식이면 워커가 멈춘 동안 알림이 계속 꺼져 있다.
  무기한은 `NULL` 이 아니라 **먼 미래 시각**이다: `NULL` 은 이미 "알림 켬"의 뜻이고, 한 컬럼에
  두 뜻을 담으면 판정이 "값이 있는가"와 "시각이 지났는가" 둘로 갈린다.
- `pinned_at`: 고정끼리는 **나중에 고정한 것이 위**다(가장 최근 의도를 존중한다).
- `hidden_at`: **숨김은 나가기가 아니다.** 새 메시지가 오면 돌아오므로 판정이
  "숨겼는가"가 아니라 **"숨긴 뒤로 새 메시지가 없었는가"** 다.

숨김을 **값 비우기로 하지 않은 이유**: 비우려면 메시지가 올 때마다 모든 참여자의 행을 고쳐야
하고, 그건 메시지 한 건이 만드는 일을 참여자 수에 비례하게 만든다(D-156 "상한 없는 증폭").
비교로 판정하면 조건이 저절로 풀린다 — 통합 테스트가 "값을 안 비웠는데 돌아온다"를 확인한다.

### 부분 갱신에는 두 겹의 `Option` 이 필요하다

`Option<Option<i64>>` — 바깥은 "보냈는가", 안쪽은 "값이 있는가"다. 한 겹이면
**"알림 켜기"(`null` 을 보냄)와 "이 필드는 안 보냈다"를 구분할 수 없다.**

SQL 도 `COALESCE` 로는 안 된다(NULL 을 보내면 기존 값이 유지된다). "바꿀 것인가"를 별
인자로 함께 넘기고 `CASE` 로 가른다.

**시각 파싱 실패는 "비움"이 아니다.** 그러면 오타가 알림을 켜 버린다 — 400 으로 거부한다.

### 정렬은 서버와 앱이 같은 순서를 내야 한다

어긋나면 **새로고침할 때마다 목록 순서가 바뀐다.** 서버 쿼리(`(pinned_at IS NOT NULL) DESC,
pinned_at DESC, updated_at DESC`)와 앱 `rules.ts::sortConversations` 가 같은 규칙이고,
도메인의 `list_sort_key` 가 그 규칙의 정본이다.

### 검색은 세 겹으로 좁힌다 (2-7)

① **참여자 조인** — 필터가 아니라 조인이다. 느슨하게 하면 남의 대화가 검색된다
(사보타주로 조인 조건을 뺐더니 4건이 깨졌다).
② **삭제분 제외** — 남으면 삭제의 뜻이 사라진다(본문이 검색 결과로 흘러나온다).
③ **열람 범위(2-11)** — 목록이 가리는 것을 검색이 뚫으면 그 정책이 무의미해진다.

**빈 검색어는 빈 결과다**(전체 목록이 아니다): 실수로 빈 요청을 보냈을 때 대화 전문이
흘러나오면 안 된다.

목록 조회는 열람 범위를 **도메인이** 자르지만(D-199) 검색은 **SQL 이** 자른다. 검색은
전체를 훑으므로 나중에 걸러내면 `LIMIT` 이 무의미해진다 — 페이지 안에서 거르는 것과 다르다.

### 제목 변경은 생성과 같은 정규화를 쓴다 (2-3)

**이것이 API 공백이었다** — 생성 시에만 제목을 지정할 수 있어 만든 뒤에는 바꿀 방법이 없었다.

`normalize_title` 을 공유하는 이유: 경로가 갈리면 **만들 때는 거부되는 제목이 바꿀 때는
통과한다.** 1:1 은 제목 자체가 없어(상대 이름으로 그린다) 거부하고, 참여하지 않은 대화는
403 이 아니라 404 다(403 은 그 대화가 있다는 것을 알려 준다).

## D-201: 모으는 두 경로, 그리고 판정을 두 곳에 두면 앞의 것은 시험되지 않는다 (2026-07-31)

**날짜**: 2026-07-31 · **관련**: D-171 §11-5, D-152, D-148, D-147, D-191

### 결정

초대 링크와 공개 채널을 구현한다 (M8 §11-5). `Kind` 에 `Channel` 을 더하고,
`chat_conversations` 에 `visibility`·`slug`·`read_only` 를, 새 테이블로 `chat_invites` ·
`chat_invite_uses` 를 둔다. 엔드포인트 6개:
`GET/POST /chat/conversations/{id}/invites` · `DELETE .../invites/{code}` ·
`GET /chat/invites/{code}` · `POST /chat/invites/{code}/accept` ·
`GET /chat/channels` · `POST /chat/conversations/{id}/join`.

### 사람을 모으는 두 경로는 **숨길 것이 달라서** 거부 방식이 다르다

| | 초대 링크 | 공개 채널 참여 |
|---|---|---|
| 대화의 존재 | 링크를 가진 사람만 안다 | 디렉터리에 이미 공개돼 있다 |
| 거부 사유 | 만료·폐기·상한·차단이 **모두 한 코드**(410 `invite_unusable`) | 차단은 차단이라고 말한다(403) |
| 대상 | 그룹·채널 | 공개 채널만 |

링크 쪽에서 사유를 나누면, 링크를 주운 사람이 "당신은 차단됐습니다"를 받고 **자기가 그 방장에게
차단됐다는 사실**을 알게 된다. 채널 쪽은 채널이 있다는 것이 이미 공개돼 있어 숨길 것이 남지 않는다.

참여 판정은 **종류와 공개 여부를 함께** 본다(`authorize_join`). 공개 여부만 보면 실수로 공개된
그룹에 아무나 들어온다.

### 판정을 두 곳에 두면 앞의 것은 시험되지 않은 채 초록으로 남는다

처음에는 응용 층이 `can_accept_invite` 로 만료·폐기·상한을 판정하고, 어댑터의 UPDATE 가 경합만
막게 했다 — "판정은 왜 안 되는지를 주고, SQL 은 동시성을 막는다"는 이유였다. **사보타주가 그것을
반증했다**: 어댑터에서 `AND (max_uses IS NULL OR used_count < max_uses)` 를 지웠는데 통합 테스트
19건이 전부 통과했다. 답을 내는 것은 언제나 앞의 검사였고, 뒤의 문장은 한 번도 실행 경로에서
시험되지 않았다.

그래서 **응용의 사전 판정을 지웠다.** 만료·폐기·상한은 어댑터의 한 문장이 원자적으로 판정하고
(D-152: 검사와 쓰기를 한 문장으로), 응용은 **차단만** 본다 — 그것은 SQL 이 볼 수 없는 사실이다.
세 사유가 어차피 같은 코드로 답하므로 앞에서 나눠 봐야 얻는 것도 없었다.

도메인의 `can_accept_invite` 는 남긴다. 미리보기(`usable`)와 앱 화면이 쓰는 **명세**이고,
서버의 수락 경로가 그것을 쓰지 않는다는 사실을 주석과 `@server` 표기에 적었다.

### 두 번째 사보타주도 통과했다 — 테스트가 조건을 후보에 올리지 못했다

디렉터리 쿼리에서 `AND c.kind = 'channel'` 을 지워도 통과했다. 테스트가 **슬러그로** 검색했는데,
"실수로 공개된 그룹"에는 슬러그가 없어 애초에 검색 후보가 아니었다. 세 대화가 **같은 이름**을
공유하도록 고쳐, 셋 다 후보에 오른 뒤 `visibility` 와 `kind` 가 걸러 내는 것을 확인하게 했다.

**두 사보타주의 공통점**: 테스트는 통과했지만 그 조건은 실행되지 않았다. "초록"과 "지켜졌다"는
같은 말이 아니다 (D-147).

### 그리고 DB 가 꺼져 있었다

이 슬라이스의 통합 테스트를 처음 돌렸을 때 19건 전부 "통과"했다 — 실제로는 `TestApp::spawn()` 이
DB 접속 실패로 `None` 을 돌려 **전부 skip** 된 것이었다(60초는 접속 타임아웃이었다).
로컬은 skip, CI 는 실패시키는 설계(`db_is_required`)라 CI 에서는 드러나지만, **로컬에서 초록을
보고 다음으로 넘어가는 사이에 아무것도 확인되지 않는다.** 통합 테스트가 비정상적으로 느리면
그 자체가 신호다 — 실제 19건은 2.5초다.

### 열거값을 늘릴 때는 분기를 컴파일러가 찾게 한다 (D-191 실행)

`Kind::Channel` 을 더하자 `if kind == Kind::Direct { .. } else { 그룹 취급 }` 형태의 분기가
전부 **채널을 조용히 그룹으로** 다루게 됐다. `match` 로 바꿔 컴파일러가 각 지점에서 답을
요구하게 했다 — `normalize_participants`(채널은 혼자 시작한다) · `authorize_invite` ·
`authorize_removal` · `can_rename` · `HistoryVisibility::default_for`(채널만 `since_join`).
`ChatError` 에 변형을 더한 것도 같은 효과를 냈다: HTTP 매핑표가 컴파일 오류로 7개를 요구했다.

### 나머지 규칙

- **만료는 필수**다(`expires_at NOT NULL`, 기본 7일, 상한 90일). 무기한 링크는 유출됐을 때
  회수 수단이 폐기뿐이고, 폐기는 **누군가 유출을 알아차려야** 일어난다. 만료는 아무도
  알아차리지 못해도 닫힌다.
- `used_count` 는 파생 캐시가 아니라 **경합을 막는 카운터**다. 누가 썼는지는 `chat_invite_uses`
  에만 있고, PK 가 (invite_id, user_id) 라 같은 사람이 나갔다 돌아와도 자리를 또 먹지 않는다.
- **공개 채널에는 참여자 상한이 없다.** 상한의 이유였던 팬아웃 증폭(D-156)은 채널이 애초에
  전제하는 규모라, 100명에서 막으면 기능이 아니게 된다.
- **채널만 이름을 요구한다**: 그룹은 참여자 이름으로 대신 그릴 수 있지만(서로 아는 사람들이다),
  디렉터리에서 처음 만나는 채널은 이름 말고 알아볼 단서가 없다.
- 주소(slug)는 소문자 아스키만 받는다. 대소문자를 허용하면 `News` 와 `news` 가 **다른 채널**이
  되어 링크를 옮겨 적는 사이에 엉뚱한 곳으로 간다.
- 공개 범위와 주소는 **짝**이다(`normalize_visibility`). 채널이 아닌 대화는 public 을 요청해도
  private 으로 눌러 담는다 — 조용히 무시하는 것이 아니라, 공개는 채널만의 성질이라는 규칙이다.
- 폐기는 **대화 안에서만**. 코드만으로 지우면 남의 링크를 코드 추측으로 없앨 수 있다.
  없는 코드도 성공이다(멱등) — 404 는 화면에 "실패"를 그리고 사용자는 링크가 살아 있다고 여긴다.
- 미리보기는 채팅에서 **유일하게 사용자 토큰 없이** 부를 수 있다(`actor` 를 부르지 않는다).
  앱은 로그인 전에 링크를 열기 때문이다. 대신 돌려주는 것은 대화명·인원수·만료·사용 가능
  여부까지 — 참여자 명단도 메시지도 없다.
- 링크 주소의 도메인은 `.env` 의 `SITE_URL` 에서 온다. 하드코딩하면 파생 사이트가 이 저장소의
  주소로 초대를 뿌린다 (D-026 이식성).

### 미룬 것 (D-192 규칙에 따라 기록)

**채널 생성 권한의 회원 레벨 제한**(설정)은 넣지 않았다. 지금은 사용자 토큰을 가진 회원이면
누구나 공개 채널을 만들 수 있어 디렉터리가 스팸에 열려 있다. 정정 수단(관리자 삭제)이 있고
이 슬라이스가 이미 컸다 — ROADMAP 에 항목으로 남긴다.

## D-202: 채널 생성 문턱 — 설정 하나, 판정 한 줄, 그런데도 도메인에 둔다 (2026-08-03)

D-201 에서 미룬 "공개 채널 생성 권한을 회원 레벨로 제한"을 구현했다. `site_settings.chat_channel_min_level`
(기본 `1` = 문턱 없음, 지금까지의 동작과 동일)을 넘는 레벨만 채널을 만들 수 있다.

**판정은 핸들러가 아니라 도메인에 둔다.** 그누보드식 게시판 `write_level` 검사는 핸들러가
직접 SQL 로 읽어 비교하는 방식(`handlers/post/write.rs`, `handlers/wiki.rs`)이지만, 채팅은
이미 DDD-lite(D-169)라 `create()` 유스케이스 안의 다른 판정(공개범위·주소 짝, 참여자 정규화)과
같은 자리에 둬야 두 갈래로 갈라지지 않는다. D-201 이 겪은 사고 — "판정을 두 곳에 두면 앞의 것은
시험되지 않는다" — 를 반복하지 않으려는 선택이다.

- `domain::chat::ensure_channel_level(kind, actor_level, min_level)` — 채널일 때만 본다.
  그룹·1:1 은 초대로만 사람이 들어와 디렉터리 노출이 없으므로 문턱이 없다.
- `ChatRepository::channel_creation_gate(user_id) -> (actor_level, min_level)` 포트 메서드 하나로
  왕복을 한 번에 — 채널이 아닌 생성에서는 아예 부르지 않는다(그룹·1:1 생성이 더 잦다).
- 새 `ChatError::ChannelLevelTooLow` → `403 channel_level_too_low`. `chat_err` 가 전수 매치라
  컴파일러가 이 매핑을 요구했다(D-191 과 같은 장치).
- 관리자 설정(`/admin/settings`)에 위키 작성/편집 레벨과 같은 자리·같은 컴포넌트(`TIERS` 드롭다운)로
  추가했다 — 새 UI 패턴을 만들지 않았다.
- 테스트: 도메인 2 + 통합 1(레벨 게이트, `tests/chat_channel_level.rs`) + 설정 폼 왕복 1
  (`tests/site_settings.rs`). 레벨 게이트 테스트는 전역 `site_settings` 를 바꾸므로 기존
  채널 테스트(`chat_invites.rs`)와 파일을 분리했다 — 같은 파일이었다면 병렬 실행 중인 다른
  테스트가 일시적으로 높아진 문턱에 걸려 흔들렸을 것이다.

**대안(기각)**: wiki 처럼 핸들러에서 직접 `setting_value()` + `user.level` 비교. 더 짧지만
채팅에는 세션 기반 `CurrentUser` 가 없고(토큰 인증, D-165) `ApiAuth` 에 레벨이 없어 결국 DB 를
다시 물어야 했고, 이 기능만 판정을 응용 층 밖으로 빼면 다음 사람이 어디를 고쳐야 하는지 헷갈린다.

## D-203: 관리자 신고 큐 — 열람 자체가 조작이라 감사 로그가 붙는다 (2026-08-03)

`/admin/chat/reports`(목록·상세·처리)를 배선했다. D-198 이 스냅샷·차단을 만들었지만 그걸 보는
화면이 없어 신고가 쌓이기만 하고 아무도 처리할 수 없었다 — Phase 16-2 M8 최장기 미착수 항목.

- **상세 화면은 실시간 대화가 아니라 스냅샷만 보여준다.** `chat_reports.snapshot`(JSONB)을
  `SnapshotMessage` 로 역직렬화해 그대로 렌더한다 — 대화 전체를 열람하지 않는 것이 D-198 이 세운
  프라이버시 경계이고, 관리자 화면이 그 경계를 어기면 스냅샷을 만든 이유가 없어진다.
- **처리는 `chat_reports.status`(open/actioned/dismissed)를 쓴다** — 게시판 신고의
  `resolution_value`(spam/dismissed)와 값 집합이 달라 그대로 재사용할 수 없었다.
  새 `moderation::chat_report_status_value` 를 짝으로 추가하고, 두 함수가 같은 `is_spam` 에서
  같은 방향을 가리키는지 테스트로 묶었다(`chat_report_status_pairs_with_report_action`) —
  board 신고에서 이미 한 번 한 실수(방향 불일치)를 반복하지 않으려는 목적.
- **스팸 확정 시 라벨은 신고 자체가 아니라 신고된 메시지를 대상으로 남긴다**
  (`target_kind="chat_message"`, 본문은 스냅샷에서 `target=true` 인 항목의 값). 신고 id 를
  target으로 쓰면 D-136 재학습 추출기가 다른 target_kind들과 다른 의미의 행을 만난다.
- **`admin_audit_log` 도 함께 남긴다** — 스냅샷 열람 자체가 사적 대화를 들여다보는 조작이라
  "누가 언제 봤는지"가 필요하다는 판단. `AuditAction`(D-138, 원래 "권한·금전 조작" 전용)에
  `ChatReportResolve` 를 추가했다 — 범위가 살짝 넓어지지만 열거를 둘로 쪼개면 호출부마다
  어느 로그로 가는지 기억해야 한다.
- **재제출은 조용히 무시한다**(`status != 'open'` 이면 목록으로). 검토 없이 두 번 누르면
  라벨이 두 번 남거나 `handled_by` 가 나중 사람으로 덮인다 — 통합 테스트가 이 사각을 잡는다
  (처음엔 없었고, 사보타주 관점에서 추가했다).
- 네비게이션은 기존 `"reports" in user.caps` 게이트를 그대로 쓴다(새 Capability 없음) —
  board 신고·D-136 검토 큐와 같은 권한 단위로 취급한다.

**대안(기각)**: 신고 id 를 `moderation_events.target_id` 로 쓰는 안. 관리자가 "이 메시지가
스팸이었다"를 남기는 것이지 "이 신고가 스팸이었다"가 아니다 — 후자는 재학습 추출기가 읽을 때
의미가 뒤집힌다.

## D-204: 신고한 사람이 없는 신고 — `reporter_id` 를 비워도 되게 한다 (2026-08-03)

D-136(게시판 스팸 판정)을 채팅 메시지 전송에 연결했다. 게시판은 판정을 라벨로만 적재하고
끝나지만(`classify_and_record`, Phase 0), 채팅은 로드맵이 처음부터 "임계 초과 시 신고 큐에
자동 등재"를 요구했다 — 이유는 D-198 이 세운 프라이버시 경계다: 게시판 글은 관리자가
`/admin/moderation`에서 본문을 바로 볼 수 있지만, 채팅은 열람 자체가 사적 대화를 들여다보는
일이라 **스냅샷 기반 신고 큐**(D-203) 말고는 관리자가 내용을 볼 방법이 없다. `moderation_events`
에만 남기면 아무도 못 보는 라벨이 된다.

- **`chat_reports.reporter_id`를 nullable 로 바꿨다**(마이그레이션 0040). NULL = 시스템이
  등재했다는 뜻 — `moderation_events.actor_id`가 이미 같은 관례(사람이 없으면 `None`)를 쓰고
  있어 새 개념이 아니라 기존 관례의 연장이다. 새 컬럼(`is_system` 같은) 대신 기존 컬럼을
  비워 표현했다: 상태 하나를 표현하는 데 컬럼을 늘리면 "둘 다 참인 경우"를 걱정해야 한다.
- **사람 신고 경로(`ChatModerationService::report`)는 건드리지 않았다.** 참여자 검사·자기 신고
  차단·중복 방지는 전부 "신고한 사람"을 전제하는 규칙이라 시스템 등재에는 적용할 것이
  없다 — 대신 `moderation.rs`에 별도 함수(`flag_chat_message`)를 두어 판정(`score_text`)과
  분리했다. 사람 경로에 `Option<reporter>`를 끼워 넣는 것보다 경로를 나누는 쪽이 "신고자가
  없을 때 이 검사들은 어떻게 되나"를 코드에서 매번 되묻지 않아도 된다.
- **목록·상세 SQL을 `JOIN`에서 `LEFT JOIN`으로 바꿨다**(D-203에서 사람 신고만 있다고 가정하고
  짠 코드). 이걸 놓쳤다면 시스템 등재 신고가 관리자 화면에서 **조용히 사라진다** — 기능은 있는데
  아무도 볼 수 없는 상태가 D-198이 경계하려던 바로 그 실패다. 화면은 `reporter`가 없으면
  "시스템(AI 판정)"으로 표시한다.
- **판정(모델 채점)과 등재(기록+DB 삽입)를 분리**했다(`classify_chat_message_and_record` →
  `score_text` + `flag_chat_message`). 모델 로딩·외부 LLM 프리셋이 필요한 판정 경로는 이
  저장소에서 한 번도 통합 테스트로 결정적으로 재현된 적이 없다(게시판의 `classify_and_record`
  도 마찬가지) — 그래서 새로 추가한 등재 로직만 골라 테스트할 수 있게 나눴다. 판정 자체의
  정확성은 `domain::classify` 단위 테스트의 몫으로 남긴다.
- 테스트는 두 결을 확인한다: 기본값(`classify_method=off`)에서는 전송이 신고 큐를 건드리지
  않는다(Phase 0 전제), 그리고 관리자 큐가 사람 신고자 없는 행도 실제로 보여준다(SQL로 직접
  등재해 `flag_chat_message`가 만들 행과 같은 모양을 재현). 라이브 판정 경로 자체는 기존
  게시판 관례를 따라 테스트하지 않는다.
- 김에 `db.rs`의 마이그레이션→feature 매핑에서 `0039_chat_invites_channels`가 빠져 있던 것도
  같이 채웠다 — 없으면 `chat` 기능을 꺼도 그 마이그레이션은 항상 실행돼 D-163의 "기능이 꺼지면
  스키마도 없다" 원칙이 깨진다. D-201 때의 누락으로 보인다.

## D-205: 보존 워커 — 정책을 먼저 켤 수 있게, 대화별 축은 뒤로 (2026-08-03)

`chat_retention` 워커를 만들었다. 조사해 보니 D-193("보존 안내와 아바타")이 결정한 보존
정책(`retention_days`/`retention_mode`, 두 축 합성 `effectiveRetentionDays`)은 **앱 프런트엔드
목업에만** 있었다 — `apps/chat/src/data/rules.ts:226`의 `@server domain::chat::effective_retention_days`
주석은 아직 아무도 안 쓴 약속이었다. `grep -rn "retention" crates/ondol-core/src`가 0건이었다.

- **전역 축만 지금 만든다.** `site_settings`(`chat_retention_days` 기본 0=무제한,
  `chat_retention_mode` 기본 anonymize) + `/admin/settings`에서 관리자가 켠다. 대화별 상한
  (`chat_conversations.retention_days` 컬럼, `GET /chat/policy`, 그 값을 정하는 화면/API)은
  **만들지 않았다** — 만들어도 값을 넣을 방법이 없어(앱 어디에도 그 설정 UI가 없다) 죽은
  컬럼·죽은 엔드포인트만 남긴다. ROADMAP에 남겨 M9(연결) 작업과 묶기로 했다(D-192 규칙).
- **그래도 `domain::chat::effective_retention_days(global, conversation)`는 지금 만들었다.**
  두 축 합성 규칙(0/None=무제한, 둘 다 있으면 작은 쪽) 자체는 이미 D-193이 정해 뒀고 앱
  `rules.ts`에 그대로 있다 — 나중에 대화별 축이 생겼을 때 워커가 다시 계산 규칙을 새로 짜지
  않도록, 지금은 두 번째 인자에 `None`만 넘기는 채로 미리 옳게 만들어 둔다. 함수 자체는
  이번 작업의 범위이지, 그걸 채울 컬럼·화면은 범위 밖이라는 구분이다.
- **`RetentionMode`는 도메인 열거로**: 모르는 문자열은 `anonymize`(덜 파괴적인 쪽)로 떨어진다
  — `Role::parse`·`Visibility::parse`가 이미 쓰는 "오타는 안전한 쪽으로" 관례. 관리자 설정
  폼이 임의 문자열을 보내도 하드 삭제가 오타로 켜지지 않는다(통합 테스트로 확인).
- **워커는 `maintenance`/`file_jobs`와 같은 골격**: advisory lock(`727_007`, 다음 빈 키),
  한 틱에 최대 500건(`file_jobs::BATCH`와 같은 이유 — 대량 삭제가 다른 쿼리를 굶기지 않는다),
  `hard` 모드는 CASCADE로 첨부 행이 사라지기 **전에** `file_delete_jobs`에 경로를 적재한다
  (D-101과 같은 이유 — 안 하면 DB 행은 지워졌는데 디스크 파일이 고아로 남는다).
  `anonymize`는 `content <> ''` 조건이 이미 처리한 행의 자연스러운 재처리 방지가 된다 —
  별도 "처리됨" 컬럼이 필요 없다.
- **모듈을 `pub`으로 뒀다** — `moderation`(대부분 `pub(crate)`)과 다르다. `maintenance`·
  `file_jobs`는 이미 `pub`인데, 이유는 통합 테스트가 주기를 기다리지 않고 `run()`을 직접
  불러 검증하기 때문이다(`tests/workers.rs`). 워커 모듈은 이 저장소에서 공개가 관례고,
  `moderation`처럼 여러 기능이 공유하는 유틸리티 모음은 비공개가 관례다 — 둘을 구분했다.
- 테스트는 `tests/workers.rs`와 같이 `lock_worker_queue()`로 프로세스 밖까지 직렬화한다 —
  `file_delete_jobs`가 여러 워커가 공유하는 전역 큐라, Stop 훅의 `cargo test`와 겹치면
  서로의 잡을 가로챌 수 있다(D-180).

## D-206: 그룹 아바타 변경 — 목업이 서버보다 먼저 완결된다 (2026-08-03)

`apps/chat` M7 잔여 두 항목 중 "설정 → 계정 삭제"는 이미 D-190(2026-07-30)에서 끝나 있었다
(로드맵 체크 누락) — 실제로 남은 것은 그룹 아바타 변경뿐이었다. 표시(`displayAvatar`, D-193)는
이미 있었고, 바꾸는 쪽만 없었다.

**후속 확인(같은 날)**: 이 작업을 마친 뒤 M7 의 나머지 한 줄 "로그인 폼"도 다시 봤더니
`app/(auth)/login.tsx`가 **D-184(M7 묶음 1, 커밋 `14b8547`)에서 이미 완성**돼 있었다 — 캡차
분기·유예 복구 화면·소셜 4종(Apple 은 iOS 전용)까지 전부. 즉 **M7 은 오늘 시작 시점에 이미
전량 완료 상태**였고, 실제 신규 작업은 그룹 아바타뿐이었다. 체크 누락이 한 슬라이스(D-190)가
아니라 **두 슬라이스에 걸쳐** 있었다는 뜻이라 — 로드맵 체크는 그 슬라이스를 커밋하는 순간
같이 하지 않으면 이렇게 며칠 뒤에도 남는다. D-192 의 "미룬 것은 목록에" 규칙을 "체크는 그
자리에서"로 한 번 더 좁혀 두는 계기로 남긴다.

- **첨부(2-1) 업로드 경로를 그대로 재사용한다.** `useUpdateConversationAvatar`가
  `chatClient.uploadAttachment()`로 먼저 올리고 받은 URL을 `updateConversation(id, {avatar})`로
  보낸다 — `useSendWithAttachments`와 같은 "업로드 → 사용, 두 단계를 한 뮤테이션으로" 구조다.
  새 업로드 경로를 만들지 않았다.
- **`updateConversation`의 시그니처를 `title: string`에서 `patch: ConversationUpdatePatch
  ({title?, avatar?})`로 바꿨다** — 로드맵이 처음부터 "PATCH ... {title?, avatar?}의 뒤쪽 절반"
  이라고 불러 온 모양 그대로다. 낙관적 캐시 갱신도 "보낸 필드만 고친다"로 맞췄다 — 패치 객체를
  그대로 스프레드하면 보내지 않은 필드까지 `undefined`로 덮어쓸 수 있어, 존재하는 키만 골라
  반영한다.
- **조사 중 발견**: 실제 백엔드에는 `chat_conversations.avatar` 컬럼 자체가 없고
  (`crates/ondol-core/migrations/*.sql` 전체에 0건), `PATCH /chat/conversations/{id}`
  (`rename_conversation`, D-200)도 `title`만 받는다. 즉 그룹·채널 아바타는 **처음부터 목업
  전용 개념**이었다(1:1의 `displayAvatar`가 쓰는 `users.avatar`는 실재하지만, 그룹 고유
  아바타는 서버에 저장할 곳이 없다). D-183("계약이 서버보다 먼저 확정된다")가 전제하는
  정상적인 순서이지 사고가 아니다 — 로드맵에 M9 잔여로 남겼다.
- 아바타 변경은 방장만(`canManage`, 제목 변경과 같은 조건) — 1:1은 상대 사진을 그대로 쓰므로
  바꿀 대상이 없다.
- **웹 프리뷰(`expo start --web`)로 시각 확인을 시도했으나 이 세션에서 만든 변경과 무관하게
  베이스 코드에서도 같은 크래시가 재현됐다**(`Cannot manually set color scheme, as dark mode
  is type 'media'` — nativewind 설정 문제로 보인다, `git stash`로 격리 확인). 이 앱의 web
  타깃 자체가 이 저장소에서 한 번도 검증된 적이 없다는 뜻이라 별도로 다룰 사안이다 — 이번
  슬라이스 범위 밖이라 손대지 않고 `tsc --noEmit` + `vitest`(55건)로 검증을 대신했다.
  (원인·해소는 **D-217** 참고 — `tailwind.config.js`에 `darkMode: 'class'` 누락이었다.)

## D-207: 채팅 스코프는 회원이 고를 수 없다 — 동의는 한 사람이 하는데 읽히는 건 두 사람의 대화다 (2026-08-03)

D-057(외부 연동 API)이 세운 개발자 콘솔은 **회원 누구나** `/developer/apps` 에서 앱을 만들 수
있다. D-169 가 채팅 스코프를 얹으면서 `message:read` 를 다른 읽기 스코프와 같은 칸
(`READ_SCOPES`, 즉시 승인)에 넣었고, `message:write` 만 승인 대기(`WRITE_SCOPES`)로 뒀다.
이 비대칭이 옳은지 물음이 제기돼 다시 봤고, **틀렸다는 결론**이다.

### 채팅은 "내 데이터"가 남의 데이터와 분리되지 않는다

OAuth 의 전제는 "자기 데이터를 자기가 위임한다"다. 게시판 글은 원래 공개고, 상점 주문은
본인 것뿐이라 그 전제가 성립한다. **채팅만 성립하지 않는다**:

> B 가 어떤 앱에 `message:read` 를 승인하면 그 앱은 `GET /api/v1/chat/conversations` 로
> **A 와 B 의 1:1 대화 전문**을 읽는다. A 는 동의한 적이 없고 그런 앱이 있는지도 모른다.

동의 화면(`oauth/consent.html`)은 B 에게만 뜬다. 즉 이 경로에서 OAuth 동의는 **제3자 데이터에
대한 위임**을 정당화하지 못한다. D-198 이 신고 스냅샷의 열람 범위를 신고 구간으로 좁히면서
세운 프라이버시 경계와도 정면으로 어긋난다 — 관리자조차 대화 전체를 못 보게 해놓고, 회원이
만든 앱에는 열려 있었다.

### 업계는 두 갈래이고 이 제품은 한쪽이다

| | 서드파티 메시지 읽기 | 예 |
|---|---|---|
| 워크스페이스·커뮤니티 채팅 | 있다(정상) | Slack(`channels:history`), Discord, Telegram |
| 개인 메신저 | 없다 | 카카오톡, LINE, WhatsApp |

Slack 이 여는 이유는 대화가 **조직의 자산**이고 워크스페이스 관리자가 앱 설치를 통제하기
때문이다. 지금 만드는 것은 친구·차단·신고·1:1 이 있는 **개인 메신저**(D-137/D-169)라 저쪽
관례를 따라야 한다.

### 결정 — 채팅 스코프만 분리한다 (개발자 콘솔 자체는 회원에 남긴다)

1. **`message:read`·`message:write` 를 회원 생성 폼에서 제거한다.** `READ_SCOPES` 에서
   `message:read` 를 빼고, `WRITE_SCOPES` 에서 `message:write` 를 뺀다 — 승인 대기로
   내리는 것이 아니라 **선택지 자체를 없앤다**. 승인제로 두면 "관리자가 실수로 승인"이
   한 번이면 되는 문이 남고, 그 실수의 대가가 제3자의 사적 대화다.
2. **관리자 전용 앱 생성 화면을 신설한다** — `/admin/api/apps`(`Capability::Api`).
   기존 `/admin/api`(오버사이트: 승인·비활성화)와 같은 자리에 붙이고, 여기서는 채팅 스코프를
   포함한 전 스코프를 고를 수 있다. 파생 사이트가 Slack 형 서비스를 만들 여지는 남긴다
   (D-026: 뼈대는 특정 서비스를 전제하지 않는다) — 다만 **기본은 닫혀 있고 여는 것은 관리자**다.
3. **`/developer/docs` 는 회원에 남기되 채팅 장을 관리자에게만 보인다.** 문서 전체를 옮기지
   않는 이유: 게시판·위키·상점 연동은 회원이 계속 만들 수 있고 그 문서가 필요하다. 회원이
   고를 수 없는 스코프의 엔드포인트 11개를 문서에 남겨 두면 "되는 줄 알고 만들었다가
   `forbidden_scope` 로 막히는" 경로가 된다 — 없는 문은 그리지 않는다.

### 기각한 대안

- **개발자 콘솔 전체를 관리자로 이관**: 가장 단순하고 안전하지만, 게시판·상점 연동까지 함께
  닫힌다. D-057 이 만든 생태계를 채팅 하나 때문에 통째로 접는 것은 과하다.
- **`message:*` 를 `first_party` 클라이언트에만 허용**(카카오톡 모델): 가장 강하다. 그러나
  뼈대에서 이걸 못박으면 파생 사이트가 Slack 형 서비스를 만들 때 코어를 고쳐야 한다
  (D-164 가 닫힌 열거를 개방한 것과 반대 방향). 관리자 승인이라는 손잡이를 남기는 쪽을 택했다.

### 구현 시 주의점

- **1st-party 앱(`ondol-chat-app`)은 이 경로를 타지 않는다** — `db::seed` 가 직접 INSERT 하므로
  `READ_SCOPES`/`WRITE_SCOPES` 상수와 무관하다. 즉 이 변경으로 우리 앱은 영향받지 않는다.
- **이미 발급된 서드파티 토큰은 자동으로 무효화되지 않는다.** 상수에서 빼도
  `api_clients.scopes` 에 남아 있는 기존 행은 계속 동작한다. 마이그레이션으로 기존
  서드파티 클라이언트의 `message:*` 를 회수할지는 구현 시 판단한다(운영 데이터가 없는
  지금은 사실상 무해하지만, 판단을 미뤘다는 사실 자체는 남긴다).
- 문서 숨김은 `page_context` 가 이미 넣는 `user.is_admin`/`user.caps` 로 판정한다
  (`templates/admin/_nav.html` 과 같은 패턴) — 새 컨텍스트 키를 만들지 않는다.

### 구현 (같은 날)

- `developer.rs`: `READ_SCOPES` 7→6, `WRITE_SCOPES` 3→2, 새 `MESSAGE_SCOPES`(`message:read`/
  `message:write`) 상수 추가. `developer_create` 는 이미 `READ_SCOPES.contains`/
  `WRITE_SCOPES.contains` 로만 걸러 담았으므로 **상수에서 빼는 것 자체가 차단**이다 —
  별도 거부 로직이 필요 없었다.
- `admin_api_apps`/`admin_api_apps_create`(`GET/POST /admin/api/apps`) 신설. 관리자의 생성
  행위 자체가 승인이라 `pending_scopes` 를 거치지 않고 고른 스코프 전부 즉시 활성. 삭제·시크릿
  회전·웹훅은 새로 만들지 않았다 — `/developer/apps/{id}/*` 가 `owner_user_id` 기준이라 관리자가
  만든 앱(owner = 그 관리자)도 그대로 관리된다(중복 라우트를 만들지 않는 근거).
- 문서 숨김은 **`ep-chat-*` 22개가 아니라 24개**를 감쌌다 — `ep-friends`/`ep-friends-request`/
  `ep-friends-respond`/`ep-user-search` 도 `message:*` 스코프라 같은 처지였다(설계 시점에
  "11개"로 추정한 건 사이드바에 등록된 링크 수였고, 실제 콘텐츠 섹션과 사이드바가 이미 어긋나
  있었다 — 사이드바에 없던 친구 API 링크 3개도 이번에 채웠다).
- **사보타주 아닌 사보타주 하나가 통과했다**: `{% if user.is_admin or "api" in user.caps %}` 로
  24개 섹션을 감쌌더니 **비로그인 방문자에게 500**이 떴다(`Variable user.caps not found`).
  `/developer/docs` 는 로그인을 요구하지 않는 페이지라 `user` 가 `None` 일 수 있는데, Tera 는
  `None` 값의 속성 접근을 "찾을 수 없음" 오류로 취급한다. `admin/_nav.html` 의 같은 패턴이
  안전했던 이유는 그쪽은 `RequireCap` 이 보장하는 페이지에서만 렌더되기 때문이다(`user` 가
  항상 `Some`) — 공개 페이지에는 `user and (...)` 널 가드가 필요하다(`post_view.html` 의
  기존 관례). `cargo test`(정확히는 `openapi_and_docs_are_public`)가 그 자리에서 잡았다.
- 통합 테스트 4건: 회원 셀프서비스가 채팅 스코프를 조용히 거르는지, 비관리자가 `/admin/api/apps`
  에 닿지 못하는지, 관리자가 만든 채팅 앱이 즉시 활성인지, 문서 장이 비로그인·회원에게는
  안 보이고 관리자에게만 보이는지.

## D-208: 푸시는 메시지가 아니라 그 순간의 상태를 본다 (2026-08-04)

M5(§5-E)의 마지막 조각 — `chat_push_tokens`는 D-172부터 준비돼 있었지만 실제 Expo 발송이
없었다. 웹훅 전송 큐(`api_webhook_deliveries`)와 같은 골격으로 `chat_push_deliveries`를
신설하고, 새 마이그레이션 `0041_chat_push_deliveries.sql`을 `db.rs` feature map(`chat`)에
등록했다.

### 적재와 발송을 시점으로 나눈 이유

메시지가 저장되는 순간 큐에 적재하는 것은 **메시지 하나**뿐이다("누구에게 보낼지"는 그때
계산하지 않는다). 수신자 계산(안읽음·뮤트 판정, `domain::chat::should_push` — `is_unread`와
`is_muted`를 하나로 묶은 순수 함수)은 워커가 **발송 직전**에 다시 한다. 적재 시점에 수신자
목록을 확정해 버리면, 적재와 발송 사이(웹훅과 같은 20초 주기) 참여자가 이미 웹소켓으로
읽었어도 푸시가 나간다 — "오프라인 참여자에게만"이라는 CHAT-APP-PLAN §5-E 의 설계 의도가
그 순간의 상태를 봐야 성립하기 때문이다.

### 수신자 언어를 모른다

D-151(메일 다국어)은 그 메일을 **유발한 사람**의 UI 언어를 쓴다(가입 확인 메일 = 가입한
사람의 언어). 푸시는 반대로 **받는 사람** 화면에 뜨는데, 회원별 언어를 저장하는 컬럼이
없다. 지금은 사이트 기본 언어(`DEFAULT_LANG`, D-095)로 보낸다 — 회원별 언어 저장이
생기면 `chat_push.rs`의 이 한 줄만 바뀐다. 알림 제목은 발신자 이름(사용자 데이터라 i18n
대상이 아니다)이고, 본문은 메시지 내용이거나(잘림 120자) 첨부만 있으면
`push.chat.attachment_body`(신규 i18n 키, ko/en/ja) 다.

### Expo 티켓 오류는 전부 같은 뜻이 아니다

`DeviceNotRegistered`만 토큰을 지운다(`domain::chat::should_forget_push_token`). 나머지
(`MessageTooBig`·`MessageRateExceeded` 등)는 토큰이 아니라 그 요청 자체의 문제라, 지우면
다음 정상 메시지도 그 기기에 못 간다 — 웹훅의 "URL이 안전한지 매번 재검증"과 같은 태도로,
한 번 유효했던 신원을 계속 유효하다고 가정하지 않는다.

### 구현 노트

- 다중 인스턴스 방어는 advisory lock 도, `file_jobs`의 `SKIP LOCKED` 도 아니다 — 웹훅
  워커와 같은 "그냥 SELECT + UPDATE" 골격. 실운영이 단일 서버라는 전제(배포 문서 참고)에서
  중복 실행의 최악은 알림이 두 번 가는 것뿐이라, 그 정도 위험에 잠금 인프라를 얹지 않았다.
- 워커 주기는 20초(웹훅과 동일) — 너무 느리면 "오프라인 참여자에게 실시간 알림"이라는
  기능의 존재 이유가 흐려진다.
- `send_message` 핸들러는 적재 실패를 **전송 실패로 승격하지 않는다** — 알림 하나 못
  적재하는 것과 메시지 저장 실패는 다른 심각도다.
- Expo 실 발송(네트워크 왕복)은 통합 테스트로 닫히지 않는다 — 웹훅 전송과 같은 취급
  (PG 샌드박스 왕복과 같은 부류). 대신 네트워크를 부르기 **전에** 걸러지는 경로들
  (삭제된 메시지·탈퇴 발신자·토큰 없음)이 실제로 네트워크 없이 `delivered`로 끝나는지,
  그리고 수신자 계산(`recipients_with_tokens`)이 발신자 본인·이미 읽은 사람·뮤트한
  사람을 실제 DB 상태로 걸러내는지를 통합 테스트 5건이 본다. 도메인 단위 테스트 5건
  (`should_push` 3 + `should_forget_push_token` 2) 은 그 판정 자체의 순수 로직을 본다.

## D-209: 화면이 이미 다 있는데, 서버로 가는 문이 하나도 없었다 (2026-08-04)

M9(연결)의 본체 — 목업(`IS_MOCK=true`)을 걷어내고 `apps/chat`을 실제 백엔드에 붙였다.
로그인·`httpClient`·WS 구독·목업 삭제까지가 이번 범위이고, **푸시 등록은 뺐다**(이유는 아래).

### 계약을 다시 읽다가 발견한 세 가지 배선 누락

앱의 `src/api/types.ts`는 D-183 때 서버보다 먼저 계약을 확정해 둔 파일이다("M8이 여기 맞춘다").
실제로 붙여 보니 서버가 그 계약을 못 지키는 자리가 셋 있었다 — 전부 **응용 층은 값을 이미
갖고 있는데 DTO 조립 함수(`chat.rs`)가 안 실어 보내는** 같은 모양의 결함이다:

1. **`GET /chat/policy` 자체가 없었다.** `chatClient.policy()`가 부를 곳이 없어 대화 화면의
   보존 안내 배너(D-193)가 실연결 즉시 죽는다. `chat_retention.rs` 워커가 읽는 것과 같은
   두 설정(`chat_retention_days`/`chat_retention_mode`)을 그대로 비추는 핸들러를 신설했다.
2. **`card_json`/`conversation_detail`/`create_conversation` 응답 모두 `my_settings`를
   빠뜨렸다.** `ConversationCard.my_settings`(뮤트·고정·숨김)는 응용 층
   (`application::chat::ConversationCard`)이 이미 채워서 반환하는데, JSON 조립 시점에
   담지 않고 있었다 — 실연결하면 모든 대화가 "뮤트 안 함·고정 안 함·숨김 안 함"으로만
   보인다(§11-4 2-6 화면이 D-198 때 이미 완성돼 있었는데도). `create_conversation`은
   추가로 `unread`·`my_joined_at`도 빠뜨려 `CreatedConversation`(`ConversationDetail`
   확장) 계약을 못 지켰다. 세 자리 모두 이미 조회해 둔 `detail`/`c` 값을 얹기만 하면
   되는 수선이었다 — 응용 층을 다시 쿼리하지 않는다.
3. **`uploadAttachment`가 대화 id를 안 받았다.** 서버 경로가
   `/chat/conversations/{id}/attachments`(참여자만 올리게 하는 근거)인데, 앱 인터페이스는
   `(uri, mime, size)`뿐이었다 — 목업은 대화 구분 없이 그냥 저장해서 드러나지 않았던 계약
   결함이다. `uploadAttachment(conversationId, uri, mime, size)`로 시그니처를 바꾸고
   `useSendWithAttachments`/`useUpdateConversationAvatar`(둘 다 이미 `id`를 쥐고 있었다)
   호출부만 고쳤다.

세 가지 다 통합 테스트로 확인했다(`tests/chat.rs`: `policy_reflects_retention_settings`,
`conversation_responses_include_my_settings_and_joined_at`).

### `avatar`·`retention_days`는 고치지 않는다 — 스키마가 없다

`Conversation.avatar`(D-206 잔여)와 `retention_days`(D-205 잔여, 대화별 축)는 위 셋과 달리
**Rust 구조체 자체에 필드가 없다** — 값을 담아 보낼 데이터가 없다, DTO 조립 누락이 아니라
스키마 공백이다. 이번 라운드는 "그룹 아바타 서버 저장"을 명시적으로 미뤘으므로(사용자가
메뉴에서 다른 항목을 골랐다), 여기서 컬럼을 추가하지 않는다. 대신 `chatClient.ts`의
`normalizeConversation()`이 빈 문자열/`null`로 채워 계약 타입은 지키되, `updateConversation()`
이 `patch.avatar`를 받으면 **조용히 성공한 척하지 않고 에러를 던진다** — 사용자가 그룹 사진을
바꿨는데 서버가 저장 못 하는 걸 화면이 "성공"으로 보여주는 것이 최악이다.

### `httpClient` — 세 가지 일만 한다

fetch 래퍼(`src/data/httpClient.ts`)는 base URL 붙이기·`Authorization` 주입·401 이면
refresh 토큰으로 **한 번만** 갱신해 재시도, 그 이상은 하지 않는다. 캐싱·재시도 정책은
React Query 가 이미 갖고 있다(D-137 §2, 서버 상태는 한 곳만 갖는다는 원칙을 클라이언트
쪽에도 그대로 적용). refresh 동시 요청은 in-flight Promise 하나로 합친다 — 여러 요청이
동시에 401을 맞아도 `/api/oauth/token`은 한 번만 나간다.

`ApiClientError`는 서버 오류 봉투 전체(`raw`)를 들고 다닌다 — `captcha_required`의
`challenge`, `withdrawal_pending`의 `pending`처럼 `error` 옆에 형제 필드로 오는 값을
호출부(`authClient.login`)가 그대로 꺼내 쓴다.

### 세션은 `expo-secure-store`, 웹은 못 한다

`stores/session.ts`가 토큰을 시큐어스토어에 저장한다(`rememberMe=false`면 저장하지 않는다).
**웹은 SecureStore 자체가 없다** — 네이티브 키체인/키스토어 전용 API라 웹에서는 항상
메모리뿐이고 새로고침하면 로그아웃된다. README의 "Expo Go·웹에서 그대로 돈다"는 **화면
확인용** 전제였지 세션 영속을 약속한 적이 없다 — 이 차이를 코드 주석에 명시했다.

기동 시 복원(`hydrateSession`)이 끝나기 전에는 `useAuthGate`가 아무 곳으로도 보내지 않는다
(`hydrated` 플래그) — 안 그러면 복원 중 잠깐 `user===null`을 보고 로그인 화면으로 튕겼다가
복원이 끝나는 순간 다시 탭으로 튕기는 깜빡임이 생긴다.

### WS는 네이티브에서만 인증된다 — 브라우저의 한계이지 이 앱의 선택이 아니다

`/api/v1/chat/ws`의 인증은 `Authorization` 헤더뿐인데, 브라우저 `WebSocket` API는 핸드셰이크에
커스텀 헤더를 실을 방법이 없다(표준 자체의 제약). React Native의 `WebSocket`은 세 번째 인자로
헤더를 받는 **네이티브 전용 확장**이라 iOS/Android에서는 그대로 인증된다. 그래서
`connectChatSocket`은 `Platform.OS === 'web'`이면 아예 열지 않는다 — 실패를 반복하는 재연결
루프보다, 애초에 시도하지 않는 것이 정직하다.

이벤트 → 캐시 반영은 두 갈래다(D-188과 같은 판단): **지금 화면에 뜬 메시지 목록에는 바로
끼워 넣는다**(그게 실시간의 요점이다, 열려 있지 않은 대화의 캐시는 미리 만들지 않는다).
그 밖의 파생값(목록 정렬·안읽음·참여자 변화)은 전부 무효화한다 — 이벤트 하나의 필드만으로
서버가 무엇을 계산했는지 다 알 수 없고, 잘못 추측해 보여주는 비용이 재조회 한 번보다 크다.
`typing` 이벤트는 어떤 화면도 그리지 않으므로 처리하지 않는다(쓰지 않는 상태를 미리 만들지 않는다).

### 뺀 것 둘 — 이유가 있다

- **소셜 로그인 실연동**(카카오·네이버·구글·Apple)은 여전히 API 자격증명이 없어 건너뛴다
  (앞선 세션들과 같은 제약). `authClient.loginWithSocial()`은 `provider_unavailable`을
  던진다 — 서버가 "이 사이트에 그 제공자가 설정되지 않았다"고 답할 때와 같은 코드라 화면
  문구가 이미 자연스럽다. 가짜 성공을 만들지 않는다.
- **푸시 토큰 등록**(`expo-notifications`)은 이번 라운드에서 뺐다. README가 이 앱의 원칙으로
  못박은 것이 "네이티브 모듈을 쓰지 않아 Expo Go·웹에서 그대로 돈다(dev build 불필요)"인데,
  Expo SDK 53 이후 iOS 원격 푸시는 Expo Go에서 동작하지 않는다 — 추가하면 이 앱 전체가
  dev build를 요구하게 된다. 그 트레이드오프를 받아들일지는 사용자가 고를 결정이라 이번에는
  건드리지 않았다(백엔드 워커는 D-208로 이미 완성돼 있다 — 언제든 이어 붙일 수 있다).

### vitest 가 RN 을 만나다

`rules.test.ts`(순수 판정 함수만 본다는 게 D-183의 전제)가 `hooks/chat.ts`를 거쳐
`chatClient` → `httpClient` → `session.ts`로 이어지는 import 그래프를 타면서 처음으로
`react-native`/`expo-secure-store`까지 끌고 들어왔다 — RN 소스는 Flow 문법이라 Vite가
파싱하지 못해 무관한 판정 테스트가 깨졌다. `vitest.config.ts`에 두 모듈을 가벼운 스텁으로
`resolve.alias`했다 — Metro(실제 앱 번들)는 이 설정을 보지 않으므로 프로덕션 코드는 그대로다.

## D-210: 화면이 두 필드를 다뤄 온 지 얼마인데, 서버는 한 필드만 알았다 (2026-08-04)

D-206 잔여, D-209 가 명시적으로 미룬 항목의 해소 — `chat_conversations`에 `avatar` 컬럼을
추가하고, `PATCH /chat/conversations/{id}`가 title 뿐 아니라 avatar 도 부분 갱신하게 했다.
앱은 D-206 때 이미 두 필드를 다 다루는 화면을 완성해 뒀었다(`useUpdateConversationAvatar`).

### 하나로 묶은 이유

제목·아바타를 **같은 방장 판정, 같은 엔드포인트**로 묶었다 — 따로 두면 "제목은 되는데
아바타는 막힌다" 같은 판정 불일치가 생길 여지가 생기고, 애플리케이션 서비스 메서드도
`rename()`에서 `update()`로 넓혔다(제목만 바꾸는 호출은 `avatar: None`을 넘기면 그만이다).
`users.avatar`(`TEXT NOT NULL DEFAULT ''`)와 같은 규약을 그대로 따랐다 — 빈 문자열이
"사진 없음"이고 화면은 이름 첫 글자로 대신 그린다, `NULL`을 쓰지 않는다(이미 있는 코드
경로가 `Option<String>` 이 아니라 `String`을 기대한다).

### 요청 바디 형태 — `Option` 한 겹으로 충분했다

설정 갱신(§11-4 2-6, D-171)은 "보냄/안 보냄"과 "값 있음/없음"을 구분해야 해서
`Option<Option<T>>`(double option)이 필요했다 — `null`이 "지운다"는 뜻이었기 때문이다.
제목·아바타는 다르다: 둘 다 **"지운다"는 뜻 자체가 없다** — 빈 제목은 애초에 도메인이
거부하고(`normalize_title`), 빈 아바타는 "사진 없음"이라 이미 값으로 표현된다. 그래서
`title: Option<String>`/`avatar: Option<String>` 한 겹으로 "보냄/안 보냄"만 가르면 충분했다
— double option 을 여기도 썼으면 존재하지 않는 상태 하나(`avatar: null`)를 굳이 처리해야
했다.

### 구현

- 마이그레이션 `0042_chat_conversation_avatar.sql` — `chat_conversations` 조회 쿼리 두 곳
  (`find`/`list_for_user`)에 `avatar` 컬럼을 더했다. `sqlx::FromRow`가 이름으로 매핑하므로
  SELECT 목록에서 빠뜨리면 컴파일은 되지만 필드가 항상 빈 문자열로 온다 — 실수하기 쉬운
  자리라 두 곳 다 통합 테스트로 값을 확인한다.
- `ChatRepository::set_avatar` — `set_title`과 같은 골격(단일 컬럼 UPDATE).
- `ChatService::rename` → `ChatService::update(actor, id, title: Option<&str>, avatar: Option<&str>)`
  로 이름과 시그니처를 바꿨다 — 호출부가 핸들러 하나뿐이라 안전했다(레포지토리 트레이트의
  유일한 구현도 `SqlxChatRepository`, 페이크가 없어 다른 곳에서 깨질 여지도 없었다).
- `card_json`/`conversation_json`에 `avatar`를 추가 — 목록·상세·생성 응답 전부 D-209 때
  고친 `my_settings`와 같은 방식으로 한 번에 반영된다(세 핸들러가 전부 `conversation_json`을
  거친다).
- 앱 쪽 `chatClient.updateConversation()`은 D-209 에서 avatar patch 를 받으면 에러를
  던지던 것을 실제 PATCH 호출로 교체했다 — 보낸 필드만 body 에 담는다.
- 채널 디렉터리(`GET /chat/channels`)의 `ChannelCard`는 이번에 손대지 않았다 — 같은 테이블의
  같은 컬럼을 쓸 수 있게 됐지만, `application::chat_invites::ChannelCard` 구조체 자체가
  avatar 필드를 안 갖고 있고 이번 요청 범위(그룹 아바타 변경 화면)에 포함되지 않았다.
  채널 찾기 화면에 사진을 보여줄 필요가 생기면 그때 추가한다.
- 통합 테스트 4건(`tests/chat_settings.rs`): 방장만 바꿀 수 있는지, 아바타만 보내면 제목이
  그대로인지(부분 갱신 규약), 1:1 대화는 거부되는지, 목록·상세 응답에 실제로 실리는지.

## D-211: 웹 실연결을 컴파일까지만 확인하고 "됐다"고 말했다 (2026-08-04)

D-210 확인 중 사용자가 그룹 아바타 변경에서 "사진을 바꾸지 못했습니다"를 만났다 — 원인을
쫓다가 D-209("실연결")가 실제로는 **브라우저에서 한 번도 끝까지 안 되고 있었다**는 것을
발견했다. D-209 검증 때 웹 번들이 에러 없이 컴파일되는 것과 로그인 화면 렌더 시도까지만
확인했고(그 뒤는 D-206 조사 때 이미 발견해 둔 무관한 nativewind 크래시에 막혀 "쫓지 않기로"
했다), **실제 네트워크 왕복은 한 번도 통과시켜 보지 않았다.** 그 판단이 틀렸다 — 크래시
너머에 이 저장소 자체의 결함이 하나 더 있었다.

### 원인 하나 — CORS 가 로그인·채팅 API 에 안 걸려 있었다

`tower_http::cors::CorsLayer::permissive()`는 이미 이 크레이트에 있었지만 `public_routes()`
(`/api/site`, D-066 헤드리스 부트스트랩) 하나에만 걸려 있었다. `oauth_endpoints()`
(`/api/v1/auth/login`, `/api/oauth/token`)와 `v1_routes()`(Bearer 로 막힌 채팅·친구·초대 API
전부)에는 없었다 — `curl` 은 Origin 을 안 보내니 통과했고, 브라우저의 `fetch`(JSON body →
preflight 필수)만 막혔다. 재현: `OPTIONS /api/v1/auth/login`이 CORS 헤더 없이 **405**를
돌려줬고, 브라우저 콘솔에서 직접 `fetch()`를 실행하면 `TypeError: Failed to fetch`였다.

Bearer 토큰 인증(쿠키 아님)이라 `public_routes()`가 이미 세운 것과 같은 논리로 permissive
가 안전하다 — 자격증명이 앰비언트(쿠키)가 아니라 앱이 직접 들고 다니는 토큰이라, 아무
웹사이트나 CORS 를 열어 둔다고 해서 로그인한 사용자의 권한을 훔쳐 쓸 수 없다. 두 라우터
끝에 같은 레이어를 추가했다 — **가장 바깥**이어야 한다: `route_layer(require_api)` 안쪽에
두면 토큰 없는 preflight OPTIONS 가 401 로 막혀 정작 실제 요청이 나가지도 못한다.

### 원인 둘 — `{uri, name, type}` 은 어느 쪽 `FormData` 에도 안전하지 않았다

같은 증상 조사 중 `httpClient.ts::apiUpload`도 함께 고쳤다. `form.append('file', { uri, name,
type })` 는 React Native 전용 비표준 확장으로 알려져 있어 **웹에서만** 갈랐었는데(최초 커밋),
사용자가 iOS 시뮬레이터에서 재현한 실제 에러(`Error: Unsupported FormDataPart
implementation`)로 그 전제가 틀렸다는 게 드러났다 — RN 0.86 의 네트워킹 구현은 **네이티브
에서도** 그 객체 모양을 파일로 인식하지 않는다. 최종 수정은 플랫폼 분기 자체를 없애고
`fetch(uri).then(r => r.blob())`로 통일했다 — Expo 의 fetch 폴리필은 웹의 `data:`/`blob:`
뿐 아니라 네이티브의 `file://` 로컬 경로도 읽어 실제 `Blob` 을 만들어 준다(Expo 공식 업로드
가이드가 쓰는 방식). 플랫폼마다 다른 코드를 둘 이유가 애초에 없었다.

### 검증

- 통합 테스트 신설(`tests/api.rs::browser_preflight_is_allowed_on_login_and_chat_api`) —
  `/api/v1/auth/login`·`/api/oauth/token`·`/api/v1/chat/conversations` 세 곳에 Origin 헤더로
  preflight OPTIONS 를 보내 CORS 헤더가 실제로 오는지 확인한다. 이게 없었으면 이번 결함도
  다음 리팩터링에서 조용히 되풀이됐을 것이다.
- 로컬 서버를 재빌드·재기동해 curl 로 Origin 헤더까지 재현한 로그인 → 아바타 업로드 →
  `PATCH` → DB `chat_conversations.avatar` 반영 → 디스크 파일 존재까지 전 구간을 확인했다
  (UI 클릭 경로는 D-206 크래시의 오버레이가 매번 안정적으로 안 닫혀 curl 로 대신했다).
- **그런데 이 검증이 두 번째 원인을 못 잡았다** — curl 은 실제 파일 바이트를 멀티파트로
  올렸을 뿐 앱의 `apiUpload` 코드 경로 자체를 통과한 게 아니다. 사용자가 iOS 시뮬레이터에서
  **화면을 직접 눌러** 재현했고, 화면의 에러 배너는 원인을 숨기므로(D-184, 사용자에게 서버
  내부 사정을 노출하지 않는다는 원칙) `onError`에 `console.error`를 추가해 Metro 콘솔에서
  실제 예외와 콜스택을 받은 뒤에야 진짜 원인이 드러났다.

### 교훈

"컴파일된다"·"curl 로 재현된다"와 "그 화면의 그 코드 경로가 실제로 실행된다"는 다른
확인이다. curl 재현은 **서버가 옳게 답하는가**만 증명한다 — 클라이언트가 실제로 보내는
바이트가 무엇인지는 클라이언트 코드 자체를 실행해야 안다. 웹 렌더가 막혀 있어도 네이티브
플랫폼(시뮬레이터)까지 막힌 건 아니었다 — 다음에는 웹이 막히면 네이티브로 우회해서라도
실제 코드 경로를 한 번은 통과시킨다. 그리고 실패를 사용자 문구 뒤로 숨기는 화면일수록
`onError`에 로그를 남겨 둬야 재현 없이도 원인을 알 수 있다.

### 원인 셋 (안드로이드) — 네이티브 모듈 버전이 Expo Go 빌드와 안 맞았다

iOS 시뮬레이터에서 위 수정을 확인한 뒤, 사용자가 안드로이드 에뮬레이터로 넘어가자 앱이
스플래시만 뜨고 Expo Go 홈으로 되돌아갔다. JS 번들은 iOS·안드로이드 둘 다 에러 없이
번들됐다(각각 1905·1832 모듈) — **JS 로직 문제가 아니라는 뜻**이다. `npx expo install
--check`로 확인하니 `react-native`·`react-native-reanimated`·`react-native-worklets`를
포함해 7개 패키지가 설치된 Expo SDK(57.0.9)가 기대하는 버전보다 낮았다. Reanimated/Worklets
는 Expo Go 에 **미리 컴파일돼 들어 있는 네이티브 바이너리**와 JS 쪽 버전이 정확히 맞아야
한다 — 패치 버전 하나만 어긋나도 네이티브 초기화 단계에서 크래시가 나고, 이게 안드로이드에서
더 두드러졌다(iOS 는 우연히 더 관대했을 뿐 근본 원인은 같았을 수 있다). `npx expo install
--fix`로 정렬했다.

### 원인 넷 (안드로이드) — `127.0.0.1`은 에뮬레이터 자기 자신이다

네이티브 모듈을 맞춘 뒤에도 안드로이드에서 로그인이 "네트워크를 확인해 주세요"로 실패했다.
iOS 시뮬레이터는 호스트와 네트워크 네임스페이스를 공유해 `127.0.0.1`이 개발 PC를 가리키지만,
안드로이드 에뮬레이터는 그 자신을 가리킨다 — 개발 PC 의 서버가 안 보인다. 두 갈래가 있었다:
에뮬레이터 전용 별칭 `10.0.2.2`(서버 변경 불필요하지만 실기기·iOS 에는 안 통해 플랫폼별
`.env` 분기가 필요) 또는 **개발 PC 의 LAN IP + 서버를 모든 인터페이스에 열기**(`BIND_ADDR=
0.0.0.0:3000`, 실기기 포함 같은 와이파이의 모든 플랫폼이 동일한 주소를 쓴다). 후자를
택했다 — 뼈대 프로젝트라 파생 앱이 실기기로도 테스트하는 경우를 기본으로 상정하는 게 맞고,
플랫폼별 `.env` 분기는 그 자체로 유지보수 부담이다. 루트 `.env`의 `BIND_ADDR`과
`apps/chat/.env`의 `EXPO_PUBLIC_API_BASE`를 LAN IP로 맞추고 서버를 재기동해 두 주소
모두(`127.0.0.1`, LAN IP) curl 로 응답을 확인했다. 두 파일 모두 `.gitignore` 대상이라
저장소에는 흔적이 없다 — 파생 프로젝트도 각자의 `.env.example` 안내(D-184 주석)를 따라
자기 환경의 LAN IP로 채워 넣으면 된다.

## D-212: 파일은 올라갔는데 화면엔 안 보였다 — 저장까지 갔다, 디코딩이 막혔을 뿐 (2026-08-04)

D-211을 거쳐 로그인·업로드·PATCH 왕복 자체는 됐는데, 사용자가 그룹 아바타를 실제로
바꿔보니 "파일은 새로 생기는데 화면엔 안 바뀐다"를 iOS·안드로이드 둘 다에서 보고했다.
서버 로그·curl 만으로는 재현이 안 돼 `uploads/chat/` 을 직접 열어 봤다 — 그 폴더 안의
실제 바이트가 진짜 원인을 말해 줬다:

- **HEIC 원본이 그대로 저장됐다.** `crate::media::is_raster()`가 `jpg|jpeg|png|webp`만
  인식해 `.heic`는 재인코딩 없이 원본 그대로 저장되고, `content_type_for()`도 `.heic`를
  몰라 `application/octet-stream`으로 응답한다 — 아이폰 카메라의 기본 저장 포맷이 HEIC라
  갤러리에서 고르면 이 경로를 100% 탄다. `image` crate(0.25)는 HEIC 코덱을 아예 안 갖고
  있다(특허 걸린 코덱이라 시스템 라이브러리 의존이 필요한데, 이 저장소는 여러 파생
  서비스의 뼈대라 그 대가가 크다) — 그래서 **서버가 아니라 클라이언트에서** JPEG로 미리
  바꿔 보내기로 했다: `apps/chat/src/data/httpClient.ts::apiUpload`가 업로드 직전
  mime이 `image/hei[cf]`면 `expo-image-manipulator`로 JPEG 변환한다.
- **로컬 파일을 못 읽으면 오류 문구를 사진인 척 올렸다.** RN 의 fetch 폴리필은 유효하지
  않은 로컬 URI(예: 에뮬레이터에서 이미 정리된 `content://` 캐시)를 만나면 예외를 던지는
  대신 몸체가 `"File not found"`(14바이트)인 실패 응답을 준다. 기존 코드는 `.ok`를 보지
  않고 그 응답의 `.blob()`을 그대로 폼에 담아 올렸다 — 서버는 그걸 정상 이미지로 받아
  저장했다(확장자 검사만 있고 내용 검증이 없어 통과). `apiUpload`에 `res.ok` 체크를
  추가해 이제 진짜 에러로 던진다.
- **바꿀 때마다 예전 파일이 안 지워졌다.** 프로필 사진(`handlers/user/profile.rs::
  avatar_upload`)은 교체 전 값을 기억해 뒀다가 DB 갱신 성공 후 지우는데, 채팅 그룹
  아바타(`rename_conversation`)는 이 정리가 아예 없었다 — 재시도할 때마다
  `uploads/chat/`에 고아 파일이 쌓였다(실제로 이번 세션에서 7개, 그 중 2개가 위 "File
  not found" 가짜 파일, 2개가 2.8MB HEIC 원본이었다). 같은 패턴으로 맞췄다: PATCH 전에
  `ChatRepository::find()`로 옛 avatar 경로를 보고, 성공 후 `state.files.delete()`.

### 검증

- `cargo test -p ondol-core --test chat --test chat_settings` 33건 통과(회귀 없음).
- `npm run typecheck`, `npm test`(55건) 통과 — `expo-image-manipulator`가
  `expo-modules-core`를 끌어와 vitest 환경(`__DEV__` 미정의)에서 깨지는 걸
  `vitest.config.ts`의 `resolve.alias`로 스텁 처리(D-209와 같은 패턴).
- `uploads/chat/`을 직접 열어 파일 내용(`file` 명령)까지 확인해 가설을 검증했다 —
  로그·curl 재현이 안 통하는 문제는 실제 저장된 바이트를 보는 게 가장 빠른 길이었다.
- 세션 중 쌓인 dev 테스트 잔재(고아 파일 7개, 존재하지 않는 파일을 가리키던 아바타
  참조 2건)를 정리해 원상태로 되돌렸다 — 운영 데이터가 아니라 이번 세션의 수동 테스트
  부산물이라 안전하게 지웠다.

### 교훈

"업로드 API가 200을 반환한다"는 "화면에 보인다"를 증명하지 않는다 — 그 사이에 디코딩
가능한 포맷인지, 서버가 실제로 유효한 바이트를 받았는지가 낀다. 이번엔 로그도 에러
배너도 없어서(둘 다 "성공"했으니까) 디스크의 실제 파일을 열어보는 것만이 원인을 드러냈다.

### 후속 — 안드로이드에서 같은 가드가 다른 원인을 잡았다, 그리고 폴더를 세분화했다

D-212 배포 직후 안드로이드에서 `ApiClientError: Could not read the selected file.`이
떴다. `normalizeForUpload`를 HEIC 전용 분기에서 **GIF 를 제외한 모든 사진을
`ImageManipulator`에 통과**시키는 방식으로 넓혔다 — 안드로이드 포토 피커가 주는
`content://` URI 자체를 RN 의 `fetch()`가 못 읽는 경우가 있는데(피커가 고른 이미지는
보통 JPEG 라 HEIC 분기를 안 탔다), `ImageManipulator`는 네이티브 API 로 URI 를 직접
디코드해 항상 읽을 수 있는 `file://` 캐시 경로를 돌려주므로 포맷 문제와 URI 접근
문제를 동시에 우회한다. GIF 만 원래 경로(`fetch(uri).then(blob)`)를 그대로 쓴다 —
재인코딩하면 애니메이션이 사라지고, 서버 `is_raster()`도 같은 이유로 GIF 를 제외해
왔다(둘이 어긋나면 "서버는 원본을 보존하려는데 클라가 이미 정지 이미지로 바꿔 보낸다"가 된다).

### 후속 2 — 내가 넣은 가드가 정상 파일을 거절했고, 내가 넣은 정규화가 상한을 넘겼다

위 수정 뒤에도 iOS·안드로이드 **양쪽에서** 실패했고, 에러가 둘로 갈렸다. 둘 다
**D-212 에서 내가 추가한 코드가 원인**이었다.

- `Could not read the selected file.` — `res.ok` 가드가 **멀쩡한 파일을 거절했다.**
  `file://` 응답에는 HTTP 상태라는 것이 없어 RN 이 `status: 0` 을 주는 플랫폼이 있는데,
  `Response.ok` 는 `200..300` 이 아니면 실패로 읽는다. D-211 시점에 이 경로가 실제로
  동작했다는 증거가 이미 있었다(사용자가 "파일이 새로 생긴다"고 했고 디스크에 유효한
  JPEG 이 있었다) — 그런데도 `.ok` 를 넣은 것은, 앞서 본 `"File not found"` 14바이트
  파일의 원인을 **상태 코드로 단정**했기 때문이다. 실제 원인은 `content://` 를 fetch 에
  넘긴 것이었고 그건 이미 `ImageManipulator` 도입으로 없어졌다. 판정을 되돌렸다:
  읽기 가능 여부는 네이티브 디코드(`normalizeForUpload`)가 판정하고, fetch 뒤에는
  `blob.size === 0` 만 본다 — 이건 플랫폼과 무관하게 실패다.
- `File is too large.` — `manipulateAsync` 의 `compress` 기본값이 1.0 이라, **이미
  압축돼 있던 사진을 풀 해상도 무손실급으로 다시 인코딩해 원본보다 키웠다.** 10MB
  상한(`ATTACHMENT_MAX`)에 걸린다. `compress: 0.8` + 긴 변이 `MAX_EDGE`(2048, 서버
  `media::MAX_EDGE` 와 같은 값)를 넘으면 축소하도록 고쳤다. 서버도 같은 크기로 줄이지만
  (D-099 백스톱) **10MB 검사가 그보다 먼저** 일어나 클라가 먼저 줄여야 통과한다.
  축소 여부는 1차 인코딩 결과의 `width`/`height` 를 보고 정한다 — 작은 사진을 MAX_EDGE
  로 맞추면 확대돼 오히려 커진다.

### 후속 3 — 옛 파일 삭제가 조용히 아무것도 안 지우고 있었다

폴더 세분화 후 curl 로 교체 시나리오를 실제로 돌려 보니(업로드 → PATCH → 다시 업로드
→ PATCH) **옛 파일이 그대로 남아 있었다.** D-212 본문에서 "정리했다"고 적은 코드가
실은 아무것도 안 지우고 있었다: DB 에는 화면이 그대로 쓰는 URL 경로(`/uploads/chat/
avatar/x.jpg`)로 저장되는데 `FileStore::delete` 는 업로드 루트 **아래의 상대 경로**를
받는다. 접두사를 붙인 채 넘기면 `root.join("/uploads/...")` 가 절대 경로로 해석돼
루트를 통째로 갈아치우고, 그 경로에 파일이 없으니 **멱등 삭제가 성공으로 답한다** —
호출부는 지웠다고 믿는다. `strip_prefix("/uploads/")` 에 성공할 때만 지우도록 고쳤다
(못 떼면 우리가 저장한 파일이 아니므로 건드리지 않는다).

프로필 사진(`users.avatar`)이 접두사 없이 저장하고 채팅이 접두사를 붙여 저장하는
불일치가 근본 원인이다 — 같은 "정리" 코드를 베껴 오면 반드시 걸린다. 통합 테스트
(`chat_settings.rs::replacing_the_avatar_deletes_the_file_it_replaced`)로 고정했다:
`FileStore` 에 파일을 직접 만들어 두고 PATCH 두 번 뒤 옛 파일이 **읽히지 않는지**
확인한다. 삭제 멱등성 때문에 반환값으로는 구분되지 않아, 확인은 반드시 "그 뒤에
읽어 본다"여야 한다.

같은 세션에서 폴더도 세분화했다: `POST /chat/conversations/{id}/attachments`에
`?purpose=avatar` 쿼리를 추가해 그룹 아바타는 `uploads/chat/avatar/`, 일반 메시지
첨부는 `uploads/chat/attach/`로 저장 경로를 갈랐다(엔드포인트 자체는 D-210 그대로
재사용 — 새 엔드포인트를 만들 이유가 없다). 인식 못 하는 `purpose` 값은 첨부로
취급한다 — 이 값은 신뢰 경계가 아니라 저장 위치 힌트일 뿐이라 화이트리스트로 막을
필요가 없다.

`/admin/uploads`(D-069)가 이 셋(에디터 이미지·게시글 첨부) 밖의 채팅 첨부·프로필
아바타는 아직 못 본다는 지적을 받아 ROADMAP M9 에 항목을 추가했다 — 지금은 DB+디스크를
직접 만져야 지운다.

### 후속 4 — 사진은 바뀌었는데 화면이 몰랐다 (두 결함, 둘 다 서버·파일과 무관)

"안드로이드에서 올린 사진이 안 보이고, 아이폰에서 바꿔도 안 보이다가 **껐다 켜면** 보인다"는
보고. 이번에는 먼저 디스크와 HTTP 를 확인했다 — 파일은 완전한 JPEG(2048×1361, `ffd9` 로
정상 종료)이고 `GET /uploads/chat/avatar/…` 는 200 에 `image/jpeg` 를 준다. 서버와 파일은
결백했다. 원인은 클라이언트 쪽 둘이었고, 서로 맞물려 증상을 키웠다.

**하나 — `Avatar` 의 실패 상태가 주소가 바뀌어도 안 풀린다.** `const [failed, setFailed] =
useState(false)` 로 두고 `onError` 에서 세우기만 했다. 한 번 실패하면 그 컴포넌트는 **영영**
첫 글자만 그린다 — 새 사진 주소가 내려와도 상태는 그대로다. 언마운트(앱 재시작)해야 풀리니
증상이 정확히 "껐다 켜야 나온다"였다. 그리고 **후속 3 에서 옛 파일을 지우기 시작한 것이 이
덫을 자주 밟게 만들었다**: 캐시에 남은 옛 주소가 404 가 되는 순간 `failed` 가 서고, 그 뒤로는
무엇을 올려도 안 보인다. 실패를 `boolean` 이 아니라 **"어느 주소가 실패했는가"**(`failedUri`)로
기억하도록 고쳤다 — 주소가 바뀌면 자연히 다시 시도한다.

**둘 — 서버가 `conversation_updated` 를 한 번도 쏘지 않았다.** 앱에는 그 이벤트가 타입
(`ChatEvent`)에도 있고 핸들러(`realtime.ts`)에서 정확한 키를 무효화하도록 M9 때 이미
만들어져 있었는데, 서버 `realtime::ChatEvent` 에는 그 variant 자체가 없었다(`crates/` 전체
grep 0건). **앱이 오지 않을 신호를 기다리고 있었다.** 바꾼 기기는 자기 PATCH 응답으로 캐시를
고치니 멀쩡해 보이고, 다른 기기에서만 안 바뀌는 — 한쪽만 보면 드러나지 않는 결함이다.
제목 변경도 같은 구멍이었다(D-171 이후로 줄곧). variant 를 추가하고 `rename_conversation`
에서 갱신 후 값을 다시 읽어 발행한다: 요청 본문의 제목은 도메인이 정규화하므로 최종값이라는
보장이 없고, 이벤트는 부분 갱신이 아니라 **갱신 후의 두 값을 모두** 실어야 받는 쪽이
"안 바뀜"과 "빈 값으로 바뀜"을 구분할 수 있다.

같이 발견한 계약 불일치: 앱의 `message_deleted` 이벤트 타입이 `message_id` 로 적혀 있었는데
서버는 `id` 로 보낸다. 지금은 핸들러가 `conversation_id` 만 써서 드러나지 않았을 뿐이라
타입을 서버에 맞췄다.

검증: 통합 테스트 2건 신설(`replacing_the_avatar_deletes_the_file_it_replaced`,
`changing_the_avatar_tells_the_other_participants` — 후자는 PATCH **전에** 버스를 구독해
`ConversationUpdated` 가 실제로 오는지 본다).

콘솔의 `Response.blob() is using React Native's Blob …` 경고는 **원인이 아니다** — 정상
동작하는 아이폰에서도 똑같이 나오는 성능 안내다(base64 왕복). `expo-blob` 로 없앨 수 있지만
안드로이드 진단 중에 변수를 하나 더 늘리지 않으려고 이번엔 넣지 않았다.

### 교훈 (후속 2·3)

세 번 연속 같은 형태로 틀렸다: **원인을 하나 찾은 뒤 그것으로 전부를 설명하고, 그
설명 위에 가드를 세웠다.** `"File not found"` 를 보고 상태 코드로 단정해 `res.ok` 를
넣었고(정상 파일을 거절), HEIC 를 보고 포맷 문제로 단정해 정규화를 넣었고(용량 폭증),
프로필 사진 코드를 보고 같은 모양이라 단정해 삭제를 베꼈다(경로 규약이 달라 무동작).
공통점은 **고친 뒤에 그 경로를 실제로 한 번도 통과시켜 보지 않았다**는 것이다.
후속 3 은 curl 로 교체를 두 번 돌려 본 순간 바로 드러났다 — D-211 의 교훈("curl 재현은
서버가 옳게 답하는가만 증명한다")의 뒷면이다: 서버 쪽 결함이라면 curl 로 **끝까지**
돌려 보는 것으로 충분히 드러난다. 사용자에게 "고쳤다"고 말하기 전에 그 시나리오를
한 번 돌리는 비용이, 사용자가 세 번 되돌아오는 비용보다 훨씬 싸다.

그리고 삭제·정리처럼 **성공과 무동작이 같은 결과로 보이는** 코드는 반드시 "그 뒤에
읽어 본다"로 검증해야 한다 — 반환값은 둘을 구분하지 못한다.

후속 4 에서는 순서를 바꿔 **먼저 디스크와 HTTP 를 확인했고**, 그 덕에 서버·파일을 5분 만에
용의선상에서 지우고 클라이언트로 직행할 수 있었다. "어디가 아닌지"를 먼저 확정하는 것이
"어디가 맞는지"를 추측하는 것보다 빠르다. 또 하나: **한쪽 기기에서만 보면 안 드러나는 결함이
있다**(내 기기는 자기 응답으로 캐시를 고치니 멀쩡해 보인다) — 다중 기기 기능은 반드시
"바꾼 쪽"과 "안 바꾼 쪽"을 나눠 생각한다.

### 후속 5 — D-211 의 "플랫폼 분기 없이 통일한다"가 틀렸다: 안드로이드는 로컬 파일을 fetch 로 못 읽는다

후속 4 배포 뒤 안드로이드에서 다시 "사진이 안 바뀐다"— 이번엔 올라간 파일을 디스크에서
직접 열어 근거를 먼저 잡았다: 14바이트, 내용이 문자 그대로 `File not found`(hex
`46696c65206e6f7420666f756e64`). **안드로이드의 RN `fetch()` 는 로컬 `file://` 을 읽지
못한다** — `ImageManipulator` 가 만들어 준 캐시 경로조차 못 읽는다. 예외도 안 던지고 몸체가
그 문자열인 "성공한 응답"을 주므로, 이전 라운드에서 넣은 `blob.size === 0` 가드는 14바이트라
통과해 버렸다(가드 자체는 옳았다 — 실패의 **모양**을 몰랐을 뿐이다).

D-211 이 "플랫폼 분기 없이 `fetch(uri).then(r => r.blob())` 로 통일한다"고 정한 전제가
근본에서 틀렸던 것이다 — 그 결정은 **보내는 방식**(웹의 비표준 `{uri,name,type}` 확장이
네이티브에서도 안 먹힌다)만 검증했지, **읽는 방식**(로컬 URI 를 JS 레이어에서 열 수 있는가)은
검증하지 않았다. 로컬 파일을 읽는 방식만 다시 갈랐다(보내는 프로토콜은 양쪽 다 multipart
`file` 필드로 여전히 같다):
- **네이티브**: `expo-file-system` 의 `File.upload()` — 네이티브 코드가 파일을 직접 읽어
  멀티파트로 보낸다. JS 로 바이트를 한 번도 옮기지 않으니 `Blob`/`FormData` 상호운용
  문제(D-211 의 `Unsupported FormDataPart implementation`)가 애초에 발생할 자리가 없다.
  `File.size` 는 "못 읽으면 0"이라고 SDK 문서가 못박아, 읽기 실패를 명시적으로 잡는다.
- **웹**: `expo-file-system` 은 웹에서 `console.warn` 만 내는 빈 껍데기다(소스로 확인).
  대신 웹의 피커·`ImageManipulator` 가 주는 URI 는 `data:`/`blob:` 라 브라우저 네이티브
  `fetch` 가 원래 읽을 수 있다 — 기존 경로를 그대로 둔다.

패키지·API 표면을 추측하지 않고 `node_modules/expo-file-system` 의 실제 타입 정의와 웹
구현 소스를 읽어 `File implements Blob`, `size`/`type` 계약, `UploadOptions`/`UploadResult`
모양, 웹 스텁이 진짜 스텁인지를 전부 확인한 뒤에 코드를 썼다 — 몰랐다면 몰랐다고 확인부터
하고, 안다고 믿은 API 도 실제 존재를 보고 썼다.

### 교훈 (후속 5)

D-211 의 검증 자체가 **부분적으로만 통과된 것을 "됐다"고 기록**한 사례였다 — 보내는
경로(멀티파트 형식)는 실제로 두 플랫폼 다 통과시켜 봤지만, 읽는 경로(로컬 URI 접근성)는
안드로이드에서 한 번도 끝까지 통과시키지 않은 채 "플랫폼 분기가 필요 없다"는 결론을 내렸다.
"하나로 통일했다"는 결정에는 특히 조심해야 한다 — 통일이 옳으려면 통일한 **양쪽 다** 실제
경로를 통과시켰어야 한다.

### 후속 6 — 관리자 업로드 파일 관리에 채팅·프로필 아바타 탭 추가 (D-212 잔여, ROADMAP M9)

`/admin/uploads`(D-069)에 두 탭을 추가했다. **채팅 첨부**(`chat_attachments`)는
`deleted_at` 컬럼이 없어(메시지 자체가 이미 소프트 삭제라 이중으로 안 남긴다) 에디터
이미지와 같은 하드 삭제(파일+행)로 뒀다. 여기서 새로 넣은 규칙 하나: **지금 어느 대화의
아바타로 걸려 있는 파일은 삭제 버튼을 주지 않는다**(`chat_conversations.avatar` 와
`EXISTS` 로 대조) — 안 막으면 관리자가 D-212 의 자동 정리 경로를 벗어나 지워서 그
그룹의 화면을 그 자리에서 깨뜨린다. **프로필 아바타**(`users.avatar`)는 업로드
추적 테이블 자체가 없어 갤러리가 아니라 "아바타를 설정한 회원" 목록이고, 삭제는
파일 삭제 + 컬럼을 빈 문자열로 되돌리는 것(`profile.rs::avatar_upload` 의 자동 정리와
같은 동작).

`chat` 기능이 꺼진 빌드를 배려했다: 탭은 `cfg!(feature = "chat")` 로 보이지 않게 하고
(`chat_attachments` 테이블이 그 빌드엔 없다), 삭제 핸들러 자체와 라우트 등록은
`#[cfg(feature = "chat")]` 로 없앤다 — URL 을 직접 두드리는 것까지 막아야 하므로 `page()`
의 문자열 비교 가드보다 한 단계 더 확실한 방법을 썼다(`admin::chat_routes()` 의 채팅
신고 큐와 같은 기준). 이 참에 `--no-default-features` 로 확인해 보니 `moderation.rs`·
`handlers/admin/settings.rs` 가 `chat` 없이는 이미 컴파일이 안 되는 **기존** 결함을
발견했다 — 이번 변경과 무관하고 범위 밖이라 손대지 않았다, 다음에 이 근처를 만질 사람을
위해 여기 남겨 둔다.

**경로 저장 관례가 갈래마다 다르다**는 것도 여기서 다시 문제였다 — `chat_attachments.path`
는 `/uploads/` 접두 URL, `users.avatar`/`editor_images.stored_name`/`attachments.stored_name`
은 접두사 없는 상대 경로다. 후속 5 까지 세 번이나 이 지점에서 발이 걸렸던 만큼, 이번엔
처음부터 각 삭제 핸들러에 접두사 처리를 명시하고 **통합 테스트로 접두사가 실제로 떨어져
나가는지**(`chat_attachment_delete_removes_row_and_file`)와 **사용 중인 파일은 정말
안 지워지는지**(`chat_attachment_currently_used_as_an_avatar_is_not_deleted`)를 고정했다.
i18n 키 8개를 ko/en/ja 세 파일 모두에 추가, 파리티 테스트로 확인.

## D-213: 추적할 수 없는 흔적은 관리할 수 없다 — D-198/D-203의 열람 경계를 번복한다 (2026-08-04)

D-212 잔여로 관리자 업로드 관리에 채팅 첨부 탭을 넣었더니, 각 첨부가 "어느 대화의 몇 번째
메시지에서 왔는가"를 관리자가 확인할 방법이 없다는 게 바로 드러났다 — `conversation_title`은
보이는데 그 대화를 열어 볼 화면이 없다. 신고 큐(D-203)도 같은 벽에 막혀 있었다: 스냅샷 앞뒤
맥락(`REPORT_SNAPSHOT_CONTEXT`)만 보고 판단해야 하니, 스냅샷 구간 밖에서 벌어진 패턴(반복
신고 대상인지, 첨부가 이미 다른 신고에도 등장했는지)은 관리자가 영영 알 수 없었다.

**사용자 결정으로 D-198의 두 번째 축("관리자는 대화 전체를 열람하지 않는다")과 그 구현체인
D-203의 "상세 화면은 스냅샷만 보여준다"를 번복한다.** D-198의 첫 번째 축(스냅샷은 원본이
지워져도 살아남아야 한다, §11-3)은 **그대로 유지** — 오히려 이번 결정으로 그 축의 값어치가
더 커진다: 삭제된 메시지는 실시간 대화 화면(`chat_messages.content`, 소프트 삭제로 빈 문자열)
에서도 여전히 비어 보이므로, 신고 시점의 원문은 지금도 `chat_reports.snapshot` 에만 남는다.

### 무엇을 새로 만들었나

`/admin/chat/conversations`(목록, 검색: 대화 제목·참여자 닉네임) → `/admin/chat/conversations/{id}`
(상세: 참여자 + 메시지 전체를 페이지네이션으로, 삭제된 메시지는 배지만 + 첨부 인라인).
콘텐츠 카테고리에 넣었다(신고 큐는 회원 카테고리에 있지만, 이 화면의 첫 소비처가 업로드
관리·첨부 추적이라 사용자가 콘텐츠 쪽을 지정) — 권한은 신고 큐와 같은 `"reports"` 캡(새
Capability 를 만들면 캡 하나로 두 화면을 가르는 실익이 없다, D-203의 선택과 같은 이유).
`_nav.html`의 `show_content` 게이트에 `"reports" in user.caps` 를 더해야 캡이 reports뿐인
스태프에게도 콘텐츠 카테고리 자체가 나타난다.

### 연결 지점 — 양방향

첨부·신고 화면에서 대화로 들어가는 문만 있으면 절반이다. 반대로 대화를 보다가 "이 대화의
첨부가 더 있나", "이 대화가 신고된 적 있나"를 확인할 수 있어야 순환이 완성된다.

- **업로드 관리 → 대화** (`/admin/uploads?tab=chat`): `conversation_title` 을 링크로 바꿨다
  (`ChatAttachmentItem.conversation_id` 추가). 그룹 아바타로 걸려 삭제 버튼이 없는 파일도
  이제 "그 대화가 실제로 뭘 하는 대화인지" 확인하고 삭제 여부를 판단할 근거가 생겼다.
- **신고 상세 → 대화** (`/admin/chat/reports/{id}`): 스냅샷 표 옆에 "대화 보기" 링크를 추가했다.
  스냅샷은 여전히 그대로 렌더한다(D-203의 화면은 안 바꾼다) — 다만 그 옆에 전체를 볼 문이
  생겼을 뿐이다. `adm.chat_report_snapshot_desc` i18n 문구에서 "대화 전체는 열람하지
  않습니다"를 지우고 열람 가능·감사 기록을 명시하도록 세 언어 모두 갱신했다.
- **대화 → 업로드 관리 / 신고**: 상세 화면 상단에 "첨부 파일 관리"·"신고 내역" 버튼을 추가했다.
  두 화면 모두 `conversation_id` 쿼리 파라미터로 필터링한다 — 업로드 관리는
  `UploadsQuery.conversation_id`(`chat` 탭 전용, SQL은 `$1::bigint IS NULL OR m.conversation_id = $1`
  로 널이면 무필터), 신고 큐는 공용 `ListQuery`에 `conversation_id` 필드를 더해 재사용했다
  (신고 큐·대화 목록 둘 다 이 필드를 쓰므로 한 곳에 두는 편이 낫다, D-172의 채널/제공자 필터와
  같은 선례). 필터가 걸리면 두 화면 다 "이 대화로 필터링됨 · 초기화" 안내를 보여준다.
- **아바타 표시**: `chat_conversations.avatar`(D-210, `/uploads/` 접두 URL — `chat_attachments.path`
  와 같은 관례)를 목록·상세 양쪽에 그린다. 비어 있으면 `users.avatar`/공개 프로필과 같은
  패턴(`avatar-fallback`, 이름 첫 글자)으로 대체한다 — 새 CSS를 만들지 않고 `static/style.css`
  의 기존 `.avatar`/`.avatar-lg`/`.avatar-fallback`을 그대로 재사용했다.

### 완화 장치 — 되돌린 경계이니 최소한 남긴다

프라이버시 경계를 없애는 대신, D-203이 신고 처리에 붙인 것과 같은 최소 안전장치를 그대로
가져왔다: **상세 화면을 열 때마다(페이지를 넘길 때도 다시) `admin_audit_log` 에 기록한다**
(`AuditAction::ChatConversationView`, target_kind="chat_conversation"). "열어 봤다"가 아니라
"무엇을 봤는가"가 목적이라 페이지 이동마다 다시 남긴다 — 신고 처리가 결과 하나만 남기는 것과
다른 점이다(여기는 조회 이력 자체가 감사 대상). `/admin/audit` 필터 목록과
`adm.audit_act.chat_conversation_view` i18n 키도 함께 추가했다.

### 유지한 것 / 일부러 안 한 것

- `history_visibility='since_join'`(§11-4 2-11, 참여 전 이력을 숨기는 공개 채널 설정)은
  **참여자 관점의 제한**이지 관리자 열람 범위와는 다른 축이다 — 관리자는 이 설정과 무관하게
  항상 전체를 본다. 통합 테스트로 이 예외를 못박지는 않았다(참여자용 API 경로가 이미
  `chat_settings.rs` 쪽에서 다루고, 관리자 화면은 그 필터를 아예 타지 않는 별도 쿼리라 섞일
  자리가 없다).
- 상대(참여자)에게 "관리자가 열람했다"는 알리지 않는다 — D-198의 "차단 사실은 어느 쪽으로도
  새지 않는다" 정신을 그대로 따른다. 감사 로그는 관리자 내부용이지 사용자 통지 채널이 아니다.
- 열람 사유를 입력하게 하거나, 짧은 시간에 여러 대화를 열람하면 경고하는 등의 오남용 방지
  장치는 **이번에 넣지 않았다** — 필요성이 확인되면 그때 추가한다(ROADMAP M9 후속 항목).

### 검증

- `crates/ondol-core/tests/moderation_chat.rs`에 7건 추가:
  스냅샷 밖 메시지까지 전부 보이는지, 삭제된 메시지가 여기서도 빈 본문+배지로 보이는지,
  열람이 감사 로그에 남는지, 권한 없는 회원은 목록·상세 둘 다 못 보는지, 아바타·연결 링크가
  실제로 렌더되는지, `conversation_id` 필터가 업로드 관리·신고 큐 양쪽에서 다른 대화의
  항목을 새지 않게 막는지.
- 기존 `admin_lists_and_views_the_report_snapshot`(스냅샷 화면이 여전히 스냅샷만 보여주는지)
  은 그대로 통과 — D-203의 화면 자체는 건드리지 않았다는 증거.
- i18n 파리티(`catalogs_loaded_with_key_parity`)·한국어 하드코딩 게이트
  (`templates_have_no_hardcoded_korean`) 통과.

**대안(기각)**: 스냅샷 컨텍스트 값(`REPORT_SNAPSHOT_CONTEXT`)만 키워 앞뒤로 더 보여주는 안.
"몇 건을 더 보여줄까"의 숫자놀음이 될 뿐 원하는 질문("이 파일이 왜 여기 있는가", "이 패턴이
반복되는가")에 답하지 못한다 — 사용자가 요청한 것은 정도의 조정이 아니라 경계 자체의 재검토였다.

### 정정 — 그룹 아바타 전용 업로드가 `conversation_id` 필터·"대화 보기" 링크 양쪽에서 새지 않았다

배포 직후 실사용 데이터(대화 1개, 첨부 1건 — 그 대화의 그룹 아바타)로 확인하다가 바로 드러났다:
`/admin/chat/conversations/1`에서 "첨부 파일 관리"를 눌러도 그 아바타 첨부가 목록에 안 보였다.

**원인**: `chat_attachments`의 대화 소속을 `chat_messages.conversation_id`를 거쳐서만 찾았는데,
그룹 아바타로만 쓰인 업로드는 메시지에 붙은 적이 없어 `message_id`가 NULL이다 — 메시지 경유
join이 애초에 갈 곳이 없다. 그래서 `conversation_id` 필터도 못 걸리고, 갤러리에서도
`is_current_avatar` 분기가 먼저 걸려 "그룹 아바타로 사용 중"만 보이고 대화 링크 분기(`elif`)로
넘어가지 못했다 — 두 결함이 겹쳐 있었다.

**고침**: `chat_conversations`를 `avatar = ca.path`로 한 번 더 LEFT JOIN 해서, 대화 소속을
"메시지 경유 OR 아바타 직접 매치" 둘 중 하나로 판정한다(`COALESCE(c.id, avc.id)`). 갤러리
템플릿도 `is_current_avatar`와 대화 링크를 배타적(`elif`)이 아니라 **동시에** 보여주도록
바꿨다 — 아바타로 쓰이는 중이어도 그 대화가 무엇인지는 알아야 한다.

곁들여 신고 상세(`/admin/chat/reports/{id}`)에도 "첨부 파일 관리"(`conversation_id`로 필터링된
업로드 관리) 링크를 추가했다 — 대화 → 업로드/신고, 신고 → 대화/업로드까지 세 화면이 서로
막힘없이 오갈 수 있어야 한다는 원칙을 신고 쪽에도 마저 적용했다.

**검증**: `crates/ondol-core/tests/uploads.rs`에 `an_avatar_only_attachment_is_still_linked_to_its_conversation`
추가 — 메시지 없이 아바타로만 존재하는 첨부가 필터 결과에 나오는지, 갤러리에서 대화 링크가
함께 보이는지 고정. `moderation_chat.rs`의 `admin_lists_and_views_the_report_snapshot`에도
신고 상세의 업로드 관리 링크 단언을 추가.

### 정정 2 — "대화로" 만으로는 부족했다, "그 채팅글로" 까지 가야 확인이 끝난다

첨부 하나가 대화 하나에 묶여 있다고 해서 그 대화의 어느 메시지인지까지 아는 것은 아니다 —
채팅글로 이동을 만들어 두지 않으면 관리자는 대화를 열고 최신 30건씩 뒤로 넘겨 가며 눈으로
찾아야 한다(대화가 30건보다 길면 특히). `/admin/uploads?tab=chat`의 각 첨부에 "채팅글 보기"
링크를 추가해 `/admin/chat/conversations/{conv}?message_id={mid}#msg-{mid}`로 바로 간다.

**페이지 계산**: 메시지 목록은 최신순(id DESC)이라, 목표 메시지보다 id가 큰(=더 최신인)
메시지 수를 세면 그 메시지가 몇 번째 줄인지 나오고 페이지 크기로 나누면 몇 쪽인지 나온다
(`rank / ADMIN_PER_PAGE + 1`). `message_id`와 `page`가 같이 오면(페이지네이션을 다시 누른
경우) `page`가 이긴다 — 그렇지 않으면 다음 쪽으로 넘길 때마다 원래 목표로 되돌아간다.

**강조는 서버가 계산하지 않는다.** `<li id="msg-{id}">` + CSS `:target`만으로 프래그먼트가
가리키는 메시지가 강조된다 — URL의 `#msg-N`이 그 요소를 `:target`으로 만드는 건 브라우저가
공짜로 해 주는 일이라, "지금 보고 있는 메시지"를 서버 상태로 따로 들고 다닐 이유가 없다.

**검증**: `moderation_chat.rs`에 `jumping_to_a_message_lands_on_the_page_that_actually_contains_it`
추가 — 35건짜리 대화에서 2쪽에 있는 메시지로 바로 가는지, 1쪽 내용이 안 섞이는지, 앵커가
실제로 렌더되는지 확인. `uploads_chat_tab_can_be_filtered_to_one_conversation`에도 "채팅글
보기" 링크 URL 단언을 추가.

### 정정 3 — 링크 글자가 대화명이면 "무엇을 하는 링크인지"보다 "무슨 대화인지"가 먼저 읽힌다

`/admin/uploads?tab=chat`에서 대화 링크의 글자를 그 대화 제목(`conversation_title`)으로 뒀더니,
카드마다 이름이 들쭉날쭉해 "여기를 누르면 채팅 내역으로 간다"는 게 한눈에 안 들어온다는 피드백.
글자를 고정 라벨 `adm.chat_history_title`("채팅내역")로 바꾸고 `class="btn btn-sm"`(전역
`.btn`이 `border-radius: var(--radius-pill)`이라 이미 알약형이다 — 새 CSS 없이 기존 버튼과
통일)을 입혀 "첨부 파일 관리"·"신고 내역" 버튼과 같은 모양으로 맞췄다. "그룹 아바타로 사용 중"
표시는 별도 줄로 분리해 버튼과 섞이지 않게 했다.

이 변경으로 갤러리·필터 화면 어디에도 대화 제목 텍스트가 더 이상 렌더되지 않으므로,
`an_avatar_only_attachment_is_still_linked_to_its_conversation`의 "아바타방"(대화 제목) 문자열
단언 2건을 링크 URL(`/admin/chat/conversations/{id}`) 단언으로 바꿨다 — 화면이 무엇을
보여주는지 바뀌었으면 테스트도 같은 것을 보게 맞춰야 한다.

## D-214: 메시지를 보내면 화면이 터졌다 — 실시간과 REST가 같은 메시지를 두 번 끼워 넣었다 (2026-08-05)

`apps/chat` 채팅방에서 메시지를 보내면 FlatList가 "Encountered two children with the same
key" 로 죽었다. 사용자가 붙여준 에러에는 정작 그 메시지 줄이 없고 코드 프레임과 콜스택만
있었다 — Metro 터미널로 리다이렉트하면 `console.error`의 멀티 인자 중 첫 줄(정작 중요한
메시지 본문)이 빈 줄로 삭제되는 표시 결함이 있어서였다(같은 에러를 두 번 받고서야 이 패턴을
확인했다). 온디바이스 LogBox 에는 전체 문구가 있었는데, 사용자가 보던 화면·터미널 캡처
어느 쪽에도 그 한 줄이 안 남아 있었던 것으로 보인다.

### 재현 — 터치 자동화 없이

시뮬레이터(부팅된 iPhone 17 Pro, Expo Go)는 있었지만 `osascript`/System Events로 탭을
흉내 내려 하니 손도 못 대 봤다(macOS 손쉬운 사용 권한이 이 세션에 없다, `-1719`). 대신
**같은 프로덕션 코드 경로를 터치 없이 태운다**로 방향을 바꿨다: `ChatRoomScreen`에 임시
`useEffect`를 붙여 마운트 3초 뒤 `send.mutate(...)`를 직접 호출하게 하고,
`xcrun simctl openurl booted "exp://<lan-ip>:8081/--/chat/{id}"`로 그 방을 깊은 링크로
열었다 — 사람이 입력창에 타이핑하고 전송 버튼을 누르는 것과 똑같은 뮤테이션이 실행된다.
DB에 임시 사용자 둘 + 대화 하나를 직접 심어 로그인 화면 자체를 건드릴 필요도 없앴다
(마침 시뮬레이터에 예전 세션이 남아 있어 그마저 필요 없었다). 재현·검증이 끝난 뒤
임시 코드·임시 사용자·대화·메시지는 전부 지웠다(diff에 안 남는다).

### 원인 — 서버가 소켓을 HTTP 응답보다 먼저 쏜다

`send_message` 핸들러(`handlers/api/public/chat.rs`)는 메시지를 저장한 뒤 **HTTP 응답을
만들기 전에** `state.chat_realtime.publish(ChatEvent::Message{..})`부터 부른다(§16-2, D-169
실시간 팬아웃). 그래서 클라이언트 쪽에서는 REST POST 의 `fetch` 프라미스가 아직 안 풀렸는데
WebSocket 프레임이 먼저 도착하는 순서가 실제로 일어난다.

`useChatRealtime`(`src/hooks/realtime.ts`)의 `onEvent`는 이미 한쪽 방향의 중복은 막아
뒀다 — "내가 보낸 메시지는 REST 응답으로 이미 들어와 있다"는 가정으로
`prev.some(m => m.id === event.id)`면 끼워 넣지 않는다. 그런데 그 가정이 **REST 가 소켓보다
먼저 도착한다**는 순서를 전제하는데, 실제로는 반대로도 일어난다. 소켓이 먼저 오면:

1. 소켓 핸들러가 실제 id 로 새 행을 배열 끝에 **추가**한다(이 시점엔 낙관적 자리(음수 id)만
   있어 `some(id===실제id)` 가 거짓이라 막히지 않는다).
2. 뒤이어 REST 응답이 오면 `useSendMessage`의 `onSuccess`가 낙관적 자리를 실제 메시지로
   **그 자리에서 바꿔치기**한다(`.map()`) — 이미 1번에서 같은 실제 id 가 배열에 들어와
   있다는 걸 모른 채로.

결과: 같은 `id`(따라서 같은 `key: m-${id}`)를 가진 행이 배열에 **두 개** 남는다.

### 고침 — `onSuccess` 도 대칭으로 방어한다

`useSendMessage`(`src/hooks/chat.ts`)의 `onSuccess`를 "낙관적 자리를 지우고, 실제 id 가
이미 있으면 그걸로 끝, 없으면 그제서야 덧붙인다"로 바꿨다:

```ts
qc.setQueryData<Message[]>(keys.messages(id), (prev) => {
  const withoutOptimistic = (prev ?? []).filter((m) => m.id !== ctx?.optimisticId);
  if (withoutOptimistic.some((m) => m.id === saved.id)) return withoutOptimistic;
  return [...withoutOptimistic, saved];
});
```

소켓 쪽 가드("이미 있으면 끼워 넣지 않는다")와 REST 쪽 가드가 **같은 규칙을 서로 다른
도착 순서에 대해** 적용하는 셈이라, 어느 쪽이 먼저 오든 최종 배열에는 그 메시지가 정확히
한 번만 남는다. 서버의 발행 순서(소켓이 응답보다 먼저)를 클라이언트가 바꿀 수는 없으니,
**도착 순서를 가정하지 않는 쪽**으로 고쳤다.

### 검증

- 고치기 전: 시뮬레이터에서 재현 → LogBox에 "Encountered two children with the same key,
  `.$m-4`" 확인(스크린샷).
- 고친 뒤: 같은 방식으로 재확인 — 이번엔 백그라운드에 남아 있던 화면 인스턴스까지 Fast
  Refresh로 같이 반응해 같은 방에 메시지가 두 건(서로 다른 id) 실제로 전송됐는데도
  중복 key 에러 없이 둘 다 정상 렌더됐다. `npm run typecheck`·`npm test`(55건) 통과.
- `apps/chat/app/chat/[id]/index.tsx`는 진단용 임시 코드를 넣었다 뺀 것이라 최종 diff에
  없다 — 실제 변경은 `src/hooks/chat.ts` 한 곳뿐이다.

**대안(기각)**: 소켓 핸들러 쪽에서 "낙관적 배열에도 없고 실제 id 도 없으면"처럼 더 정교하게
판단하는 안. 어느 쪽이 검사를 하든 "지금 배열에 이 실제 id 가 있는가"만 물으면 충분하고,
양쪽에 각각 두면 실패 모드가 하나(순서 가정)에서 둘(양쪽 다 순서를 가정)로 늘 뿐이다.

## D-215: 사람이 읽는 초대 주소는 있는데, 그 주소를 받아 주는 화면이 없었다 (2026-08-05)

앱에서 만든 초대 링크(`http://.../chat/invite/{code}`)를 브라우저로 열면 404였다.
`handlers/api/public/invites.rs::invite_url`이 이 정확한 주소를 **사람이 읽는 링크**로
만들어 문자·메신저에 붙여넣도록 설계돼 있었는데(§11-5, D-171: "링크 주소의 도메인은
`SITE_URL`에서 온다"), 그 경로에 대응하는 라우트 자체가 한 번도 만들어진 적이 없었다 —
`GET /api/v1/chat/invites/{code}`(미리보기 API)만 있고, 이건 앱 전용 API 클라이언트 토큰이
있어야 불릴 수 있어 브라우저로 직접 열 수 없다.

### 새 라우트 — API 를 다시 부르지 않고 같은 서비스를 web 에서 그대로 쓴다

`handlers/chat_invite.rs`에 `GET /chat/invite/{code}`를 추가했다(feature `chat`).
`InviteService::preview()`(application 층)를 API 핸들러와 **그대로 공유**한다 — 판정
로직(만료·폐기·상한·차단을 `usable` 하나로 뭉개는 것, §11-5)을 두 곳에 복제하면 하나가
안 시험된다(D-201 이 이미 겪은 실수). 세션 로그인은 선택적이다: 있으면 `viewer`로 넘겨
차단 여부까지 반영된 `usable`을 받고, 없어도(문자로 링크만 받은 사람) 그대로 본다 — API
쪽과 같은 "미리보기는 나 없이도" 규칙(D-171)을 웹에도 그대로 적용했다.

없는 코드는 `ChatError::NotFound` 하나뿐이라(다른 사유는 전부 `usable: false`로 표현되지
오류가 되지 않는다), `Err(_)`를 뭉뚱그려 "찾을 수 없음" 페이지로 렌더한다 — 404 상태 +
안내 문구가 있는 HTML(공백 404 아님). 페이지가 이미 `Html`(text/html)로 렌더되므로
`error_page` 미들웨어(4xx/5xx 를 공용 에러 페이지로 덮어쓰는 계층, `handlers/errors.rs`)가
"이미 HTML"로 보고 건드리지 않는다 — 그 가드를 처음부터 겨냥해 설계했다.

### "앱에서 열기" 버튼의 스킴은 설정에서 온다

`site_url`과 같은 이유(D-171의 "도메인은 SITE_URL에서 온다")로, 앱의 커스텀 URL 스킴도
하드코딩하지 않는다 — 파생 사이트마다 앱 번들 id·스킴이 다르다(D-026 이식성). `.env`에
`CHAT_APP_SCHEME`(기본 `ondolchat`, 레퍼런스 앱 `apps/chat/app.json`의 `scheme`과 일치)을
추가하고 `Config.chat_app_scheme`으로 노출, 버튼은 `{scheme}://invite/{code}`로 연결한다
(레퍼런스 앱의 `app/invite/[code].tsx`가 받는 경로, ROADMAP M7 §11-5 계획과 같은 스킴).

**주의할 점 하나**: 이 딥링크는 앱이 **standalone/dev-client 빌드**로 설치돼 있을 때만
동작한다(iOS/Android 가 그 스킴을 그 앱에 등록해 둬야 한다). Expo Go 로 개발 중인 앱은
커스텀 스킴을 못 받는다 — 그건 `exp://<메트로 호스트>/--/invite/{code}` 형태인데, 서버는
개발자의 메트로 호스트를 알 방법이 없어 대신 만들어 줄 수 없다. 이 페이지는 **배포된 앱**을
겨냥한 것이고, Expo Go 개발 중 딥링크 한계는 이미 ROADMAP(§11-6 앞 M9 "딥링크 × 인증 게이트")
에 별개 항목으로 있다.

### 검증

- `crates/ondol-core/tests/chat_invite_web.rs` 신규 3건: 사용 가능한 초대가 대화명·앱
  딥링크를 보여주는지, 폐기된 초대가 딥링크 없이 "사용 불가" 문구만 보여주는지, 없는
  코드가 (빈 화면이 아니라) 안내 문구가 있는 404를 주는지.
- `Config`에 새 필드를 추가하며 수동으로 struct 리터럴을 쓰던 두 자리
  (`security/mod.rs::cfg_with_proxies`, `tests/common/mod.rs`)도 함께 채웠다 — `Default`
  를 안 쓰는 설계라 컴파일러가 누락을 바로 잡아 줬다.
- i18n 파리티·한국어 하드코딩 게이트 통과, `cargo clippy --workspace --all-targets` 클린.

**대안(기각)**: 딥링크 실패 시 앱스토어로 보내는 스마트 배너까지 이번에 넣는 안. 스토어
등록 전 단계라 가리킬 주소가 없다 — 나중에 배포되면 그때 `CHAT_APP_STORE_URL` 류의 설정을
더해 넣을 자리를 남겨 둔다(지금 없는 값을 위해 빈 배너를 만들 이유가 없다).

## D-216: 로그인 화면으로 튕기면서 원래 가려던 곳을 잊었다 — 딥링크 × 인증 게이트 (2026-08-05)

D-215(초대 링크 웹 랜딩)를 만들다가 ROADMAP·`CHAT-APP-PLAN.md §11-7`에 이미 적혀 있던
M9 잔여 항목을 다시 봤다: 비로그인 상태에서 딥링크(`ondolchat://invite/{code}` 등)로
앱에 들어오면 `useAuthGate`가 로그인 화면으로 튕기는 것까지는 맞는데, 로그인이 끝나면
무조건 `/(tabs)`로 보내 **딥링크가 가리킨 곳을 잊었다** — `app/invite/[code].tsx`에
`TODO(M9)`로 남아 있던 바로 그 구멍이다. M7 에서 안 닫은 이유는 참여(`accept`)에 세션이
필요해서였고, 목업 단계에는 "로그인 후 복귀"를 검증할 진짜 로그인이 없었다 — 지금은
있다(D-209 로그인 실연결 이후).

### 경로 하나만 기억한다 — 초대에 종속되지 않는다

세션 스토어(`src/stores/session.ts`)에 `pendingRedirect: string | null`을 추가했다.
**일부러 영속시키지 않는다** — `persist()`가 담는 `Persisted`(user/accessToken/refreshToken)
에 넣지 않았다, 다음에 앱을 켰을 때 몇 주 전 목적지로 돌아가면 오히려 혼란스럽다.

`useAuthGate`(`app/_layout.tsx`)가 하는 일은 두 줄뿐이다:
- 비로그인 + 인증 그룹 밖 → `usePathname()`을 `pendingRedirect`에 담고 로그인으로 보낸다
- 로그인됨 + 아직 인증 그룹 → `pendingRedirect`가 있으면 그리로, 없으면(첫 실행 등)
  기존 기본값 `/(tabs)`로 replace 하고 비운다

**초대만을 겨냥해 만들지 않았다** — "지금 이 경로를 기억했다가 로그인 뒤 돌아간다"는 특정
화면을 모른다. ROADMAP 이 이미 지적한 대로 푸시 알림 진입도 같은 구멍을 공유하는데, 그
기능은 아직 없다(`expo-notifications`, M9 잔여로 별도). 그게 나중에 붙어도 똑같이 경로
하나만 던지면 이 메커니즘을 그대로 탄다 — 딥링크 종류별로 복귀 로직을 또 짤 필요가 없다.

### 판정은 순수 함수로 뺐다

이 앱엔 RN 컴포넌트 렌더 테스트 인프라가 없다(§ D-214 세션에서 확인 — jest-expo/RNTL 없이
vitest만 있고, `rules.test.ts`가 지금까지 순수 로직만 고정해 왔다). `useAuthGate`에 로직을
전부 인라인하면 이 판정이 테스트 없이 나간다. 그래서 "이 경로를 기억할 가치가 있는가"
(`shouldRememberDestination`)와 "로그인 뒤 어디로 가는가"(`destinationAfterLogin`) 둘만
`src/data/rules.ts`로 빼 vitest 5건으로 고정하고, 훅은 그 결과를 `router.replace`에
넘기기만 한다.

**타입 캐스팅 한 곳**: Expo Router 의 정적 타입 라우트(typed routes)는 런타임에 계산된
임의 문자열 경로를 받아들이지 않는다(`tsc`가 `Argument of type 'string' is not assignable`
로 거부). `Href` 타입을 따로 import 하는 대신 `Parameters<typeof router.replace>[0]`으로
그 자리에서 기대하는 타입을 직접 가져와 캐스팅했다 — 내부 빌드 경로(`expo-router/build/...`)
를 참조하지 않아도 되고, `router.replace` 시그니처가 바뀌면 캐스트도 같이 바뀐다.

### 검증

- `src/data/rules.test.ts`에 5건 추가: 인증 그룹 밖 경로는 기억하는지, 로그인 화면
  자체는 기억하지 않는지, 빈 경로는 기억하지 않는지, 기억한 목적지로 복귀하는지, 없으면
  기존 기본값(`/(tabs)`)으로 떨어지는지.
- `npm run typecheck`·`npm test`(60건) 통과.
- `app/invite/[code].tsx`의 `TODO(M9)` 주석을 실제로 닫힌 상태로 갱신.

**대안(기각)**: 초대 화면에서만 `code`를 어딘가(예: 쿼리 파라미터)에 실어 로그인 화면까지
직접 넘기는 안. 화면마다 "내 딥링크 파라미터를 로그인에 실어 나르는" 코드를 반복해야 하고,
푸시 알림처럼 나중에 생기는 딥링크는 매번 그 배선을 또 만들어야 한다 — 인증 게이트 한
곳에서 경로 문자열 하나만 다루는 것이 유일한 진실의 원천이다.

## D-217: `expo start --web`이 기동 직후 죽던 것 — nativewind 가 자기 규칙을 자기가 어겼다 (2026-08-05)

D-206 조사 중 발견해 "미해결 과제"에 원인 불명으로 남겨 뒀던 크래시
(`Cannot manually set color scheme, as dark mode is type 'media'`)를 사용자가 다시 겪어
원인을 끝까지 봤다.

### 재현 — 실제 브라우저 콘솔로 정확한 호출부를 잡았다

이전엔 "베이스 코드부터 이미 그랬다"까지만 확인하고 멈췄다. 이번엔 `expo start --web` 을
띄우고 Chrome(claude-in-chrome)으로 직접 열어 콘솔 예외의 **전체 스택**을 봤다:

```
Error: Cannot manually set color scheme, as dark mode is type 'media'. ...
    at Object.set (…/react-native-css-interop 번들 내부)
    at MutationObserver.observe.attributes (…같은 번들)
```

`node_modules/react-native-css-interop/src/runtime/web/color-scheme.ts`를 열어 확인했다:
`darkMode` 플래그가 없을 때(예: 개발 서버가 스타일시트를 늦게 꽂는 순간) 라이브러리가
**스스로** `<head>` 를 `MutationObserver` 로 지켜보다가, 나중에 플래그가 생기면
`colorScheme.set(...)`을 **자동으로** 호출해 초기값을 맞춘다. 그런데 그 `colorScheme.set()`
함수 자체가 `darkMode === "media"` 면 무조건 예외를 던지도록 짜여 있다 — **라이브러리의
자체 부트스트랩 코드가, 라이브러리 자신이 던지는 가드에 걸려 죽는** 자기모순이었다.
`darkMode: 'media'`(설정 안 하면 nativewind 기본값)를 쓰는 프로젝트는 전부 이 경로를
타므로, 이 앱의 코드가 아니라 **설정 하나가 빠진 것**이었다.

### 고침 — 에러 메시지가 이미 답을 주고 있었다

`tailwind.config.js`에 `darkMode: 'class'`를 추가했다 — 정확히 에러 메시지가 안내하는
값이다. `'class'`에서는 저 부트스트랩 코드가 예외 없이 통과하고, 통과한 뒤
`colorScheme.set("system")`(`<html>` 에 클래스가 없으면 "system")을 호출해 **관찰값을
`undefined`로 되돌린다** — `colorScheme.get()`은 그 상태에서 `systemColorScheme`(OS
`Appearance` 변경을 계속 추적하는 별도 옵저버블)로 폴백하므로, **자동 시스템 다크모드
추종은 그대로 유지된다.** 앱이 실제 화면 색을 고르는 `src/ui/theme.ts::useNavColors`는
애초에 react-native 의 `useColorScheme()`(OS 값을 직접 읽는 별개 축)을 쓰므로 이 변경과
무관하다 — 바뀌는 것은 `dark:` Tailwind 변형(nativewind 전용, 코드베이스에 몇 곳 있다)이
웹에서 어떤 메커니즘으로 켜지는가뿐이다.

앱 코드 어디에도 `colorScheme.set`/`toggleColorScheme`을 직접 부르는 곳이 없다(수동 다크모드
전환 기능 자체가 없다) — 그런데도 죽었던 것은 순전히 라이브러리 내부 부트스트랩 때문이었다.

### 검증

- Chrome 콘솔에서 재현 → 고침 → `-c`(캐시 초기화)로 재기동 후 콘솔에 예외 0건, 로그인
  화면이 정상 렌더되는 것을 스크린샷으로 확인.
- `npm run typecheck`·`npm test`(60건, 무관한 회귀 없음) 통과.
- "미해결 과제"에 원인 불명으로 남아 있던 항목을 해소로 갱신.

**대안(기각)**: `react-native-css-interop`/`nativewind` 버전을 올려서 고쳐지길 기다리는 안.
설정 한 줄로 지금 당장 해소되는데 업스트림 패치를 기다릴 이유가 없다 — 게다가 `'class'`
모드는 이 프로젝트가 나중에 수동 다크모드 토글(설정 화면 등)을 추가할 때도 필요한
전제조건이라(D-206 조사 당시에도 이미 그 필요성이 언급됐다), 미루면 언젠가 다시 마주칠
설정이었다.

## D-218: 백업 복원 스크립트 — `scripts/restore.sh` 신설 + 두 스크립트 모두 `.env` 자동 로드 (2026-08-05)

D-122에서 `scripts/backup.sh`(pg_dump gzip + uploads tar + `KEEP_DAYS` 보존)를 만들었지만
**복원은 `docs/OPERATIONS.md`에 수동 커맨드로만** 적혀 있었다. 사용자가 "백업 스크립트처럼
복원도 스크립트로, 백업 목록 중 골라서 복원되게" 요청해 `scripts/restore.sh`를 추가했다.

### 설계

- **안전 기본값**: 인수 없이 실행하면 `docs/OPERATIONS.md` 「복원」 절이 이미 권장하던 절차 —
  운영 DB(`PG_DB`)를 직접 건드리지 않고 `${PG_DB}_restore` 라는 별도 DB에 먼저 복원한다.
  uploads도 `UPLOADS_DIR`을 바꾸지 않고 `uploads-restore-<타임스탬프>/`에 풀어, 사람이
  내용을 검증한 뒤 수동으로 교체하게 한다.
- **`--live` 플래그**: 실제 장애 복구처럼 운영 DB/디렉터리를 직접 교체해야 할 때만 쓴다.
  `PG_DB` 값을 그대로 타이핑해야 진행되는 확인 프롬프트를 넣어 스크립트 실수(엔터 한 번)로
  운영 DB가 지워지는 사고를 막았다 — `AGENTS.md`/`CLAUDE.md`의 "파괴적 작업은 확인 후"
  원칙을 셸 스크립트 레벨에도 그대로 적용.
  두 경로를 한 스크립트의 인수 분기로 합친 것: cron이 매일 자동 실행하는 `backup.sh`에
  복원 로직까지 넣으면(백업/복원 모드를 인수로 받는 단일 스크립트) 인수 실수 한 번의
  블라스트 반경이 "DB 전체 삭제"가 돼버려 위험하다고 판단해, 복원은 처음부터 사람이
  직접 실행하는 **별도 스크립트**로 뗐다.
- **타임스탬프 매칭**: `ondol-db-<ts>.sql.gz`을 고르면 같은 `<ts>`의 `ondol-uploads-<ts>.tar.gz`를
  자동으로 찾아 같이 복원 대상에 포함한다(둘 다 `backup.sh`가 같은 `$ts`로 동시에 찍기 때문에
  항상 쌍을 이룬다).
- **`.env` 자동 로드**: 사용자가 원래 요청한 "스크립트가 `.env`를 읽어서 DB 접속 정보·백업
  폴더·보존 일수를 가져오게" 방식대로, `backup.sh`/`restore.sh` 둘 다 시작 시 프로젝트 루트의
  `.env`(또는 `ENV_FILE`로 지정한 경로)를 `source`해 `BACKUP_DIR`/`PG_CONTAINER`/`PG_USER`/
  `PG_DB`/`UPLOADS_DIR`/`KEEP_DAYS`/`DATABASE_URL`을 자동으로 채운다. cron처럼 환경변수를
  미리 export해 둔 경우도 여전히 그대로 동작(`.env` 값보다 이미 export된 값이 우선하도록
  `${VAR:-기본값}` 패턴 유지, `.env`는 `set -a`로 로드해 이미 export된 값을 덮어쓰지 않음).
- 두 스크립트 상단에 실제로 실행 가능한 사용 예시(기본 실행/디렉터리 즉석 지정/`ENV_FILE`
  지정/`--live`)와 `.env` 항목별 설명을 주석으로 넣었다 — `.env.example`에도
  `BACKUP_DIR`/`PG_CONTAINER`/`PG_USER`/`PG_DB`/`KEEP_DAYS` 절을 추가.

### 검증

- `bash -n scripts/backup.sh` / `bash -n scripts/restore.sh` 통과.
- `restore.sh`를 실제 gzip 더미 백업 2개(타임스탬프 다름, 하나는 uploads tar 동반)로 실행 —
  최신순 목록·번호 선택·타임스탬프 매칭 uploads 자동 포함·안전 모드 메시지가 의도대로 나오는
  것을 확인. `PG_CONTAINER`/`DATABASE_URL` 둘 다 없는 환경에서 의도한 에러 메시지로
  종료하는 것도 확인(실제 DB 접속이 필요한 마지막 단계는 이 환경엔 postgres 컨테이너가
  없어 end-to-end로는 못 돌렸다 — `docs/OPERATIONS.md`가 요구하는 분기 1회 복원
  리허설로 실제 postgres 대상 검증은 대체).
- `backup.sh`도 동일하게 `.env` 로드 실패 시(파일 없음) 조용히 건너뛰고 기존 폴백 로직대로
  동작하는 것을 확인.

**대안(기각)**: 웹 관리자 화면에 백업/복원 버튼을 넣는 안 — ROADMAP.md/D-022가 이미
"앱 내 구현 비권장, `pg_dump`/`pg_restore` 운영 절차 권장"으로 못 박아 뒀고, 이번 요청도
셸 스크립트 형태라 그 결정과 배치되지 않는다(뒤집은 게 아니라 그 운영 절차를 스크립트로
자동화한 것).

## D-219: 채팅앱을 "친구 먼저"에서 "방 먼저"로 — 로비 모델 전환 (2026-08-05)

Phase 16-2를 마치고 앱을 실제로 써 본 사용자가 "생각하던 결과물이 아닌 것 같다"고 했다.
무엇이 어긋났는지 코드로 짚어보니 **기능이 모자란 게 아니라 순서가 뒤집혀 있었다.**

### 진단 — 부품은 이미 다 있는데 입구가 막고 있었다

D-171/D-191에서 만든 것들이 서버에 그대로 있다: `kind='channel'`(주석에 명시 —
*"direct는 참여자가 고정이고, group은 방장이 초대해야 들어온다. **채널은 스스로 들어온다**"*),
`visibility='public'`, `slug`, 공개 채널 전용 부분 인덱스, 참여 레이트리밋. 앱에도
`chat/channels.tsx`("채널 찾기")가 실제로 있다.

그런데 앱의 정보 구조가 이 부품을 가린다. 탭바 첫 자리가 **친구**고(D-185), 대화 목록은
처음에 비어 있고, `+`를 누르면 나오는 `chat/new.tsx`는 **회원 검색창**이다. 즉 상대의 아이디를
미리 알아야 무엇이든 시작된다:

```
지금:  친구 = 대화의 전제조건   (아이디 검색 → 요청 → 수락 → 대화)
목표:  친구 = 대화의 결과물     (방 목록 → 입장 → 대화 → 이어지기)
```

사용자가 말한 "CMS 부속물 같다"(3번 불만)의 정체가 이것이다. **계정 가입 때문이 아니라,
이미 아는 사람이 있어야만 쓸모가 생기는 앱이라서** 부가 기능처럼 느껴졌다. 레퍼런스로 든 것은
네이트온 토크온 — 아무나 방을 만들고, 목록에서 골라 들어가고, 방장이 정원을 조정하고,
비밀방이 있고, **거기서 만난 사람과 나중에 이어지는** 모델이다.

### 결정 — 신원 앵커는 그대로, 입구만 뒤집는다

전화번호 앵커(텔레그램·왓츠앱)로 가는 안을 검토했고 **기각**했다. 사용자가 명시적으로 원치
않았고(요구는 "로비"였지 "번호"가 아니었다), SMS 발송 비용·개인정보 수집·주소록 매칭
프라이버시가 줄줄이 붙으며, 무엇보다 뼈대(D-026)의 전제인 "게시판 회원 = 채팅 회원"(같은
`users` 테이블)이 깨진다. **로비 모델은 계정 앵커로 충분히 성립한다** — 디스코드가 그 증명이고,
공개 방 목록은 오히려 게시판(목록 → 입장 → 쓰기)과 구조가 같아 뼈대와 궁합이 좋다.

바꾸는 것은 여섯 가지다:

1. **탭 재편 + 아이콘 전용** — `방 찾기 / 내 대화 / 사람 / 설정`, 초기 화면은 방 찾기.
   `chat/channels.tsx`를 탭으로 승격한다. 방 찾기는 `compass-outline`, 내 대화는
   `chatbubbles-outline` — **둘 다 말풍선이면 구분이 안 된다.**
2. **정원** — `max_members` 컬럼. 지금은 그룹이 100명 고정(`MAX_PARTICIPANTS`)이고 채널은
   상한을 아예 안 건다. 방장이 "20명짜리 방"을 만들 수 있어야 한다.
3. **비밀방** — `password_hash` 컬럼. `visibility`와 **직교한 축**으로 둔다(3-state로 만들지
   않는다): `public`+비번없음=자유방, `public`+비번=비밀방(목록엔 보이되 입장 시 확인),
   `private`=초대 링크 전용. 기존 데이터 마이그레이션이 필요 없고 두 축이 섞이지 않는다.
4. **참여자 → 이어지기** — `chat/[id]/info.tsx`에 친구 관련 코드가 **0줄**이다. 방에서 만난
   사람에게 그 자리에서 요청을 걸 수 있어야 이 모델이 닫힌다. 이게 2번 불만의 핵심이었다.
5. **방 만들기 폼** — 지금 `chat/new.tsx`는 *사람을 고르는* 화면이다. "방 이름 + 정원 +
   공개/비밀번호"를 받는 폼이 따로 필요하다.
6. **관계 명칭을 만들지 않는다** — 아래 참조.

### 관계에 이름을 붙이지 않기로 한 것

"친구"가 무겁다는 지적에서 출발해 대안(연락처·버디·메이트·말동무)을 검토하다,
**이름이 관계 모델을 규정해버린다**는 것을 확인했다. "연락처"류는 일방향(승인 없이 담기)이라
지금 구현된 요청→수락 구조와 어긋나 *"민수님이 연락처 추가를 요청했어요"* 같은 문구가 나온다.

결론은 **탭바를 아이콘 전용으로 바꾸고(`tabBarShowLabel: false`), 화면 문구에서 명사를
동사로 우회**하는 것이다 — 카카오톡·인스타·디스코드가 이미 그렇게 한다.

```
빈 화면:  "아직 이어진 사람이 없어요 / 방에서 만난 사람을 추가해보세요"
버튼:     [+ 추가]
알림:     "민수님이 추가를 요청했어요"  → [수락] [거절]
설정:     "차단 목록"
```

관계를 명명하지 않으면 사용자가 알아서 해석한다 — 가볍게 쓰는 사람은 가볍게, 친해진
사람은 친구로. **뼈대 관점에서 이게 결정적이다**: 파생 사이트마다 "우리는 이걸 뭐라 부를까"를
정할 필요가 없어지고, i18n 카탈로그 3개국어(D-093)에서 그 어휘가 통째로 빠진다.
단 **접근성 라벨은 남긴다** — 스크린리더가 읽어야 하고 스토어 심사도 본다. 화면에 안 보이는
값이라 톤 고민 없이 기능적으로(`방 찾기 / 대화 / 사람 / 설정`) 두면 되고, i18n 키도
`nav.people` 같은 중립어로 간다.

### 번복·일반화되는 기존 결정

- **D-185 번복**: "탭을 `친구/대화/설정`으로 재편"을 `방 찾기/내 대화/사람/설정`으로 바꾼다.
  친구 기능 자체(요청·수락·차단·재요청 쿨다운)는 잘 만들어져 있어 **그대로 둔다** — 문제는
  존재가 아니라 **위치**였다. 입구에서 빼면 제자리(결과물)로 간다.
- **D-169 일반화**: 100명 고정 상한(`MAX_PARTICIPANTS`)을 방별 `max_members`로 옮긴다.
  상수는 **상한의 상한**으로 남는다(방장이 무제한을 부를 수 있으면 안 된다).
- `can_admit_participant(kind, current, adding)`이 정원 인자를 받도록 확장 — 도메인 순수 함수라
  테스트를 먼저 쓴다(D-035/D-036/D-103). 마지막 한 자리에 둘이 동시에 들어오는 경합은
  `chat_invites.used_count`가 이미 쓰는 방식(D-152: 판정과 증가를 한 UPDATE로)을 따른다.

### WebRTC 화상채팅 — 하되, 나중에

사용자가 부가 기능으로 원했다. 정직한 평가:

- **1:1은 할 만하다** — 시그널링은 이미 있는 WebSocket에 얹고, STUN은 공짜, TURN(coturn)만 띄우면 된다.
- **다자 화상은 차원이 다르다** — P2P 메시는 N명일 때 각자 N-1개를 업로드해 4~5명이 한계다.
  방 단위로 하려면 **SFU**(LiveKit/mediasoup)가 필요하고, 이건 기능이 아니라 *앱 서버 옆에
  미디어 서버를 따로 운영하는 일*이다. 대역폭·CPU 비용도 별도로 든다.
- **Expo Go에서 안 돌아간다** — `react-native-webrtc`는 네이티브 모듈이라 dev client 빌드가
  필수다. 지금까지의 테스트 워크플로가 깨진다(D-209에서 겪은 것과 같은 종류의 벽).
- 뼈대 관점에서 미디어 서버 의존은 **feature로 격리**해야 한다(D-163 방식) — 안 그러면 게시판만
  쓰는 파생 사이트가 인프라를 떠안는다.

그래서 **로비 모델을 먼저 세우고 화상은 그 다음, 그것도 1:1부터**로 순서를 고정한다.
같이 하면 둘 다 어중간해진다. 상세는 [ROADMAP.md](ROADMAP.md) Phase 16-3 E.

**대안(기각) — 친구 기능 삭제**: 입구에서 빼는 김에 없애는 안. 요청/수락/차단/쿨다운까지
이미 잘 만들어져 있고(D-185/D-186), 로비에서 만난 사람과 1:1로 이어지는 경로가 없으면
"만나서 친해진다"는 모델 자체가 닫히지 않는다. 위치만 옮긴다.

## D-220: Phase 16-3 B1 구현 — 탭 재편 + `channels.tsx` 승격 (2026-08-05)

D-219 결정의 첫 단계(서버 변경 0). [ROADMAP.md Phase 16-3 B1](ROADMAP.md#p163-b1) 항목을 구현했다.

### 파일명이 진짜 결정권자였다

당초 `chat/channels.tsx`를 `(tabs)/rooms.tsx`로 옮기고 `Tabs`에 `initialRouteName="rooms"`를
주면 첫 진입 화면이 바뀔 거라 예상했다 — **틀렸다.** 실제 브라우저(Chrome, mock 모드)로
로그인해 확인하니 여전히 "대화"(옛 `index.tsx`)가 떴다. expo-router는 그룹 경로
(`/(tabs)`)를 파일명이 `index`인 화면으로 **URL 단계에서** 매핑한다 — 이건 `Tabs` 내비게이터의
`initialRouteName`(React Navigation 런타임 옵션)보다 앞선 결정이라 옵션이 무시된 것처럼
보였다. 그래서 **파일명을 서로 바꿨다**: `rooms.tsx` → `index.tsx`(첫 진입 = 방 찾기),
기존 `index.tsx`(대화 목록) → `chats.tsx`. `initialRouteName`은 필요 없어져 뺐다.

### 부수 효과 하나 — 방 나가기 목적지

`chat/[id]/info.tsx`의 "나가기"가 `router.replace('/(tabs)')`였는데, 이제 그 경로가 방 찾기로
가버린다. 방을 나간 직후엔 **남은 내 대화 목록**으로 돌아가는 게 맞아 `/chats`로 명시했다.
로그인 직후 목적지(`destinationAfterLogin`)와 초대 링크 오류 화면의 "뒤로"는 그대로
`/(tabs)`(=방 찾기)로 둔다 — 로그인 직후엔 오히려 방 찾기가 목표 화면이었으므로 이게 맞다.

### 그 외 변경

- `screenOptions.tabBarShowLabel: false` + 각 `Tabs.Screen`에 `tabBarAccessibilityLabel` —
  화면엔 라벨이 없지만 스크린리더는 여전히 읽는다.
- 아이콘: 방 찾기 `compass-outline` / 내 대화 `chatbubbles-outline`(뱃지 유지) / 사람
  `people-outline`(뱃지 유지) / 설정 `settings-outline`. 방 찾기·내 대화가 둘 다 말풍선이면
  탭바에서 구분이 안 돼 나침반으로 갈랐다(D-219에서 이미 결정한 내용의 실행).
  방 목록 항목의 "채널" 표기·검색 placeholder 등 화면 **안의** 문구는 그대로 뒀다 — 정원·
  비밀방(Phase 16-3 A)이 들어오면서 자연히 "방"으로 정리될 것이라 지금 손대는 건 이르다.
- `chat/new.tsx`의 "채널 찾기" 행 제거 — 같은 화면으로 가는 길이 입구(첫 탭)와 여기 둘이면
  헷갈린다(§13-1에서 지적한 "묻혀 있던" 경로가 이번에 사라진 것).
- 루트 `Stack`에서 `chat/channels` 등록 제거(탭으로 승격했으니 스택 화면일 필요가 없다).
- i18n: `nav.friends`→`nav.people`("사람"), `nav.rooms`("방 찾기") 신설, 안 쓰게 된
  `channels.title` 3언어 제거(D-093 — 죽은 키를 남기지 않는다).
  **"친구" 명사 자체를 화면에서 빼는 작업(§13-6, Phase 16-3 D)은 이번 범위 밖**이다 —
  탭 헤더 타이틀만 중립화했고, `사람` 탭 안의 "친구 검색"·"요청함" 등 본문 문구는 아직 그대로다.

### 검증

- `npm run typecheck`·`npm test`(60건) 통과.
- Chrome(claude-in-chrome, `EXPO_PUBLIC_MOCK=true`로 임시 기동 — `.env`는 안 건드림)으로 로그인 →
  방 찾기가 첫 화면으로 뜨는 것, 탭 4개가 라벨 없이 아이콘·뱃지만 보이는 것, 각 탭 헤더
  타이틀(방 찾기/대화/사람/설정)이 올바른 것을 스크린샷으로 확인. 콘솔 에러 0건.
  확인 후 서버 프로세스 종료 + 탭 정리.

## D-221: Phase 16-3 A 구현 — 방의 정원 · 비밀번호 (2026-08-05)

D-219 로비 모델의 두 번째 단계(서버). [ROADMAP.md Phase 16-3 A](ROADMAP.md#p163-a)를
TDD로(D-035/D-036/D-103) 구현했다 — 도메인 규칙과 테스트를 먼저 쓰고 응용·인프라·핸들러
순으로 얹었다.

### 스키마 — 컬럼 둘, `chat_conversations` 전체에 (`0043_chat_room_capacity.sql`)

`max_members INT`(NULL=무제한)·`password_hash TEXT`(NULL=자유 입장). 실제로 값을 갖는 건
`kind='channel'` 뿐이지만(direct·group은 각자 고정 규칙), kind별 테이블을 새로 만들 이유가
없어 대화 전체에 뒀다 — §13-3 스펙과 동일.

### 도메인 — `effective_capacity` 하나로 세 종류를 통일했다

예전엔 `can_admit_participant(kind, current, adding)`가 `Kind::Channel => true`(무제한)로
분기했다. 이번에 **분기를 없앴다**:

```rust
pub fn effective_capacity(custom_cap: Option<i64>) -> usize {
    match custom_cap {
        Some(c) if c > 0 => (c as usize).min(MAX_PARTICIPANTS),
        _ => MAX_PARTICIPANTS,
    }
}
pub fn can_admit_participant(current: usize, adding: usize, custom_cap: Option<i64>) -> bool {
    current + adding < effective_capacity(custom_cap)
}
```

direct·group은 항상 `custom_cap=None`을 넘겨 예전과 동일하게 동작한다(회귀 없음, 테스트로
고정). 채널은 `custom_cap`을 안 정하면 **이제 100명이 상한**이다 — 예전엔 무제한이었다.
이 변경 자체가 D-219의 목적("방장이 정원을 정한다")이라 의도된 것이지만, **기존에 100명을
넘긴 채널이 있었다면 이 배포 이후 초대·참여가 막힌다**는 뜻이라 여기 명시해 둔다(이 저장소는
실사용자가 없어 해당 사례가 없다 — 파생 사이트가 실서버에 적용할 때 확인할 항목).

`normalize_capacity(requested: Option<i64>) -> Result<Option<i64>, ChatError>`가 방장의
요청값을 검증한다 — `None`은 항상 통과, `Some(1)`은 `CapacityTooLow`(혼자만 들어가는 "방"은
모순), `Some(101)`은 `CapacityTooHigh`. **커스텀 정원은 절대 전역 기본(100)을 넘어설 수
없다** — "상한의 상한"이 정확히 이 뜻이다(테스트 작성 중 `Some(101)`을 넘겨 "상한을 넘겼으니
통과해야 한다"고 잘못 기대한 테스트를 하나 썼다가 즉시 실패로 잡아냈다 — 상한의 상한이라는
개념을 글로만 알고 코드로는 반대로 짜기 쉬웠다는 뜻이라 여기 남겨 둔다).

`normalize_room_password(raw: &str) -> Result<String, ChatError>`는 형식만 본다(4~64자) —
해시는 안 한다(async라 인프라 몫, `pwhash::hash`/`pwhash::verify` 재사용 — 계정 비밀번호와
같은 bcrypt 경로).

### 응용 — 정원·비밀번호는 채널에서만 뜻이 있다, 그룹·1:1은 조용히 무시

`read_only`가 이미 쓰던 규칙(`req.read_only && kind == Kind::Channel`)을 그대로 따랐다 —
그룹 생성 요청에 `max_members`/`password`를 실수로 보내도 에러가 아니라 무시로 답한다.
`ChatService::update()`는 `SettingsPatch`와 같은 `Option<Option<_>>` 규약을 하나 더
받는다(`max_members`/`password`) — 바깥 `None`은 "안 보냄", 안쪽 `None`은 "해제"(무제한/
자유 입장). 권한은 기존 `can_rename`(방장만, 1:1은 애초에 거부)을 그대로 재사용했다 —
"이름 바꾸기"와 "정원 바꾸기"가 같은 권한 등급이라는 판단.

`InviteService::join()`(디렉터리 참여)은 순서가 있다: **차단 → 비밀번호 → 정원**. 비밀번호를
정원보다 먼저 본 이유는 사용자 관점에서다 — "정원이 찼습니다"보다 "여긴 잠겨 있습니다"가
먼저 알아야 할 사실이다(비번을 몰라서 못 들어가는 사람에게 정원 얘기부터 하면 헷갈린다).

### 동시 입장 경합 — 카운터 컬럼 대신 행 잠금

`chat_invites.used_count`(D-152)는 "판정과 증가를 한 UPDATE로" 묶어 원자성을 얻는다. 참여자
정원은 그 패턴을 그대로 못 쓴다 — 세는 대상(`chat_participants`)이 정원을 든 테이블
(`chat_conversations`)과 다른 테이블이라 카운터 컬럼을 새로 만들어 참여·나가기마다 동기화해야
하는데, 이는 `chat_participants`가 이미 갖고 있는 정보를 중복시켜 드리프트 버그의 씨앗이
된다. 대신 **대화 행을 `FOR UPDATE`로 잠가 직렬화**했다:

```sql
BEGIN;
SELECT id FROM chat_conversations WHERE id = $1 FOR UPDATE;  -- 동시 요청을 여기서 줄세운다
SELECT count(*) FROM chat_participants WHERE conversation_id = $1;  -- 잠금 이후라 정확하다
INSERT INTO chat_participants(...) VALUES(...) ON CONFLICT DO NOTHING;  -- 정원 안이면
COMMIT;
```

`repo.join()`(디렉터리 참여)에 적용했다. `chat_invite_repository::consume_and_join`(초대
링크 수락)에는 **적용하지 않았다** — 아래 스코프 결정 참고.

### 스코프 결정 — 초대 링크 경로는 이번에 정원을 안 본다

**대안(기각 아님, 유예)**: `consume_and_join`(초대 링크 수락)에도 같은 정원 검사를 넣는 안.
당장 넣지 않은 이유:

1. `max_members`는 이번에 **새로 생긴 컬럼**이라, 이 배포 전에는 모든 대화가 `NULL`(무제한
   상당)이었다 — 오늘 이 순간까지는 이 갭이 아무 실효가 없다.
2. 초대 링크는 원래 **그룹**(§11-5 표: "종류 | 그룹·채널")의 주 진입로다. 정원을 쓰는
   채널의 주 진입로는 디렉터리(`/chat/channels` → 참여)지 링크가 아니다 — B2(방 만들기 폼)가
   나오기 전엔 정원을 가진 채널 자체가 실질적으로 존재하지 않는다.
3. `consume_and_join`은 이미 `tx` 안에서 다단계 문장을 쓰므로 기술적으로 어렵지 않다 —
   **막혀서** 미룬 게 아니라 지금 리스크가 0인 일에 트랜잭션을 하나 더 복잡하게 만들 이유가
   없어서 미뤘다. 채널에 정원을 걸고 초대 링크로도 공유하는 조합이 실제로 쓰이기 시작하면
   (B2 이후) `join()`과 같은 `FOR UPDATE` 패턴을 `consume_and_join`에도 넣는다.

### 핸들러 — 기존 몸통 없는 POST를 깨지 않았다

`POST /chat/conversations/{id}/join`은 원래 몸통이 없었다(비밀방이 생기기 전엔 보낼 게
없었다). `Json<JoinBody>`로 바로 바꿨더니 **통합 테스트 4개가 415로 깨졌다** —
`Content-Type: application/json` 없이 부르던 기존 호출을 axum의 `Json` 추출기가 거부한다.
`axum::body::Bytes`로 원시 바이트를 받아, 비어 있으면(기존 호출) `JoinBody::default()`로,
있으면 JSON으로 파싱하는 방식으로 바꿔 하위 호환을 지켰다. **테스트가 실제로 이 회귀를
잡아냈다** — 앱(`apps/chat`) 쪽 `inviteClient.ts::join()`은 아직 몸통 없이 부르고 있어(B2
전까지는 비밀방 UI가 없다), 여기서 깨졌으면 배포 후에야 발견했을 사안이다.

`PATCH /chat/conversations/{id}`의 `max_members`/`password`도 `settings` 엔드포인트와 같은
`double_option` 역직렬화(§ D-171 계열 규약)를 쓴다 — 기존 `String` 전용이던 헬퍼를 제네릭
(`T: Deserialize`)으로 넓혀 `i64`에도 재사용했다.

### 응답에서 해시는 절대 나가지 않는다

`Conversation`/`ChannelCard`엔 `password_hash: Option<String>`을 아예 안 둔다 — `locked: bool`
(해시 존재 여부)만 응용 층에서 계산해 넘긴다. 리포지토리의 `From<ConversationRow>`가 유일한
변환 지점이라 "해시를 JSON에 실었다"는 실수가 나려면 그 한 곳을 고쳐야 한다(D-165 "전용
DTO" 원칙의 실행).

### 검증

- 도메인 12개 신규/수정 테스트(`effective_capacity`·`normalize_capacity`·
  `normalize_room_password`·경계값 회귀 포함) + 기존 스위트 전체 — `cargo test -p ondol-core
  --features chat --lib` 637건 통과(0 실패).
- `application::chat_invites` 단위 테스트에 정원/비밀번호 조합 6건 추가(Fake 리포지토리,
  실제 `pwhash::hash`/`verify` 사용).
- 통합 테스트(`tests/chat_invites.rs`, 실 PostgreSQL) 6건 신규: 그룹은 정원/비번을
  무시한다·정원 범위 검증(1→400, 101→400)·비밀번호 길이 검증·잠긴 방 전체 흐름(목록
  locked→비번 없이 400→오답 403→정답 201)·정원 꽉 찬 방 거부·방장만 수정 가능. 기존
  19건 포함 25건 전부 통과. `chat_messages`·`chat_settings`·`chat_retention`·`chat_push`·
  `chat_invite_web`·`moderation_chat`·`uploads`·`api` 전 스위트 회귀 없음.
- `cargo clippy -p ondol-core --features chat --all-targets -D warnings` 클린(신규 튜플
  반환 타입 2곳에 `#[allow(clippy::type_complexity)]`).
- `/developer/docs`(OpenAPI JSON, D-207로 관리자 전용) 창조/수정/참여 세 엔드포인트에
  새 필드·에러 코드 반영. 겸사겸사 create 엔드포인트 문서에 빠져 있던 `channel` kind와
  `visibility`/`slug`/`read_only`도 채웠다(이번 변경과 무관한 기존 문서 결손이었지만, 같은
  블록을 고치는 김에 정직하게 채우지 않으면 새로 추가한 필드만 붕 떠 보인다).

**대안(기각) — `chat_conversations`에 `participant_count` 캐시 컬럼 추가**: 정원 판정마다
`COUNT(*)` 서브쿼리 대신 캐시된 카운터를 쓰는 안. 위 "카운터 컬럼" 문단과 같은 이유로
기각 — 참여·나가기·방장 승계(여러 경로)마다 캐시를 갱신해야 하는데 하나라도 빠뜨리면
드리프트가 조용히 쌓인다. `FOR UPDATE` 행 잠금은 매 참여마다 대화 행 하나를 잠그는 비용이
있지만(참여는 메시지 전송보다 훨씬 드문 이벤트라 무시할 만하다), 실수로 어긋날 데이터가
없다.

## D-222: Phase 16-3 B2 구현 — 방 만들기 폼 + 비밀방 입장 시트 (2026-08-05)

D-221(서버)에 이어 앱 쪽. [ROADMAP.md Phase 16-3 B2](ROADMAP.md#p163-b2)를 구현했다.

### 항상 공개 채널로 만든다 — 화면이 안 받는 값이 둘

방 만들기 폼(`app/chat/room-new.tsx`)은 §13-3 스펙대로 **이름 + 정원(선택) + 비밀번호(선택)**
뿐이다. 서버 `POST /chat/conversations`가 요구하는 `visibility`/`slug`는 화면이 받지
않고 호출부가 채운다:

- `visibility`는 항상 `'public'` — 로비 모델의 "방"은 찾아지는 것이 핵심이라(D-219) 비공개로
  만들 이유가 없다. 아는 사람끼리 대화는 "새 대화"(그룹)의 몫으로 남는다.
- `slug`는 `generateRoomSlug()`(영숫자 10자, `room-` 접두사)가 클라이언트에서 임의로
  만든다 — 사람이 아니라 URL이 읽을 값이라 한글 제목을 트랜스리터레이션할 필요가 없다.
  실서버·목업 양쪽에 같은 함수를 둬 형식(서버 `normalize_slug` 규칙: 소문자·숫자·하이픈,
  3~30자)이 갈리지 않게 했다.

### 클라이언트 미러가 서버보다 먼저 낡아 있었다

`src/data/rules.ts::canAdmitParticipant`가 D-221 이전 서버 규칙("채널은 상한 없음")을 그대로
미러링하고 있었다 — 실제로 쓰이는 곳은 없었지만(어디서도 호출되지 않는 죽은 미러), 서버가
바뀐 뒤에도 앱 쪽 계약 문서 역할을 하는 이 파일은 그대로였다. `effectiveCapacity`를 새로
추가하고 `canAdmitParticipant(kind, current, customCap?)`로 시그니처를 서버와 맞췄다 —
드리프트가 눈에 띄지 않게 오래 남을 뻔한 사례라 §11-0("M8은 이 파일을 먼저 읽고 구현한다")의
계약 미러링 규약이 실제로 지켜야 할 이유를 보여준다.

### 오류 코드 매핑 — 기존 관행을 그대로 따랐다

이 앱엔 서버 오류를 `.code`로 분기하는 화면이 로그인(`AuthError`) 하나뿐이었다. 채팅 쪽
목업은 전부 `throw new Error('코드_문자열')`(메시지 자체가 코드)이고, 실서버는
`ApiClientError.code`(별도 필드, `.message`는 사람이 읽는 영문)다 — 이 둘을 하나로 묶는
`ChatError` 류의 새 타입을 만들지 않고, 화면 쪽에 짧은 `errorCode(e)` 헬퍼
(`e instanceof ApiClientError ? e.code : (e as Error).message`)를 둬 기존 두 관행을
그대로 이었다. 방 만들기·비밀번호 입장 두 화면이 각자 이 헬퍼를 갖는다(공유 유틸로
빼기엔 아직 두 곳뿐이라 이르다고 판단).

### 발견한 것 — `Sheet`의 웹 하이드레이션 버그 (D-186 잔여)

비밀번호 입장 시트를 처음 구현하고 Chrome으로 확인하는 중, 콘솔에 "In HTML, `<button>`
cannot be a descendant of `<button>`. This will cause a hydration error."가 떴다.
`Sheet`(D-186, `ConfirmSheet`가 얹혀 있는 그 컴포넌트)의 배경 `Pressable`이
`accessibilityRole="button"`을 갖고 있었다 — 웹에서 실제 `<button>` 태그로 렌더되는데,
그 안에 `Button`/`SheetItem`(둘 다 `Pressable`, 마찬가지로 `<button>`)을 넣으면 **버튼
안에 버튼**이라는 무효 HTML이 된다. `ConfirmSheet`는 지금까지 `SheetItem`만 안에 뒀어도
같은 문제를 안고 있었을 것이나, 실행 중 크래시가 아니라 콘솔 경고라 아무도 못 봤을
가능성이 높다 — 이번 화면이 처음으로 `Sheet` 안에 `Button`을 넣은 사례라 마주쳤다.

고침: 배경 `Pressable`에서 `accessibilityRole="button"`/`accessibilityLabel`을 뺐다
(`onPress={onClose}`는 그대로 — 탭하면 닫히는 동작엔 영향 없다). 배경(스크림)은 원래
스크린리더가 포커스로 찾아가는 대상이 아니라 시각적 닫기 영역이라, 역할을 안 주는 쪽이
오히려 맞는 시맨틱이었다.

**디버깅 메모**: 고친 뒤 Chrome 콘솔에서 옛 경고가 계속 보여 처음엔 "안 고쳐졌다"고
오판했다 — Metro fast refresh가 이미 열려 있던 페이지 세션에 반영이 안 됐던 것이었다.
서버를 완전히 내렸다 새로 띄우고(`-c` 캐시 초기화) 새 탭에서 열자 경고가 사라졌다.
D-217에서도 같은 종류의 "고쳤는데 그대로 보임" 함정을 겪었다 — **fast refresh를 믿지
말고 콘솔 확인 전엔 서버를 완전히 재기동**하는 걸 이 프로젝트의 웹 디버깅 루틴으로 굳힌다.

### 검증

- `npm run typecheck`·`npm test`(66건, 신규 8건: `canAdmitParticipant` 커스텀 정원
  2건 + 재작성, `effectiveCapacity` 3건, `generateRoomSlug` 형식·유일성 2건) 통과.
- Chrome(mock 모드, 서버 완전 재기동 후)으로 전체 흐름 확인: 방 목록에 정원("2/3명")·
  자물쇠 아이콘 표시 → 잠긴 방 참여 시도 → 비밀번호 시트 → 오답(403 매핑 오류 문구) →
  정답 → 입장 및 이동. "+"로 방 만들기 → 빈 이름이면 제출 버튼 비활성 → 정원 1 제출 시
  `capacity_too_low` 오류 문구 → 정상 값으로 생성 → 새 방으로 이동 → 목록에 "1/5명"·
  "열기"로 반영. 콘솔 에러 0건.
- 시연용 목업 시드 1건 추가(`작은 독서모임`, id 22, 정원 3·비밀번호 `letmein`) — 향후
  개발자가 서버 없이도 잠긴 방 UI를 바로 볼 수 있게 영구 시드로 남겼다(일회성 테스트
  데이터가 아니라 §11-0 목업 목적에 맞는 상시 시연 데이터).

## D-223: Phase 16-3 C 구현 — 참여자 목록에서 바로 이어가기 (2026-08-05)

[ROADMAP.md Phase 16-3 C](ROADMAP.md#p163-c). D-219가 "방에서 만난 사람과 나중에
이어간다"고 그린 모델의 마지막 연결 고리 — `chat/[id]/info.tsx`의 참여자 목록에 친구
관련 코드가 **0줄**이었던 것(D-219 진단)을 마감했다.

### 상태를 미리 안 묻는다 — `friends/add.tsx`가 이미 쓰던 패턴을 그대로 이었다

처음엔 "이미 친구/요청 보냄/상대가 요청함/차단됨" 네 상태를 미리 조회해 참여자별로 버튼
모양을 바꾸는 안을 생각했다. 그런데 `app/friends/add.tsx`(§11-2)를 보니 **이미 답이 있었다**
— 그 화면은 상태를 미리 안 묻는다. 버튼은 항상 "요청"이고, `useRequestFriend()` 뮤테이션이
서버가 판정한 `FriendRequestOutcome`(requested/accepted/already_friends/self/blocked/
limit_reached/rejected_recently)을 돌려주면 그걸 그대로 안내 문구로 보여준다 — **눌러
보면 서버가 알려준다.**

네 상태를 미리 알려면 대화당 참여자 수만큼 친구 목록·요청함(수신·발신)·차단 목록까지
최대 4종의 추가 조회가 필요했다. 기존 패턴을 그대로 쓰면 그게 전부 필요 없다 — 참여자
행마다 아이콘 버튼 하나(`person-add-outline`)만 두고, 눌렀을 때의 결과를 `friends/add.tsx`와
**같은 `RESULT_KEYS` 매핑**(값은 복제, 타입은 공유)으로 안내한다. 새 화면 하나 늘었다고
새 패턴을 만들지 않았다 — 일관성이 사용자에게도(어디서 시도하든 같은 문구), 코드에도
(같은 규칙 재사용) 이득이다.

### 권한 축이 다르다 — "내보내기"는 방장만, "이어가기"는 누구나

같은 참여자 행에 있는 두 버튼의 표시 조건이 다르다:
- "내보내기"(`canManage && item.user_id !== me`) — 대화 관리 권한의 일이다.
- "추가"(`item.user_id !== me`, 관리 권한 무관) — **나와 그 사람 사이의 일**이라 방장
  여부와 무관하게 누구나 누를 수 있다. 멤버가 다른 멤버에게 거는 것도, 방장에게 거는
  것도 전부 가능해야 한다.

### 라벨을 "친구 추가"로 안 썼다

`info.add_person` 키의 값은 "추가"(en: "Add", ja: "追加")다 — "친구"라는 명사를 새로
쓰지 않았다. D-219/D-220이 이미 정한 방향(관계에 이름을 붙이지 않는다, Phase 16-3 D에서
전면 정리 예정)을 이번에 **새로 만드는 문구부터** 지켰다 — 나중에 D 항목에서 고칠 것을
먼저 만들 이유가 없었다.

### 검증

- 새 도메인 규칙 없음(기존 `friendRequestOutcome`·`useRequestFriend` 재사용) — 신규
  vitest 불필요, 기존 66건 그대로 통과. `npm run typecheck` 클린.
- Chrome(mock 모드)으로 확인: 그룹 대화 정보 화면의 참여자 각각에 추가 버튼 노출(본인
  제외) → 이미 친구인 참여자는 "이미 친구입니다." → 상호 요청이 겹치는 참여자는
  "OO 님과 친구가 되었습니다."(accepted) 안내가 뜨는 것을 확인. 콘솔 에러 0건.

## D-224: Phase 16-3 D 구현 — 관계 명칭 폐기 (2026-08-05)

[ROADMAP.md Phase 16-3 D](ROADMAP.md#p163-d). D-219에서 정한 방향("친구"라는 명사를
새로 안 쓴다)을 D-220(탭 헤더)·D-223(참여자 추가 버튼)에서 새로 만드는 자리부터 지켜
왔는데, **기존 화면 3개(`friends.tsx`·`friends/add.tsx`·`friends/requests.tsx`)는 아직
그대로였다.** 이번에 그 나머지를 정리했다.

### 무엇을 바꿨고 무엇을 안 바꿨나

**바꿨다 — 사용자에게 보이는 문구와 그 문구를 가리키는 i18n 키:**
- `friends.*`/`add_friend.*` 두 네임스페이스를 `people.*` 하나로 합쳤다(§13-6 계획:
  "add_friend.* → people.*"). ko/en/ja 3개 언어 전부, 값도 새로 썼다 — 기계적 문자열
  치환이 아니라 "친구"가 들어간 자리마다 뜻이 통하는 중립 표현을 다시 골랐다:
  - 빈 화면: "아직 친구가 없습니다" → **"아직 이어진 사람이 없어요"**
    (§13-6에 적어 둔 예문을 실제로 썼다)
  - 안내 본문: 검색-추가 흐름이 여전히 있어(헤더의 "+" 버튼) "방에서 만난 사람을
    추가해보세요"만 쓰면 반쪽 안내가 된다 — **"방에서 만나거나 아이디로 찾아
    추가해보세요"**로 두 경로를 다 담았다
  - 버튼: "친구 추가" → **"추가"**(D-223에서 참여자 목록에 먼저 쓴 것과 같은 라벨)
  - 결과 안내: "OO 님과 친구가 되었습니다" → **"OO 님과 이어졌습니다"**,
    "이미 친구입니다" → **"이미 이어진 사이입니다"**
  - 끊기: "친구 끊기" → **"연결 끊기"**
  - 일본어는 "友だち"(친구) 대신 **"つながり"**(연결)를 축으로 다시 짰다 — 직역이
    아니라 "이어지다" 축과 같은 개념으로 고른 단어다.
  - `nav.back_to_friends`("친구 목록")는 **삭제**하고 기존 `nav.people`("사람")을
    재사용했다 — room-new.tsx가 이미 `nav.rooms`를 헤더백타이틀로 재사용하던
    것과 같은 패턴(§16-3-B2).
  - 부수 발견: `moderation.block_confirm`(차단 확인 문구)에도 "친구 관계도
    해제됩니다"가 남아 있었다 — grep 으로 훑다가 잡아냈다. "이어진 관계도
    해제됩니다"로 고쳤다.
  - 죽은 키 2개(`friends.title`, `friends.chat`) 발견해 이관 없이 삭제 —
    코드 어디서도 참조하지 않았다(D-093 i18n 규약이 늘 지켜지는 건 아니라는 방증).

**안 바꿨다 — 코드 식별자·주석·서버 도메인 모델:**
- `useFriends`/`useRequestFriend`/`friendClient`/`Friend`/`FriendStatus`/
  `FriendRequestOutcome`, 서버의 `domain::chat::friend_request_outcome` 등은
  그대로 뒀다. D-219가 겨눈 것은 **화면 문구**였지("화면 안 문구는 명사 대신 동사로
  우회") 내부 도메인 모델이 아니다 — 이 기능은 여전히 기술적으로 "친구 관계" 시스템이고,
  그 사실을 코드가 정확히 부르는 것은 문제가 아니다. 모든 식별자·주석·라우트 경로
  (`app/friends/*`)까지 갈아엎으면 diff가 훨씬 커지고 서버·앱 계약 표기(`@server` 태그,
  §11-0)까지 어긋난다 — 사용자가 절대 안 보는 곳까지 바꾸는 건 이번 결정의 범위가 아니다.

### 검증

- `npm run typecheck` 클린 — 리터럴 유니언 타입(`MessageKey`)이라 옛 키를 하나라도
  빠뜨렸으면 그 자리에서 컴파일이 깨진다(실제로 키 이름을 바꾸자마자 5개 파일에서
  옛 키를 쓰던 자리 전부가 컴파일 에러로 드러났고, 하나씩 새 키로 옮긴 뒤 클린해졌다).
- `grep -rn "친구"`로 `app/`·`src/`(주석 제외 목적의 화이트리스트 없이) 전수 재검사 —
  i18n 값에 남은 건 `already_friends`라는 **키 이름**(도메인 enum 값, 위 "안 바꿨다"
  참고) 하나뿐, 표시 문자열에는 0건.
- `npm test`(66건, 새 도메인 규칙 없어 신규 테스트 없음) 통과.
- Chrome(mock 모드)으로 "사람" 탭 전체 동선 확인: 검색 placeholder "검색"(친구 아님),
  "+" → "추가" 화면(친구 아님), "요청함" → 받은/보낸 요청·수락/거절(원래도 중립적이었다,
  변경 없음). 콘솔 에러 0건.

**대안(기각) — 관계 기능을 전면 삭제**: D-219에서 이미 검토·기각한 안이다(친구 요청/
수락/차단/재요청 쿨다운 로직 자체는 잘 만들어져 있고, 로비에서 만난 사람과 이어지는
경로가 없으면 모델이 안 닫힌다). 이번 D는 "지운다"가 아니라 "부른다"만 바꾸는
작업이었다는 걸 재확인.

## D-225: Phase 16-3 F — 방 찾기 정렬 · 연결 요청 실시간화 (2026-08-06)

앱을 써 보고 나온 요청 넷을 구현했다 — 서버 계약이 걸린 둘(정렬·실시간 연결 요청)과
앱 전용인 둘(당겨서 새로고침, 정원 기본값 항상 표시).

### 방 찾기 정렬 — 기본을 인기순으로

`GET /chat/channels`가 항상 `created_at DESC`(최신순)로만 답하던 것을, `sort=popular`
(기본)/`recent` 둘로 갈랐다. **모르는 값은 400이 아니라 인기순으로 본다**
(`ChannelSort::parse`, `FriendFilter::parse`·D-171과 같은 관용).

```rust
pub enum ChannelSort { Popular, Recent }
impl ChannelSort {
    pub fn parse(raw: &str) -> Self {
        match raw { "recent" => Self::Recent, _ => Self::Popular }
    }
}
```

인기순은 `participant_count DESC`(동률은 최신순으로 타이브레이크). SQL 은 서브쿼리를
반복하지 않는다 — `participant_count`를 SELECT 목록의 별칭으로 두고 `ORDER BY`에서
그 별칭을 그대로 참조했다(PostgreSQL 은 SELECT 목록을 먼저 평가한 뒤 정렬하므로
가능하다). `ChannelCard`에 `created_at`을 추가해 최신순 정렬 근거와 앱의 "최신순"
표시 자료를 함께 실었다.

**정렬은 서버가 한다 — 앱에서 한 페이지만 다시 정렬하지 않는다.** 목록이
`page`/`per_page`로 나뉘는데, 앱이 받은 페이지 하나만 클라이언트에서 재정렬하면
"인기 20위 방"이 1페이지에 없다는 이유로 통째로 안 보인다 — 페이지 경계와 정렬 기준이
어긋나면 목록이 사용자 눈에 "뒤죽박죽"으로 보인다. 그래서 정렬 파라미터를 쿼리 문자열에
그대로 실어 서버가 전체 정렬 후 자르게 했다.

### 실시간 이벤트 — "대화 앞"이 아니라 "회원 한 명 앞"으로 가는 이벤트가 처음 생겼다

친구(연결) 요청은 **대화의 사건이 아니다** — 지금까지 `ChatEvent`의 모든 변형은
`conversation_id`를 갖고, `ws_loop`는 그 대화의 참여자인지만 확인했다(D-209). 연결
요청은 참여자 명단이 없는 두 사람 사이의 사건이라 이 모델이 안 맞는다.

**선택한 모델**: `ChatEvent`에 `target_user_id()`를 추가해 "이 이벤트는 대화가 아니라
회원 한 명 앞으로 간다"는 것을 표현했다. `conversation_id()`는 `i64` 대신 `Option<i64>`로
바꿔 대화 소속이 없는 이벤트를 정직하게 `None`으로 표현한다. `ws_loop`의 라우팅 순서:

```rust
let allowed = if let Some(target) = event.target_user_id() {
    target == me                      // 회원 대상 — DB 조회 없이 바로 비교
} else if let Some(conv) = event.conversation_id() {
    /* 기존 참여자 캐시·조회 경로 */
} else {
    false
};
```

새 변형 둘: `FriendRequest`(요청 도착 — 받는 쪽에), `FriendAccepted`(수락 — **보냈던
쪽**에, 명시적 수락과 교차 요청 즉시 성립 둘 다 해당). `friends.rs` 핸들러가 쓰기가
끝난 뒤에만 발행한다(메시지 전송과 같은 순서, D-209 — 먼저 보내면 재조회로도 안 메워지는
유령 알림이 뜬다). 알리는 경우를 **상대 쪽 상태가 실제로 바뀐 두 결과**로만 좁혔다
(`Requested`/`Accepted`) — 이미 친구·차단·자기 자신 등은 상대에게 새 소식이 없으므로
발행하지 않는다.

`from_name`이 필요해 `FriendRepository`에 `nickname(id) -> String`을 추가했다(없으면
빈 문자열 — 이름 하나 비었다고 알림 자체를 막을 이유는 아니다).

### 대안(기각) — 친구 요청도 "대화"로 감싸서 기존 라우팅을 재사용

친구 관계마다 숨은 대화를 하나 만들어 `conversation_id`로 흘려보내는 안을 생각했지만
기각했다. 친구 관계는 이미 `chat_friends` 테이블이 있고 애그리게이트가 다르다
(D-171: "대화와 다른 애그리게이트"). 가짜 대화를 만들면 그 대화의 참여자 관리(나가기,
삭제 등 대화가 원래 갖는 부수 규칙)를 친구 관계에 억지로 얹어야 해 모델이 더 복잡해진다.
`target_user_id` 하나를 더하는 쪽이 훨씬 싸고 정직하다.

### 앱 — 정렬 토글 · 당겨서 새로고침 · 정원 표시

`useChannels(q, sort)`로 바뀌었고 쿼리 키도 `['channels', q, sort]`라 정렬을 바꾸면
독립된 캐시를 쓴다(전환마다 다시 물을 필요는 없지만 서로 오염되지도 않는다). 정렬은
**서버가 한다**(위 "서버" 절 참고) — 화면은 토글 상태만 들고 있다가 쿼리 파라미터로
흘려보낸다. 당겨서 새로고침은 `chats.tsx`/`friends.tsx`가 이미 쓰던
`usePullToRefresh` + `RefreshControl` 배선을 그대로 재사용했다(D-189, 새 패턴 아님).
정원 표시는 `max_members == null` 분기를 없애고 항상 `effectiveCapacity()`로 계산한
값을 보여주도록 단순화했다 — `channels.members`(정원 없는 방용 문구)가 죽은 키가 되어
3개 언어에서 함께 지웠다.

### 검증

- 서버: `cargo build -p ondol-core --features chat` 클린. `realtime.rs` 단위 테스트
  — 기존 `conversation_id()` 테스트를 `Option` 반환에 맞춰 갱신,
  `friend_events_target_a_user_not_a_conversation`·
  `friend_request_round_trips_as_tagged_json` 신규 추가.
  `application/chat_invites.rs`에 `an_unknown_channel_sort_falls_back_to_popular_not_to_a_400`
  추가(`FriendFilter::parse`와 같은 관용의 테스트). `cargo clean` 이후 전체 재빌드로
  `cargo test -p ondol-core --features chat` 재확인(기존 채널 디렉터리 통합 테스트는
  전부 고유 slug/제목으로 단일 행만 조회해 정렬 기준 변경의 영향을 받지 않음).
- 앱: `npm run typecheck`·`npm test`(66건, 룰 자체는 안 바뀌어 신규 케이스 없음) 클린.
- Chrome(mock 모드, `expo start --web -c` 재기동 후) 확인: 방 찾기에서 정렬 토글이
  즉시 반영(인기순 ↔ 최신순 하이라이트 전환), 정원 미설정 방("개발 잡담"·"온돌 공지")도
  "n/100명"으로 표시, "사람" 탭 정상 렌더(요청함 배지 2 유지) — 콘솔 에러 0건.
  **당겨서 새로고침과 실시간 소켓 전달은 mock/웹에서 재현 불가**
  (`RefreshControl`은 웹에 사실상 없다 — `pullToRefresh.ts` 자체 문서화 D-189; 소켓은
  `IS_MOCK`일 때 아예 연결하지 않는다, D-209) — 코드 리뷰와 단위 테스트로 대신 확인했고,
  실제 확인은 네이티브 dev client + 실서버 연결이 필요한 항목으로 남겨 둔다.
- `docs/ROADMAP.md` Phase 16-3에 F 항목 추가.

## D-226: 친구 재요청 유예 — 연속 3번 거절부터 (2026-08-06)

D-225 실시간 연결 요청을 실사용(테스트)하다가 나온 문제: 요청을 **한 번** 거절당하면
곧장 `FRIEND_REREQUEST_DAYS`(7일) 유예가 걸렸다. 그런데 거절은 실수로 누를 수 있는
버튼이다 — 한 번의 실수가 일주일짜리 벌칙으로 이어지면 사용자는 자기가 뭘 잘못했는지도
모른 채 갇힌다. **"패턴"(연속 3번 거절)이 보일 때만 진짜로 막는 쪽으로 바꿨다.**

### 도메인 — `reject_streak` 하나로 표현

`FriendRelation`에 `reject_streak: i32`를 추가하고, `friend_request_outcome`의 거절
분기를 스트릭 문턱으로 한 번 더 가른다:

```rust
FriendStatus::Rejected => {
    if !rel.outgoing { return O::Requested; } // 거절한 쪽은 스트릭과 무관 — 마음이 바뀐 경우
    if rel.reject_streak >= FRIEND_REJECT_STRIKES && !rejection_cooled_down(rel, f.now_unix) {
        return O::RejectedRecently;
    }
}
```

`FRIEND_REJECT_STRIKES = 3`(앱 `rules.ts` 미러와 값을 맞춘다). 연속 1~2번 거절은
`reject_streak < 3`이라 유예 자체를 안 보고 곧장 재요청이 통과한다 — 3번째부터 비로소
`rejection_cooled_down`(기존 7일 로직, 손대지 않음)이 개입한다.

### 인프라 — 카운터 증감을 `set_status` SQL 한 문장에 얹었다

응용 층(`FriendService`)은 **전혀 수정하지 않았다** — `request()`/`accept()`/`reject()`가
호출하는 `set_status(pair_key, status)`는 원래도 상태 전이의 유일한 경로였고, 그 SQL에
CASE 하나만 더했다:

```sql
UPDATE chat_friends
   SET status = $2,
       responded_at = CASE WHEN $2='pending' THEN NULL ELSE now() END,
       reject_streak = CASE
           WHEN $2='rejected' THEN reject_streak + 1
           WHEN $2='accepted' THEN 0
           ELSE reject_streak   -- pending 복귀(재요청 허용)는 스트릭을 안 건드린다
       END
 WHERE pair_key = $1
```

`reject()`가 부르면 +1, `accept()`(또는 교차 요청 즉시 성립)가 부르면 0으로 리셋,
"유예 지난 재요청"이 `Pending`으로 되돌릴 때는 그대로 둔다 — 지금까지 몇 번
거절당했는지의 기억은 **유예 재계산에만** 쓰이므로, 되살리기 자체가 그 기억을 지우면
"3번째 거절 뒤 재요청 → 또 거절 → 이번엔 곧장 통과"처럼 스트릭이 무의미해진다.
마이그레이션은 컬럼 하나(`chat_friends.reject_streak SMALLINT NOT NULL DEFAULT 0`).

### 대안(기각) — 응용 층에서 스트릭을 세기

`FriendService::reject()`에서 명시적으로 카운터를 증가시키는 안을 생각했지만, `set_status`
가 상태 전이의 **유일한 문**이라는 기존 불변식(D-171)을 그대로 활용하는 쪽이 응용 층을
전혀 안 건드리고 끝난다 — 새 브랜치 하나 없이 SQL 문장 하나로 끝나는 변경을 응용 층까지
끌고 올라갈 이유가 없었다.

### 앱 — `rules.ts` 미러, `Friend`(API 응답)엔 안 흘린다

`FriendRequestContext.existing`의 타입을 `(Friend & { reject_streak: number }) | null`로
좁혀서 이 판정 함수(§11-0 방어 3, 목업 전용)에서만 스트릭을 보게 했다 — 서버 `friend_json`
응답에는 넣지 않았다(D-165 전용 DTO 원칙과 같은 이유: 실제 판정은 서버가 하므로 클라가
스트릭 숫자 자체를 몰라도 된다). 목업 저장소(`MockFriendRow`)에 `reject_streak` 필드를
추가하고 `reject()`/`accept()`/교차-성립 분기에서 서버와 같은 증감·리셋 규칙을 그대로 미러링했다.

### 검증

- 서버: `domain::chat` 단위 테스트 — 기존 "거절 직후 재요청 차단" 테스트를
  `a_single_rejection_does_not_block_re_requesting`(스트릭 1·2 → 통과)와
  `a_third_consecutive_rejection_blocks_re_requesting`(스트릭 3 → 차단)으로 재작성,
  `the_one_who_rejected_may_ask_without_waiting`은 스트릭 5를 줘도 무관함을 확인.
  통합 테스트(`tests/friends.rs`)도 같은 방식으로 갱신 —
  `three_consecutive_rejections_trigger_the_cooldown`이 거절→재요청을 세 번 반복해
  세 번째부터 `rejected_recently`가 뜨는 것과, 그 뒤 유예(8일 경과)를 인위로 지나게 해
  `requested`로 되돌아오는 것까지 실 DB로 확인. `cargo test -p ondol-core --features chat`
  전체 통과(마이그레이션 0044 포함).
- 앱: `rules.test.ts`에 대응 케이스 추가(67건), `npm run typecheck` 클린.
- 실사용 확인: 이 기능을 만든 계기가 된 실제 dev DB 행(테스터1→관리자, 1회 거절 뒤
  7일 유예에 걸림)은 **다음 서버 기동 때(마이그레이션 0044 자동 적용, D-073) 저절로
  풀린다** — 기존 행에 `reject_streak` 기본값 0이 채워지므로, 스트릭 도입 이전 거절은
  전부 "1회 미만"으로 취급되어 곧장 재요청이 통과한다(별도 DB 정리 불필요, 소급 적용이
  자연스럽게 된 경우). 서버를 재기동하지 않았다면 이 행은 여전히 옛 무조건 유예 로직
  결과(구버전 바이너리 기준)를 들고 있을 뿐 — 재기동 후에는 코드도 데이터도 함께 갱신된다.

## D-227: 메시지 보존 정책 — 대화별(방장) 축을 없앴다 (2026-08-06)

ROADMAP의 "보존 정책 대화별 축 연결(D-205 잔여)"에 착수하려다 나온 논의. 원래 §11-6 스펙
(CHAT-APP-PLAN.md, 이번 세션보다 훨씬 전에 확정)은 축이 둘이었다 — 전역(관리자,
`site_settings.chat_retention_days`)과 대화별(방장, `chat_conversations.retention_days`,
전역보다 짧게만 유효). **후자를 만들지 않기로 했다** — 방장이 자기 방만 더 짧게 보존
기간을 정하는 기능은 이 뼈대 규모에 비해 과한 설계라고 판단했다. 전역 정책 하나로도
§11-6이 원래 대던 세 목적(무한 적재 방지·개인정보 최소화·유출 피해 축소)은 충분하다.

### 정정 — 이건 "문서 오류"가 아니었다

논의 초반엔 ROADMAP의 "방장이 그 값을 정하는 화면/API"라는 문구가 잘못된 줄 알았다(관리자가
정하고 목적은 조회 성능·저장 용량 관리를 위한 별도 아카이브 테이블이라고 생각했다). 확인해
보니 그건 처음부터 다른 기능이었다 — 아카이브-성능 개념은 이 스펙 어디에도 없었고, §11-6은
시작부터 "삭제/익명화를 통한 개인정보 최소화"가 목적이었다. 문서는 스펙과 일관됐다 — 이번
결정은 "문서를 바로잡는" 게 아니라 **기존에 잘 정의된 기능의 일부를 접는** 것이다.

### 무엇을 지웠는가

- 서버: `domain::chat::effective_retention_days(global_days, conversation_days)` 함수와
  그 테스트 4건 삭제 — `conversation_days`가 항상 `None`이 될 유일한 호출부(`chat_retention.rs`
  워커)만 남아 있어, 이 함수는 사실상 `if global_days > 0 { global_days } else { 0 }`의
  항등 함수로 죽어 있었다. 워커는 이제 `chat_retention_days` 설정값을 직접 비교한다
  (`if days <= 0 { return Ok(()); }`).
- 앱: `rules.ts::effectiveRetentionDays`/`shouldShowRetentionNotice`에서 `conversationDays`
  매개변수 제거(1-인자 함수로). `Conversation.retention_days` 필드 자체를 API 계약(`types.ts`)
  에서 삭제 — 서버에 대응 컬럼이 없었으니(D-205: "만들지 않았다") 애초에 실제 응답에
  채워진 적 없는 죽은 필드였다. `chatClient.ts`의 결손 보정 기본값, `mockDb.ts`의 대화별
  시드값(30일 등)도 함께 정리.
- 화면(`app/chat/[id]/index.tsx`·`info.tsx`): `policy.retention_days`(전역) 하나만 넘긴다.
- 문서: `CHAT-APP-PLAN.md §11-6`의 "정책 축 3개" 표에서 대화별 행 삭제 + 대화별 축을
  안 만드는 이유 명시. `ROADMAP.md`의 해당 미완료 항목을 완료가 아니라 **기각**으로 표시
  (D-192 "미룬 것은 목록에" 규칙과 구분 — 이건 미룬 게 아니라 접은 것이다).

### 대안(기각) — 사용자가 제안한 "아카이브 테이블로 조회 성능 관리"

이 세션에서 실제로 논의됐던 다른 방향: 오래된 메시지를 관리자가 정한 기간 뒤 별도
아카이브 테이블로 옮겨 메인 `chat_messages`를 가볍게 유지하는 안. **이번엔 채택하지
않았다** — 지금 규모(뼈대, 실사용자 없음)에서 조회 성능이 실제 병목이라는 근거가 없고,
필요해지면 그때 별도 결정으로 다룬다(§11-6과는 목적이 다른 기능이라 같은 축에 끼워
넣지 않는 편이 낫다 — 삭제/익명화와 아카이브는 되돌릴 수 있는 정도도, 규정 근거도 다르다).

### 검증

- 서버: `cargo build -p ondol-core --features chat` 클린. `cargo test --lib domain::chat`
  (99건) 통과. `cargo test --test chat_retention`(3건, 전역 정책 하드/익명화/기본값 각각)
  통과 — 함수 제거가 워커의 실제 동작을 바꾸지 않았음을 확인.
- 앱: `npm run typecheck` 클린. `npm test`(63건, 보존 관련 6건 → 4건으로 정리) 통과.

## D-228: 오프라인 전송 큐 (§11-4 2-8) — 서버는 이미 다 돼 있었다 (2026-08-06)

ROADMAP M9 잔여. 서버는 D-199에서 이미 `client_message_id UUID` +
`UNIQUE(conversation_id, client_message_id)` + 선점(D-148 패턴: 같은 키로 재시도하면
새로 만들지 않고 기존 메시지를 그대로 돌려준다, 레이트리밋도 안 먹는다)까지 완성해
뒀다 — 비어 있던 건 **앱 쪽 절반**뿐이었다: `client_message_id`를 생성해 실어 보내지
않았고(`types.ts`엔 필드가 있었지만 실제로는 항상 `null`), 전송이 네트워크 실패로
죽으면 낙관적 자리를 그냥 지우고 끝이었다(재시도 수단 없음 — 사용자가 처음부터
다시 입력해야 했다).

### 설계 — 실패 원인으로 가른다

`useSendMessage`의 `onError`를 **서버가 답했는지**로 분기했다:
- `ApiClientError`(레이트리밋·읽기전용 등 서버가 거부) → **되돌린다**(기존 동작). 재시도해도
  같은 답이 반복될 뿐이라 큐에 넣을 이유가 없다.
- 그 외(네트워크 자체가 끊겨 응답을 못 받음, `fetch`가 던지는 평범한 예외) → 낙관적 자리를
  **화면에 그대로 남기고** 오프라인 큐(신설 `stores/offlineQueue.ts`, Zustand)에 실패로
  표시만 한다. 말풍선은 시각 대신 빨간 "!" 아이콘을 보여주고, 누르면 재시도한다.

재시도는 `content`를 다시 만드는 게 아니라 **저장해 둔 `client_message_id`를 그대로
재사용**한다(`retry()`가 실패한 메시지 자체의 `client_message_id`를 읽어 재전송) — 그래야
실제로는 도착했는데 응답만 유실된 경우에도 서버가 같은 메시지를 돌려주지 새 메시지를
만들지 않는다.

### 오프라인 큐는 **영속시키지 않는다**

`stores/offlineQueue.ts`는 순수 인메모리 Zustand 스토어다 — 앱을 완전히 종료하면 실패
목록도 사라진다. 처음엔 AsyncStorage 를 새 의존성으로 추가할지 고민했지만:
- `expo-file-system`은 웹에서 "빈 껍데기"라 이미 알려진 한계다(httpClient.ts 주석,
  D-211/D-212) — 크로스플랫폼 영속에 못 쓴다.
- `expo-secure-store`(이미 있는 의존성)는 네이티브에서만 되고 크기 제한도 있어(항목당
  ~2KB) 여러 건이 쌓이는 텍스트 큐에 안 맞는다.
- 웹에서는 이미 **세션 토큰조차 새로고침에서 안 살아남는다**(D-209: "화면 확인용 전제였지
  영속을 약속한 적이 없다"). 오프라인 큐만 그 원칙을 깨고 영속시키면 일관성이 없어진다.

그래서 **새 의존성을 추가하지 않고** 인메모리로 남겼다 — 실패한 메시지는 화면 이동·
백그라운드 전환 사이에는 살아남고(가장 흔한 시나리오: 터널 등 일시적 단절), 앱을 완전히
죽이면 사라진다. 완전 종료까지 버텨야 한다는 실사용 신호가 보이면 그때
`@react-native-async-storage/async-storage` 도입을 다시 검토한다(지금은 근거가 없다 —
D-227에서 막 배운 "필요해지기 전에 만들지 않는다"를 바로 다음 작업에 적용한 셈이다).

### 멱등키 생성 — 새 의존성 없이

`generateClientMessageId()`(`rules.ts`)는 `crypto.randomUUID`나 `uuid` 패키지 대신
`Math.random()` 기반 수동 UUID v4 형식 생성기다 — `generateRoomSlug()`와 같은 판단
(CSPRNG 가 필요 없다, 충돌 확률은 이미 무시할 수준). RN/Hermes 버전별 `crypto.randomUUID`
가용성을 확인하는 대신 이미 검증된 패턴을 재사용했다.

### 스코프 — 첨부 전송은 이번에 포함하지 않았다

`useSendWithAttachments`(사진 첨부)는 오프라인 큐 대상에서 뺐다 — 파일 재업로드까지
재시도해야 해 복잡도가 배로 늘고, `chat_messages.client_message_id`가 애초에 텍스트
전송(`send_message`) 경로를 겨눈 계약이었다. 첨부 전송 실패도 재시도가 필요해지면
별도로 다룬다.

### 검증

- 앱: `npm run typecheck` 클린. `rules.test.ts`에 `generateClientMessageId` 형식·유일성
  테스트 추가(65건 전체 통과).
- Chrome(mock 모드) 실사용 확인: 목업에 `NETWORK_FAIL_TRIGGER`(`__offline__`, 로그인
  `MOCK_TRIGGERS`와 같은 관용 — 실서버 연결과 동시에 사라지는 목업 전용 트리거) 추가해
  네트워크 실패를 재현 — 실패 말풍선(빨간 "!", 흐림) 표시 확인 → 탭 → **같은
  client_message_id로 재시도 → 성공 → 정상 말풍선(시각 표시)으로 전환** 확인. 정상 전송도
  회귀 없음 확인. 콘솔 에러 0건.
- 서버는 이번에 변경하지 않았다(D-199에서 이미 완성) — 기존 `tests/chat_messages.rs`의
  멱등키 통합 테스트가 계속 그 계약을 지킨다.

## D-229: 기기 API 3종 — 마지막 조각만 비어 있었다 (2026-08-06)

Phase 18-0 잔여, 외부 자격증명 없이 바로 착수 가능한 항목이었다. 조사해 보니 D-172가
이미 도메인 규칙 8종(`domain::device`, 순수 함수·테스트 완비)과 스키마
(`user_devices`, `api_tokens.device_id`, `chat_push_tokens.device_id`)를 다 만들어
뒀는데, **아무 데서도 호출되지 않고 있었다** — `grep "domain::device"`가 테스트 밖에서
0건. 로그인이 기기를 등록하지 않으니 목록도 항상 비고, API 3개도 당연히 없었다.

### 서버 — 등록은 로그인 요청에 얹는다, 별도 API가 아니다

스펙 그대로: `POST /auth/login`(+ Apple·restore) 의 `device` 필드가 유일한 등록 경로다.
`issue_session()`이 토큰을 만들기 **전에** `register_device()`를 불러 검증된
`device_id`를 얻고, 그 값을 그대로 새 토큰의 `device_id` 컬럼에 찍는다 — 그래야 나중에
이 기기를 원격 로그아웃할 때 이 토큰까지 함께 폐기된다.

- **폐기는 트랜잭션 하나**: `user_devices.revoked_at` 을 찍는 것과 그 기기의
  `api_tokens.revoked = true` 를 같은 트랜잭션에서 한다. 목록에서만 사라지고 세션이
  살아 있으면 "원격 로그아웃"이 거짓말이 된다(D-157).
- **`require_api` 미들웨어에 기기 폐기 검사를 얹었다**: 토큰 조회 쿼리에
  `LEFT JOIN user_devices ... AND (t.device_id IS NULL OR d.revoked_at IS NULL)`.
  `device_id` 가 없는 토큰(웹 세션·서드파티 앱)은 판정 대상이 아니다.
- **refresh 토큰 회전에 구멍이 있었다**: `token_refresh`는 옛 토큰을 revoke 하고 새
  행을 INSERT 하는데, 원래 코드는 `device_id` 를 안 이어받았다 — 회전된 토큰이
  기기 연결 없이 발급되어, 그 기기를 원격 로그아웃해도 **다음 refresh 로 다시
  살아나는** 구멍이었다. 옛 행에서 `device_id` 를 함께 SELECT 해 새 행에 그대로
  넣는 것으로 고쳤다(새로 등록하지 않는다 — refresh 요청엔 애초에 기기 필드가 없다).
- **상한(20대) 초과 시 축출도 트랜잭션 안에서**: `devices_to_evict`(이미 있던 순수
  함수)가 고른 기기들을 `revoked_at` + `api_tokens.revoked` 둘 다 찍는다.
- **새 기기 로그인 알림**: `mail.rs`에 `new_device_login` 시나리오 추가(`MAIL_SCENARIOS`
  + i18n 카탈로그 3언어). 로그인 응답을 SMTP 왕복만큼 늦추지 않도록
  `tokio::spawn`으로 던진다(`moderation::score_signup_and_record`와 같은 패턴).
  메일 언어는 **로그인 요청에 실어 온 `lang`** 을 쓴다 — D-151("메일 언어는 그 메일을
  유발한 요청 안에서 정해진다")과 같은 원칙, 이번에도 새 컬럼을 안 만들었다.
  `site_settings.device_login_notify`(기본 켜짐)로 끈다.
- **유령 기기 정리**: `maintenance.rs`에 6번째 단계로 추가 — 180일 미접속
  `user_devices` 행을 지운다. `api_tokens.device_id`는 따로 revoke 하지 않는다 —
  refresh 토큰이 30일에 만료되므로 180일 미접속 기기가 아직 유효한 토큰을 들고
  있을 수 없다(만료가 이미 그 몫을 한다).

### 대안(기각) — `device_login_notify` 관리자 UI 체크박스

`/admin/settings`에 토글 체크박스를 추가하는 안을 생각했지만 이번엔 만들지 않았다 —
DB 시드 기본값(켜짐)으로 이미 동작하고, 관리자가 끄고 싶으면 직접 값을 바꿀 수 있다.
템플릿 편집까지 손대는 건 "기기 API 3종"이라는 원래 스코프를 넘는다고 판단했다.
필요해지면(관리자가 실제로 이 설정을 만지고 싶어 하면) 그때 추가한다.

### 앱 — `device_id` 는 SecureStore, 재전송 큐와는 다른 판단

`getOrCreateDeviceId()`가 `expo-secure-store`에 UUID 하나를 저장한다 — D-228(오프라인
전송 큐)에서 SecureStore를 "여러 건 쌓이는 텍스트 큐엔 안 맞는다"고 봤던 것과 달리,
이번엔 **값 하나**(작고 안 자란다)라 SecureStore가 정확히 맞는 도구다. 웹은 D-209와
같은 이유로 1차 범위 밖(SecureStore 자체가 없다) — `device` 필드 없이 로그인한다.

설정 → 기기 관리 화면(목록·이름 변경·원격 로그아웃)을 새로 만들었다. **지금 이 기기를
지우면 서버가 그 토큰을 이미 죽였으므로, 화면도 조용히 다음 401을 기다리지 않고
`signOut()`을 바로 불러** 로그인 화면으로 돌린다 — 사용자가 로그아웃을 눈으로
확인해야 한다(D-157, 다른 곳에서도 반복된 원칙).

### 검증

- 서버: `cargo build`/`clippy -D warnings` 클린. `domain::device`·`mail`·`i18n` 단위
  테스트 전체 통과(파리티 테스트 `catalogs_loaded_with_key_parity` 포함). 신규
  `tests/devices.rs` 8건(등록·중복 방지·이름 변경·소유자 아님 404·현재 기기 폐기 시
  즉시 401·refresh 토큰도 함께 폐기·**refresh 로 회전된 토큰도 여전히 폐기 대상**·
  상한 초과 축출) 전부 통과. `openapi_and_html_docs_cover_every_v1_route`(OpenAPI +
  개발자 HTML 문서 커버리지 게이트)까지 통과 확인 — 새 라우트 문서화 누락이 있었으면
  여기서 잡혔다. 전체 스위트(`cargo test -p ondol-core --features chat`) 회귀 없음.
- 앱: `npm run typecheck`/`test`(65건) 클린. Chrome(mock)에서 실제 확인 — 기기 목록에
  플랫폼 아이콘·"이 기기" 배지 표시, 이름 변경 반영, 다른 기기 로그아웃(목록에서
  제거), **지금 기기 로그아웃 → 그 자리에서 로그인 화면으로 전환** 확인. 콘솔 에러 0건.

## 미해결 과제 (결정 대기)

- ~~`api/oauth.rs`·`api/webhooks.rs`·`api/developer.rs`의 DB 오류 스왈로(`.ok()`/`unwrap_or_default`) 정리~~ → **D-100 후속으로 같은 날 완료** (의도된 best-effort는 로그 추가로 유지)

- ~~X-Forwarded-For 처리, 스케줄러 advisory lock~~ → ~~ROADMAP Phase 6으로 이동 (D-024)~~ → **D-025에서 구현 완료**
- ~~TRUSTED_PROXIES의 CIDR 표기 지원~~ → **D-027에서 구현 완료** (단일 IP/CIDR 혼용)
- ~~산술 캡차 → 이미지 캡차/Turnstile 교체 여부 (D-021)~~ → **D-091에서 프로바이더 선택제로 해소** (산술/이미지/Turnstile)
- ~~대량 메일 발송 큐/비동기화~~ → **D-027에서 구현 완료** (mail_queue 워커, 60초 배치)
- ~~관리자 초기 비밀번호(admin123) 정책~~ → **D-027에서 해소** (미설정 시 랜덤 생성 + 기본값 경고)
- ~~에디터 이미지 base64 본문 저장~~ → **D-027 업로드 API + D-028 고아 정리 + D-076 에디터 훅으로 전환 완료**
- ~~백업/복원(운영 절차 권장)~~ → **D-122(백업 자동화) + D-218(복원 스크립트)로 완료** (`scripts/backup.sh`/`scripts/restore.sh`, 분기 1회 복원 리허설은 여전히 운영자 몫)
- 다음 작업은 [ROADMAP.md](ROADMAP.md) 참고 — 남은 보류: PG(카드) 연동(가맹점 키 선행 — **선행 설계는 D-092/[PAYMENTS.md](PAYMENTS.md) 완료**)
- ~~`apps/chat`의 `expo start --web` 이 기동 직후 크래시한다(`Cannot manually set color scheme,
  as dark mode is type 'media'`)~~ → **D-217에서 원인 확인 + 해소** (`tailwind.config.js`
  `darkMode: 'class'`)

## D-230: 채팅 도메인 분해 — 세 계층은 이미 갈라져 있었는데 도메인만 한 파일이었다 (2026-08-12)

리팩터링 점검에서 나온 1순위. `domain/chat.rs`가 **2,073줄**로 두 번째로 큰 도메인
파일(`classify.rs` 700)의 3배였다. 문제는 줄 수가 아니라 D-160이 갓 파일을 자를 때 쓴
바로 그 기준이었다 — **한 파일 안에서 규칙이 서로 다른데 그게 안 보이는 것.**

### 분해가 이미 결정돼 있었다는 점이 핵심

채팅은 애그리거트가 하나가 아니고, 그 사실은 이미 세 계층에서 파일로 표현돼 있었다:

| | 대화 | 친구 | 신고·차단 | 초대 |
|---|---|---|---|---|
| `application/` | `chat.rs` | `friends.rs` | `moderation_chat.rs` | `chat_invites.rs` |
| `infrastructure/` | `chat_repository.rs` | `friend_repository.rs` | `moderation_chat_repository.rs` | `chat_invite_repository.rs` |
| `handlers/api/public/` | `chat.rs` | `friends.rs` | `moderation.rs` | `invites.rs` |
| `domain/` | ← **전부 `chat.rs` 한 파일** → | | | |

D-197은 "대화는 *누가 참여하는가*, 친구는 *누가 서로를 아는가*의 문제"라며 포트를
일부러 갈랐다. 그 판단이 도메인 층에는 적용되지 않은 채로 남아 있었다.

**시점이 원인이다.** D-160/D-162 캠페인은 7/27에 끝났고, 채팅 작업(D-197~D-229)은
7/30부터 8/6까지 이어졌다. 캠페인이 걷어낸 형태가 캠페인 **직후 11일 동안** 같은
자리에 다시 쌓였다. 큰 기능을 연달아 붙이면 이런 일이 생긴다는 것을 기록해 둔다.

### 결정 — 애그리거트별 7개 하위 모듈 + `mod.rs` 재수출

`domain/chat.rs` → `domain/chat/{mod,friend,moderation,message,settings,invite,retention,push}.rs`.
파일 안에 이미 구역 주석 7개로 경계가 그어져 있었으므로 **자를 자리를 새로 정할 필요가
없었다** — 주석이 하던 일을 파일이 하게 바꿨을 뿐이다. 최대 2,073 → 847줄.

- **순수 이동, 로직 변경 0.** 테스트 99개도 각자 검증하는 모듈로 따라 옮겼다(어느 테스트가
  어느 모듈로 가는지는 참조 심볼로 기계적으로 배정했다 — 사람이 고르면 어긋난다).
  971줄짜리 단일 `mod tests` 가 모듈별로 흩어져, 이제 규칙을 고칠 때 그 규칙의 테스트가
  같은 파일에 있다.
- **`pub use <sub>::*` 로 전부 재수출**한다. 호출부 19개 파일의 `domain::chat::X` 경로가
  그대로 유지된다(D-081/D-160과 같은 방식).
- `friend`·`moderation`·`retention` 세 모듈은 **코어에서 아무것도 가져오지 않는다**
  (`use super::*` 가 unused 경고를 냈다). 진짜로 독립된 애그리거트였다는 증거라
  임포트를 지우고 그대로 뒀다.
- 공개 표면은 안 건드렸다 — `tests/public_contract.rs`가 `domain::chat`을 참조하지 않아
  파생 계약면 밖이다(D-161). 그래서 D-081 유예 절차 없이 바로 갈랐다.

### 대안(기각) — 줄 수 상한을 CI 게이트로

"파일 300줄 초과 금지" 같은 린트를 걸어 재발을 막는 안. 기각한다 — D-160이 이미
`book/prompts.rs`(1,162)를 "분해 불필요"로 판정했듯, **응집된 큰 파일은 문제가 아니다.**
줄 수로 재면 그런 파일을 억지로 쪼개게 되고, 정작 이번 같은 "여러 애그리거트가 한 파일"은
각각이 300줄 미만이면 통과한다. 재발 방지는 규칙이 아니라 이 기록으로 둔다.

## D-231: 스튜디오 인가를 시그니처로 — 빠뜨려도 컴파일되던 47곳 (2026-08-12)

리팩터링 점검 2순위. `handlers/studio/` 의 프로젝트 스코프 핸들러가 본문마다 같은 세 줄을
반복했다 — 52곳이었다:

```rust
let Some(user) = gate(&state, &session).await? else { return Ok(Redirect::to("/").into_response()); };
let Some(project) = load_project(&state, id).await? else { return Ok(Redirect::to("/studio").into_response()); };
if !can_access(project.created_by, &user) { return Ok(Redirect::to("/studio").into_response()); }
```

### 문제는 반복이 아니라 두 가지였다

- **빠뜨려도 컴파일이 통과했다.** D-080은 관리자 화면의 인가를 `RequireCap<caps::X>`/`Staff`
  추출기로 시그니처에 올려 "인가 누락이 컴파일 단계에서 드러나게" 했는데, 스튜디오는 그
  전환을 받지 못한 채 남아 있었다. 새 핸들러가 세 줄을 잊으면 남의 원고가 열린다.
- **같은 인가 실패가 5가지 모양으로 나갔다.** `/studio` 리다이렉트 16회, `{"error":"auth"}`
  2회, 빈 배열 1회, `{"state":"none"}` 1회, 403+번역문 1회. 클라이언트가 실패를 일관되게
  다룰 수 없었다.

### 결정 — `StudioProject` 추출기 + 원재료 봉인

`StudioProject { user, project }` 를 인자로 받으면 추출 단계에서 세션→권한→프로젝트→소유를
확인하고, 실패하면 본문을 실행하지 않는다. 경로의 `{id}`를 읽는다(스튜디오의 프로젝트
스코프 라우트 61개가 전부 이 이름을 쓴다). 61개 중 **56개가 이 추출기**를 쓴다.

**진짜 강제는 가시성이다.** `can_access`·`load_project` 를 `pub(super)` → private 으로
닫았다. 판정을 직접 부를 수 있으면 부르는 것을 잊을 수도 있다 — 이제 handlers/studio/의
다른 파일에서 프로젝트를 얻는 길은 추출기와 `guard_project` 둘뿐이고, 둘 다 판정을 건너뛸
수 없다. 세 단계를 손으로 재조립하는 코드는 컴파일되지 않는다.

### 5곳은 추출기를 쓰지 않는다 — 실패의 *모양*이 클라이언트 계약이라서

`outline_status`·`outline_gen_status`·`bible_suggest`·`plan_draft`·`node_panel`.
이들은 fetch 로 호출되고 응답을 `r.json()`/`r.text()` 로 바로 먹는다. 리다이렉트를 주면
파싱이 깨져 **폴링이 멎지 않거나(4초마다 영원히), 모달 안에 로그인 페이지가 통째로 그려진다.**
그래서 각자의 모양을 유지하되, 세 줄 복붙은 `guard_project()` 호출 한 줄로 바꾸고 왜
추출기가 아닌지를 주석으로 남겼다. **하나의 거부 응답으로 5곳을 통일하려는 시도는 하지
않았다** — 어떤 모양을 골라도 나머지 클라이언트 경로가 깨진다.

### 리팩터 도중 실제로 터진 것 (이 결정의 근거)

일괄 변환 중 `bible_delete` 가 **가드를 통째로 잃었다.** 정규식이 3-튜플 경로
(`Path<(i64, String, i64)>`)를 못 맞춰 `if bible_guard(..)` 껍데기만 벗겨졌고,
그 상태로 `cargo check` 가 **경고 하나 없이 통과했다.** 라우트 표에서 프로젝트 스코프
핸들러 61개를 긁어 가드 보유 여부를 대조하는 감사를 돌려서야 찾았다.

바꾸려던 그 위험이 바꾸는 중에 그대로 재현된 셈이다. 추출기 전환 후 같은 실수는
타입 오류가 된다.

### 동작 변화 (의도적)

폼 POST 22곳은 예전에 인가 실패 시 **조용히 아무것도 안 하고** 원래 화면으로
리다이렉트했다(그 화면이 다시 튕겨 결국 `/studio`). 이제 한 번에 `/studio` 로 간다 —
최종 도착지는 같고 왕복이 하나 줄었다.

## D-232: 메인 사이트를 종합 데모로 — 파생이 각자 만든 것을 코어로 올린다 (2026-08-13)

기획 문서 일습은 `docs/main-renewal/`, 미리보기는 같은 폴더의 `preview.html`. 여기에는
**결정과 그 경계**만 남긴다. 구현은 아직 하지 않았다.

### 발단 — 파생 10종의 자산이 메인에 한 톨도 없다

`sites/main` 은 44줄짜리 `run(DefaultSite)` 다. 그 결과 홈은 게시판 목록 테이블 + 최근글이
전부이고, 시드는 게시판 3개에 **글 0건**이라 첫 화면이 비어 있다. 반면 파생 10종은
`themes/<id>/` 에 컴포넌트 CSS(1.5~4.2KB) + 템플릿 오버라이드 + 실사진 22장을 만들어 뒀다.

전수 감사에서 나온 것: **같은 패턴이 최대 7번 다시 만들어졌다.** 섹션 머리말 7벌
(`.fbanner`·`.blog-masthead`·`.mag-masthead`·`.jobs-head`·`.re-head`·`.bk-h`·`.dcgall-banner`),
사진 카드 그리드 6벌, 커버 아트 4벌, 세리프 폰트 스택 3벌(문자열이 완전히 동일).
그리고 **빈 상태가 5벌** — `.empty` 가 코어에 이미 있는데 아무도 쓰지 않았다.

마지막 항목이 원인을 말해 준다. 코어에 컴포넌트가 있으면 테마는 토큰 몇 줄로 끝나고
(`shop`·`wiki`·`community` 가 그렇다), 없거나 **있는 줄 모르면** 새 네임스페이스를 판다.

### 결정 4가지

- **① 디자인은 혼합 통합** — 반복 패턴 8종을 코어 `static/style.css` 로 승격(671 → 약 1,100줄),
  `main` 고유 톤은 `themes/main` 패키지로. 기존 클래스명은 **하나도 바꾸지 않는다**(추가만)
  — 파생 10종이 코드 변경 없이 그대로 떠야 한다. 승격분으로 갈아타는 것은 후속 과제다.
- **② 홈은 종합 데모 사이트** — 기능을 다 켠 한 사이트로 살고, 홈은 그 실제 콘텐츠를
  편집형으로 큐레이션한다(6블록). 파생 10종 소개는 `/about` 으로 분리한다.
  **랜딩 페이지가 아니다** — "실제로 도는 사이트"라는 인상이 이 저장소의 가장 좋은 증명이다.
- **③ 데이터는 Unsplash 사진 + 자체 작성 텍스트** — 저장소가 이미 쓰는 방식(`ATTRIBUTION.md`).
  실제 사이트 콘텐츠 복제는 하지 않는다(벤치마크는 *디자인 방향*이지 콘텐츠가 아니다).
  인물 사진을 가짜 회원 아바타로 쓰지 않는다.
- **④ 트랙 B(`fronts/*`, Next.js)는 범위 밖** — 통합 대상은 트랙 A(`themes/<id>`, Tera)만.

### 경계 — 데모가 뼈대로 새지 않게 (이 결정의 핵심)

데모 콘텐츠가 코어 시드로 새면 **모든 파생 사이트가 낯선 글 120건을 상속한다**. 한 줄로 가른다:

```
코어 db.rs::seed      골격만 — 관리자 1 · 게시판 3 · 메뉴 · 기본 페이지
sites/main init_db()  데모 전부 — demo::seed_all() 한 호출 뒤에. 지우면 빈 사이트가 된다
```

`themes/main` 도 같은 이유로 패키지다 — 코어 템플릿을 고치지 않고 오버레이한다.
코어 `templates/index.html`(목록형 홈)도 **갈아엎지 않는다**: 게시판만 쓰는 파생에겐
지금의 홈이 맞고, 6블록 홈은 `main` 의 성격이다. 다만 **섹션 데이터 로더는 코어에 둔다**
— 파생이 자기 홈 템플릿에서 골라 쓸 수 있어야 하고, 로더가 테마 안에 있으면 Rust 코드가
테마 패키지에 들어가는 모순이 된다. 컨텍스트에 실어 주고 **쓰는 것은 템플릿이 고른다.**

**이 결정은 `sites/main` 의 정체를 바꾼다.** `main.rs` 주석의 "코어를 아무 확장 없이 그대로
실행한다"가 더 이상 사실이 아니게 되므로, 구현 시 그 주석과 `ARCHITECTURE.md`·
`DERIVED-SITES.md` 의 "레퍼런스 사이트" 설명을 같은 커밋에서 고친다.

### 시드 메뉴의 언어 — 원칙의 예외를 명시한다

`partials/header.html` 은 "메뉴명 등 DB 콘텐츠는 운영자 입력이라 번역 대상이 아니다"라고
적어 뒀고 그 원칙은 맞다. 그런데 **시드 메뉴는 운영자가 지은 것이 아니라 우리가 넣은 것**이다.
그래서 시드가 넣을 때 `i18n::translate(default_lang, "seed.menu.*")` 로 해석해 저장한다
— 번역은 **초기값에만** 관여하고, 운영자가 바꾸면 그 뒤로는 운영자 것이다.
`menus` 에 언어별 컬럼을 두는 안은 기각한다: 관리 화면이 언어 수만큼 복잡해지는데
실제로 필요한 것은 초기값의 언어뿐이다.

메뉴는 **feature 도 따라가야 한다** — 지금 시드는 `default-features = false` 파생에서
`/shop`·`/reserve` 를 404 로 보내는 죽은 링크를 만든다. `db.rs` 가 스키마 테이블을 feature 로
거르는 매니페스트(`required_feature()`, D-163)를 이미 갖고 있으므로 같은 자리에서 같은 방식으로 거른다.

### 재발 방지는 린트가 아니라 카탈로그로

`.empty` 가 5번 다시 만들어진 것을 린트로 막지 않는다 — 파생이 자기 유형에만 필요한
컴포넌트를 만드는 것은 정상이고, 막으면 테마 시스템의 목적(개방-폐쇄, D-066)이 깨진다.
막을 것은 **모르고 다시 만드는 것**뿐이라, `docs/design-preview/` 에 컴포넌트 카탈로그를
한 장 추가하고 `THEME-SYSTEM.md` 가 "새 테마 전에 먼저 본다"로 가리킨다.

## D-233: 미리보기를 명세로 승격한다 — 시드와 한 몸으로 묶어 검사한다 (2026-08-13)

D-232 의 기획을 진행하며 미리보기(`docs/main-renewal/preview.html`)를 세 번 고쳤고,
그 과정에서 "구현하면 이 화면이 되는가"라는 질문이 나왔다. 정직한 답은 **아니오**였다 —
레이아웃은 오겠지만 사진·문자열·날짜·로그인 상태·언어가 전부 갈릴 여지가 있었다.
목업이 참고 그림으로 남으면 구현이 조금씩 어긋나고, 나중에는 아무도 목업을 안 본다.

### 결정 ① 미리보기의 문자열이 곧 시드다

"비슷한 느낌의 데이터를 넣는다"로는 절대 같아지지 않는다. 그래서 방향을 뒤집었다:
**미리보기에 보이는 제목·작성자·추천수·상품명·문서명은 `sites/main/content/` 의 시드 값 그대로다.**
둘은 같은 내용의 두 표현이고, 한쪽만 고치는 것은 버그다.

### 결정 ② 어긋날 수 있는 지점을 세어서 문서로 닫는다

`docs/main-renewal/05-parity.md` 에 9가지를 열거하고 각각 무엇으로 닫는지 적었다.
그중 **날짜(9번)는 의도적으로 닫지 않는다** — 시드가 상대값(`days_ago`/`days_ahead`)이라
실행일마다 달라지는데, 그래야 언제 돌려도 "2일 전"·"이번 주 무대"가 성립한다.
검사는 날짜가 아니라 제목으로 한다. **닫지 못하는 것을 닫은 척하지 않는 것**도 명세의 일부다.

구현 시 반드시 해야 하는 것으로 드러난 것 하나: 코어 `base.html` 의 폰트 URL 에
**700 weight 가 없다.** 승격 컴포넌트가 700 을 쓰므로 그대로 두면 브라우저가 가짜 볼드로
합성해 제목이 뭉개진다 — 미리보기와 즉시 달라지는 지점이라 01 문서에 필수 항목으로 올렸다.

### 결정 ③ 데모 콘텐츠는 코드가 아니라 데이터 파일

`sites/main/content/**.toml` + `include_str!`. 파생 10종이 시드를 `main.rs` 에 튜플로 박아
`realestate/main.rs` 가 397줄인 것을 반복하지 않는다. 텍스트가 코드에서 분리돼 교정·증량이
쉽고, 로더는 나중에 붙여도 된다(실제로 데이터를 먼저 작성했다).

분량은 계획의 120건에서 **73건으로 낮춰 잡았다.** 기준은 "홈과 각 목록 1페이지가 차는 양"이고,
그보다 많이 쓰면 교정되지 않는 텍스트만 는다. 데이터의 결(추천 롱테일·댓글 0건 40%·
답변 없는 질문 6건·헤비 작성자 3명)은 실제로 그렇게 넣었다 — 균일하면 채워도 가짜로 보인다.

### 결정 ④ 검증은 눈이 아니라 기계로 — `e2e/tests/home-parity.spec.ts`

이 세션에서 미리보기 CSS 가 **조용히 깨져 있었다.** 주석에 적은 경로 `themes/*/assets/photos`
의 `*/` 가 CSS 주석을 조기 종료시켰고, 파서가 복구하며 `:root` 블록이 통째로 사라졌다.
문법 오류도 콘솔 경고도 없이 **모든 `var()` 가 빈 값**이 되어 색·보더·라운드가 전부 초기값으로
렌더됐다. 레이아웃(리터럴 px)은 멀쩡해서 "왜 밋밋하지"로만 보였고, 눈으로는 세 번을 봐도
못 찾았다. `e2e/` 의 Playwright 로 계산값을 물어보고 나서야 5분 만에 찾았다.

그래서 홈 패리티 스펙을 게이트로 둔다: 토큰이 빈 문자열이 아닌지 · 컴포넌트가 존재하는지 ·
폰트 굵기 700 이 실제로 로드됐는지 · 940px 에서 햄버거가 열리는지 · 깨진 이미지가 0인지 ·
**미리보기의 대표 문자열이 실제 홈에 있는지**. 마지막 항목이 결정 ①을 강제한다.

저장소의 실제 CSS(`static/`·`themes/`)에 같은 `*/` 사고가 있는지 전수 검사했다 — **0건**.
주석에 경로를 쓸 때는 `themes/<id>/…` 로 적는다(01 §5).

### 아직 안 바꾼 것

`ARCHITECTURE.md` 와 `sites/main/src/main.rs` 주석은 **구현 시점에** 고친다(D-232 §4).
지금 `sites/main/content/` 는 로더 없는 데이터일 뿐이라, 구조 문서가 앞서 나가면
문서가 코드보다 먼저 거짓말을 하게 된다.

---

## D-234: 편집형 컴포넌트를 코어로 승격 — `.empty` 가 5번 다시 만들어진 이유 (2026-08-13)

**결정**: 파생 10종이 각자 만들던 편집형 컴포넌트를 `static/style.css` 로 올린다(671 → 916줄).
토큰 8종(`--font-serif` `--ratio-*` `--section-gap` `--card-min` `--c-accent`)과 컴포넌트
11종(`.section-head` `.hero-split` `.cover` `.hot` `.card-grid` `.card` `.row-list`
`.read-list` `.chip-row` `.banner-strip` `.duo`)이다. **기존 클래스명은 하나도 바꾸지 않았다.**

**이유**: 감사 결과가 명확했다 — 섹션 머리말 7번, 사진 카드 그리드 6번, 커버 아트 4번,
칩 줄 3번, 세리프 스택 3번(문자열이 완전히 동일했다). 그런데 가장 뼈아픈 건 **`.empty` 가
5번 다시 만들어진 것**이다. 코어에 이미 있는데도. 없어서가 아니라 **있는 줄 몰라서**였다.

그래서 승격만으로는 재발을 못 막는다고 보고 `docs/design-preview/components.html` 을 함께
만들었다. 목업 사본이 아니라 **`static/style.css` 를 직접 읽는다** — 카탈로그가 코드와
어긋날 수 없다. 린트로 강제하지는 않는다. 파생이 자기 유형에만 필요한 컴포넌트를 만드는 것은
정상이고, 막으면 테마 시스템의 목적(개방-폐쇄)이 깨진다. 막을 것은 **모르고 다시 만드는 것**뿐이다.

**충돌을 피한 방법 세 가지** — 승격은 추가만 해야 파생 10종이 코드 변경 없이 뜬다:
- `.badge` 는 코어에 이미 있고 70여 곳이 쓴다(연녹 알약). 미리보기의 오버레이 배지는
  `.card-media .badge` 로 **한 단계 안쪽에서만** 되돌린다.
- `.cat` 도 이미 있다(코랄 카테고리 탭). 행 안의 분류 꼬리표는 `.row-meta .cat`.
- `.chip` 은 `themes/realestate`·`themes/jobs` 가 `.re-chips .chip` 처럼 쓰고 있어
  특이도(0,2,0)가 코어의 새 규칙(0,1,0)을 계속 이긴다 — 손대지 않아도 안전하다.

**필수 부수 변경**: `templates/base.html` 의 구글 폰트 URL 에 **700 을 추가**했다.
승격 컴포넌트가 700 을 쓰는데 없으면 브라우저가 가짜 볼드로 합성해 획이 뭉개진다.

**대안(기각)**: 파생 테마를 먼저 승격분으로 갈아타게 하기. 10종을 동시에 건드리는 것은
회귀 위험이 크고, 이번 목적(메인 리뉴얼)에 필요하지도 않다. 승격은 추가만 하고
**갈아타기는 후속**으로 남긴다 — 그때 각 테마 CSS 가 줄어드는 것이 이 결정의 이득 확인이다.

**구현하며 밟은 것 두 가지** (둘 다 눈으로는 안 보였다):
- 카드의 자식이 전부 `<span>`(카드 전체가 `<a>`)이라 `display:block` 을 안 주면
  "제목 발췌 가격"이 한 줄로 이어 붙는다.
- 그리드 칸의 기본 최소폭은 `auto` 라, 제목 한 줄이 길면 칸이 부풀어 **페이지 전체가 가로로
  스크롤된다**. 데스크톱에서는 전혀 안 보이고 380px 에서만 59px 넘쳤다.
  `.hero-split > * , .duo > * , .card-grid > * , .read-list > * { min-width: 0 }` 로 닫고,
  패리티 스펙에 6개 너비 전수 검사를 넣었다.

---

## D-235: 홈 섹션 로더는 코어에, 쓰는 것은 템플릿이 고른다 (2026-08-13)

**결정**: 편집형 홈이 쓰는 9개 섹션 쿼리를 `handlers/home/sections.rs` 에 두고,
`handlers/home` 이 **항상** 컨텍스트에 싣는다. 코어 기본 홈(`templates/index.html`)은
게시판 목록형이라 그중 아무것도 쓰지 않는다.

**이유**: 로더가 테마 안에 있으면 Rust 코드가 테마 패키지(D-066)에 들어가는 모순이 된다.
테마는 zip 으로 갈아끼우는 정적 자산이다. 그래서 데이터는 코어가 주고 **고르는 것은 템플릿**이다.

**application 층을 두지 않는다**: 전부 읽기 전용 조회다. 불변식도 상태 전이도 없어 유스케이스로
만들 것이 없다(D-036 과설계 금지, DDD-MIGRATION "읽기 전용은 쿼리 모델로").

**설계에서 갈린 판단 넷**:
- **인기글은 한 번만 읽는다.** 히어로의 "지금 뜨는 글 3"과 커뮤니티의 "인기글 7"은 같은
  순위표다. 두 번 조회하면 집계 사이에 추천이 들어와 두 곳의 순위가 갈릴 수 있다.
- **인기글에서 사진 있는 글을 뺀다.** 그건 ③ 읽을거리가 가져가므로, 안 빼면 같은 글이 홈에
  두 번 나온다. 게시판 이름(`magazine`)으로 가르지 않는다 — 코어가 특정 slug 를 알면
  그 이름을 안 쓰는 파생에서 조용히 틀린다. 가르는 축은 **콘텐츠의 모양**이다.
- **갤러리는 slug 가 아니라 `boards.skin = 'gallery'` 로 고른다.** 같은 이유다.
- **공연은 `DISTINCT ON (title)`.** 회차가 곧 행이라 시각 순으로 뽑으면 인기 공연의
  토요일·일요일 회차가 두 칸을 다 먹고, 홈에는 공연이 하나뿐인 것처럼 보인다.

**feature 가 꺼지면**: `#[cfg]` 로 빈 `Vec` 를 싣고, 템플릿은 `| length > 0` 로 분기한다.
그래서 "기능이 꺼짐"과 "켜졌지만 데이터가 아직 없음"이 **하나의 조건**으로 합쳐진다.

**함께 추가한 코어 필터 둘**: `| ago(lang=lang)`("2일 전" — 문구는 `time.*` 카탈로그 키라
언어를 따라간다), `| num`("45,000"). 편집형 화면은 날짜와 수치가 읽히는 형태여야 한다.

**남은 것**: 상점·예약 목록 화면은 아직 `{{ p.price }}` 를 날것으로 찍는다. `| num` 을
전 화면에 적용하는 것은 이번 범위 밖으로 둔다.

---

## D-236: 시드 메뉴·게시판을 설치 언어로 번역해 넣는다 (2026-08-13)

**결정**: `db.rs::seed` 가 넣는 메뉴·게시판 그룹·게시판 이름/설명/카테고리를 `seed.*` 카탈로그
키로 바꾸고, 시드 시점의 `DEFAULT_LANG` 으로 해석해 저장한다. 메뉴 IA 도 함께 재구성했다 —
평면 5개 → 2뎁스 묶음(커뮤니티/스토어/예약·예매/지식/공지 + feature 조건부).

**이유**: `partials/header.html` 주석은 "메뉴명 등 DB 콘텐츠는 운영자 입력이라 번역 대상이
아니다"라고 말하고, **원칙은 맞다.** 운영자가 "우리 동네 장터"라고 지은 메뉴를 코어가 번역할
수는 없다. 문제는 **시드 메뉴는 운영자가 지은 것이 아니라 우리가 넣은 것**이라는 점이다.
3언어 사이트인데 메뉴만 영원히 한국어로 남는 것은 뼈대(D-026)의 갭이다.
설치 후 운영자가 고치면 그때부터는 운영자 것이다 — **번역은 초기값에만 관여한다.**

함께 고친 것 둘:
- **feature 를 따라가는 메뉴**(D-163 스키마 매니페스트와 같은 원칙). `default-features = false`
  파생에서 `/shop`·`/reserve` 는 링크가 아니라 404 였다.
- **"홈"을 뺐다** — 로고가 이미 `/` 다. 메뉴 한 칸을 로고와 같은 일에 쓰지 않는다.

**현재 위치 표시**(`.menu-item.on`)를 위해 요청 경로가 필요했는데, `page_context` 는 요청을
받지 않는다 — 코어에서만 110곳이 부르는 함수라 시그니처에 인자를 하나 더 얹으면 그 110곳과
파생 사이트가 전부 따라 바뀐다. 메뉴 하이라이트 하나에 치를 값이 아니라서 **요청 수명 동안만
사는 태스크 로컬**(`track_request_path` 미들웨어)로 건넨다. 판정은 순수 함수
`menu_matches(path, url)` 로 빼고 단위 테스트를 붙였다 — 접두 비교를 문자열 그대로 하면
`/board/free` 가 `/board/freetalk` 까지 잡으므로 경계는 반드시 `/` 여야 한다.

**대안(기각)**: `menus` 에 언어별 제목 컬럼/테이블 추가. 운영자 입력 메뉴까지 다국어가 되지만
관리 화면이 언어 수만큼 복잡해지고 스키마가 는다. 실제로 필요한 것은 **초기값의 언어**뿐이다.

**부작용 하나 — 알고 받아들인다**: 게시판 이름·카테고리가 설치 언어를 따르므로,
`DEFAULT_LANG=en` 으로 시드한 DB 에서는 `'잡담'`·`'질문답변'` 을 리터럴로 쓰는 E2E 스펙이
깨진다. `e2e/playwright.config.ts` 가 서버를 띄울 때 `DEFAULT_LANG=ko` 를 강제하므로 CI 는
영향이 없고, 로컬에서 다른 언어로 띄운 서버를 재사용할 때만 나타난다.


---

## D-237: `themes/main` — 메인은 색을 주장하지 않는 액자다 (2026-08-13)

**결정**: `sites/main` 의 표정을 테마 패키지 `themes/main` 으로 만든다(D-066 포맷).
니어블랙 주조 + 딥그린 액센트 하나. 홈(`index.html`)·헤더·푸터 partial 을 오버레이한다.
데모 시드가 최초 설치 시 `site_settings.theme = main` 을 켠다(플래그를 남겨 1회만).

**이유**: 파생 10종이 각자 강한 색을 쓴다(커뮤니티 남색·매거진 적색·상점 흑색·예약 청색).
홈은 그 10종의 콘텐츠를 한 화면에 모으므로, 메인이 자기 색을 강하게 주장하면 부딪힌다.
**메인은 액자여야 한다.**

**헤더 partial 을 오버라이드한 이유**: 코어 헤더는 `.menu-item` 을 감싸개 `<span>` 에 두는데,
승격 컴포넌트의 알약 스타일은 링크에 붙어야 한다. 구조(체크박스 햄버거 D-054 · 2뎁스 D-050 ·
검색 · 계정 · 언어 전환)는 그대로 두고 클래스 위치와 `m.active` 표시만 바꿨다.
**코어 헤더는 건드리지 않는다** — 파생 10종이 상속한다.

**좁은 화면 분기점을 940px 로 올렸다.** 메뉴가 6묶음이라 코어 기본(720px)까지 버티면 그 사이
구간에서 로고·검색과 겹친다. 2뎁스는 아코디언으로 만들지 않고 **칩 줄로 눕혀 전부 펼친다** —
묶음당 자식이 2~4개뿐이라 다 펼쳐도 한 화면이고, 여는 조작이 한 단계 준다.

**코어의 720px 블록과 겹치는 구간에서 두 번 물렸다** — 둘 다 화면을 봐야만 보이는 종류다:
- 코어가 `.nav-burger` 에 `align-items:center` 를 주므로 막대에 `width:auto` 를 쓰면
  내용 폭(0)으로 줄어 **햄버거가 통째로 안 보인다.** 폭을 명시해 닫았다.
- 코어의 `.account-nav a { padding: 12px 4px }` 를 되돌리려고 `padding:0` 을 주면
  `.btn` 의 여백까지 지워져 회원가입 알약이 납작해진다. `:not(.btn)` 으로 좁혔다.

**예약 회차 사진**: `reservation_slots` 에는 이미지 컬럼이 없다. 코어 스키마를 늘리는 대신
**테마가 회차 모양(지정석/정원)으로 고른다** — `themes/reserve` 가 이미 쓰는 규약이다.
그래서 `themes/main/assets/photos/` 에 사진 3장을 사본으로 둔다(테마는 교체 가능한 패키지라
남의 테마 경로를 참조하면 그 테마를 지우는 순간 사진이 사라진다).

---

## D-238: `sites/main` 은 더 이상 "코어를 그대로 실행"이 아니다 (2026-08-13)

**결정**: 레퍼런스 사이트를 **기능을 전부 켠 종합 데모 사이트**로 바꾼다. 파생 사이트가 실제로
하는 일 셋을 전부 보여 준다 — 게시판 추가(`init_db`), 데모 콘텐츠 적재(`demo::seed_all`),
사이트 전용 라우트(`/about`). 콘텐츠는 `sites/main/content/**.toml` + `include_str!`(D-233).

**경계**: 코어 시드는 골격만(관리자 1 · 게시판 3 · 메뉴 · 기본 페이지), 데모 전부는 여기.
데모가 코어로 새면 **모든 파생 사이트가 "자유게시판에 낯선 글 73건"을 떠안는다.**
그래서 지우는 방법이 한 줄이어야 한다:

```rust
async fn init_db(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
    demo::seed_all(db).await   // ← 파생을 시작하면 이 줄을 지운다
}
```

**적재 결과**: 회원 12 · 글 73 · 댓글 88 · 상품 12(옵션·후기) · 회차 14(좌석 500여) ·
위키 14(개정 2판씩) · 책 3(목차·도입부·표지) · 배너 3 · 사진 21장.

**구현에서 갈린 판단 다섯**:
- **추천 수는 `posts.likes` 에만 싣는다.** `post_votes` 는 `(post_id, user_id)` 가 유일해서
  회원 12명으로 218 표를 만들 수 없다. 숫자를 맞추려 가짜 회원을 늘리는 쪽이 더 나쁘다.
- **잔여 좌석은 진짜 예매 행으로 재현한다.** `capacity - remaining` 을 표시용으로 빼는 것과
  달리, 예매 화면에서 실제로 그만큼 팔린 상태가 된다. 예매번호도 도메인 규약(D-104)을 그대로 쓴다.
- **위키는 개정을 두 판 만든다.** 홈의 `+148` 은 직전 판과의 글자 수 차라, 최신 판 하나만
  넣으면 증감이 전체 길이가 되어 문서마다 "+3000"이 된다. 다만 **늘어난 양이 본문 전체면
  한 판만** 만든다 — 빈 초판을 남기면 "누군가 빈 문서를 만들고 갔다"는 없던 사건이 생긴다.
- **파일 순서가 곧 최신순.** 목록이 `created_at DESC` 라, 파일의 첫 항목이 가장 새 것이 되도록
  뒤로 갈수록 오래된 시각을 준다. 파일을 위에서부터 읽는 사람의 기대와 화면이 같아진다.
- **사진은 `content/photos/` 사본을 `state.files.save()` 로 `uploads/` 에 넣는다.**
  `tokio::fs` 직접 조작 금지(D-082). `init_db` 는 `AppState` 조립 전에 돌아 `state.files` 가
  아직 없으므로 같은 설정으로 포트를 한 번 더 만든다(기동 경로라 env 를 읽어도 된다 — D-090 은
  요청 경로 금지).

**`sites/main` 이 코어 feature 를 되비춘다**: 데모 시드가 `#[cfg(feature = "shop")]` 로 갈리는데
`#[cfg]` 는 **이 크레이트의 feature** 를 본다. 되비추지 않으면 조건이 항상 거짓이 되어
상점·예약·위키·서재 데모가 **조용히 안 들어간다.** 기본값은 코어와 같다(전부 켬).

**`/about` 은 코어가 아니라 사이트에 둔다** — 이 페이지의 내용은 **이 저장소의 포트폴리오**이지
뼈대의 기능이 아니다. 화면(`about.html`)은 `themes/main` 에 둔다: 배포 이미지가 `sites/` 를
복사하지 않으므로(Dockerfile 은 `templates`·`static`·`themes`·`skins` 만 담는다)
사이트 템플릿 오버레이는 `SITE_TEMPLATE_DIR` 설정에 의존하게 되고, 그건 배포마다 갈린다.
카드 문구는 카탈로그 키로 빼지 않는다 — 화면의 이름표가 아니라 **사람이 쓴 콘텐츠**다(04 §3).

**사진 출처 게이트를 추가했다**(`tests/attribution.rs`). Unsplash 는 표기 의무가 없어서
아무도 강제하지 않으면 규약이 조용히 빠진다 — 실제로 `themes/shop` 의 두 장이 기록 없이
들어와 있었고, **이 테스트를 쓰면서야 발견했다.** 사본은 내용이 같은 원본이 문서에 있으면
통과한다(24줄을 더 적게 만들면 표가 규약이 아니라 잡일이 되고, 잡일은 결국 빠진다).

---

## D-239: 상점 목록 기본 정렬을 id 가 아니라 등록 시각으로 + 정렬 선택 (2026-08-13)

**결정**: `/shop` 목록의 기본 정렬을 `p.id DESC` → `p.created_at DESC, p.id DESC` 로 바꾸고,
정렬 선택 4종(최신순·인기순·낮은 가격순·높은 가격순)을 붙인다. 정렬 키는 **화이트리스트**로
`ORDER BY` 절에 매핑하고 순수 함수로 빼 단위 테스트를 붙였다.

**이유**: `id DESC` 는 등록 시각의 **대용품**이다. 사람이 화면에서 하나씩 등록하는 동안에는
둘이 같지만, 시드·이관으로 데이터를 넣으면 어긋난다. 실제로 어긋났다 — 데모 시드가
"파일의 첫 항목이 가장 새 상품"이 되도록 `created_at` 을 역순으로 넣었더니(D-238),
홈의 "새로 들어온 것"과 `/shop` 목록의 순서가 **정확히 반대**가 됐다.

고칠 수 있는 자리가 둘이었다. 시드를 뒤집어 id 순서에 맞추는 쪽과, 목록이 진짜 기준을
보게 하는 쪽. 후자를 골랐다 — **"새로 들어온 것"의 기준은 등록 시각이지 id 가 아니다.**
시드를 맞추면 이번 증상만 사라지고 원인은 남는다.

**정렬을 문자열로 조립하는 것에 대해**: `ORDER BY {}` 에 들어가는 것은 사용자 입력이 아니라
`sort_clause()` 가 고른 **상수 네 개 중 하나**다. 모르는 값은 기본값으로 떨어진다 — 링크를
손으로 고친 사람에게 500 을 주는 것보다 목록을 보여 주는 편이 낫다. 테스트가 주입 시도
네 종류를 넣어 전부 기본값으로 떨어지는지 확인한다.

**인기순의 정의**: 확정 주문의 누적 판매 수량, 동률이면 후기 수. 후기 수를 2차 기준으로
둔 이유는 **아직 아무것도 안 팔린 상점에서도 순서가 생기게** 하기 위해서다 — 갓 연 상점에서
인기순이 등록순과 똑같으면 그 버튼은 있으나 마나다.

### 함께 고친 것 넷 — 전부 "눌러야 알 수 있는" 종류였다

- 홈 상품 카드가 `/shop/{id}` 를 가리켰다. 실제 라우트는 `/shop/item/{id}` 다.
- 시드 메뉴의 "내 예매"가 `/reserve/mine` 이었다. 실제는 `/reserve/my` 다 —
  기획 문서(03-navigation.md)에 그렇게 적어 두고 라우트를 확인하지 않았다.
- `themes/main` 의 `.account-nav a:hover`(0,2,1)가 코어의 `.btn-primary:hover`(0,2,0)를
  이겨, 회원가입 버튼에 마우스를 올리면 **니어블랙 배경 위에 니어블랙 글자**가 됐다.
  `:not(.btn)` 으로 좁혔다.
- 코어의 드롭다운 규칙은 `.menu-item.has-sub:hover` — **한 요소에 두 클래스**를 요구하는데,
  `themes/main` 은 `.has-sub` 를 감싸개에 `.menu-item` 을 링크에 둔다(D-237). 그래서 그
  규칙이 영영 안 맞아 서브메뉴가 열리지 않았다. 감싸개 기준으로 다시 걸었다.

**게이트를 붙였다** — 홈과 헤더의 내부 링크를 전부 눌러 보는 E2E. 다만 **로그인 상태로** 한다:
비로그인으로는 `/reserve/my` 와 `/reserve/mine` 이 **둘 다 303 → /login** 이다(인증 게이트가
경로 파싱보다 먼저 돈다). 로그인해야 200 과 400 으로 갈린다. 상태 코드만 보고 "살아 있다"고
판단하는 검사였으면 이 종류는 영원히 안 잡혔을 것이다 — 실제로 그렇게 짰다가 고쳤다.

---

## D-240: 로그인 헤더 — 줄어들 것은 검색창이지 계정 이름이 아니다 (2026-08-13)

**증상**: 로그인하면 계정 영역의 글자가 **세로로 쌓였다.** "알림"이 폭 14px · 높이 43px 로,
"알"과 "림"이 위아래로 놓였다. 1280px 화면에서도 이미 그랬다.

**원인**: 헤더는 `flex` 한 줄이고 칸이 넷이다 — 로고 · 메뉴(463px) · 검색(196px) · 계정.
비로그인 계정은 2항목(~130px)이라 1160px 컨테이너에 들어가지만, **로그인하면 7항목으로 늘어
자연 폭이 460px** 이 된다. 그러면 90px 이 모자라고, `flex-shrink` 기본값 1 때문에 계정 칸이
줄어든다. 여기서 한글이 문제가 된다 — **단어 경계 없이 아무 데서나 줄바꿈되므로** 폭이
좁아지는 만큼 글자가 세로로 쌓인다. 영어였다면 잘리거나 넘쳤을 것이고, 그건 눈에 띈다.

**결정 셋**:
- **계정은 `flex: none` + `white-space: nowrap`.** 절대 줄어들지 않는다.
- **검색창이 먼저 줄어든다** — `flex: 0 1 196px; min-width: 112px`. 검색창은 좁아져도
  기능이 그대로지만, 이름은 좁아지면 못 읽는다. 무엇을 먼저 포기할지는 이렇게 정한다.
- **자주 쓰는 셋을 아이콘으로** — 알림 🔔 · 쪽지 ✉️ · 스튜디오 📚. 이름은 `title`/`aria-label`
  로 남는다(스크린 리더는 그대로 읽는다). 닉네임·관리자·로그아웃은 글자로 둔다 — 이건
  아이콘으로 줄이면 무엇인지 알 수 없다. 이것만으로 460 → 250px 이 됐다.
- **분기점 940 → 1100px** (D-237 에서 940 으로 정했던 것). 위 셋을 다 해도 1100 아래에서는
  메뉴 6묶음과 계정이 여전히 다투므로, 그 아래는 햄버거로 접는다.

**대안(기각)**: 닉네임 아래 드롭다운으로 관리자·로그아웃·스튜디오를 묶기. 정석이고 폭도
가장 많이 줄지만, 클릭이 한 번 더 늘고 새 컴포넌트가 필요하다. 지금 필요한 것은 **글자가
세로로 쌓이지 않는 것**이라 거기까지 가지 않는다. 항목이 더 늘면 그때 연다.

**게이트**: 로그인 상태로 7개 폭에서 계정 항목의 높이가 32px 를 넘는지, 헤더가 62px 를
넘는지 검사한다. 화면을 크게 쓰면 이 증상은 구석에서 조용히 일어나 눈에 안 띈다.

> `.env` 의 `DEFAULT_LANG` 을 `ko` 로 바꿨다(사용자 요청). 시드가 설치 언어로 이름을 넣으므로
> (D-236) 새로 시드하면 메뉴·게시판이 한국어가 된다. **뼈대 기본값(`en`)은 그대로다** —
> 국내향은 파생이 `.env` 에서 정한다.

---

## D-241: 720px 아래 패널 — 테마가 선언하지 않은 속성으로 코어가 새어 들어온다 (2026-08-13)

**증상**(사용자 제보): 720px 이하에서 햄버거를 열면 묶음마다 **가로줄이 두 개**씩 그어지고
(제목 아래 + 칩 줄 아래) 회원가입 알약이 두 줄로 접혔다. 940~761px 에서는 멀쩡하다.

**원인**: 코어의 `@media (max-width: 720px)` 블록에 이 한 줄이 있다.

```css
.main-menu a, .account-nav a { margin: 0; padding: 12px 4px; border-bottom: 1px solid ...; }
```

`themes/main` 은 같은 대상에 더 높은 특이도로 `padding` 을 다시 주지만 `border-bottom` 은
**선언하지 않았다.** 선언하지 않은 속성은 덮이지 않는다 — 코어 것이 그대로 남는다.
`.btn` 도 마찬가지로, `:not(.btn)` 으로 제외해 둔 규칙이 닿지 않는 사이 코어의
`padding: 12px 4px`(0,1,1)가 `.btn` 의 `10px 18px`(0,1,0)를 이겨 좌우 여백이 4px 이 됐다.

**이게 세 번째다.** 같은 원인으로 이미 두 번 물렸다 — 햄버거 막대가 통째로 안 보인 것(D-237),
회원가입 알약이 납작해진 것(D-237). 미디어 쿼리가 겹치는 구간에서 **코어가 켜는 속성 중
테마가 언급하지 않은 것**이 매번 새로 나타난다. 그때그때 막는 대신 규칙으로 적는다:

> `themes/main` 의 좁은 화면 블록은 코어 720px 블록이 건드리는 **모든 속성**
> (`display` `flex` `width` `order` `flex-direction` `align-items` `margin` `padding`
> `border-bottom` `border-top` `position` `background` `box-shadow` `border-radius`)에
> 대해 값을 **명시**한다. "기본값이면 안 써도 되겠지"가 이 사고의 원인이다.

**함께 고친 것 — 좁은 화면에서 로그아웃을 못 했다**: 계정이 찌그러지는 것을 막으려고
≤760 에서 `.account-nav > a:not(.btn) { display: none }` 을 걸어 뒀는데(D-237), 그 선택자는
아이콘까지 포함해 **로그인 상태의 알림·쪽지·닉네임·관리자·로그아웃을 전부** 지웠다.
언어 전환기만 남아 좁은 화면에서는 로그아웃할 방법이 없었다.

바에서 **숨기는** 대신 햄버거 패널 **안으로 옮긴다** — 검색창(70px) 바로 아래 118px 에 고정하고
패널의 위 여백을 그만큼 늘려 자리를 비운다. 패널 안이라 항목이 많으면 `flex-wrap` 으로
접히고, 그래도 헤더 높이와는 무관하다. **숨기는 것과 옮기는 것은 다르다.**

**게이트 2종**: ≤720 세 폭에서 (1) 구분선 개수가 묶음 개수와 같은지 · 버튼이 한 줄인지,
(2) 로그인 상태에서 로그아웃 링크와 닉네임이 보이는지. 수정 전 CSS 로 되돌려 둘 다
잡는 것을 확인했다(구분선 11개 / 로그아웃 안 보임).

---

## D-242: 첫 방문 언어 — "고르는 것"과 "기본과 다른 것"은 다른 조건이다 (2026-08-13)

**증상**(사용자 제보): `.env DEFAULT_LANG=ko` 인데 한국어 브라우저의 **첫 화면이 영어**로 떴다.

**원인**: `pick_accept_language` 의 마지막 한 줄.

```rust
.find(|base| base != default && avail.contains(base))   // 예전
```

두 조건이 한 술어에 섞여 있었다. 그 결과 "지원하는 최우선 언어"가 아니라
**"기본과 다른 최우선 언어"**를 골랐다. 크롬 한국어가 보내는 헤더는

```
ko-KR,ko;q=0.9,en-US;q=0.8,en;q=0.7
```

인데, `base != "ko"` 가 앞의 ko 두 개를 지나쳐 **en 을 세션에 박았다.** 한 번 박히면
세션이 사는 동안 계속 영어라, 언어 스위처를 누르기 전엔 돌아오지 않는다.
국내향 사이트 + 한국어 브라우저는 **가장 흔한 조합**이라 사실상 모든 첫 방문이 틀렸다.

**고침**: 두 조건을 분리한다.

```rust
.find(|base| avail.contains(base))    // ① 방문자가 원하는 것 중 우리가 줄 수 있는 첫 번째
.filter(|base| base != default)       // ② 그게 기본과 같으면 저장할 이유가 없다
```

②는 여전히 필요하다 — 기본과 같으면 `ui_lang` 이 어차피 기본으로 폴백하므로 세션에 쓸 것이
없다(불필요한 세션 쓰기·캐시 분기 방지). 다만 그건 **저장 여부**의 조건이지 **선택**의 조건이 아니다.

### 왜 테스트가 못 잡았나 — 헤더를 잘라 썼다

단위 테스트에는 이 줄이 있었다.

```rust
// q 가중치 내림차순: en이 q=1이라도 기본과 같으면 건너뛰고 ja 선택.
assert_eq!(pick_accept_language("en;q=1.0,ja;q=0.5", "en"), Some("ja".into()));
```

**틀린 동작을 의도로 적어 두고 고정해 놨다.** 방문자가 1순위로 고른 언어를 사이트가
제공하는데 2순위를 주는 것은 어떤 근거로도 옳지 않다. 기대값을 `None` 으로 바꿨다.

통합 테스트(`tests/i18n.rs`)는 `"ko-KR,ko;q=0.9"` 를 보내고 있었다 — **진짜 브라우저가
보내는 헤더가 아니다.** 실제 크롬은 뒤에 `en-US;q=0.8,en;q=0.7` 을 붙이고, 버그를 일으키는
것이 바로 그 en 이다. 잘라 쓴 헤더에는 en 이 없어서 테스트가 통과했다.
헤더를 실물로 바꾸고 `!html.contains("Log in")` 를 더했다. 고치기 전 코드로 되돌려
이 테스트가 실패하는 것을 확인했다.

> **교훈**: 외부 입력을 흉내 낼 때는 **실물 그대로** 쓴다. 짧게 줄인 헤더는 테스트를 읽기 쉽게
> 만드는 대신, 실물에만 있는 조건을 통째로 지운다. 여기서 지워진 것이 정확히 버그의 원인이었다.

**남는 것**: 이미 en 이 박힌 세션은 그대로다(세션 데이터라 마이그레이션 대상이 아니다).
쿠키를 지우거나 헤더의 KO 를 한 번 누르면 정상으로 돌아온다.

---

## D-243: 천 단위 구분은 사람이 보는 자리에만 + E2E 로그인 검증을 실물로 (2026-08-13)

### ① `| num` 을 전 화면으로

D-235에서 만든 `| num` 필터를 홈에만 쓰고 있었다. 그래서 같은 값이 화면마다 다르게 보였다 —
홈은 `45,000원`, 상품 상세는 `45000원`. 84곳에 적용했다: 상점(목록·상세·장바구니·주문·결제),
예약(회차·좌석·숙박·대기), 포인트(프로필·관리자 회원), 관리자(방문자·주문·상품),
스튜디오(목표 글자수·개정 분량).

**적용 규칙**은 하나다 — *정수 표시면 넣는다. 1,000 미만이면 필터가 아무것도 바꾸지 않으므로
"큰 수인가"를 미리 따지지 않는다.* 대신 **넣으면 안 되는 자리**를 명확히 한다:

| 넣지 않는 곳 | 왜 |
|---|---|
| `<input value="…">` | 콤마가 붙으면 서버가 정수로 못 읽는다 — 폼이 깨진다 |
| `<meta content="…">` · `data-*` | 크롤러·스크립트가 읽는 값이다 |
| `style="width:…%"` | 서식이 끼면 CSS 가 무효가 된다 |
| 페이지 번호·퍼센트 | 사람이 읽어도 콤마가 어색하다 |

**실제로 하나 밟았다.** 일괄 적용에서 상품 상세의
`<meta property="product:price:amount" content="{{ product.price | num }}">` 가 걸렸다.
화면에는 아무 변화가 없어 **눈으로는 절대 못 찾는다** — 페이스북·구글 머천트가 가격을
못 읽게 되는데 증상이 화면에 안 나타난다. 정밀 검사를 돌려서야 찾았다.

그래서 게이트를 붙였다(`tests/machine_values.rs`): `value` `content` `style` `datetime`
`min` `max` `step` 속성 **안쪽**에 `| num`·`| ago` 가 있으면 실패한다.
`| num` 을 다시 넣어 이 테스트가 잡는 것을 확인했다.

> Tera 의 필터는 산술식 **전체**에 붙는다(`{{ a - b | num }}` → `47,000`). 확인하고 적용했다 —
> `b` 에만 붙었다면 `50000-3,000` 이 나왔을 것이다.

### ② E2E 관리자 로그인 검증이 새고 있었다

`global-setup.ts` 는 이렇게 확인하고 있었다.

```ts
const res = await page.goto('/admin', ...);
if (!res || res.status() >= 400 || page.url().includes('/login')) throw ...
```

**둘 다 새는 조건이다.** 비로그인으로 `/admin` 을 열면 **303 → `/`**(홈)다 — `/login` 이 아니라
홈이고, 홈은 200 이다. 그래서 **틀린 비밀번호로도 검증을 통과**해 익명 storageState 가
저장되고, 관리자 스펙 59개가 `input[name="slug"]` 를 못 찾는 타임아웃으로 줄줄이 깨졌다.
실패 메시지 어디에도 "비밀번호"라는 단어가 없어서 원인을 찾는 데 오래 걸렸다.

도착 주소가 아니라 **관리자 전용 표식**(`header.admin-header`)이 그려졌는지로 판정하고,
실패 시 현재 주소와 해결법 두 줄(ADMIN_PW / 재시드)을 함께 출력한다.

**비밀번호 값도 한 줄로 모았다.** CI 와 `helpers.ts` 는 `admin123` 을 쓰는데 개발 DB 만
다른 값이라 매번 `ADMIN_PW=` 를 넘겨야 했다 — 그 불일치가 위 사고의 씨앗이었다.
`playwright.config.ts` 의 webServer env 가 `ADMIN_INITIAL_PASSWORD` 를 `ADMIN_PW` 와
같은 값으로 넘기게 해, 스위트가 서버를 새로 띄우면 **시드되는 비밀번호와 로그인에 쓰는
비밀번호가 같은 곳에서 나온다.**

---

## D-244: 운영자 입력 이름도 다국어 — D-236의 기각안을 연다 (2026-08-13)

**D-236 번복.** 그때는 이렇게 적어 두고 기각했다:

> 대안(기각) — `menus` 에 언어별 제목 컬럼/테이블 추가. (…) 실제로 필요한 것은 **초기값의
> 언어**뿐이라 여기서 멈춘다. **필요해지면 그때 D-번호로 다시 연다.**

필요해졌다. 화면이 반쪽이었기 때문이다 — EN 으로 바꾸면 이렇게 됐다:

```
섹션 제목   Community · Reads · New arrivals   ← 영어 (i18n 카탈로그)
메뉴        커뮤니티 · 읽을거리 · 스토어         ← 한국어 (DB 저장값)
칩(게시판)  공지사항 · 자유게시판 · 질문답변      ← 한국어 (DB 저장값)
```

D-236 의 판단("초기값의 언어만 필요하다")이 틀렸던 지점은 **언어 전환이 실제로 쓰이는
사이트에서는 초기값도 결국 화면 문구**라는 것이다. 시드 시점에 한 언어를 골라 굳히면
그 뒤로는 어떤 언어로 봐도 그 하나만 나온다.

### 형태 — 범용 테이블 하나가 아니라 표 셋

```sql
menu_translations       (menu_id  FK CASCADE, lang, title)
board_translations      (board_id FK CASCADE, lang, name, description, categories)
board_group_translations(group_id FK CASCADE, lang, name)
```

`content_translations(entity, entity_id, field, lang, value)` 하나로 하면 대상이 늘어도
스키마가 안 늘지만, **외래키를 걸 수 없다.** 이 저장소는 삭제 정합성을 FK CASCADE 에
의존하기로 정해 뒀고(D-005), 범용 테이블은 게시판을 지울 때마다 손으로 지워야 하는 고아 행을
만든다. 지우는 것을 잊는 것이 정확히 D-005 가 막으려던 버그다. 대상이 셋이라 표 셋이 싸다.

**원본 컬럼(`menus.title` 등)은 그대로 둔다** — 기본 언어의 값이자 폴백이다. 번역 행이
없거나 비면 원본이 나온다. 관리 화면도 기본 언어 칸을 따로 만들지 않는다: 같은 값을 두 곳에
두면 어느 쪽이 진짜인지 알 수 없게 된다.

### 카테고리만 규칙이 하나 더 있다

`boards.categories` 는 표시 문구인 동시에 **`posts.category` 에 저장된 값**이고 목록 필터가
`?cat=` 로 되돌려 보내는 값이다. 그래서 번역은 **이름표에만** 건다 —
`(value, label)` 쌍으로 만들어 링크·`<option value>` 는 `value`(원본), 눈에 보이는 것은 `label`.

그리고 **개수가 다르면 번역을 통째로 버린다.** 원본이 3개인데 2개로 번역하면 부분 매칭이
"정보"에 "Review" 를 붙이는 식으로 조용히 어긋나는데, 그건 번역이 없는 것보다 나쁘다.
이 판정은 `domain/localize.rs` 의 순수 함수이고 단위 테스트가 지킨다.

### 조회는 조인으로

게시판 이름은 홈·검색·스크랩·임시저장·글 상세·프로필 등 **10곳 넘는 쿼리**가 각자 읽는다.
조회 뒤에 덮어씌우려면 그 10곳이 모두 `board_id` 를 함께 뽑고 왕복을 한 번씩 더 해야 한다.
`LEFT JOIN … AND lang = $n` + `COALESCE(NULLIF(...))` 는 한 줄이고 왕복이 늘지 않는다.
조각은 `handlers/localize.rs` 에 상수로 두어 규칙이 한 곳에 있고, **언어는 바인딩 파라미터**다
(`format!` 로 값을 SQL 에 박는 것은 이 저장소가 이미 끊어 낸 안티패턴 — D-142).

### 시드는 3언어를 함께 넣는다

시드 항목은 우리가 카탈로그에 문구를 이미 갖고 있다(`seed.menu.*` `seed.board.*`) —
운영자가 손으로 3벌을 쓸 이유가 없다. `db.rs::seed` 와 `sites/main` 데모가 만들면서 바로
`seed_*_langs` 로 채운다. 운영자가 나중에 고치면 그 값이 이긴다. 결과: 메뉴 60행 · 게시판 21행 ·
그룹 9행이 설치 직후부터 채워져 있다.

### 안 한 것

`pages`(약관·개인정보) · `faqs` · `banners.title` · `site_settings`(사이트명·설명·푸터)는
이번 범위 밖이다. 앞의 둘은 **긴 문서**라 언어별 본문 편집기가 따로 필요하고, 그건 메뉴 이름
번역과는 다른 기능이다. 필요해지면 같은 형태(표 + FK CASCADE)로 늘리면 된다 —
이번에 만든 폴백 규칙과 관리 화면 패턴을 그대로 쓸 수 있다.

`/api/site` 에는 `?lang=` 을 붙였다. 메뉴가 언어를 따라가게 됐으니 헤드리스도 고를 수 있어야
한다. 세션이 없는 API 라 Accept-Language 자동 감지(D-096)는 하지 않는다 — 고르는 것은 프런트의 몫이다.

### 테스트를 쓰다 실제로 데이터를 날렸다 — 기록해 둔다

새 E2E 의 정리 코드가 이랬다.

```js
const row = page.locator('tr', { hasText: ko }).first();   // ← 만든 메뉴를 찾으려던 것
```

이게 **커뮤니티 메뉴와 자식 넷을 통째로 지웠다.** 메뉴 관리 목록의 각 행에는 상위 메뉴
`<select>` 가 있고, 그 `<option>` 들이 **최상위 메뉴 제목을 텍스트로** 담고 있다. 방금 만든
메뉴도 최상위라 모든 행의 옵션 목록에 들어갔고, 그래서 `hasText` 가 **모든 행**에 맞았다.
`.first()` 는 첫 행(커뮤니티)이었고 `menus.parent_id` 가 CASCADE 라 자식까지 사라졌다.

증상은 엉뚱한 곳에서 나왔다 — 전체 스위트에서 **다른 테스트**가
"메뉴에 '커뮤니티'가 없다"로 깨졌다. 단독 실행에서는 통과했다(지우는 쪽이 마지막이라).

교훈 둘:
- **행을 텍스트로 찾지 않는다.** 관리 목록의 행에는 다른 행의 이름이 옵션·라벨로 섞여 있다.
  입력값(`tr:has(input[value="…"])`)처럼 그 행에만 있는 것으로 잡는다.
- **정리 코드에 단언을 건다.** 예전 코드는 `if (await del.count())` 로 조용히 건너뛰었고,
  그래서 실패한 정리가 다음 실행을 오염시켰다. 지금은 `toHaveCount(1)` 로 멈춘다.

## D-245: 페이지 상단 여백은 컨테이너가 갖는다 + 스킨은 코어 클래스만 쓴다 + 호스트 경로 변수에 HOST_ (2026-08-14)

세 가지가 한 뿌리다 — **"각자 알아서"를 허용한 자리마다 값이 흩어졌다.**

### 1. 헤더와 본문 사이 여백 (0·6·28·34·60px)

`main.container` 는 위 패딩이 없었고(테마 main 이 `padding: 0 24px 8px` 로 덮었다),
헤더와의 간격은 **본문 첫 요소의 margin 이 우연히** 만들고 있었다. 그래서 페이지마다 달랐다:

| 첫 요소 | 페이지 | 간격 |
|---|---|---|
| `div` (게시판 목록·위키) | /board/*, /wiki | **0px** |
| `h1` | /faq, /shop, /reserve, /books, /search | 6px |
| `div.auth-box` | /login, /register, /inquiry | 28px |
| `div.hero-split` | / | 34px |
| `section.magazine-skin` | /board/magazine | 60px |

매거진만 멀쩡해 보였던 이유는 실력이 아니라 **최상위 `<section>` 이어서** 였다 —
`main.container > section { margin-top: var(--section-gap) }` 에 걸렸을 뿐이다.

**결정**: 간격은 컨테이너가 혼자 책임진다.

```css
--page-top: var(--section-gap);          /* :root */
main.container { padding: var(--page-top) …; }
main.container > :first-child { margin-top: 0; }   /* 첫 요소의 몫을 회수 */
```

토큰 하나라 테마가 `--section-gap` 만 바꾸면 따라온다(테마 main: 60px, 760px 아래 44px).
`:first-child` 마진 회수가 핵심이다 — 이걸 빼면 패딩과 기존 마진이 더해져 이번엔 반대로 벌어진다.

**대안 기각**: 페이지마다 `padding-top` 을 넣는 안 — 지금 상태를 손으로 다시 만드는 것이고,
새 페이지가 생길 때마다 또 빠진다. 흩어진 값의 원인은 값이 아니라 **책임의 소재**였다.

**남는 6px**: `.auth-box` 계열만 66px 이다. `.auth-box` 에 패딩이 없어 자식 `h1` 의
`margin-top: 6px` 이 밖으로 상쇄돼 나온다. 손자 선택자까지 동원할 값어치가 없어 둔다.

### 2. 스킨은 CSS 를 실을 곳이 없다 — 그러니 코어 클래스만 쓴다

매거진 스킨의 커버 이미지가 본문 밖으로 넘쳤다. 원인은 레이아웃 버그가 아니라
`.magazine-thumb`·`.magazine-grid`·`.magazine-card` **가 어디에도 정의된 적이 없다**는 것이다.
스킨 패키지(D-066)는 템플릿만 싣고 CSS 를 싣지 못하므로, 스킨 전용 클래스는 영원히 무스타일이다.
`<img>` 는 원본 1400px 그대로 그려졌다.

D-234 에서 `.mag-card` 를 `.card` 로 통합할 때 **이 스킨만 따라오지 못했다** —
`static/style.css` 의 통합 주석에는 `.mag-card` 가 대체 대상으로 적혀 있는데 실물은 안 바뀌어 있었다.

**결정**: 스킨 템플릿은 코어 디자인 시스템 클래스만 쓴다(`.card-grid`/`.card`/`.card-media`/`.kicker`).
비율은 `.card-media img { aspect-ratio; object-fit: cover }` 가 강제하므로 원본이 아무리 커도 격자를 못 깬다.
덤으로 이 스킨에 없던 툴바(카테고리·검색)·페이저를 코어 partial 로 되찾았고,
htmx 카테고리 필터가 요구하는 `#board-list` 래퍼도 채웠다.

**남은 것**: `skins/photo` 도 같은 병(`.pd-*`·`.plw-*` 무정의)이다. 데모 게시판이 쓰지 않아
눈에 안 띄었을 뿐이고, 파생 사이트가 켜면 똑같이 깨진다.

**곁가지 — 테스트는 화면 문구가 아니라 구조로 판정한다**: 이 스킨을 고치자
`board_uses_installed_skin_package` 가 깨졌다. 그 테스트는 스킨 템플릿이 쓰였는지를
`<p class="skin-tag">magazine skin</p>` 이라는 **화면에 그대로 찍히던 개발용 문구**로
판정하고 있었다. 운영 화면에 남아서는 안 될 문구라 지운 것이므로, 되살리는 대신 판정을
바꿨다 — 코어는 표(`list-table`), 스킨은 카드 격자(`card-grid`). 양쪽을 서로 배타적으로
단언해 "무엇이 렌더됐나"를 직접 본다. 같은 파일의 이웃 테스트가 이미 `list-table` 을
코어 마커로 쓰고 있어 방식도 일치한다.

교훈: **테스트가 잡아 준 것이 회귀가 아니라 테스트 자신의 근거였다면, 코드를 되돌리지 말고
근거를 옮긴다.** 디버그 문구를 어서션에 묶으면 그 문구가 제품에 영영 남는다.

### 3. `UPLOAD_DIR` vs `UPLOADS_DIR` — s 한 글자로 갈린 두 계층

같은 것의 다른 이름이 아니라 **바인드 마운트의 양쪽 끝**이었다:

```
UPLOADS_DIR  →  /app/uploads  ←  UPLOAD_DIR
  (호스트)      (마운트 지점)    (컨테이너 안, 앱)
```

**결정**: 도커에서 `UPLOAD_DIR` 은 마운트 지점과 같아야만 하는 **상수**이지 설정이 아니다.
상수를 `.env` 의 편집 가능한 자리에 두면 언젠가 누가 만지고, 만지면 업로드가 마운트 밖
이미지 레이어에 쌓여 컨테이너 교체 때 사라진다. 그래서 compose 가 직접 넣는다:

```yaml
      UPLOAD_DIR: /app/uploads          # .env 를 덮어씀 — 마운트 지점과 불일치가 불가능해진다
      LOG_DIR: ${LOG_DIR:+/app/logs}    # 경로가 아니라 켜고 끄는 스위치로만
```

새 규칙이 아니라 **이 파일에 이미 있던 규칙**이다 — `DATABASE_URL`(서비스명 접속)과
`BIND_ADDR` 은 컨테이너 내부 값이라 진작 compose 가 `.env` 를 덮어쓰고 있었고,
`UPLOAD_DIR`/`LOG_DIR` 이 그 처리에서 빠져 있었을 뿐이다. `LOG_DIR` 의 `:+` 도
`REDIS_URL` 이 쓰던 관용구다(값이 있으면 켜고, 없으면 빈 값 = 파일 로깅 끔).

결과: 도커 운영자가 만지는 손잡이는 `UPLOADS_DIR` 하나. `UPLOAD_DIR` 은 비도커 실행
(cargo run·systemd)에서만 의미를 갖는다 — 남겨 두는 이유는 그것뿐이다.

**대안 기각 — 변수를 하나로 합치기**: 호스트 경로와 컨테이너 경로는 마운트의 서로 다른
끝이라 값이 다르다. 한 변수로는 비도커 실행에서 앱이 쓸 경로를 표현할 수 없다.

**대안 기각 — 호스트 변수에 `HOST_` 접두사**(`HOST_UPLOADS_DIR` 등): 한 번 적용했다가
되돌렸다. compose 가 `UPLOAD_DIR` 을 직접 넣는 순간 **운영자 눈앞의 도커 손잡이는 이미
하나**가 되므로, 개명은 같은 문제를 두 번 푸는 것이었다. 값어치에 비해 대가가 컸다 —
compose·백업 스크립트·문서를 모두 고쳐야 하고, 옛 `.env` 를 쓰는 서버가 조용히 기본값
`./uploads` 로 갈아타지 않도록 구 이름 폴백까지 달아야 했다(`restore.sh --live` 는 그
경로를 `rm -rf` 한다). **이름을 바꾸는 것보다 만질 수 없게 하는 편이 쌌다.**

`PGDATA` 는 이름만 보면 위험해 보인다 — postgres 이미지가 **컨테이너 안** 데이터 경로로
읽는 변수명인데 호스트 경로를 담고 있다. 다만 postgres 서비스에 `env_file` 이 없어
컨테이너로 전달되지 않으므로 실제 사고는 나지 않는다. 개명 대신 compose 에
"이 서비스에 `env_file` 을 붙이지 말 것"을 주석으로 남겼다.

**전수조사 결과**: `.env.example` 79개 중 **죽은 변수는 없었다.**
`OAUTH_*` 6개는 `format!("OAUTH_{up}_CLIENT_ID")` 로 조립돼 정적 grep 에 안 잡힐 뿐이고,
`PAY_MOCK` 은 반대로 코드에만 있다(모의 결제 게이트웨이 — 운영자에게 광고할 값이 아니라 의도적 비공개).
지울 것이 없다는 것도 조사 결과다.

## D-246: 관리자 전용(내부) 게시판 — 등급 축과 직교하는 `audience` (2026-08-15)

게시판 접근은 D-019 이후 **숫자 등급 하나**로만 갈렸다(`list_level`/`read_level`/…).
관리자 전용 게시판을 만들려면 `list_level = 10` 이 유일한 방법이었는데, 이게 성립하지 않는다:

1. **등급 10은 "관리자"가 아니다.** `CurrentUser.level` 은 `max(users.level, 그룹 rank)` 라
   (D-048) rank 10 짜리 VIP 회원이 관리자와 같은 순위로 통과한다.
2. **세분화가 불가능하다.** 등급은 계단식이라 "문의 담당자만 보는 게시판"을 표현할 수 없다.
   관리 권한(Capability)은 평면적·배타적이고, 필요한 것은 이쪽이었다.
3. **화면이 사이트 크롬이다.** 내부 업무 게시판인데 공개 헤더·메뉴 안에서 열리고,
   관리 화면에는 진입점이 없다.
4. **관리자에게는 그대로 샌다.** 등급 필터는 `b.list_level <= $viewer_level` 이므로,
   관리자로 로그인하면 홈 최신글·검색 결과에 내부 글이 섞인다.

**결정**: 등급과 **직교하는 축**을 하나 둔다.

```
boards.audience  = 'site' | 'staff'      -- 'site' 는 지금까지와 완전히 동일
boards.staff_cap = ''(스태프 전원) | 관리 권한 키
```

- 판정은 순수 함수 `domain::board_audience::can_enter(audience, staff_cap, access)` (D-035).
  `site` 는 **무조건 통과**시킨다 — 그 뒤의 등급 판정이 원래 하던 일을 그대로 한다.
  `staff` 만 여기서 잘리고, 등급은 쳐다보지 않는다.
- 게이트는 조회 함수 자체에 심었다: `post::find_board(state, slug, user)` /
  `post::load_board(state, id, user)`. 호출부마다 검사를 흩어 놓으면 새 핸들러 하나가
  빠뜨리는 순간 내부 게시판이 열린다 — **시그니처가 게이트 통과를 강제**하게 했다.
- 공개 노출면(홈·검색·RSS·사이트맵·llms.txt·공개 API·프로필·스튜디오/AI 발행 대상)은
  전부 `audience = 'site'` **화이트리스트**로 건다. 누락이 곧 유출이므로 통합 테스트
  (`tests/staff_board.rs`)가 노출면 6종을 한 번에 지킨다.
- 화면은 **URL 은 그대로 두고 크롬만 바꾼다**: `base.html` 이 `board.audience == "staff"`
  일 때 `admin/_header.html` 을 include 한다(게시판 목록·글보기·글쓰기 모두 `board` 를
  컨텍스트에 담고 있어 한 곳에서 갈린다). 진입점은 관리 헤더의 "내부 게시판" 드롭다운 —
  `page_context` 가 **내가 들어갈 수 있는 것만** 담는다(D-048 "보이는 메뉴 = 쓸 수 있는 메뉴").

**대안 기각 — `/admin/board/{slug}` 미러 라우트**: 목록만이 아니라 글보기·글쓰기·댓글·
첨부·추천까지 전부 미러링해야 하고, 템플릿의 `/post/{id}` 링크가 전부 분기해야 한다.
얻는 것은 주소창의 `/admin` 접두사 하나뿐이라 값어치가 없었다.

**대안 기각 — 별도 "내부 게시판" 테이블/컨텍스트**: 글·댓글·첨부·알림·포인트·검색을 통째로
복제하게 된다. 필요한 차이는 **누가 들어오는가**와 **어디에 노출되는가** 둘뿐이었다.

### 두 방향의 뒤집힘을 모두 막는다

저장된 값의 해석(`Audience::parse`)은 **"site 가 아니면 닫힘"** 이다 — 오탈자나 미래의 새 값이
"공개"로 열리면 알아채기 전에 이미 새기 때문이다. 그런데 이 규칙을 **폼 입력**에 그대로
적용했더니 정반대 사고가 났다: `audience` 필드를 담지 않은 부분 폼 제출 하나에
**공개 게시판이 통째로 관리자 전용으로 잠겼다**(rbac 통합 테스트가 잡았다).

그래서 폼 정규화는 `resolve_audience(submitted, current)` 로 분리했다 —
**아는 값이 왔을 때만 바꾸고, 없거나 모르는 값이면 현재 값을 유지한다.** 뒤집힘은 양방향
모두 사고이므로, 명시적 지정이 없으면 아무 일도 일어나지 않는 편이 맞다.
`staff_cap` 도 같은 이유로 `Option` 이며, 실재하는 권한 키만 저장한다(오타가 저장되면
슈퍼관리자 외에는 아무도 못 여는 게시판이 되고, 원인이 화면 어디에도 드러나지 않는다).

### 파생 사이트

사이트 정의 권한(D-164)도 `staff_cap` 에 그대로 쓸 수 있다 — 판정이 키 문자열 비교라
(`Access::has_key`) 코어가 모르는 권한도 동작한다. 슈퍼관리자는 어떤 내부 게시판이든
들어간다(아무도 못 여는 게시판이 만들어지지 않도록).

**부수 수정 — i18n 오버레이 테스트의 격리 (D-146 후속)**: 이 작업에서 추가된 단위 테스트로
실행 순서가 바뀌자 `i18n::overlay_tests` 가 간헐적으로 다른 테스트를 깨뜨리는 것이 드러났다.
전역 `OVERLAY` 에 `nav.home` 을 넣었다 지우는 사이, 같은 프로세스에서 병렬로 돌던
`translate_falls_back_lang_then_default_then_key` 가 그 값을 읽었다. 폴백 체인을 순수 함수
`lookup_chain(lang, key, overlay, core)` 로 분리해 **우선순위 검증에서 전역 상태를 걷어냈고**,
전역 배선 검증은 **코어 카탈로그에 없는 전용 키**(`__overlay_probe__…`)만 쓰도록 바꿨다 —
아무 테스트도 읽지 않는 키라 병렬 실행에 안전하다.

## D-247: 사람이 입력한 숫자는 관대하게 읽고, **못 읽으면 거부한다** (2026-08-16)

전수 검수 중 상품 등록/수정에서 나온 결함이다.

```rust
"price" => input.price = value.parse().unwrap_or(0).max(0),   // ← 조용한 0원
```

멀티파트를 손으로 파싱하는 자리라 serde 의 파싱 실패(400)를 거치지 않는다. 그래서 읽지 못한
값이 **0 으로 저장**됐다. 등록이면 0원 상품이 생기고, **수정이면 팔리던 상품의 가격이
파괴**된다 — 게다가 저장은 성공한 것처럼 보인다. 재고도 같다.

브라우저 폼은 `type="number" required` 라 정상 경로에서는 잘 드러나지 않는다. 노출면은
멀티파트를 직접 만드는 클라이언트(스크립트·앱·연동)다. 증상이 드물다는 것은 **더 늦게
발견된다**는 뜻이지 덜 위험하다는 뜻이 아니다 — 가격이 0 이 된 상품은 팔리고 나서야 보인다.

**결정 두 가지.**

1. **관대하게 읽는다** — `domain::shop::parse_amount` 가 `10,000`·`10 000`·`10,000원`·`+500`
   을 전부 10000 으로 읽는다. 화면이 천 단위 구분으로 보여 주기 때문이다(D-243). 사람이 화면에서
   본 그대로 붙여넣는 것은 실수가 아니라 자연스러운 행동이고, 그걸 서버가 못 읽을 이유가 없다.
2. **못 읽으면 0 이 아니라 `None`** — 호출부가 저장을 거부하고 `?error=number` 로 폼에 돌려보낸다.
   기존 값은 손대지 않는다. 조용한 기본값은 "실패를 성공으로 보이게" 만드는 가장 흔한 방법이다
   (D-101 이 권한 조회에서 세운 것과 같은 원칙 — 뭉개지 말고 드러낸다).

`₩10,000` 처럼 **앞에** 붙는 통화 기호는 일부러 거부한다. 뒤의 `원` 과 달리 표기가 갈리고
(`$`·`¥`·`₩`), 통화 변환을 암시하게 된다 — 원 단위 정수만 다루는 도메인이 감당할 범위를 넘는다.

**적용 범위**: 손으로 파싱하는 곳은 상품 등록/수정 한 곳뿐이었다. 나머지 금액·수량 폼은
`Form<T>` 라 serde 가 400 으로 거부하므로 조용한 0 이 생기지 않는다.

## D-248: 관리자 목록 조회를 헬퍼 하나로 + 캡차 전역 설정을 프로세스 밖까지 잠근다 (2026-08-16)

전수 검수 3단계(중복·일관성)에서 나온 두 가지다.

### 1. `search_page` — 여덟 화면이 반복하던 여섯 줄

D-043 이 페이지네이션 **계산**(`paginate`)과 템플릿(`partials/pager.html`)은 공통화했지만,
**조회**는 화면마다 손으로 썼다. COUNT 조회 → `paginate` → 목록 조회에
`.bind(&q).bind(&like).bind(pager.per_page).bind(pager.offset)`. SQL 은 화면마다 다르지만
바인딩 규약과 순서는 하나였고, 그래서 새 목록을 만들 때마다 그 규약을 기억해 다시 써야 했다.

```rust
let (rows, pager) = search_page::<Row>(&pool, count_sql, list_sql, &q, params.page).await?;
//  count_sql: $1 = 검색어, $2 = %검색어%
//  list_sql : + $3 = LIMIT, $4 = OFFSET
```

`%` 를 씌우는 것도 헬퍼 안으로 들였다 — 호출부마다 만들다 보면 한 곳쯤 어긋난다.

**규약에 맞는 6곳만 옮겼다.** 상품 목록(카테고리 필터가 `$3`)·주문 목록(상태 필터가 `$1`)·
게시물 관리(게시판 id 가 `$1`)는 파라미터 배치가 달라 **그대로 뒀다** — 헬퍼에 맞추려고 SQL 을
비트는 것은 공통화가 아니라 전가다. 헬퍼는 다수파를 위한 것이고, 소수파는 손으로 쓰는 편이 정직하다.

### 2. 캡차 전역 설정 — 프로세스 안 잠금만으로는 부족하다

전체 테스트에서 friends 계열이 간헐적으로 `strong 없음` 으로 죽었다. 원인은 `captcha.rs` 가
`site_settings.captcha_provider` 를 `image`/`turnstile` 로 바꾸는 창에 **다른 테스트 파일의
회원가입**이 들어와, 산술 캡차를 기대한 파싱이 실패한 것이다.

captcha.rs 는 이미 `GATE`(tokio Mutex)로 자기들끼리 직렬화하고 원복도 했다. 그런데 cargo 는
**테스트 파일마다 별도 프로세스**를 병렬로 돌린다 — 프로세스 안 잠금은 프로세스 밖에 아무 효력이 없다.
이 저장소엔 이미 그 해법(advisory lock `LOCK_*`)이 있었고, `captcha_provider` 만 목록에서 빠져 있었다.

읽기/쓰기를 나눈 것이 요점이다:

- 프로바이더를 **바꾸는** 쪽(`captcha.rs`) → `pg_advisory_lock`(배타)
- 프로바이더를 **읽어 쓰는** 쪽(회원가입 헬퍼) → `pg_advisory_lock_shared`(공유)

전부 배타로 잠그면 거의 모든 테스트가 회원가입을 하므로 스위트가 통째로 직렬화된다.
공유 모드면 가입끼리는 병렬을 유지한 채 설정 변경 구간만 갈라진다.

## D-249: 크레이트 루트는 컴포지션 루트만 — lib.rs 1330줄을 넷으로 (2026-08-16)

전수 검수 4단계(구조). 84,339줄 중 100줄 넘는 함수는 9개뿐이라 "큰 파일 = 나쁜 파일"이
성립하지 않았다. 그래서 **줄 수가 아니라 섞인 관심사의 수**로 골랐다.

`lib.rs` 는 네 가지를 한꺼번에 하고 있었다: 의존성 컨테이너(`AppState`)·확장점(`SiteHooks`)
정의, 프로세스 기동(`run`), 라우터 조립(`build_app`), 템플릿 병합·핫스왑. 크레이트를 처음 여는
사람이 "이 라이브러리가 무엇을 조립하는가"를 보려면 1330줄을 스크롤해야 했다.

| 파일 | 줄 | 맡는 일 |
|---|---|---|
| `lib.rs` | 1330 → **317** | 컴포지션 루트 — AppState/SiteHooks + 모듈 선언·재수출 |
| `startup.rs` | 505 | `run()`, 로깅 초기화, 워커 스폰, 종료 신호 |
| `app.rs` | 343 | `build_app()` — 라우터·미들웨어 계층 |
| `templating.rs` | 212 | 코어+오버레이+테마 병합, 핫스왑 |

`startup` / `app` 을 가른 것이 이 분해의 요점이다. **워커는 전부 `run()` 이 소유하고
`build_app()` 은 라우터만 조립한다**(D-034/D-100)는 규칙이 한 파일 안에 있을 때는 주석으로만
존재했는데, 파일이 갈리면서 구조가 그 규칙을 말하게 됐다.

`reserve.rs`(838) 는 포트/인메모리/Redis 세 층이 겹쳐 있어 `reserve/{mod,in_memory,redis_store}.rs`
로, `handlers/social.rs`(807) 는 로그인 흐름과 **가입 확인 흐름**(한 번 더 묻는 구간 — 재인증
유효시간·닉네임 중복 등 규칙이 따로 붙는다)이 겹쳐 `social/{mod,confirm}.rs` 로 갈랐다.

**그대로 둔 것**도 결정이다. `handlers/api/public/openapi.rs`(699줄 단일 함수)는 OpenAPI 스펙
리터럴이라 쪼개면 오히려 읽기 어려워지고, `book/prompts.rs`(1162)는 프롬프트 문서라 한 곳에
모여 있는 편이 낫다. 큰 파일이 곧 결함은 아니다 — **섞였을 때만** 결함이다.

기존 경로(`ondol_core::run`·`build_app`·`build_tera`·`reserve::InMemoryReservationStore` …)는
루트에서 재수출해 파생 사이트와 테스트가 한 줄도 바뀌지 않는다.

분해 도중 `cargo check` 는 통과하는데 `--all-targets` 가 깨지는 일이 있었다 — `reserve` 의
테스트가 인메모리 구현의 비공개 메서드(`hold_seat_at`)를 쓰고 있었다. 테스트를 검증 대상 옆
(`in_memory.rs`)으로 옮겨 해소했다. **테스트는 그것이 검증하는 코드와 같은 파일에 산다**는
규칙이 파일을 가를 때 자동으로 지켜지지는 않는다는 점을 기록해 둔다.

## D-250: 주문 API의 2N 쿼리와 무제한 품목 + FK 커버링 인덱스 보강 (2026-08-16)

전수 검수 5단계(성능). 루프 안 쿼리 84곳 중 **대부분은 결함이 아니었다** — 워커의 배치 처리는
건별로 도는 것이 의도다(부분 실패를 격리해야 하므로). 요청 경로만 남기니 17곳이었고, 그중
쓰기 루프(소량·유한)를 빼면 실제 문제는 하나였다.

### 주문 API — 품목마다 2쿼리, 그리고 품목 수 무제한

`POST /api/v1/shop/orders` 가 줄마다 상품 조회 + 옵션 존재 확인을 돌아 **2N 쿼리**가 나갔다.
게다가 `items` 개수에 상한이 없었다 — 1000개를 보내면 2000쿼리다. 이건 성능이 아니라
**DoS 표면**이다. 웹 체크아웃은 장바구니 UI가 자연히 규모를 제한하지만, 외부 API는 그 UI를
거치지 않는다.

두 가지를 나눠 고쳤다.

1. **상한은 도메인에** — `MAX_ORDER_LINES = 100`, `DraftOrder::new` 가 강제한다.
   `Quantity::MAX` 가 한 줄의 상한이듯 줄 수의 상한도 도메인의 몫이고, 웹·API가 같은
   유스케이스를 지나므로(D-035) 한 곳에서 막으면 둘 다 막힌다.
2. **조회는 한 번에** — `WHERE id = ANY($1)` 두 번으로 읽고 판정은 메모리에서. 판정 순서를
   그대로 두어 오류 응답은 예전과 같다.

새 오류를 `PlaceFailure::TooManyLines` 로 표현하자 **컴파일러가 처리 안 된 두 곳을 정확히
지목**했다(웹·API 핸들러). 사용자가 나눠 주문하면 풀리는 상황이므로 500이 아니라 400 안내로
매핑했다 — D-153이 `AmountTooLarge` 에 대해 내린 것과 같은 판단이다.

### FK 커버링 인덱스 4건 (0017의 후속)

자식 테이블의 FK 열에 인덱스가 없으면 **부모 행을 지울 때마다 자식 전체를 스캔**한다.
0017 이후에 생긴 테이블들이 빠져 있었다:

| 열 | 언제 아픈가 |
|---|---|
| `chat_push_deliveries.message_id` | 채팅 보존 워커(D-205)가 오래된 메시지를 **대량 삭제** — 건마다 풀스캔 |
| `chat_invite_uses.user_id` / `chat_invites.created_by` | 회원 탈퇴·삭제 |
| `users.signup_client_id` (D-172) | api_clients 삭제 시 users 전체 |

FK 인덱스 누락은 평소엔 조용하다가 **삭제할 때만** 드러나서, 운영 중에 발견되면 이미 늦다.
누락 여부는 카탈로그 질의로 기계적으로 확인할 수 있다(`pg_constraint` × `pg_index`).

## D-251: `| safe` 출력에 이스케이프하지 않은 변수를 이어붙이지 않는다 (2026-08-16)

전수 검수 6단계(템플릿 146개). 반복 블록은 대부분 테이블 닫는 태그 같은 구조적 보일러플레이트라
뽑아낼 값어치가 없었다. 대신 `| safe` 48곳을 전수로 봤다.

대부분은 안전했다 — 본문(`post.content`)은 ammonia 로 정화되고(D-008), 검색 하이라이트는
**이스케이프 후** `<mark>` 를 넣는다(D-022). 문제는 문구에 링크·강조를 끼우는 관용구였다:

```jinja
{{ t(key="...") | replace(from="{group}", to='<strong>' ~ promo_progress.target_group ~ '</strong>') | safe }}
```

그룹 이름은 운영자 입력이다. 권한을 위임받은 스태프(`roles` 캡)가 스크립트를 넣으면
**다른 관리자 화면에서** 실행된다 — 권한 상승 경로다. D-147 이 동의 화면(앱 이름)에서 이미
같은 이유로 고쳤는데, 같은 패턴이 다른 화면에 남아 있었다.

**두 번 반복된 결함은 규칙으로 만든다.** `handlers::render` 에 정적 게이트를 뒀다 —
`| safe` 가 있는 줄에서 `~` 로 이어붙인 변수가 `| escape` 를 거치지 않았거나 `_esc` 관용구가
아니면 테스트가 실패한다. 게이트를 켜자 손으로 찾은 1건 외에 **2건이 더 나왔다**
(`active_theme`, `queue_pending`).

`queue_pending` 은 숫자라 위험하지 않지만 **예외를 두지 않고 이스케이프했다**. 예외 목록이
생기는 순간 "이건 왜 예외인가"를 매번 판단해야 하고, 그 판단이 한 번 어긋나면 게이트가 없느니만
못하다. 숫자에 escape 를 거는 비용은 0이다.

게이트가 실제로 잡는지도 확인했다 — 이스케이프를 되돌리자 정확히 그 줄을 지목하고 실패했다.

## D-252: 정리 전수조사 — 지울 것이 거의 없었다는 것도 결과다 (2026-08-16)

"불필요한 주석·파일·코드 삭제"를 전 코드에 적용하려고 전수 조사했다. 결과부터:

| 검사 | 결과 |
|---|---|
| 주석 처리된 죽은 코드 | 0건 |
| 디버그 흔적(`dbg!`·임시 `println!`) | 0건 (기동 콘솔 출력은 D-027 의도) |
| 미사용 템플릿 | 0건 (126개 전부 참조) |
| 미사용 의존성 | 0건 (41개 전부 사용) |
| 고아 정적 자산 | 0건 |
| 미사용 pub 항목 | 8건 → 실제 **1건** |
| 미사용 i18n 키 | 84건 → 실제 **5건** |

### 정적 grep 이 거짓말을 하는 두 지점

**i18n 키 84건 중 79건은 사용 중이었다.** `cap.*`·`adm.audit_act.*`·`shop.status.*` 는
`format!("cap.{}", …)` 로, `social.*` 는 템플릿 `t(key="social." ~ provider)` 로 **조립**된다.
문자열이 소스에 통째로 등장하지 않을 뿐이다. 그대로 지웠다면 화면에 키 원문이 떴을 것이다.

**미사용 pub 항목 8건 중 7건은 의도적 보존이었다.** 3건은 `#[deprecated]` 유예 중이고
(D-081: 표시 후 *다음 릴리스부터* 제거 가능 — 마지막 릴리스 v0.1.1 이 표시 시점보다 앞서므로
아직 때가 아니다), 2건은 앱(`rules.ts`)·OIDC 와 맞추는 계약 상수, 2건은 문서화된 도메인 상수다.

### 실제로 한 일

1. 추적되던 `.DS_Store` 제거 + `.gitignore` 보강
2. **오래된 경로 참조 주석 7건 정정** — D-249 에서 `social.rs`·`lib.rs` 를 분해했는데 다른
   파일의 주석이 옛 경로를 가리키고 있었다. 코드를 옮길 때 주석은 따라오지 않는다
3. 미사용 `Conversation::kind_enum()` 삭제
4. 검증된 미사용 i18n 키 5개 삭제(세 언어 동시 — 파리티 게이트가 강제한다)

### 미사용 i18n 키 게이트는 만들지 않는다

만들 뻔했지만 접었다. 오탐이 84건 중 79건이라 예외 목록이 본체보다 커지고, 그 목록을 관리하는
비용이 "쓰이지 않는 문자열 몇 줄"보다 크다. 게다가 예외 목록은 시간이 지나면 아무도 검토하지
않아, 게이트가 있다는 착각만 남는다. 미사용 키는 **해롭지 않다**(용량뿐) — 반면 잘못 지운 키는
화면에서 즉시 드러난다. 비대칭이 반대인 문제에는 게이트를 걸지 않는다.

## D-253

**2026-08-16 · SNS 마케팅 (Phase 1) — 관리자에서 채널로 내보내는 파이프라인**

설계 문서는 `docs/SOCIAL-PUBLISHING.md`(PRD, 화면 목업은 `SOCIAL-PUBLISHING-MOCKUP.html`).
이번 커밋은 그중 **Phase 1**만 구현한다 — 텔레그램·디스코드, 수동 작성, 즉시/예약 발행,
분류별 재시도, 캘린더·목록·상세·채널 계정 화면.

### 결정

**1. 새로 만든 것은 어댑터·큐·화면뿐이다.** 아웃바운드 전송에 필요한 부품이 이미 다 있었다:
큐/재시도는 `api_webhook_deliveries`, claim/좀비회수는 `mail_queue`, 자격증명 암호화는
`crypto.rs`(D-071), 주기 실행은 `spawn_periodic`, SSRF 방어는 웹훅의 `webhook_url_is_safe`.
스키마도 그 두 큐의 모양을 그대로 따랐다.

**2. 재시도 여부는 어댑터가 아니라 오류 분류가 정한다.** `domain::social::classify`가
`Transient`(네트워크·5xx·**429**) / `Auth`(401·403) / `Invalid`(그 외 4xx)로 나눈다.
SNS API는 **재시도하면 안 되는 실패**가 흔하고, 죽은 토큰으로 계속 두드리면 계정이 잠긴다.
429를 Transient로 둔 것이 중요하다 — 한도 초과는 잘못이 아니라 타이밍이고, 실패로 확정하면
그 홍보는 그냥 사라진다.

**3. 채널별 문구는 발행 시점이 아니라 큐 적재 시점에 확정한다**(`social_deliveries.rendered_body`).
발행 때 잘라내면 무엇이 나갔는지 아무도 모른다. 그래서 화면 미리보기와 큐 적재가
**같은 함수**(`domain::social::render`)를 쓴다 — 갈라지면 미리보기가 거짓말이 된다.
링크는 절대 자르지 않는다(잘린 링크는 죽은 링크고, 그러면 그 발행이 통째로 무의미하다).

**4. 권한을 둘로 가른다.** 작성·발행은 `Capability::Promo`, **채널 자격증명 화면만
`Capability::Settings`**. 이 분리가 없으면 실무에서 벌어지는 일이 정해져 있다 —
외주 마케터에게 회사 SNS 계정 비밀번호를 알려주고, 계약이 끝나도 그 비밀번호는 남는다.
토큰을 시스템이 쥐고 작성자는 "보낼 수만 있는" 구조가 이걸 없앤다. 통합 테스트가 지킨다.

**5. 자격증명은 평문으로 저장하지 않고 화면으로 되돌려 보내지도 않는다.**
`APP_SECRET`이 없으면 **저장 자체를 거부**한다 — 조용히 평문으로 흐르면 암호화 약속이 깨진다.
오류 문자열에서도 봇 토큰·웹훅 URL을 가린다(`last_error`가 관리 화면에 그대로 표시되므로,
안 가리면 암호화한 의미가 사라진다).

**6. 디스코드는 호스트를 못박는다.** SSRF 검증만으로는 부족하다 — 임의 URL로 POST를 보낼 수
있게 두면 이 기능이 **서버를 통한 요청 발사대**가 된다. `discord.com` 계열 웹훅 경로만 허용하고,
등록 시 1차 검증 + 전송 시 재검증(DNS 리바인딩)한다.

**7. 부분 실패는 성공으로 덮지 않는다.** 전달 하나라도 실패하면 글 전체를 `failed`로 둔다.
부분 성공을 `done`으로 덮으면 실패가 화면에서 사라지고, 사라진 실패는 아무도 고치지 않는다.

**8. 홈은 목록이 아니라 캘린더다.** 마케터의 질문은 "무엇이 있나"가 아니라 "언제가 비었나"이고,
공백(사흘 내내 아무것도 안 나감)과 중복 발행은 목록 화면에서 보이지 않는다. 실패도 별도
화면이 아니라 그 날짜 칸에 점으로 찍는다 — 실패를 보러 다른 화면에 갈 사람은 없다.

**9. 발행 전 점검은 막지 않고 확인만 요청한다.** 첫 줄 길이·해시태그 과다·채널별 초과를
짚어 주되 차단은 없다. 의도적 예외는 항상 있고, 막히면 사용자는 시스템 밖에서 일하기 시작한다.

**10. 어댑터·워커의 진단 메시지는 영어로 통일한다.** 채널 API 응답(영어)과 섞여 `last_error`에
저장되는 자리라, 한국어를 섞으면 문장이 반씩 갈린다. i18n 규칙의 "API 메시지는 영어 고정"과
같은 취급이다(D-093). 사용자에게 보이는 화면 문구는 전부 카탈로그 키(84개, 3언어).

### 함께 바뀐 것

- 테스트 공용 설정의 `app_secret`을 빈 값에서 실제 값으로 — 빈 값이면 "암호화 없이 도는"
  경로만 검증하게 되어, 실제 운영과 다른 길을 지키고 있었다.
- `AuditAction::SocialAccountChange` 추가. **자격증명 조작만** 감사 대상이다
  (발행 자체는 `social_posts.author_id`로 충분하다).
- `LIFECYCLE.html`에 SNS 발행 워커 추가 (D-039).

**11. 최상위 모듈 이름은 `socialpub`이다.** `handlers::social`이 이미 **소셜 로그인**(D-087)이라,
`crate::social`을 SNS 발행에 쓰면 한 코드베이스에서 `social`이 두 가지를 뜻하게 된다.
지금이 바꾸기 가장 싼 시점이다 — 파생 사이트가 참조하기 시작하면 비파괴 원칙(D-081)상 못 바꾼다.
(`domain::social`은 그대로 뒀다 — domain 네임스페이스에는 소셜 로그인이 없어 모호하지 않다.)

### 유의

`social.*` i18n 네임스페이스는 **소셜 로그인**(D-087, `social.google`/`kakao`/`naver` —
`t(key="social." ~ provider)`로 조립)과 겹친다. provider 이름이 고정 집합이라 충돌하지
않지만, 새 키를 넣을 때 provider와 같은 이름은 피할 것.

### 브라우저 검증에서 드러난 것 — 테스트가 전부 통과해도 화면은 깨질 수 있다

1208개 테스트가 전부 통과한 상태에서 **화면은 깨져 있었다.** 원인은 하나였다:
**존재하지 않는 CSS 클래스를 만들어 썼다**(`admin-form`·`help`·`alert`·`inline-check`·`badge-danger`).
`.form` 이 없으니 `label { display:block }` 이 안 걸려 폼 전체가 한 줄로 늘어붙었다.
관리자 화면의 실제 규약은 `.form` + label 로 감싸기 + `<small class="desc">` + `<p class="error">` 다.
**새 화면을 만들 때는 쓰려는 클래스가 `static/style.css` 에 실제로 있는지 먼저 확인할 것.**

함께 드러난 것:

- **`common.detail` 키가 없어 화면에 `COMMON.DETAIL` 이 그대로 떴다.** 렌더는 성공한다
  (폴백이 키를 돌려주므로) — 그래서 어떤 테스트도 잡지 못했다.
  → **게이트 신설**: `templates_never_reference_a_missing_key`. 런타임 조립 키
  (`t(key="social.kind." ~ a.kind)`)는 접두사로 시작하는 키가 하나라도 있으면 통과시킨다.
  뮤테이션으로 검증했다. 반대 방향(미사용 키)에 게이트를 안 만든 것(D-252)과 상충하지 않는다 —
  이쪽은 오탐이 거의 없고 놓치면 사용자 화면에 바로 드러난다. **비대칭이 반대다.**
- **`.form` 선택자에 `input[type="url"]`·`datetime-local` 이 빠져 있었다**(코어의 기존 누락).
  그 타입만 스타일 없이 렌더된다. 이번에 보완했다.
- 캘린더에 요일 머리가 없었다("언제가 비었나"를 읽으려면 요일이 보여야 한다). `common.wd_*` 추가.

### 추가 구현 — AI 초안 연결 (§12)

Phase 1 이후 같은 세션에서 이어 붙였다. **새로 만든 설정은 없다** — `ai_assignments`(용도별 모델
배정)에 용도 키 `social` 을 하나 더한 것이 전부다. `/admin/ai` 에 "SNS 마케팅" 항목이 생기고,
**배정이 없으면 작성 화면에 AI 블록 자체가 뜨지 않는다**(파생 사이트에 LLM 사용을 강제하지 않는다 — D-026).

1. **AI는 초안 생성기이지 최종본 생성기가 아니다.** 3안을 만들고 사람이 "이 안 쓰기"를 눌러야
   본문에 들어간다 — **자동 삽입하지 않는다**. 품질 때문이기도 하지만(AI는 우리 브랜드 톤도
   지금의 사회적 맥락도 모른다), **3안을 놓고 고르는 행위 자체가 훈련**이기 때문이다.
   1안을 바로 채워 넣으면 사용자는 아무것도 배우지 않는다(§11-5의 역설).
2. **환각은 숫자로 잡는다.** SNS 문구는 짧아서 "30% 할인"이 "50% 할인"이 되면 그건 오탈자가
   아니라 사고다. 우리는 원본을 쥐고 있으므로(주제·기존 문구·링크) 프롬프트에 근거로 싣고,
   **생성 결과에 근거에 없는 숫자가 있으면 그 안에 경고를 단다**(`domain::social::invented_numbers`,
   순수 함수 + 테스트 5개). 근거가 없으면 대조할 수 없다는 사실도 화면에 표시한다 — 숨기지 않는다.
3. **쿼터가 걸린 경로**(`resolve_writer_metered`, D-149)를 쓴다. 사람이 유발한 호출이므로
   한 사람이 하루치를 다 태우지 못한다. 쿼터 초과는 조용히 실패하지 않고 화면에 뜬다.
4. **`origin`(manual|ai_edited|ai_asis)을 기록한다.** §9의 유입 집계와 붙이면 "AI 초안이 실제로
   성과가 좋은가"를 **우리 데이터로** 답할 수 있다. 좋다고 주장하지도, 나쁘다고 배제하지도 않고
   재서 보여주는 것이 이 시스템이 AI에 대해 취할 수 있는 가장 정직한 태도다.
   폼 값은 화이트리스트로 거른다 — 모르는 값은 `manual` 로 떨어진다(집계 오염 방지).
5. **`generate_json` 으로 받되 파싱 실패를 대비한다.** 스키마 미지원 프로바이더에서는 일반
   생성으로 폴백하므로 JSON이 아닐 수 있다. 그때는 줄/문단 단위로 끊는다 — 폴백 경로에서
   화면이 비면 "AI가 안 된다"로 보이지만 실제로는 파싱만 실패한 것이다.

**테스트 격리**: `ai_assignments` 는 `purpose` 가 UNIQUE 인 **전역 설정**이라 배정을 건드리는
테스트끼리 서로의 전제를 무너뜨린다. 기존 `LOCK_AI_ASSIGNMENTS` advisory lock 으로 직렬화했다
(D-248 의 캡차 설정과 같은 문제였다).

### 배정 안내로 전환 — "지정했는데 왜 안 보이나"를 없앤다

사용자가 실제로 겪은 실패: `/admin/ai`에서 SNS용 모델을 배정했다고 생각했는데(다른 용도만
배정돼 있었다) 작성 화면에 AI 블록이 통째로 없었다. 원인은 두 겹이었다.

1. **미배정 시 블록을 숨겼다.** 배정 여부를 "있음/없음"으로만 다뤄, 없으면 조용히 사라졌다.
   → **블록은 항상 뜨고**, 미배정이면 버튼 대신 "AI 모델이 배정되지 않았습니다 → AI 모델 관리"
   안내로 바꿨다. 스크립트도 요소가 없을 때 예외를 던지지 않게 `social_ai_assigned`로 가드.
2. **조회 오류를 `.ok().flatten()`으로 삼켰다.** 배정 없음과 조회 실패가 화면에서 구분되지
   않았다. → `match`로 갈라 오류는 `tracing::warn!`으로 남긴다(D-101 — 조용히 삼키지 않는다).
3. **AI 모델 관리 화면에서 SNS 항목의 배정 상태가 드롭다운을 열어야만 보였다.** →
   라벨 옆에 배정/미배정 배지를 붙였다(`badge` / `badge.is-fail` — `badge-danger`는
   존재하지 않는 클래스라 다시 쓸 뻔했다, 이전 세션의 같은 실수). 다른 9개 용도 행은
   이번 범위가 아니라 건드리지 않았다.

회귀 테스트를 갈았다: `the_ai_button_appears_only_when_a_model_is_assigned` →
`unassigned_ai_shows_guidance_instead_of_disappearing` — 미배정이어도 `social-ai` 블록은 있고
`/admin/ai` 링크가 보이며, `ai-topic` 입력창만 없는 것을 확인한다.

### 배정 자체가 저장되지 않았다 — 화이트리스트 갱신 누락

위 안내 개선 직후 실사용에서 또 걸렸다: SNS 항목을 배정해도 **저장 자체가 안 됐다.**
`handlers/ai/models.rs::ai_assign`이 유효한 `purpose`를 하드코딩된 화이트리스트로 검증하는데,
`social`을 그 목록에 추가하지 않았다 — 폼을 제출하면 **오류 없이 `/admin/ai`로 조용히
리다이렉트**만 됐다. 배정 없음(정상 상태)과 저장 실패(버그)가 화면에서 구분되지 않았다.

화이트리스트에 `"social"`을 추가했다. 그리고 이 종류의 실수가 또 나지 않도록
`social_purpose_assignment_actually_persists` 통합 테스트를 추가했다 — 배정 폼을 제출하고
DB에 실제로 반영됐는지 확인한다. **뮤테이션으로 검증**: 화이트리스트에서 `social`을 다시
빼 보니 이 테스트가 정확히 실패했다(`assigned != Some(pid)`). 새 용도를 추가할 때는
① `ai_assign`의 화이트리스트 ② 이 테스트 두 곳을 함께 고쳐야 한다.

### 이름 변경 — "SNS 홍보 초안" → "SNS 마케팅" (`aim.social`)

AI 모델 관리 화면의 용도 라벨을 사용자 요청으로 바꿨다. "홍보 초안"은 그 용도가 하는 일
(초안 3개 생성)을 설명하려던 이름이었지만, 실제로는 어색하게 읽혔다. 카탈로그 값만 바꿨고
`social.*`(작성 화면·캘린더 등 기능 전체의 라벨)는 건드리지 않았다 — 요청이 AI 모델 관리
화면의 그 항목 하나였고, 범위를 넓히면 검증 안 된 다른 문구까지 바뀐다.

### 검수 (같은 세션, 기능 완성 후)

기능을 다 만든 뒤 일관성·보안·상태정합성·테스트·문서·화면 순으로 훑었다. **테스트 1219개가
전부 통과하는 상태에서 실제 결함 3건이 나왔다** — 전부 워커의 상태 전이였고, 그때까지 테스트가
화면·권한·저장에만 있었지 **워커 전이를 검증하는 것이 하나도 없었다.**

1. **비활성 채널의 전달이 좀비가 됐다.** 워커는 `a.is_active` 로 걸러 집지 않는데, 걸러진 전달은
   영원히 `pending` 이고 `settle_posts` 도 글을 확정하지 못해 글이 영원히 `publishing` 에 갇혔다.
   화면에는 "발행 중"으로 멈춘 채였다. → `fail_undeliverable` 단계를 추가해 **실패로 확정**한다.
   채널을 껐다는 건 "이리로 보내지 마라"이므로 그 발행은 실패한 것이 맞고, 실패로 확정돼야
   화면에 드러나 운영자가 채널을 켜고 재시도할 수 있다(§4-1: 조용한 좀비보다 명시적 실패).
2. **취소한 글을 재시도하면 영원히 안 나갔다.** `cancel` 은 글을 `draft` 로 되돌리는데 `retry` 는
   `status='failed'` 인 글만 되살려서, 전달만 `pending` 이 되고 글은 `draft` 에 남았다
   (워커는 `publishing` 인 글만 집는다). → `retry` 의 조건을 `IN ('failed','draft')` 로 넓혔다.
3. **전달이 0건인 글이 '발행 완료'가 됐다.** 계정을 지우면 CASCADE 로 전달이 사라지는데,
   `settle_posts` 의 `NOT EXISTS(pending|sending)` 가 참이 되어 `done` 으로 확정됐다.
   아무 데도 안 보낸 글이 발행 완료로 남으면 기록이 거짓말을 한다. → `AND EXISTS(전달 존재)` 추가.

세 건 모두 회귀 테스트로 고정했다(`a_disabled_channel_fails_...`, `retrying_a_canceled_post_...`,
`a_post_with_no_deliveries_...`). 워커는 `TestApp.state` 로 직접 호출한다(mail/studio 선례와 동일).

추가로 **UI 정직성 2건**을 더 고쳤다:

4. **취소가 "요청 오류"로 표시됐다.** `cancel` 이 `failure_kind='invalid'` 로 남겨서 화면에
   "요청 오류 — 내용을 고쳐야 합니다"가 떴다. 취소는 **운영자가 의도한 행동**이지 오류가
   아니고, 고칠 내용도 없다. → `domain::social::CANCELED` 상수 + `social.failure.canceled`
   문구로 갈랐다. `Failure` **열거에는 넣지 않았다** — 취소는 전송 실패가 아니라 사람의
   결정이라, 분류에 섞으면 "재시도해야 하는가"에 답할 수 없는 값이 하나 끼어든다.
5. **연결 테스트 메시지가 기본 언어로 고정돼 있었다.** 이 메시지를 실제로 받는 사람은
   버튼을 누른 **운영자 자신**인데, `DEFAULT_LANG` 고정이라 영어/일본어로 쓰는 운영자가
   한국어 메시지를 받았다. → `ui_lang` 을 따르게 했다(메일이 "보낸 사람의 언어"를 쓰는 D-151과 같은 이유).

**보안·XSS·SQL·권한은 문제 없었다**: social 템플릿에 `| safe` 0건(전부 자동 이스케이프),
SQL 전부 바인딩, 자격증명은 화면 컨텍스트에 오르지 않으며, 13개 라우트 전부 시그니처에 가드가
있고 작성=`Promo` / 자격증명=`Settings` 로 갈려 있다.

### AI 모델 관리 행의 일관성

SNS 행에만 배정 상태 배지를 달고 버튼을 `btn-sm`(하위 항목용)으로 둬서, **최상위 용도인데
하위 항목처럼 보이고 혼자 튀었다.** 배지를 걷고 버튼을 `btn-sm btn-primary`(다른 최상위 용도와
동일)로 맞췄다. 배지를 넣었던 이유("지정했는데 왜 안 보이나")는 화이트리스트 버그가 진짜 원인이었고
그건 이미 고쳤으므로, 이제 SNS만 특별대우할 근거가 없다. 함께 미사용이 된 `aim.assigned` 키는 삭제.

### 월간 캘린더 + E2E

**월간 뷰 추가.** 주간만으로는 "이번 주 밖의 일정"이 안 보여서, 캠페인 단위로 생각하는
마케터(§4-2)에게는 시야가 너무 좁았다. 두 뷰는 **같은 `Day` 구조·같은 템플릿·같은 조회 함수**를
쓰고 격자의 시작과 칸 수만 다르다 — 뷰마다 자료구조를 따로 두면 한쪽만 고치는 실수가 나고,
그러면 두 뷰가 서로 다른 사실을 보여준다.

- 격자 계산(`month_grid`)은 순수 함수로 분리해 단위 테스트를 붙였다: **항상 7의 배수**(35/42),
  **말일이 격자 밖으로 밀려나지 않음**(그러면 그날 예약이 화면에서 사라진다), 잘못된 월(13월 등)에도
  패닉하지 않음. `parse_year_month`·`prev/next_month`도 경계(연 넘김)까지 고정했다.
- **주 시작 요일을 주간과 공유**한다(월요일). 열이 어긋나면 사용자가 요일을 잘못 읽는다 —
  단위 테스트와 E2E 양쪽에서 확인한다.
- 앞뒤 달에서 물고 온 칸은 흐리게, 월간의 빈 칸 힌트는 hover 시에만 — 42칸에 "비어 있음" 문구가
  반복되면 격자가 글자로 뒤덮인다.

**E2E는 좁게 넣었다**(`e2e/tests/social.spec.ts`, 3개). 판단 기준은 "깨졌을 때 조용한가"다.
HTMX 미리보기·캘린더 클릭은 깨지면 화면에 즉시 드러나므로 E2E 없이 둔다. 반면
**AI 3안 채택 → `origin='ai_edited'`** 는 순수 프런트 동작이라 서버 테스트가 닿지 못하고,
깨져도 글은 멀쩡히 발행되며 `origin` 만 조용히 `manual` 로 남는다 — 몇 달 뒤 §12-4의 성과 비교를
하려 할 때 데이터가 전부 비어 있는 것을 발견하게 되는 종류다. 그래서 이것만 E2E로 고정했다.
(SNS 전반에 E2E를 까는 것은 미뤘다 — Phase 2에서 캠페인·승인·자동화로 화면이 크게 바뀐다.)

### 명칭 통일 — "SNS 홍보" → "SNS 마케팅" (전면)

앞서 AI 모델 관리 화면의 용도 라벨만 바꿨더니(`aim.social`) 다른 화면은 "SNS 홍보"로 남아
**같은 기능이 두 이름으로 불렸다.** 관리 메뉴는 "SNS 홍보", AI 배정 화면은 "SNS 마케팅"이라
사용자가 둘을 다른 기능으로 읽을 여지가 있었다. 전면 통일한다.

- **화면 문구**: `social.title`(메뉴·페이지 제목) 3언어. AI 시스템 프롬프트(`social.ai_system`)도
  같은 표현으로 맞췄다 — 모델에게 주는 역할 설명이라 톤이 갈리면 결과물의 어휘도 갈린다.
- **코드 주석·문서**: 모듈 doc, 템플릿 주석, PRD·목업·ARCHITECTURE·ROADMAP.
- **바꾸지 않은 것**: 식별자(`social`·`socialpub`·`social_*` 테이블·`SOCIAL-PUBLISHING.md` 파일명)와
  **이 문서의 이름 변경 이력**. 식별자를 따라 바꾸면 마이그레이션·라우트·파생 사이트가 전부
  움직여야 하는데(D-081 비파괴) 얻는 것은 표기 일관성뿐이다. 이력은 "무엇이 무엇으로 바뀌었나"가
  그 절의 내용이므로 바꾸면 기록이 스스로를 지운다.

### 남은 범위 (Phase 2+)

캠페인·승인 흐름(검토 화면 인라인 편집 + 리비전)·자동화 규칙(L1/L2/L3)·유입 측정
(`social_referrer()` + UTM 집계)·메타 계열 채널. 전부 PRD에 설계돼 있다.
`ai_asis`(AI안을 손대지 않고 그대로 낸 경우) 판별은 아직 없다 — 지금은 채택하면 모두 `ai_edited` 다.

---

## D-254

**2026-08-16 · 풀블리드 화면은 컨테이너를 상쇄하지 않는다 — 본문 셸의 클래스를 화면이 고른다**

`/studio` 상단에 45px, 왼쪽에 66px 여백이 생겼다. 스튜디오 CSS는 한 줄도 바뀌지 않았다.

### 원인 — 상쇄는 상대의 값을 베껴 쓰는 일이다

`.studio-wrap` 은 D-070 이래 이렇게 쓰여 있었다.

```css
.studio-wrap{margin:-15px calc(-1 * clamp(16px,4vw,48px) - 1px) -20px}
```

주석까지 친절했다 — "main.container(14px 상하 패딩·clamp 좌우 패딩·1px 테두리·5px 하단 마진)를
상쇄해". 즉 **컨테이너의 실제 값 네 개를 손으로 베껴 적어 둔 것**이고, 그 값이 바뀌면 조용히 깨진다.
실제로 둘이 바뀌었다.

- **D-245** 가 헤더 아래 여백의 책임을 `--page-top` 으로 옮기면서 상단 패딩이 `14px → 60px` 이 됐다.
  `-15px` 는 그대로라 **45px** 이 남았다.
- 메인 테마가 `.container{max-width:1160px}` + `main.container{padding:… 24px …;border:0}` 으로
  덮었다. 좌우 상쇄값 `49px`(=48+1)은 이제 존재하지 않는 패딩을 겨냥하고 있었고, 폭 상한 때문에
  화면 전체를 쓰지도 못했다. 1343px 뷰포트에서 왼쪽 **66.5px**.

D-245 가 "간격을 첫 요소의 margin 이 우연히 만들고 있었다"고 지적한 것과 같은 병이다.
그때는 **값**이 흩어져 있었고, 여기서는 **값의 사본**이 다른 파일에 있었다.

### 결정 — 상속하고 되돌리는 대신, 처음부터 상속하지 않는다

`base.html` 의 본문 셸 클래스를 블록으로 연다. 기본은 지금까지와 같은 `container`.

```html
<main class="{% block main_class %}container{% endblock main_class %}">
```

자체 사이드바로 화면 전체를 쓰는 화면은 `workspace` 를 고른다. `.container` 를 아예 달지
않으므로 폭 상한·좌우 패딩·테두리·`--page-top` 이 **처음부터 걸리지 않는다** — 상쇄할 값이
없으니 베껴 쓸 값도 없다.

```css
main.workspace { display:block; width:100%; margin:0; padding:0; border:0; background:transparent; }
```

스튜디오는 `{% block main_class %}workspace{% endblock %}` 한 줄을 더하고
`.studio-wrap` 에서 음수 마진을 지웠다(`overflow-x:hidden` 만 남는다). 100vw 를 쓰지 않는다는
D-070 의 원칙은 그대로다 — 세로 스크롤바 폭이 가로 스크롤을 만들지 않는다.

### 기각안

- **`.studio-wrap` 의 상쇄값을 새 값에 맞춘다.** 30분이면 끝나고, 테마를 하나 더 만들거나
  `--page-top` 을 한 번 더 손대면 다시 깨진다. 값이 아니라 **참조 방식**이 문제였다.
- **`main.container:has(> .studio-wrap)` 으로 코어에서 무력화.** 상쇄보다는 낫지만 코어가
  특정 화면의 내부 클래스를 알아야 하고, 테마가 `main.container` 를 더 센 선택자로 덮으면
  다시 진다. 화면이 자기 셸을 **선언**하는 편이 방향이 옳다.

### 부수 효과

모바일(≤760px)에서 컨테이너 좌우 패딩은 16px 인데 상쇄는 49px 이라 스튜디오가 화면 왼쪽으로
33px 넘쳐 있었다. 같은 수정으로 함께 사라진다.

파생 사이트에 주는 확장 지점이기도 하다 — 관리 콘솔·대시보드처럼 풀블리드가 필요한 화면은
이제 `main_class` 를 고르면 되고, 코어 CSS 를 건드릴 이유가 없다.

---

## D-255

**2026-08-16 · CI e2e 5건 — 정적 게이트가 렌더를 증명하지 못했고, 헬퍼가 실패를 삼켰다**

`main` 의 e2e 잡이 5건 실패했다(138 passed). 원인은 둘이고, 둘 다 **검증이 한 칸 못 미친**
자리였다.

### ① `/admin/mail` 500 — `escape` 를 숫자에 걸었다 (4건)

`mail.spec` 2건 · `order-mail.spec` · smoke 도달성이 전부 이것 하나에서 나왔다.

D-251 이 `| safe` 앞의 이스케이프 누락을 잡는 정적 게이트를 넣으면서, 게이트가 지적한
`queue_pending` 에 이렇게 적었다.

```jinja
{% set pending_esc = queue_pending | escape %}
```

`queue_pending` 은 `COUNT(*)` 결과인 **i64** 다. Tera 의 `escape`(`escape_html`)는
`try_get_value!(…, String, value)` 로 **String 만 받는다** — 숫자를 주면 렌더가 실패하고
페이지가 500 이 된다. D-251 의 커밋 메시지는 "숫자에 escape 를 거는 비용은 0이다" 라고 적었는데,
비용은 0이 아니라 **화면 하나였다.**

`| as_str | escape` 로 고친다. 예외를 두지 않는다는 D-251 의 규칙은 유지한다 — 규칙이 틀린 게
아니라 **관용구가 틀렸다.** 게이트의 실패 메시지에 숫자용 관용구를 적어 다음 사람이 같은 자리에
빠지지 않게 했다.

배운 것은 게이트의 한계다. 이 게이트는 **소스가 escape 를 거쳤는지**만 본다(파일을 텍스트로
스캔한다). 그 소스가 렌더되는지는 보지 못하고, 보지 못한다는 사실이 통과한 초록불에 적혀 있지
않았다. 렌더를 증명한 것은 e2e 도달성 스펙이었다 — 그래서 게이트를 렌더링 테스트로 바꾸는 대신
게이트 문서에 "여기까지가 이 게이트의 범위"를 명시했다. 도구가 무엇을 못 보는지는 도구 옆에
적혀 있어야 한다.

### ② SNS 채널 등록이 조용히 거부됐다 (1건)

`social.spec` 의 실패는 `page.waitForURL` 30초 타임아웃으로, 화면은
`/admin/social/new?error=nochannel` 에 가 있었다. 정작 원인은 30초 전 **다른 함수**에 있었다.

자격증명 암호화(D-071)는 `APP_SECRET` 이 없으면 **저장 자체를 거부**한다(평문으로 흐르는 것보다
낫다 — 이 결정은 옳다). CI e2e 잡에는 `APP_SECRET` 이 없다. 그래서 `ensureSocialChannel` 의
등록이 `?error=secret` 으로 튕겼고, 채널이 없으니 작성 화면의 체크박스 목록이 비었고,
제출이 `nochannel` 로 돌아왔다. dev 머신은 `.env` 에 있어서 티가 나지 않았다 —
`DEFAULT_LANG` 이 CI 에서만 `en` 이 됐던 것과 **같은 병**이다.

- **`playwright.config.ts` 의 webServer env 에 `APP_SECRET` 을 넣는다.** CI 워크플로가 아니라
  여기다 — `DEFAULT_LANG`·`SMTP_*`·`ADMIN_INITIAL_PASSWORD` 가 이미 여기 있고, 신선한 로컬
  체크아웃도 같은 문제를 겪는다. 환경 전제는 한 곳에 모여 있어야 한다.
- **`ensureSocialChannel` 이 등록 성공을 단언한다.** 헬퍼가 실패를 삼키면 그 실패는 **다른
  테스트의 엉뚱한 타임아웃**으로 나타난다. 30초 뒤 `nochannel` 이 아니라 7초 안에
  "SNS 채널 등록 실패" 로 멈추게 했다. 셋업 헬퍼는 자기가 보장한다고 말한 것을 확인해야 한다 —
  그러지 않으면 보장이 아니라 시도다.

### 확인

`APP_SECRET=` 로 CI 조건을 재현해 새 단언이 헬퍼에서 즉시 잡는 것을 보고, 정상 환경에서
`social.spec` 3건 · `mail.spec` 2건 · `order-mail.spec` · smoke 51건이 전부 통과하는 것을 봤다.

---

## D-256

**2026-08-17 · SNS 마케팅 — PRD 정합화 + Phase 1.5~3 전체 계획 확정**

D-253이 Phase 1만 구현했는데, 이후 "다 됐다"는 전제로 여러 수정이 들어갔다. 확인해보니
`docs/SOCIAL-PUBLISHING.md`(PRD)와 실제 구현·`docs/ROADMAP.md` 사이에 드리프트가 있었다 —
ROADMAP은 맞았고 PRD가 안 고쳐져 있었다.

### 드리프트 2건 (PRD를 실제에 맞춰 정정)

**① §17이 "승인 흐름은 Phase 1(토글, 기본 OFF)"이라고 적었는데, 실제 D-253과 ROADMAP Phase 19
체크리스트는 승인 흐름·캠페인을 이미 Phase 2.5로 미뤄놓았다.** 착수 시점에 캠페인·승인·자동화
규칙을 한 번에 넣으면 "파이프라인이 실제로 도는 것을 먼저 증명한다"는 Phase 1의 목적이
흐려진다고 판단해 뒤로 미룬 것으로 보이나, 그 판단이 PRD에는 반영되지 않았다. §17의 Phase 1
문단에서 승인 흐름 문구를 빼고, Phase 2.5로 옮겼다는 각주를 남겼다.

**② §6 채널 티어표가 Slack Webhook을 "Tier A / Phase 1"로 적었는데, §17·ROADMAP·실제 구현·
화면 목업(`SOCIAL-PUBLISHING-MOCKUP.html`) 어디에도 Slack이 Phase 1에 들어간 흔적이 없다.**
목업의 채널 점 CSS(`.c-tg/.c-dc/.c-th/.c-ig`)는 텔레그램·디스코드·스레드·인스타그램 넷뿐이다.
진입 비용은 Slack이 텔레그램·디스코드와 동일(토큰/URL 하나, 심사 없음)하지만, Phase 1은
채널 수를 최소로 두고 파이프라인 자체를 증명하는 것이 목적이었다는 §17의 서술과 일치시켜
Slack을 Phase 2.5(채널 확장 배치)로 명시했다.

### 남은 페이즈 전체 계획 확정 (착수는 이후 커밋에서, D-257~D-260 예정)

| 페이즈 | 범위 | 비고 |
|---|---|---|
| **1.5** | `social_referrer()`(`ai_referrer` 동형) + UTM 집계를 overview 30일 루프에 추가 | 새 테이블 없음, 함수 하나 |
| **2** | 자동화 규칙(`social_rules`/`social_templates`) — 이벤트/일정 트리거, L1→L2, §10-5 방어 6종 전부 | **슬롯 큐는 Phase 3** — 일정 트리거(화·목 20시)는 `trigger_spec` 문자열 하나로 되지만, 슬롯 큐는 별도 테이블+재활용 후보 조회(측정 필요)가 전제라 다른 페이즈다. 둘을 같은 것으로 착각하면 Phase 2가 부풀고 Phase 3가 빈다 |
| **2.5** | 캠페인(`social_campaigns`) + 승인 흐름(`review` 상태, `social_post_revisions`, `SocialApprove` 권한) + Slack/Threads/Instagram | 메타 채널은 **앱 심사·OAuth 동의 화면을 만들지 않는다** — 운영자가 Meta 밖에서 발급받은 장기 토큰을 텔레그램 봇 토큰과 같은 자리(`AccountForm.credential`)에 붙여넣는 모델. Meta 앱 심사(1~2주, 실제 비즈니스 계정 필요)는 이 세션이 완결할 수 없는 외부 절차다 |
| **3** | 슬롯 큐·에버그린 재활용, 캠페인 전환(가입·주문) 리포트, 주간 회고, Tier D 반자동 브리지 | A/B 테스트·L3 화이트리스트 세부 확장은 **범위 밖으로 확정** — PRD 1050줄 전체에서 §17 나열 항목 한 줄 말고 설계가 전무하다. 근거 없이 구현하면 추측이 되므로 별도 설계 세션이 필요하다고 명시했다 |

### 설계 결정 두 가지 (§18 미해결 과제 중 확정된 것)

**승인 권한은 `Capability::Site`가 아니라 새 고정 변수(`SocialApprove`)로 추가한다.**
`Site(&'static str)`는 도메인 코드 주석에 "코어를 수정하지 않고" 관리 권한을 늘리는 통로라고
명시돼 있다 — 파생 사이트가 자기 권한을 추가할 때 쓰라는 확장점이다. SNS 마케팅은 코어 기능이고
Promo·Settings·Studio·Reservations가 전부 그렇게 고정 변수로 늘어난 전례가 있으므로, 같은
방식이 기존 패턴과 맞는다. `CORE` 배열이 19에서 20이 된다.

**`emit_event()`를 `handlers/api/webhooks.rs`에서 `events.rs`로 승격한다.** SNS 규칙 평가가
두 번째 소비자가 되는 시점이 D-030의 "두 번째 소비자가 경계를 증명한 뒤 추출" 원칙에 정확히
들어맞는다 — PRD §10-1이 이미 이 시점을 지목해 놓았다.

### 재확인한 재사용 지도 (구현 착수 전 조사, 중복 방지)

`socialpub::SocialChannel` trait(boxed-future, `discord.rs`가 호스트 고정+SSRF 재검증+토큰
redact의 정확한 템플릿) · `webhook_url_is_safe()`(등록 시+발송 직전 이중 호출 관례) ·
`domain::geo::ai_referrer()`(호스트 접미 매칭, `social_referrer()`가 그대로 복제할 패턴) ·
`overview.rs`의 30일 `visitor_log` 단일 패스 집계 루프(새 SQL 없이 버킷 하나 추가) ·
`mail::substitute()`(SNS 전용 템플릿 엔진 새로 안 만든다) · `setting_value(state, key, "0")`
(`wiki_require_approval`과 동일 패턴으로 `social_require_approval`) · 기존 notifications
인프라 · `pager::search_page`.

위키 승인 화면(D-038)은 참고만 한다 — 실제로 읽어보니 diff를 안 보여주고 승인/반려 시
작성자에게 알림도 안 간다. PRD §4-4가 요구하는 "diff + 알림 + 인라인 수정"은 위키에 아예
없는 것이라 새로 만들어야 한다는 것을 확인했다.

`social.google/kakao/naver` i18n 키는 소셜 로그인(D-087) 소유다 — SNS 마케팅 채널 이름에
재사용하지 않는다(D-253이 이미 남긴 경고를 재확인).

### 확인이 필요한 것 (Phase 3 착수 전 코드로 확인)

`visitor_log`가 리퍼러 호스트만 남기는지, UTM이 붙은 전체 쿼리스트링도 남기는지 아직
확인하지 않았다. 후자가 없으면 "채널별 유입 수"는 되지만 "이 세션이 어느 캠페인이었나"는
못 잇는다 — 이 경우 캠페인 전환 리포트(§9-3)는 `visitor_log`에 컬럼을 추가하는 별도 커밋으로
스코프를 좁힌다(트래픽마다 쓰는 핫 테이블이라 독립시킨다).

---

## D-257

**2026-08-17 · SNS 마케팅 Phase 1.5 — 유입 측정, `social_referrer()`**

D-256 계획대로 착수. 채널 API 없이 우리 `visitor_log`만으로 "뭐가 먹혔나"에 답한다(PRD §9).

**`domain::geo::social_referrer()`** — `ai_referrer()`와 완전히 동일한 구조(호스트 접미
매칭). 손을 대는 김에 두 함수가 공유하던 호스트 파싱 8줄을 `referrer_host()`/
`match_host_suffix()`로 뽑아 공유시켰다 — 호스트 파싱은 보안에 민감한 코드라(잘못 파싱하면
오탐/누락으로 이어진다) 두 곳에 따로 두면 한쪽만 고치는 실수가 난다.

초기 채널은 텔레그램(`t.me`)·디스코드(`discord.com`/`discordapp.com`) 둘뿐이다. Slack·
스레드·인스타그램 호스트는 D-256 계획대로 해당 어댑터가 실제로 생기는 Phase 2.5 커밋에서
추가한다 — 채널 없이 매칭 테이블만 미리 채우면 테스트가 검증 못 하는 죽은 항목이 된다.

**집계**: `handlers/admin/overview.rs`의 기존 30일 `visitor_log` 단일 패스 루프(D-029, D-110
P3의 `by_ai`/`ai_ref_total`과 나란히)에 `social_ref_total` 버킷 하나만 추가했다 — 새 SQL 쿼리
없이 이미 도는 스캔에 분기 하나를 더한 것이다. 일별 시리즈(차트)는 만들지 않고 30일 합계
테이블만 뒀다 — AI 세그먼트와 성격이 달라 같은 차트에 섞으면 오독되고, PRD도 이 페이즈를
"함수 하나 수준"으로 규정했다(§17).

**화면**: `/admin/visitors`(접속자 통계)에 "SNS 유입 (30일)" 표를 AI 유입 표 옆에 추가.
새 화면을 만들지 않았다 — 이미 있는 유입 통계 화면이 정확히 이 정보의 자리다.

### 확인된 것 — `visitor_log`는 UTM을 담지 못한다

Phase 3 착수 전 확인하기로 한 것(D-256 "확인이 필요한 것")을 여기서 확인했다.
`visitor_log.referer`는 **방문자가 타고 온 이전 페이지의 URL**(HTTP Referer 헤더)이지,
**우리 사이트로 들어온 요청 자신의 쿼리스트링**이 아니다 — 브라우저로 `https://t.me/…`에서
클릭해 들어오면 `referer`엔 그 `t.me` 주소가 남지, 우리가 UTM을 붙인 우리 쪽 URL
(`?utm_source=telegram&utm_campaign=…`)은 애초에 이 컬럼에 닿지 않는다. 실제로 합성 방문
행을 넣어 확인했다(채널 판별 자체는 정상 동작).

즉 **참조원 판별(이번 커밋)과 캠페인 귀속(Phase 3)은 서로 다른 데이터가 필요하다** — 전자는
`referer`만으로 충분하고 지금 됐다. 후자("이 세션이 어느 캠페인이었나")는 우리 쪽 요청의
쿼리스트링을 별도로 캡처해야 하며, 이건 트래픽마다 쓰는 핫 테이블에 손대는 일이라 Phase 3에서
독립 커밋으로 다룬다(D-256에서 이미 이렇게 스코프를 열어 뒀다 — 예상대로였다).

### 검증

`domain::geo` 신규 단위 테스트 4개(매칭·오탐 방지, TDD 먼저) + 기존 706개 전부 통과.
i18n 파리티 게이트 통과. 브라우저로 `/admin/visitors` 렌더 확인 — 빈 상태("SNS 유입 없음")와
실제 데이터 상태(합성 텔레그램 방문 삽입 → "Telegram · 1" 표시) 둘 다 확인 후 정리.

---

## D-258

**2026-08-17 · SNS 마케팅 Phase 2 — 자동화 규칙, `social_rules` + `events.rs` 승격**

D-256 계획대로 착수. PRD §10의 자동화 루틴을 구현한다 — 반복(자동화 대상)과 판단(사람이
계속 해야 함)을 가르고, L1(제안)/L2(유예)/L3(즉시)로 사람의 개입 지점을 고른다.

### 스키마·도메인

`social_rules`(트리거·필터·템플릿·채널·단계·방어 설정값) + `social_templates`(mail_templates
보다 단순 — 언어 분기 없음, §18 다국어 발행은 여전히 미정). `social_posts`에 `rule_id`·
`hold_until`·`trigger_count`(아래 참고) 추가.

`domain::social_rule`(신규, 순수, TDD 먼저 — 14개 단위 테스트) — `schedule_due`(일정 트리거
도래 판정, `last_run_at`으로 같은 창 재실행 방지), `shift_out_of_quiet_hours`(자정 넘는
창까지 테스트로 고정), `allowed_now`(Throttle: Send/Digest/Defer), `should_disable`(연속
실패 5회 — `social::MAX_ATTEMPTS`와 같은 수, 다른 수를 고를 근거가 없다).

**슬롯 큐(`social_slots`)는 여기 없다** — D-256에서 이미 Phase 3로 분리해 뒀다. 일정
트리거(예: 매주 화·목 20시)는 `trigger_spec` 문자열 하나로 순수 함수가 판정할 뿐, 슬롯 큐
(빈 슬롯에 에버그린 콘텐츠 자동 배치)와는 다른 것이다.

### `emit_event()` → `events.rs` 승격

D-256에서 확정한 대로. `handlers/api/webhooks.rs`에 있던 이유가 없어졌다 — SNS 규칙 평가가
두 번째 소비자가 되면서 D-030의 "두 번째 소비자가 경계를 증명한 뒤 추출" 원칙에 들어맞았다.
콜백 레지스트리는 만들지 않았다 — 소비자가 웹훅 큐잉과 규칙 평가 둘뿐인데 일반화하면
추측성 설계가 된다. 세 번째 소비자가 생기면 그때 레지스트리로 뽑는다.

### L1/L2/L3는 기존 기전을 최대한 재사용한다

**L2(유예)·L3(즉시)는 새 기전이 필요 없었다** — `social_posts.status='scheduled'` +
`scheduled_at`을 넣으면 기존 워커가 그대로 집어간다. 다른 건 "언제로 스케줄하는가"뿐이다.
**L1(제안)만 특별하다** — 전달을 안 만들고 `draft`로 멈춘다. 초안을 작성 화면에서 바로
열어 미리 채우는 편의는 이번 범위에서 뺐다(스코프 컷, 아래 "남긴 것" 참고) — 운영자가
목록/캘린더에서 내용을 보고 새로 작성해야 한다.

### 폭주 방어(§10-5 #1) — 상한을 넘긴 것은 묶거나 다음 시간으로 민다

`Throttle::Send`(정상)/`Digest`(상한 도달, 첫 초과분을 묶음 시작)/`Defer`(묶음도 이미 나간
뒤, 다음 시간으로). 묶음은 새 행을 안 만들고 기존 포스트에 `body`를 이어붙이는데, **이번
시간에 몇 건이 나갔는지를 `social_posts` 행 수로 세면 병합된 항목이 하나도 안 잡혀 상한이
사실상 무제한이 된다** — 실제로 처음엔 이렇게 짜서 테스트가 잡았다(`trigger_count`
컬럼 없이 시도 → Digest 가 계속 같은 포스트에만 쌓이고 `Defer`가 영원히 도달 불가능한
죽은 분기가 됐다). `social_posts.trigger_count`(기본 1, 병합마다 +1)를 추가해 `SUM`으로
세도록 고쳤다.

### 발행 직전 원본 재확인(§10-5 #2) — claim 이후가 아니라 이전에

규칙이 만든 글은 예약해 둔 사이 원본 게시글이 삭제·비밀글·임시저장으로 바뀔 수 있다.
처음엔 `deliver_batch`가 claim 한 **뒤** 개별로 확인하게 짰는데, `cargo test --workspace`
(단일 크레이트 실행이 아니라)로 돌리면 간헐적으로 실패했다 — claim 배치가 `BATCH_SIZE`(20건)
로 잘리는데, 공유 테스트 DB(D-044)에 다른 테스트가 남긴 pending 전달이 많으면 이 검사에
아예 못 미치는 건이 조용히 통과했다. `fail_undeliverable`(비활성 채널)과 같은 자리로
옮겨 **claim 전에** 일괄 SQL로 걸러내는 `fail_posts_whose_source_vanished`로 다시 짰다 —
배치 크기와 무관해진다.

### 테스트 격리 — 공유 워커 큐를 두 테스트가 동시에 돌리면 서로의 전달을 가로챈다

위 원본 재확인 방어를 고치고도 `--workspace` 전체 실행에서 한 번 더 걸렸다: 내 테스트가
`process_queue()` 호출을 끝냈는데 방금 만든 전달이 `sending` 상태로 남아 있었다 — **다른
병렬 테스트의 워커 호출**이 `SKIP LOCKED` claim으로 그 전달을 먼저 집어간 것이었다.
`socialpub::worker::process_queue`를 직접 부르는 테스트 5개(기존 2개 포함) 전부에
`#[serial_test::serial(social_worker)]`를 붙였다 — 공유 DB에서 같은 큐를 처리하는 워커를
동시에 부르면, 워커가 실제로 몇 단계에 있는지(claim 됐는지, 아직 전송 중인지)를 테스트가
통제할 수 없다.

이 두 결함(트리거 카운트, 클레임 레이스) 모두 **처음 짠 코드가 단위/개별 실행에서는
통과했지만 전체 실행에서만 드러났다** — D-253이 남긴 "테스트가 다 통과해도 화면은 깨질 수
있다"의 이번 버전이다. 여기서는 화면이 아니라 **동시성**이 그 자리였다.

### 남긴 것 (스코프 컷, 정직하게 기록)

- **규칙 편집(수정) 화면이 없다** — 목록·생성·활성전환·삭제만. 수정하려면 삭제 후 재생성.
- **L1 초안을 작성 화면에서 바로 열어 편집하는 편의가 없다** — 위 참고.
- **필터(`filter_json`)를 실제로 쓰지 않는다** — 게시판 화이트리스트는 지금 하드코딩된
  `audience='site'` 검사 하나뿐이다(§10-5 #3, 옵트인이 아니라 애초에 공개 게시판만).
  게시판/카테고리 단위 세부 필터는 Phase 2.5 이후.
- **조건(condition) 트리거는 없다** — event/schedule 둘만. PRD §10-1의 "이벤트 종료 D-3"류는
  이 코드베이스에 대응하는 캘린더/행사 개념이 없어 후속 과제로 미뤘다.

### 검증

`domain::social_rule` 단위 테스트 14개(TDD 먼저) + `tests/social_rules.rs` 통합 테스트
8개(이벤트/일정 트리거 × L1/L2/L3, 폭주 방어, 범위 누출 차단, 중복 링크 억제, 자동 비활성+
알림) + `tests/social.rs`에 원본 재확인 테스트 3개 추가. 브라우저로 `/admin/social/rules`
실제 조작 — 규칙 생성 시 `axum::Form`이 반복 체크박스 필드(`account_ids`)를 시퀀스로 못
읽어 422가 나는 걸 잡았다(PostForm과 같은 이유로 `axum_extra::extract::Form`으로 교체,
D-253이 이미 겪은 함정을 규칙 폼에서 또 밟을 뻔했다). 실제 게시판 글쓰기 → 이벤트 발행 →
규칙 매칭 → 템플릿 렌더 → L2 유예 스케줄 → UTM 부착까지 **전 구간을 실제 웹 요청으로**
확인(캘린더·상세 화면에도 기존 UI 그대로 자연스럽게 노출됨 — 별도 화면 변경 없이 재사용).
`cargo test --workspace --locked` 반복 실행 안정성 확인, `scripts/preflight.sh` 통과.

## D-259

**2026-08-17 · SNS 마케팅 Phase 2.5 — 승인 흐름 + 캠페인 + 채널 확장(슬랙/인스타그램/스레드)**

D-256 계획대로 착수. 세 가지를 한 커밋에 묶었다 — 스키마가 서로 얽혀 있고
(`social_posts.campaign_id`/`pending_account_ids`가 승인 흐름과 캠페인 양쪽에서 쓰인다),
채널 확장은 승인 흐름이 먼저 있어야 "권한 없는 작성자가 새 채널로 바로 내보내는" 경로가
막힌다.

### 승인 흐름(§4-4)

`social_require_approval`(사이트 설정, 기본 OFF — `wiki_require_approval`과 같은 패턴) +
`Capability::SocialApprove`(고정 변수, `Site(&str)`가 아니다 — D-164 결정 2). 켜져 있고
작성자가 이 권한이 없으면 `create()`가 `status='review'`로 멈추고, **전달은 만들지 않는다**
(§7-2의 "확정 시점"이 검토 중엔 아직 안 왔다 — 대신 고른 채널을 `pending_account_ids`에
잠시 문자열로 들고 있다가 승인 시점에 `social_deliveries`로 바꾼다).

위키 승인 화면(D-038)을 읽어보고서야 알았다 — **diff를 안 보여주고, 승인/반려 결과를
작성자에게 알리지도 않는다**(승인 큐는 제목·작성자·코멘트뿐, 본문 대조가 없다). PRD §4-4가
요구하는 셋을 위키에 없는 걸 새로 만들었다: `social_post_revisions`(wiki_revisions과 같은
모양, 승인자가 자기가 고친 것도 남긴다) + 작성자 알림(승인/수정후승인/반려 셋 다 다른 문구) +
그 자리에서 고쳐 승인하는 `edit_approve`. 반려는 **승인자가 고쳐 쓰지 않고** `draft`로
되돌린다 — 방향 자체가 틀린 글을 승인자가 대필하기 시작하면 그건 승인이 아니다.

### 캠페인(§4-2)

`social_campaigns`(name/utm_source/utm_campaign/starts_on/ends_on/is_archived) — 선택
사항이라 포스트는 `campaign_id` NULL이어도 성립한다. 캠페인의 UTM이 기본값, 포스트의
기존 자유텍스트 `utm_campaign` 필드가 있으면 그게 캠페인 값을 오버라이드한다(작성 화면에
필드 둘을 나란히 남겨, "이번 건만 다르게 태그하고 싶다"는 경우를 캠페인 재설계 없이 받는다).
보관(`is_archived`)된 캠페인은 새 글의 기본값 조회에서 제외되지만 과거 포스트의 연결은
유지된다(리포트를 위해 — Phase 3 예정).

### 채널 확장 — 슬랙·인스타그램·스레드

`domain::social::KINDS`를 2→5로. 슬랙은 `discord.rs`를 그대로 복제한 웹훅 모델
(`hooks.slack.com`만 허용, JSON body `{"text": body}`, 동일 SSRF 재검증+URL 리댁션).
인스타그램·스레드는 다른 모양이다 — 계획한 대로 **Meta 앱 심사·OAuth 동의 화면은 만들지
않고**, 운영자가 Meta 밖에서 직접 발급받은 장기 액세스 토큰을 `credential`에, 계정 ID를
`target`에 붙여넣는다(기존 `AccountForm{kind,label,credential,target}` 그대로 — 화면 변경
없이 `kinds` 순회로 자동 반영). 발행은 Graph API 2단계(컨테이너 생성 `/media` → 발행
`/media_publish` 또는 스레드는 `/threads` → `/threads_publish`) — 오류의 진짜 원인은 HTTP
상태가 아니라 응답 본문 JSON의 `error.code`에 있다(`190`=토큰 만료→Auth, `4/17/32`=한도
초과→Transient, 그 외→Invalid).

**인스타그램 피드는 텍스트만으로 게시할 수 없다** — `image_url` 없이 컨테이너를 만들면
Graph API가 거부한다. `SocialChannel::publish`에 5번째 인자 `image_url: Option<&str>`을
추가해(디스코드/텔레그램/슬랙은 무시) 워커가 `social_posts.image_path`를 `seo::abs_url`로
절대경로화해 넘긴다. 이미지가 없으면 인스타그램은 즉시 `Failure::Invalid`(재시도 무의미 —
사람이 이미지를 붙여야 한다), 스레드는 `media_type=TEXT`로 넘어간다(스레드는 텍스트 전용
게시가 된다). "연결 테스트" 버튼은 이미지를 안 주므로 인스타그램 계정에서는 항상 이 오류가
뜬다 — 이게 버그가 아니라 정상 동작 확인이라는 점을 코드 주석에 남겼다.

`domain/geo::social_referrer`에 슬랙(`slack.com`)·인스타그램(`l.instagram.com`,
`instagram.com`)·스레드(`threads.net`, `threads.com`) 호스트 추가 — 인스타그램 인앱
브라우저는 리퍼러 자체를 안 보내는 경우가 많아 완벽히는 못 잡는다는 한계를 주석에 남겼다.

### 테스트 격리 — 전역 설정을 건드리는 테스트는 advisory lock으로

`social_require_approval`을 테스트에서 켜면 `cargo test --workspace`로 병렬 실행되는 다른
파일(`tests/social.rs`, `tests/social_rules.rs`)의 `/admin/social/new` 호출이 같은 값을
읽어 의도치 않게 `review`로 빠질 수 있다 — D-258에서 겪은 클레임 레이스·카운팅 버그와 같은
부류다. `LOCK_PAY_SETTINGS`/`LOCK_CAPTCHA_PROVIDER`와 같은 패턴으로 `LOCK_SOCIAL_APPROVAL`
advisory lock을 추가했지만, 실제로는 게이트 판정 자체를 검증하는 테스트 하나만 그 락으로
감싸고(`the_review_gate_only_applies_when_the_setting_is_on_and_the_writer_cannot_approve`),
승인/수정승인/반려의 핵심 로직(이력·알림·전달 생성·상태 전이)은 `review` 상태 포스트를
전역 설정을 안 건드리고 SQL로 직접 심어 검증했다 — 전역 상태를 흔드는 테스트는 최소화하는
쪽이 락을 넓게 쓰는 것보다 안전하다.

### 남긴 것 (스코프 컷, 정직하게 기록)

- **재수정 → 재검토 순환이 없다** — 승인 후 발행 전 누군가 다시 고치면 `review`로 되돌리는
  로직이 PRD §4-4에 있지만, 이 코드베이스에 "승인된 글을 발행 전에 또 고치는" 진입점 자체가
  없다(취소/재시도/삭제뿐). 없는 진입점의 방어를 만드는 건 추측성 설계라 뺐다.
- **diff는 이력 테이블에 남지만 화면에서 나란히 비교해 보여주지 않는다** — 목업의 취소선/
  강조 diff는 없다. `social_post_revisions.body`를 읽으면 되지만 렌더링은 안 만들었다.
  전 후 원문이 짧은 SNS 문구라 텍스트에어리어 두 개를 눈으로 비교해도 실무상 충분하다고
  판단했다 — 필요해지면 이력 테이블은 이미 있으니 화면만 추가하면 된다.
- **캠페인 인라인 생성이 없다** — 작성 화면의 "+ 새 캠페인"은 새 탭으로
  `/admin/social/campaigns`를 여는 링크다. 만들고 돌아오면 드롭다운을 다시 열어 골라야
  한다 — 모달·AJAX 없이 `pager::search_page`를 그대로 재사용하기 위한 선택.
  `search_page`가 페이지네이션까지 갖췄지만 모달에서 쓰려면 별도 부분 렌더가 필요해진다.
- **규칙 화면(D-258)이 새 채널을 자동으로 반영한다** — `account_ids` 선택이 활성 계정을
  그대로 순회하므로 슬랙/인스타그램/스레드 계정도 규칙 대상으로 즉시 고를 수 있다. 별도
  변경이 필요 없었다(확인만 했다).
- **인스타그램·스레드는 실제 Meta 계정으로 발행 테스트를 못 했다** — 가짜 토큰으로는
  Graph API가 인증 단계에서 막혀 컨테이너 생성 이후 경로(캡션 렌더링·이미지 URL 전달)는
  코드 리뷰와 유닛 테스트로만 확인했다. 슬랙은 브라우저로 실제 `hooks.slack.com`에 발행을
  시도해 `HTTP 404 no_team`(가짜 팀 ID)을 받는 것까지 실제 검증했다 — SSRF 재검증 통과,
  오류 분류(Invalid, 재시도 안 함), 토큰/URL 리댁션이 실제 네트워크 왕복으로 확인됐다.

### 검증

`tests/social_review.rs`(신규) 7개 — 게이트 on/off × 권한, 그대로 승인(전달 생성+알림),
수정 후 승인(이력+렌더된 전달+"수정됨" 알림), 반려(draft 복귀+사유+알림), Promo만으로는
검토 화면 접근 불가, 캠페인 UTM 기본값과 자유텍스트 오버라이드, 보관된 캠페인 제외.
어댑터 단위 테스트: 슬랙 3개(호스트 허용/거부, URL 리댁션 — discord.rs 패턴), 인스타그램·
스레드 각 3개(토큰 리댁션, 오류 코드 분류). `domain::social`/`domain::geo` 기존 테스트에
5채널·확장된 리퍼러 호스트 반영. 브라우저로 `/admin/social/accounts`에서 5개 채널 드롭다운
확인 → 슬랙 계정 실제 등록 → `/admin/social/new`에서 즉시 발행 → 워커가 실제로
`hooks.slack.com`에 요청을 보내 실패를 올바르게 분류하는 것까지 확인 후 테스트 데이터 정리.
`cargo test --workspace`(730개) 전부 통과, `cargo clippy --workspace --all-targets --locked
-- -D warnings` 무경고, i18n 파리티(D-093)·`templates_never_reference_a_missing_key`(D-253)
게이트 통과.

## D-260

**2026-08-17 · SNS 마케팅 Phase 3 — 슬롯 큐 + 재활용 + Tier D 반자동 브리지 + 타이밍 제안 + 주간 리듬**

D-256 계획대로 착수. §9-4가 이미 "`social_metrics`는 아직 없다"고 명시했듯, 이 페이즈의
가장 큰 제약은 **post 단위 성과 지표가 없다**는 것이었다 — 그래서 §10-4(재활용)·§11-3 B
(타이밍 제안)·§11-3 D(주간 리듬)를 PRD 원문 그대로 구현하면 존재하지 않는 데이터를 있는
척하게 된다. 아래는 그 제약 안에서 실제로 낸 것과, 정직하게 뺀 것이다.

### 캠페인 전환 리포트 — 스코프 컷(사전 확인으로 확정)

D-257에서 이미 확인한 대로 `visitor_log`는 `referer`(방문 이전 페이지)만 남기고 UTM
쿼리스트링은 안 담는다. 이번에 한 번 더 확인한 것: `visitor_track` 미들웨어가 **세션당
하루 1회만** 기록한다(`record_visit`의 `visit_mark` 중복 방지) — 캠페인 링크를 클릭한
그 방문이 오늘의 첫 방문이 아니면 애초에 기록 자체가 안 생긴다. 이 둘을 합치면 "이 세션이
어느 캠페인이었나"는 스키마 하나 추가로 될 일이 아니라 **첫 접촉 시점의 UTM을 세션에
붙잡아 두는 재설계**가 필요하다(트래픽마다 쓰는 핫 테이블·미들웨어라 조심스러운 변경).
계획서가 예고한 대로 이 서브태스크는 스코프에서 뺀다 — "채널별 30일 유입"(D-257이 이미
구현)까지만 있고, 캠페인별 유입·가입·주문 전환은 없다. 후속 세션에서 세션 첫 접촉 UTM
캡처를 별도로 설계·구현해야 한다.

### 슬롯 큐 + 재활용(§10-3·§10-4)

`social_slots`(신규) — PRD §10-7의 `weekday SMALLINT`/`at_time TIME` 두 컬럼 대신
`social_rules.trigger_spec`과 같은 문자열 형식(`"MON@00:00"`)을 쓴다. `domain::social_rule::
{parse_schedule, schedule_due}`(D-258에서 이미 TDD로 검증됨, 자정 경계 포함)를 그대로
재사용해 거의 같은 개념(일정 판정)을 두 번 짜지 않는다 — 다른 게 딱 하나, 슬롯은
`account_ids`가 아니라 **재활용 큐에서 콘텐츠를 뽑아 새 초안을 만든다**는 점이다.

`social_posts.is_evergreen`(재활용 큐 표시) + `evergreen_recycled_at`(마지막으로 꺼낸
시각 — 큐 순서와 "방금 또 안 뽑기"에 씀) + `slot_id`(추적용, `rule_id`와 같은 자리).
`/admin/social/queue`에서 재활용 후보(발행완료·3개월 이상 지난·링크 있는 글, `RECYCLE_
MIN_AGE_DAYS=90`)를 큐에 넣고 뺄 수 있고, 워커의 `evaluate_slots`가 슬롯 도래 시 큐에서
가장 오래 안 꺼낸 것을 새 초안으로 복제한다.

**설계 이탈(중요)**: PRD §10-2는 "슬롯이 이미 큐에 있는(이미 승인된) 콘텐츠를 배치하는
것은 L3(즉시 발행)도 된다"고 했지만, §10-4는 동시에 "같은 문구·같은 링크 반복은 스팸
신호이니 재활용 시 문구 변형을 거쳐야 한다"고 못박았다. 이 세션에서는 자동 문구 변형
(AI 재작성)을 구현하지 않았다 — 그래서 원문 그대로 L3로 내보내면 §10-4가 명시적으로
경고한 사고를 그대로 낸다. **더 안전한 쪽인 L1(제안, 규칙의 `insert_rule_post` "draft"
경로와 정확히 같은 모양)을 택했다.** 슬롯이 채운 초안은 `/admin/social/{id}` 상세로는
보이지만 캘린더/목록에서는 안 보인다 — D-258이 이미 문서화한 "L1 초안은 목록/캘린더에서
제외" 제약을 그대로 물려받는다(별도로 만든 새 제약이 아니라 기존 제약의 재사용).

### Tier D 반자동 브리지(§6-3)

`domain::social::{NAVER_BLOG, NAVER_CAFE, MANUAL_KINDS, is_manual_kind, MANUAL_PENDING}` —
`KINDS`(어댑터 있는 채널)와 분리된 별도 목록. `social_accounts.credential`을 이 채널에서는
**글쓰기 페이지 URL**로 재해석해 쓴다(자격증명이 아니다 — 스키마 변경 없이 기존 암호화
저장 경로를 그대로 태운다). 워커(`deliver_batch`)는 claim한 전달이 manual 채널이면
HTTP를 쏘지 않고 즉시 `manual_pending`으로 돌린다 — `settle_posts`의 "아직 안 끝난 전달"
판정에 `manual_pending`을 추가하지 않으면 이 상태에 있는 동안 글이 조기에 `done`/`failed`로
확정돼 버리는 버그가 났다(TDD로 잡지 않고 직접 코드 리뷰로 발견 — settle_posts의 `NOT
EXISTS (... status IN ('pending','sending'))`에서 새 상태값을 빠뜨리기 쉬운 자리였다).
`/admin/social/queue`에서 "복사"(클립보드, 순수 프런트) → "글쓰기 페이지 열기"(새 탭) →
"완료 처리"(delivery를 `sent`로) 순서. 브라우저로 실제 네이버 블로그 계정을 등록하고
포스트를 발행 → `manual_pending`으로 대기 → 복사 버튼이 클립보드에 담고 문구가
바뀌는 것(alert 없이, 페이지가 안 멎는 방식으로) → 완료 처리 → 다음 틱에 `done`으로
확정되는 것까지 실제 네트워크 없이(발행 API 자체가 없는 채널이니까) 전 구간 확인했다.

### 타이밍 제안(§11-3 B) — 요일 단위로 축소

PRD 예시("화요일 20시가 평균 대비 2.3배")는 요일×시간대 조합인데, post 단위 지표가 없어
"발행 시각 이후 사이트 전체 SNS 리퍼러 수"라는 근사치로만 신호를 낼 수 있다. 시간대까지
쪼개면 표본이 너무 잘게 나뉘어 §11-3 B가 스스로 금지한 "3건짜리 미신"이 된다 — 그래서
**요일 단위로만** 축소했다. `domain::social_timing::suggest_weekday`(순수, TDD) —
표본 [`MIN_SAMPLES`]=5(PRD의 "3건 부족/8건 충분" 예시 사이) 미만인 요일은 후보에서
빼고, 전체 평균보다 확실히 나은 요일만 고른다. **이번 세션에서는 이 함수를 호출해
화면에 보여주는 지점을 만들지 않았다** — 작성 화면에 "요일 힌트" 배너를 넣으려면
delivery-vs-visitor_log 시각 상관 쿼리를 새로 짜야 하는데, 순수 함수는 검증됐지만 그
집계 쿼리 자체가 실제 발행 데이터가 쌓인 뒤에야 의미 있는 결과를 낸다(초기 설치 사이트는
표본이 0이라 항상 침묵한다). 판정 로직을 미리 준비해 두고, 집계 배선은 데이터가 쌓이기
시작하는 후속 세션으로 미뤘다 — 지금 배선해도 아무도 못 보는 침묵 화면만 하나 늘어난다.

### 주간 리듬(§11-3 D)

`domain::social_timing::weekly_digest_due`(순수, TDD — 월요일 09시 이후·당일 미발송)를
워커 틱에서 호출한다. 보낸 날짜는 `site_settings.social_weekly_digest_sent_on`에
`setting_value`와 같은 문자열-키 패턴으로 저장(전용 컬럼 없이 기존 사이트 설정 테이블
재사용). 발행 건수·SNS 유입(주간, `domain::geo::social_referrer` 재사용)·빈 슬롯 수·
재활용 큐 잔여를 알림 하나로 묶는다. **PRD 예시의 "가장 잘 된 것"은 뺐다** — post 단위
지표가 없어 "베스트 포스트"를 말할 근거가 없다(위 "성과 리포트" 스코프 컷과 같은 이유).
이 기능은 **실제 월요일 09시 이후에만 발동**하므로 이번 세션에서 실제 발동을 관찰 검증
하지는 못했다 — `weekly_digest_due`의 판정 자체는 4개 단위 테스트로 고정했고, 카운트
집계 SQL은 기존에 검증된 패턴(overview.rs의 30일 집계, D-258의 delivery COUNT)을 그대로
따르는 단순 COUNT라 별도 통합 테스트를 붙이지 않았다.

### 남긴 것 (스코프 컷, 정직하게 기록)

- **캠페인별 전환(가입·주문) 리포트** — 위에서 상술. `visitor_log`가 세션당 하루 1회만
  기록하고 UTM을 안 담아, 스키마 추가가 아니라 세션 첫 접촉 캡처 재설계가 필요하다.
- **재활용 시 자동 문구 변형이 없다** — 원문을 그대로 복제한다. 그래서 슬롯 채움을
  L3가 아니라 L1으로 낮췄다(위 상술). §10-4가 원하는 "변형"을 하려면 AI 재작성 호출이
  필요한데, 이번 세션 범위 밖으로 뺐다.
- **타이밍 제안이 화면에 안 보인다** — 판정 함수만 있고 배선이 없다(위 상술).
- **A/B 테스트, L3 화이트리스트 세부 확장** — D-256이 이미 "설계 없음"으로 명시한 대로
  이번에도 손대지 않았다.
- **주간 리듬을 실제 월요일에 관찰 검증하지 못했다** — 판정 함수는 테스트로 고정, 실동은
  다음 월요일 이후 확인 필요.

### 검증

`domain::social_timing` 단위 테스트 10개(TDD 먼저 — 표본 부족 침묵, 평균 이하 배제, 주간
리듬 판정 4종). `domain::social` 단위 테스트 1개 추가(manual kind가 `is_known_kind`엔
있고 `KINDS`엔 없음). `tests/social_queue.rs`(신규) 7개 — manual 채널이 실패 아닌
`manual_pending`으로 감, 완료 처리 후 settle, 슬롯이 가장 오래된 에버그린을 뽑음(최근
꺼낸 것 아님), 빈 큐는 아무것도 안 만들고 재시도 가능 상태 유지, 에버그린 플래그가
`done` 글에만 적용, 큐 화면 접근 권한(Promo 허용, 자격증명 화면과 다름), 큐 화면이
슬롯·후보·manual 대기를 실제로 나열. 브라우저로 `/admin/social/queue`·`/admin/social/
accounts`(7개 채널 드롭다운) 실제 조작, 슬롯 생성 → 실제 워커 틱이 재활용 큐에서 초안을
만드는 것 → 상세 화면에서 "초안" 상태로 렌더되는 것까지 실 데이터로 확인 후 정리.
`cargo test --workspace`(741개) 전부 통과, `cargo clippy --workspace --all-targets
--locked -- -D warnings` 무경고, i18n 파리티(D-093)·`templates_never_reference_a_missing_
key`(D-253) 게이트 통과, `scripts/preflight.sh` 통과.

## D-261

**2026-08-17 · 폼 스타일 결함 3종 + SNS 마케팅 검수 — 열거를 제외 목록으로 뒤집는다**

사용자가 D-258~D-260 으로 만든 화면 넷에서 스타일 누락을 지적했다(작성 화면 체크박스·
라디오, 캠페인 시작일·종료일, 자동화 규칙 발행 금지 시각, 슬롯 큐 체크박스). 증상 넷을
파고드니 **원인은 셋**이었고, 셋 다 "테스트는 전부 통과하고 렌더도 200 인데 화면만 틀린"
D-253 계열이었다.

### ① 스튜디오 전용 클래스가 관리자 화면으로 샜다

`.studio-cols`(2단 행)는 **`templates/studio/base.html` 의 인라인 `<style>` 에만** 있다.
관리자 레이아웃은 그 CSS 를 싣지 않으므로, D-258(자동화 규칙)·D-259(캠페인)가 2단 배치에
그걸 갖다 쓴 것은 **아무 일도 일어나지 않는 코드**였다 — 발행 금지 시작/끝과 캠페인
기간이 한 줄로 안 서고 그대로 세로로 쌓였다. CSS 클래스는 없으면 조용히 무시되는 것이
기본 동작이라 어떤 테스트도 이걸 잡을 수 없었다.

코어 `static/style.css` 에 `.form-cols` 를 정식으로 두고 두 템플릿을 교체했다. 스튜디오는
자기 인라인 CSS 로 자기완결이므로 건드리지 않았다(이름이 둘이 되지만, 스튜디오 것을
코어로 끌어올리는 건 이번 결함과 무관한 별도 정리다).

**정적 게이트 신설** — `studio_only_classes_never_leak_into_other_templates`
(`handlers/render.rs`, D-251 게이트 옆 같은 관례). `templates/studio/` 밖의 템플릿이
`studio-` 를 참조하면 실패한다. 고치기 전 실제로 2건이 잡혔고 고친 뒤 0건이다.

### ② `.form` 선택자가 input 타입을 열거하고 있었다 — 세 번째 재발

```css
.form input[type="text"], … [type="number"], [type="url"], [type="datetime-local"], …
```
이 방식은 **새 입력 타입을 쓸 때마다 조용히 스타일이 빠진다.** D-253 이 `url`·
`datetime-local` 로 한 번 겪고 주석까지 남겼는데, D-259 가 `date`(캠페인 기간)로,
D-260 이 `time`(발행 금지 시각)으로 같은 자리를 두 번 더 밟았다. 주석은 다음 사람을
막지 못한다.

그래서 목록에 `date`·`time` 을 **더하지 않고**, "글상자가 아닌 것"만 빼는 방식으로
뒤집었다 — `input:not([type="checkbox"]):not([type="radio"]):not([type="file"])…`.
앞으로 어떤 타입(`month`·`week`·`color`·`search`·`tel`…)을 써도 자동으로 맞는다.
**이 결함 계열이 끝난다는 것이 요점이다.** 열거는 계속 고치면 계속 새고, 제외는 한 번
고치면 끝난다.

### ③ 체크박스·라디오에 디자인 토큰이 없었다

`accent-color` 가 아예 없어 브라우저 기본 파란 체크가 그대로 나왔다 — SNS 화면만의
문제가 아니라 코어 전역이었다. `accent-color: var(--c-primary)`(테마가 바꾸는 변수라
다크에서도 맞는다) + 16px 크기 + 커서/히트영역/호버를 줬다. 전역 변경이라
`/admin/geo`(`.form-block .checkbox`)·`/admin/settings` 회귀를 브라우저로 확인했다.

### 검수에서 찾은 테스트 공백 — 슬롯이 매 틱 재발화하는지 아무도 안 봤다

D-260 의 슬롯 테스트는 `process_queue` 를 **한 번만** 불렀다. 워커 틱은 20초마다 도는데
`last_filled_at` 가드 저장이 빠지면 도래한 슬롯이 매 틱 초안을 찍어 재활용 큐를 말리고
검토 대기를 쓰레기로 채운다. D-258 의 일정 규칙 경로에는 "같은 창에서 두 번 안 돈다"
검증이 있었는데 슬롯 경로에는 없었다 — **같은 순수 함수(`schedule_due`)를 쓰더라도
가드를 저장할 책임은 호출부에 있으므로 경로마다 따로 고정해야 한다.**
`a_slot_fills_once_per_window_and_then_rotates_the_queue` 추가(연속 3틱 → 초안 1개,
가드를 푼 뒤 → 큐의 **다음** 글이 나오는 회전까지). 통과했다 — 구현은 옳았고 증거가
없었을 뿐이다.

### 겪은 것 — 테스트를 동시에 돌리면 안 된다

`cargo test --workspace` 를 백그라운드로 띄운 채 `--test social_queue` 를 겹쳐 돌렸다가
`completing_a_manual_delivery_lets_the_post_settle` 가 실패했다. `serial_test` 와
advisory lock 은 **프로세스 안에서만** 직렬화하므로 공유 테스트 DB(D-044)에 두 프로세스가
붙으면 D-258 이 겪은 클레임 레이스가 그대로 재현된다. 단독 실행에서 8개 전부 통과 —
진짜 결함이 아니었다. 통합 테스트는 한 번에 한 프로세스만 돌린다.

### 후속 — Tailwind + shadcn 확대 적용 검토 문서

위 결함 셋이 전부 "손으로 쓴 코어 CSS라서" 생긴 것이라, 사용자 요청으로 확대 적용 검토를
[TAILWIND-SHADCN.md](TAILWIND-SHADCN.md)에 정리했다(**제안 상태, 미착수**).

검토 중 **내가 처음에 "CSS 라이브러리를 안 쓴다"고 잘못 보고한 것을 정정했다** — 실제로는
트랙 B(`fronts/`)가 이미 shadcn 스타일 컴포넌트 8개를 갖고 있고(D-111), 트랙 A 테마는 이미
Tailwind CLI 정적 빌드다(D-116). Tailwind 밖인 것은 **코어 `static/style.css` 1,048줄과
Tera 템플릿 142개(관리자 전 화면)뿐**이다. `themes/*/assets/style.css` 가 `wc -l` 로 0줄로
보인 것은 minify 된 1줄 산출물이기 때문이지 비어 있어서가 아니다(main 6.4KB).

문서의 핵심 판단 둘: ① shadcn 은 React 컴포넌트 복사 배포라 Tera 에 직접 못 넣는다 —
**스타일 레시피만 이식**하는 A안 권고. ② `@apply` 로 클래스 이름만 유지하는 2단계에서
멈추면 **빌드만 복잡해지고 얻는 게 없으므로**, 유틸리티 직접 사용(4단계)까지 갈 의지가
없으면 착수하지 않는 편이 낫다.

### 검증

브라우저로 네 화면 before/after 확인(캠페인 기간·발행 금지 시각이 2단 정상 스타일로,
체크박스·라디오가 사이트 강조색으로), 전역 CSS 회귀로 `/admin/geo`·`/admin/settings`
확인, EN/JA 전환해 신규 키 렌더 확인(키 노출·한국어 누출 없음).
`tests/social_queue.rs` 8개 단독 통과.

## D-262

**2026-08-17 · 체크박스·라디오 커스텀 디자인 — SNS 마케팅 화면에만 한정, `.social-scope`**

D-261이 넣은 `accent-color` 전역 규칙을 사용자가 "SNS 마케팅에서만 바꿔 달라"고
정정했다. 전역 39개 템플릿(테이블 일괄선택 등)까지 브라우저 기본 컨트롤 색을 건드릴
근거가 없었다 — 요청은 SNS 화면 넷의 스타일 결함(D-261)을 고치는 것이었지 사이트
전역 디자인을 바꾸는 것이 아니었다.

**되돌린 것**: `input[type="checkbox"], input[type="radio"] { accent-color… }`(전역)과
`.form .checkbox`/`.form .checkbox input`에 얹은 추가 스타일(hover·크기·margin)을 D-261
이전 값으로 원복.

**대신 넣은 것**: `.social-scope` 스코프 클래스 하나. `appearance: none` + 직접 그린
체크마크(회전한 테두리, 기존 코어 관례 — 아이콘 폰트·SVG 추가 없음)와 도트로 커스텀
컨트롤을 그리고, 색은 기존 토큰(`--c-primary`·`--c-on-primary`·`--c-border`·
`--radius-xs`·`--ring-input`)만 쓴다. `docs/TAILWIND-SHADCN.md`(제안 상태, 미착수)와
무관하게 진행 — 사용자가 "tailwind shadcn은 사용하지 않을 생각"이라고 명시했다.

**적용 범위**: `social_new.html`(`.social-compose`에 클래스 추가)·`social_rules.html`·
`social_queue.html`(콘텐츠 블록을 `<div class="social-scope">`로 감쌈) 셋뿐이다.
`social_review.html`·`social_campaigns.html`은 체크박스·라디오가 없어 대상이 아니다.

### 검증

브라우저로 세 화면 실제 클릭 확인(체크·해제 시 강조색 채움 + 체크마크/도트, 자바스크립트로
computed style 이 `--c-primary`(rgb(23,23,28))와 일치함을 확인 — 확대 스크린샷이 안티앨리어싱
으로 흐리게 보여 처음엔 색이 의심스러웠다). 전역 회귀 확인(`/admin/geo`·`/admin/pages`
일괄선택 체크박스 — 브라우저 기본 그대로, 변화 없음). `cargo test --workspace` 단독 실행
(동시 실행 후유증 없이) 실패 0, `scripts/preflight.sh`(clippy·test·cargo-deny) 통과.

## D-263

**2026-08-17 · 리팩터링 6차 — 캠페인 규칙이 아직 안 닿은 구역을 규칙에 맞춘다**

"전 코드 리팩터링" 요청으로 시작했다. 전수 조사 결과 **재작성할 코드베이스가 아니었다**:
clippy 워크스페이스 클린, 응용 층의 sqlx·`AppState` 직결 0건, 주석 처리된 죽은 코드 0건,
TODO/FIXME 3건이 전부 오탐. 이미 다섯 차례의 캠페인(D-080/084/085 → D-159~164 →
D-230/231 → D-249/252)을 거친 상태였다.

그래서 범위를 다시 잡았다 — **고칠 것은 코드가 아니라 "규칙이 안 닿은 구역"**이다.
두 종류가 있었다: 캠페인 **이후**에 쌓인 것(SNS 마케팅 D-253~D-262)과 캠페인 **이전**에
만들어져 전환에서 빠진 것(스튜디오 D-070).

### Phase 1 — SNS 마케팅을 캠페인 규칙에 맞춘다

`handlers/admin/social.rs` 는 1,809줄로 코어 최대 파일이었고, 한 파일이 일곱 화면을
담고 있었다. 섹션 주석의 번호가 ④·⑤에서 **중복될 만큼** 넘쳤다 — 파일이 자기가 무엇을
담고 있는지 스스로 세지 못하게 된 시점이다.

| | before | after |
|---|---|---|
| 파일 | `admin/social.rs` 1,809줄 | `admin/social/` 9파일, 최대 351줄 |
| 발행 판정 | 핸들러 안 | `application/social_publish.rs`(포트+서비스) |
| SQL | 핸들러 직접 52건 | 어댑터 18 + 핸들러 34 |
| 라우트 | `admin/mod.rs` 에 29줄 | `social::routes()` (D-080) |
| 단위 테스트 | 8개(달력 격자만) | 8 + **20개**(발행 규칙, 가짜 리포지토리) |

**sqlx 를 0으로 만들지 않은 것이 결정이다.** 계정·규칙·캠페인·슬롯은 단순 CRUD 이고
캘린더·목록·상세·큐는 읽기 전용 쿼리 모델이다 — 둘 다 CLAUDE.md 의 "단순 CRUD는 핸들러
직결 유지(과설계 금지)"와 D-235(읽기 전용 쿼리 모델에는 응용 층을 두지 않는다)에
해당한다. 포트 뒤로 내린 것은 **규칙이 있는 것만**이다: 작성(빈 본문·채널 없음·예약 파싱·
`origin` 화이트리스트·승인 게이트·전달 확정), 승인(review 상태만·수정이면 리비전·
승인 시점 전달 생성·작성자 알림), 반려, 재시도, 취소.

파일은 **화면 단위**로 갈랐다(`calendar`/`posts`/`compose`/`accounts`/`rules`/`review`/
`campaigns`/`queue`). 계층 단위(`queries.rs`·`forms.rs`)로 가르면 한 화면을 고칠 때 늘
여러 파일을 오가야 한다 — D-160 이 "파일이 아니라 책임으로 자른다"고 한 것과 같은 이유다.

### 합치면서 드러난 결함 3건

셋 다 **합치는 행위 자체가** 드러냈다. 흩어져 있는 동안에는 각자 그럴듯했다.

**① 승인 발행만 캠페인 UTM source 를 빠뜨렸다.** 문구 조립이 세 곳(미리보기·즉시 발행·
승인 발행)에 복붙돼 있었는데 승인 경로만 `utm_source` 를 채널 종류로 고정하고 있었다.
같은 글이 **승인을 거쳤는지에 따라 다른 링크로 나갔다** — 캠페인 유입 집계가 조용히
갈라진다. `render_for()` 하나로 합치고 회귀 테스트를 붙였다.

**② 승인 요청 알림이 한 번도 나간 적이 없다.** `INSERT INTO notifications (user_id, message)
SELECT DISTINCT u.id FROM users u …` — 대상 열은 둘인데 SELECT 는 하나다. **항상**
SQL 오류였고, 호출부가 `if let Err(e) = … tracing::warn!` 로 삼켜서 아무도 몰랐다.
승인 게이트를 켠 사이트에서 검토 대기열은 아무도 들여다보지 않는 곳이었다는 뜻이다.
알림 경로에 자동 테스트가 없었던 것이 진짜 원인이다 — 사보타주(옛 SQL 복원)로 새
테스트가 실제로 무는 것을 확인했다.

**③ 워커 테스트가 프로세스 밖에서 서로를 밟고 있었다.** `a_manual_kind_delivery_becomes_
manual_pending_not_failed` 가 단독 실행에서는 통과하고 전체 실행에서만 실패했다.
`#[serial_test::serial(social_worker)]` 는 **한 바이너리 안에서만** 통하는데(D-182),
`social.rs` 와 `social_queue.rs` 두 파일이 각각 워커를 부르면서 cargo 가 둘을 별도
프로세스로 병렬 실행했다. `LOCK_SOCIAL_WORKER`(729_008) DB advisory lock 으로 바꿨다.

D-182 를 기록해 두고도 같은 함정에 다시 빠졌다 — **인프로세스 `#[serial]` 은 "전역 상태를
만지는 테스트"의 해답이 될 수 없다**는 것을 규칙으로 굳힌다. 새 워커 테스트는 처음부터
advisory lock 을 쓴다.

### Phase 2 — 스튜디오: 절 하나에 손대는 다섯 경로를 한 규칙으로

스튜디오(D-070)는 캠페인 **이전**에 만들어져 D-159 의 포트/어댑터 전환에서 빠져 있었다.
`handlers/studio/nodes.rs` 748줄에 세 가지가 섞여 있었다 — 절의 내용, 목차의 구조,
프로젝트의 진행.

| | before | after |
|---|---|---|
| 파일 | `nodes.rs` 748줄 | `nodes.rs` 287 + `outline_edit.rs` 285 + `write.rs` 128 |
| 절 생애주기 판정 | 핸들러 다섯 곳에 흩어짐 | `application/studio_section.rs` |
| SQL | 핸들러 직접 148건 | 어댑터 26 + 핸들러 122 |
| 단위 테스트 | 0 | **12개** |

절 하나에 손대는 경로는 다섯이다(편집·재생성·비우기·되돌리기·승인). 다섯이 같은 불변식
셋을 공유하는데 — ①워커가 쓰는 중이면 손대지 않는다 ②본문을 바꾸기 전에 리비전을 남긴다
③하류 완료 절은 stale 이 된다 — 각자 조금씩 다르게 구현돼 있었다.

**되돌리기에는 ①이 없었다.** D-156 이 "그대로 저장했다가 LLM 응답이 도착하면 사람의 수정이
덮여 사라진다"를 이유로 편집에 진행 중 검사를 붙였는데, 같은 방식으로 본문을 쓰는
되돌리기에는 붙지 않았다. 워커가 그 절을 쓰는 동안 되돌리면 되돌린 내용이 그대로 덮인다.
합치면서 드러났고, 회귀 테스트를 붙였다.

`project_busy` 판정도 화면 일곱 곳이 부르는데 SQL 이 핸들러에 있었다 — 어댑터 한 곳으로
옮기고 핸들러 헬퍼는 위임만 한다. 집필 "종료"의 네 UPDATE 도 한 트랜잭션으로 묶었다
(부분 정지 상태가 화면에 보이지 않게).

**여기서 멈춘 것도 결정이다.** 남은 122건은 bible/publish/projects/outline 의 CRUD 와
읽기 전용 쿼리다 — Phase 1 과 같은 기준(규칙이 있는 것만 포트 뒤로)을 적용하면 옮길 것이
없다. 숫자를 0으로 만드는 것이 목적이 아니다.

### Phase 3 — 채팅: 계획한 근거가 틀렸고, 대신 우회 통로를 닫았다

계획은 "`ChatRepository` 36메서드 트레이트를 애그리거트별 3개로 쪼개고, 응용 층 단위
테스트 0을 20+로"였다. **착수 전 근거를 확인했더니 둘 다 성립하지 않았다.**

- 36개는 **대화라는 애그리거트 루트 하나**를 섬긴다. 참여자·메시지·읽음 커서는 대화
  **안**에 있고, 밖으로 갈라야 하는 것(친구·초대·신고)은 D-160 이 이미 갈라 놓았다.
  쪼개면 이 저장소가 문서로 정한 경계를 근거 없이 뒤집는 일이 된다.
- 응용 층 단위 테스트가 0 인 것은 사실이지만, **규칙이 거기 없다**. `domain/chat/` 이
  단위 테스트 99개를 들고 있고 `ChatService` 는 `dom::` 호출 30번의 조율이며 통합
  테스트 114개가 그 조율을 덮는다. 여기에 가짜 리포지토리 36메서드를 짜 넣는 것은
  같은 규칙을 두 번 테스트하는 일이다.

계획의 숫자가 결함을 가리키지 않으면 그 숫자를 고치지 않는다(D-252 와 같은 결론).
대신 같은 코드를 읽다 실제 결함 두 개를 찾았다.

**① `ChatService::repo()` 가 리포지토리를 그대로 내보내고 있었다.** `&R` 을 돌려주므로
핸들러가 36개 메서드 전부에 닿을 수 있었고, 실제로 네 곳이 서비스를 우회해 직접 쓰고
있었다. "인가는 서비스가 건다"는 약속이 우회 가능한 채로 남아 있으면 D-231 이 스튜디오에서
지운 것과 같은 위험이다 — *판정을 직접 부를 수 있으면 부르는 것을 잊을 수도 있다.*
`repo()`·`repo_membership()` 을 없애고 좁은 `is_participant()` 하나로 대체했다.
**핸들러가 `ChatRepository` 를 임포트할 이유가 사라진 것**이 그 증거다(clippy 가 미사용
임포트로 알려 줬다).

**② 대화 정보를 바꾼 사람만 다른 제목을 봤다.** 제목은 도메인이 정규화하는데
(`normalize_title` 이 앞뒤 공백을 제거한다), 실시간 이벤트는 갱신 후 값을 다시 읽어
싣고 **HTTP 응답은 요청 원문을 되돌려줬다**. 바꾼 기기의 낙관적 업데이트는 공백이 붙은
제목을, 나머지 참여자는 정규화된 제목을 보게 된다. `update()` 가 정규화된 최종값과
교체 전 아바타를 함께 돌려주도록 바꿔 ①과 함께 해소했다(핸들러가 리포지토리를 열어
읽던 이유가 바로 이 두 값이었다). 응답의 **모양**은 유지했다 — 보내지 않은 필드는
여전히 `null` 이다(계약, openapi §PATCH).

### Phase 4 — 규약 잔여: 하나는 실재했고 하나는 측정이 틀렸다

**실재한 것 — `page_context` 의 요청마다 stat.** 코어에서 110곳이 부르는 가장 뜨거운
경로가 테마 디렉터리와 `assets/style.css` 에 대해 요청마다 동기 `is_dir`/`is_file` 을
돌렸다(ROADMAP 이 "손대려면 별도 결정이 필요"로 남겨 둔 항목).

**비동기화가 아니라 캐시로 고쳤다.** 이 stat 은 dentry 캐시에 걸려 마이크로초 단위인데
`tokio::fs` 로 옮기면 블로킹 풀로 넘기는 스레드 왕복이 stat 자체보다 비싸다 — 없애야
하는 것은 블로킹이 아니라 **반복**이다. 답은 테마 패키지가 설치·삭제·전환될 때만 바뀌므로
프로세스 메모로 충분하고, 무효화 지점은 스킨 매니페스트 캐시(D-144)와 **정확히 같다**.
그래서 `invalidate_skin_features()` 를 `invalidate_package_caches()` 로 넓혀 둘을 한
함수가 비운다 — 무효화 지점이 갈라지면 새 패키지 캐시를 더할 때 한쪽만 부르게 되고,
그 실패는 "재기동하면 낫는다"로 나타나 원인을 찾기 어렵다(D-144 가 겪은 실패다).
캐시 키에 테마 **디렉터리까지** 넣었다 — 그래서 테마 전환은 키가 달라 무효화 없이도
정확하고, 무효화가 필요한 경우는 "같은 id 가 설치/삭제된 경우"로 좁혀진다.
캐시를 넣은 자리에 무효화 회귀 테스트를 함께 뒀다.

**측정이 틀린 것 — `routes()` 규약 25/101.** 101 은 `.rs` **파일** 수였고, 거기에는
부모 모듈의 `routes()` 에 올바르게 위임하는 서브모듈(`admin/social/calendar.rs`,
`post/write.rs` …)이 전부 포함돼 있었다. URL 을 소유한 모듈을 세면 `core_router()` 가
merge 하는 26개가 전부이고 누락은 0이다 — **규약은 이미 100% 지켜지고 있었다.**
고칠 것이 없다는 것도 결과다.

`handlers/crates/rboard-core/src/{application,domain}` 빈 디렉터리 4개는 제거했다
(git 은 빈 디렉터리를 추적하지 않아 `git status` 에 잡히지 않던 잔재다).

### 6차 캠페인 결산

| | 값 |
|---|---|
| 코어 최대 파일 | 1,809줄 → 1,162줄(`book/prompts.rs`, D-249 가 의도적으로 남긴 프롬프트 문서) |
| 새 유스케이스 | `social_publish`(포트+서비스) · `studio_section` |
| 새 단위 테스트 | **33개** (SNS 20 · 스튜디오 12 · 패키지 캐시 1) |
| 새 통합 테스트 | 2개 (승인자 알림 · 제목 정규화 — 둘 다 사보타주로 무는 것을 확인) |
| 고친 결함 | **6건** — 승인 UTM · 승인자 알림 SQL · 워커 테스트 격리 · 되돌리기 진행 중 보호 · 서비스 우회 통로 · 갱신 응답 정규화 |
| 성능 | `page_context` 요청당 fs stat 2회 → 0회 |

**여섯 결함 중 다섯이 "합치는 행위"가 드러냈다.** 흩어져 있는 동안에는 각자 그럴듯했고,
한 함수·한 서비스로 모으는 순간 답이 다른 것이 보였다. 리팩터링의 값은 줄 수가 아니라
**같은 질문에 두 답이 있는 자리를 찾아내는 것**에 있다.

**계획의 숫자 세 개를 실행 중에 정정했다**(핸들러 sqlx 0 목표 2건, 채팅 트레이트 분해,
`routes()` 규약). 셋 다 코드를 정독하기 전에 세운 목표였고, 정독 후 근거가 없어졌다.
근거 없는 목표를 숫자 때문에 밀어붙이면 그게 곧 과설계다.

### 검증

`cargo test --workspace` **1,333개 전원 통과**(캠페인 시작 기준선은 1,319 중 1건 실패 —
Phase 1 이 고친 워커 테스트 격리 결함이다), clippy 워크스페이스 클린.

수정한 결함 셋에는 **사보타주 확인**을 붙였다 — 고친 코드를 원래대로 되돌리면 새 테스트가
실제로 실패하는지 본다. D-147 이 "silent-green"에서 배운 절차다:
① 승인자 알림 SQL 을 옛 형태로 되돌림 → `the_review_gate_only_applies_...` 실패 확인
② 갱신 응답을 요청 원문 echo 로 되돌림 → `the_response_carries_the_normalised_title_...` 실패 확인
③ 워커 테스트 격리는 되돌릴 필요가 없었다 — 기준선이 이미 그 형태로 실패하고 있었다.

`docs/LIFECYCLE.html`(D-039)은 설정 전파 문단과 최종 갱신 줄만 손봤다 — 미들웨어 계층·
기동 시퀀스·워커 구성·종료 처리는 이번 캠페인에서 바뀌지 않았다.

## D-264

**2026-08-25 · Claude Code/Codex 하네스 호환**

**결정**: 작업 규약은 루트 `AGENTS.md`를 단일 진입점으로 하고, 세션 시작·의사결정 점검·자동 테스트
라이프사이클 스크립트는 `scripts/hooks/`에서 공유한다. Claude Code는 `.claude/settings.json`,
Codex는 `.codex/hooks.json`에서 같은 스크립트를 호출한다. 자동 테스트 성공 마커도 도구 중립적인
`.hooks/.last-test-ok`로 옮긴다.

**이유**: Claude 전용 경로(`CLAUDE.md`, `.claude/hooks/`)에 로직과 규약이 있으면 동일한 저장소에서
Codex 세션이 같은 안전장치를 잃는다. 도구별 설정 형식은 남기되 실행 로직은 한 곳만 유지해야
두 하네스가 동일하게 동작하고 이후 변경 누락도 방지된다.

**대안**: 내용이 같은 `CLAUDE.md`와 Codex 전용 훅 사본을 유지 — 두 파일이 조용히 갈라질 위험이
커서 기각. Codex에만 규약 주입 — Claude의 기존 세션 시작·종료 보호가 약화되므로 부적합.

## D-287

**2026-11-07 · 게시판 운영을 공개 화면에서 `/admin/posts` 로 — 담당자 스코프 포함**

**결정**: 글 이동·복사·공지 지정을 공개 화면(글보기의 이동·복사 폼, 글쓰기 폼의 공지 체크박스)에서 빼고
백오피스 `/admin/posts` 의 일괄 처리(삭제·이동·복사·공지 지정/해제)로 옮긴다. `POST /post/{id}/move`,
`/post/{id}/copy` 라우트는 제거한다. D-020(공지를 글쓰기에서 지정)·D-022/D-023(공개 화면의 이동·복사)의
진입 경로만 번복이고, 이동·복사·공지의 **규칙**은 그대로다.

**운영 가능 판정 하나로 통일한다** (`domain/board_admin.rs`):

```
운영 가능 = 게시판 관리자(boards 권한 또는 담당자, D-049) ∧ 들어갈 수 있음(audience, D-246)
```

- 목록 범위, 일괄 처리의 원본 글, 이동·복사 대상이 전부 이 판정을 쓴다. 대상 판정이 예전(`load_board`,
  "들어갈 수 있으면 됨")보다 좁아졌다 — 담당자가 자기 글을 남의 게시판으로 밀어 넣지 못한다.
- 가드 `BoardDesk` 가 운영 가능 게시판 목록을 핸들러에 건네고, 핸들러는 이 값 밖을 조회하지 않는다.
  요청 ids·대상 id 는 `application/post_bulk.rs` 가 그 목록으로 재검증한다(폼 값을 믿지 않는다).
- 담당자는 관리 권한(caps)이 없어 `RequireCap<Boards>`·`Staff` 를 통과하지 못한다. 공개 UI 를 없애면서
  담당자가 기능을 잃지 않도록 `/admin`(`AdminEntry`)과 `/admin/posts`(`BoardDesk`)만 담당자에게 연다.
  내비·공개 헤더 노출은 같은 판정(`auth::can_open_board_desk` → `page_context.can_manage_posts`)을 써서
  "보이는 메뉴 = 쓸 수 있는 메뉴"(D-048)를 지킨다. 일반 회원 요청에는 쿼리가 나가지 않는다.
- **공지 보존은 저장 경로에서 해결한다.** 예전 경로는 `can_notice ? 폼값 : 기존값` 이라 폼에서 체크박스만
  지우면 관리자가 수정할 때마다 공지가 꺼진다. `EditedPost` 에서 공지 필드를 없애고 UPDATE 도 그 열을
  쓰지 않게 했다 — 글 수정이 값을 읽지도 쓰지도 않으므로 일괄 처리와 경합해도 되돌리지 않는다.
  새 글은 항상 공지가 아니다(`is_notice` 폼 값은 관리자가 보내도 무시).

**규칙을 하나 더한 곳 — 임시저장 글은 복사에서 제외한다.** 예전 `copy_post` 는 초안도 복사했고 사본은
발행 상태로 생겼다. 초안 글보기까지 직접 들어가야 닿던 경로가 체크박스 한 번이 되면 남의 초안이 공개되므로
막았다(제외 건수로 화면에 드러난다). 공지 지정도 답변글(D-020)과 초안은 제외하고, 해제는 조건이 없다.
그 밖의 복사 의미(첨부 물리 복사·대상 폴더, 카테고리 초기화, 비밀글·작성자 유지, 공지·답변 관계·태그·요약
미승계, 같은 게시판 복사 허용)와 이동 의미(스레드 통째, 같은 게시판이면 무동작)는 보존했다.

**`action` 은 명시 필수다.** 폼에 `action` 이 없으면 삭제가 아니라 무동작이다 — 옛 `/admin/posts` 는
제출이 곧 삭제였지만, 필드 하나 빠진 제출이 글을 지우면 안 된다(D-246 "명시적 지정이 없으면 아무 일도 없다").

**`boards` 권한자의 범위가 좁아졌다.** 옛 `/admin/posts` 는 audience 를 보지 않아 `staff_cap` 을 못 가진
`boards` 권한자도 내부 게시판 글을 목록·삭제할 수 있었다(D-246 게이트 우회). 이제 공개 경로와 같은 판정이다.

**감사 로그(audit.rs) 대상 아님**: 기준은 권한·금전·자격증명 조작과 프라이버시 경계 열람(D-138, D-253)이다.
글 운영은 어느 쪽도 아니고 공개 화면 시절에도 기록하지 않았다. 일괄 삭제의 조정 이벤트(D-136) 기록은 유지한다.

**유의**: 담당자의 운영도 이제 `/admin` 경로라 `admin_ips` 허용 목록을 탄다. 허용 목록을 쓰는 사이트에서
담당자 IP 가 목록 밖이면 예전 공개 경로와 달리 403 이다.

**파생 사이트 (D-081)**: 라우트 제거는 사용자 결정에 따른 즉시 제거로 CHANGELOG 에 BREAKING 으로 기록했다.
옛 `post_view.html` 오버레이가 `move_boards | length` 로 500 이 되지 않도록 컨텍스트 값은 빈 목록으로
한 릴리스 유지한다(Deprecated).

**대안**: `Staff` 가드에 담당자 포함 — `Staff` 를 쓰는 다른 핸들러가 조용히 함께 열려 기각. 담당자용 별도
화면 — 판정과 UI 가 둘이 되어 기각. 공개 라우트 한 버전 유예 — 공개 UI 를 없애는 변경의 목적과 맞지 않고
`#[deprecated]` 로 알릴 수 없는 URL 이라 기각. 이동·복사를 `BulkAction` 없이 라우트별로 분리 — 같은
재검증을 네 번 쓰게 되어 기각.

**검증**: 도메인 단위 16 + 유스케이스 단위 10(가짜 리포지토리) + 통합 14(`tests/posts_admin.rs`).
사보타주 확인(D-147): ① `in_scope` 를 무력화 → `forged_ids_of_other_boards_are_ignored` 실패 확인,
② 저장 경로를 `is_notice` 를 쓰는 형태로 되돌림 → `editing_keeps_the_notice_flag` 실패 확인.

## D-288: 파생 사이트 이관 중 찾은 코어 수정 — 내부 게시판 누출 + `sanitize_html` 재노출 (2026-11-07)

실서비스 파생 사이트(CodeIgniter 원본 이관, 비공개 저장소에서 관리)를 만들다 찾은 코어 문제 둘을 고쳤다.
사이트 고유 결정은 그 사이트 저장소의 `docs/DECISIONS.md` 에 있다.

1. **내부 게시판 누출 수정**: `/post/{id}.md` 가 등급만 보고 `audience` 를 보지 않아, 등급 1 인 내부 게시판(D-246)
   글이 비회원에게 나갔다(D-246 이후 잠복). `b.audience = 'site'` 를 넣고 `staff_board` 테스트로 고정했다.
   같은 패턴의 AI 작문 참고 글 조회 2곳도 고쳤다 — 내부 글이 외부 AI 제공자로 나가지 않게.
2. **`handlers::sanitize_html` 재노출** — 파생 사이트의 자체 글쓰기 화면도 코어와 같은 정화 정책(D-008)을 써야 한다.


## D-289: 비로그인 관리자 화면 요청은 로그인 화면으로 (2026-11-07)

**결정**: 로그인하지 않은 채 `/admin` 또는 `/admin/...` 를 **GET** 으로 열면 `/login` 으로 보내고, 로그인에
성공하면 원래 열려던 경로로 돌려보낸다. 로그인했지만 권한이 없는 회원은 지금처럼 홈으로 간다.

- **한 곳에서 거른다**: 미들웨어 `admin_login_gate`(세션 안쪽, CSRF 안쪽)가 경로 접두사로 판정한다. 가드
  (`RequireCap`·`Staff`·`AdminEntry`·`BoardDesk`)와 `require_cap` 을 각각 고치면 하나를 빠뜨리기 쉽고, 관리
  라우트는 여러 모듈(wiki·ai·appearance·files·api·사이트 라우트)에 흩어져 있다. 미들웨어는 "누구인지 모름"만 다루고
  권한 판정은 여전히 가드가 한다.
- **POST 는 건드리지 않는다**: 로그인 화면으로 보내면 폼 본문을 잃는다. 비로그인 POST 는 가드가 홈으로 돌린다.
- **복귀 경로**: 세션 `login_return` 에 경로+쿼리를 넣고, 로그인 성공 시 꺼내 한 번만 쓴다. OAuth 동의(D-057)가
  우선이다. 사이트 안 경로만 받는다(`//`, `/\` 로 시작하는 값과 절대 URL은 홈으로) — `login_destination` 순수 함수와
  단위 테스트가 지킨다.
- **권한 없는 회원을 로그인 화면으로 보내지 않는 이유**: 이미 로그인한 사람에게 로그인 창을 다시 띄우면 같은 화면이
  되풀이된다.

**대안**: 가드 거절을 전부 `/login` 으로 바꾸는 안 — 로그인한 비권한자가 로그인 화면에 갇힌다. 기각.
**영향**: 비로그인 `/admin*` GET 의 리다이렉트 위치가 `/` → `/login` (테스트 3건 갱신).

## D-290: 게시글·태그 다국어 — D-244 를 글로 넓힌다 (2026-11-07)

**배경**: 화면 언어를 EN/JA 로 바꿔도 글은 한국어였다. D-244 는 운영자 입력 **이름**(메뉴·게시판·그룹)만 다뤘다.
회사 소개처럼 글이 곧 화면인 사이트에서는 반쪽이 된다.

**결정**
1. **`post_translations(post_id FK CASCADE, lang, title, summary, content, updated_at)`** (마이그레이션 0052).
   원문(`posts`)은 기본 언어의 값이자 폴백이다. 빈 칸은 원문이 보인다. 세 칸이 모두 비면 행을 지운다
   (에디터의 `<p><br></p>` 도 빈 것으로 본다 — `domain::localize::html_is_blank`).
2. **조회 뒤 덧씌우기**(`localize::overlay_posts`): D-244 는 조인이었지만, 글 제목을 읽는 쿼리는 목록·홈 위젯 5종·검색·
   이웃/관련 글·스크랩처럼 바인딩 번호가 제각각이라 조인을 끼우면 번호를 하나하나 다시 매겨야 한다. 덧씌우기는 화면당
   왕복 한 번이고 **기본 언어로 볼 때는 쿼리하지 않는다.** 본문은 글 보기에서만 읽는다(`post_text`).
   `<article lang>` 에 실제로 보이는 언어를 쓴다(원문 폴백이면 기본 언어).
3. **검색은 번역문도 찾는다**(`post_search_or`) — 영어 화면에서 영어로 찾아도 걸린다. 검색할 때만 붙는다(D-138).
4. **편집 권한 = 원문 편집 권한**(`owned_post`: 글쓴이·게시판 관리자). 화면은 `/post/{id}/translate?lang=` —
   언어 탭, 원문 보기, 저장. 원문이 번역 뒤에 고쳐지면(`posts.updated_at` > 번역 `updated_at` + 1분) "원문 수정됨"을 띄운다.
   번역 본문도 `sanitize_html`(D-008)을 지난다.
5. **AI 초안**(`POST /post/{id}/translate/ai`): AI 보조(D-064)와 같은 규칙 — 관리자만, `admin_assist` 배정 모델,
   일일 예산(D-149). **저장하지 않고 칸만 채운다** — 사람이 읽고 저장해야 공개된다.
6. **태그는 값/이름 분리**(`tag_translations(tag, lang, label)`, 0053) — 카테고리(D-244)와 같은 규칙. 태그 문자열은
   주소(`/board/{slug}/tag/{tag}`)와 필터 값이라 번역하지 않는다. 화면에는 `tag_items`(value, label)·`tag_cloud[].label`·
   `active_tag_label` 을 준다(기존 `tags`·`tag` 는 호환용으로 그대로). 태그는 행이 없는 문자열이라 FK 대상이 없다 —
   쓰이지 않는 태그의 번역이 남아도 화면에 영향이 없다. 관리 화면 `/admin/tags`(`boards` 권한).
7. **RSS·사이트맵·`/post/{id}.md`·관리자 목록은 원문**이다. 세션 언어가 없는 소비자이고, 관리자는 원문을 다룬다.

**대안**: ① 범용 `content_translations` — FK 불가(D-244와 같은 이유) 기각. ② 언어별 별도 글(글 복제 + 언어 컬럼) —
댓글·추천·첨부·조회수가 언어마다 갈라지고 목록에 같은 글이 언어 수만큼 나온다. 기각. ③ 표시 시점 자동 기계번역 —
외부 호출이 페이지 응답 경로에 들어가고 품질 검수가 불가능하다. AI 는 초안까지만(5번).


## D-291: (파생 사이트 결정 — 해당 사이트 저장소에 기록) (2026-11-07)

번호만 예약한다. 영업 문의 폼은 한 파생 사이트의 기능이라 그 저장소의 `docs/DECISIONS.md` 에 있다.


## D-292: 글관리 제목은 관리자 상세로, 공개 화면은 새 창 아이콘으로 (2026-11-07)

**결정**: `/admin/posts` 목록의 제목은 새 화면 `/admin/posts/{id}`(관리자 안의 글 상세)로 간다. 공개 글은 제목 바로
옆 열의 새 창 아이콘(`target="_blank" rel="noopener"`)으로 연다.

- **상세 화면**: 본문·요약·태그·첨부·댓글 목록과 정보(게시판·글쓴이·작성/수정일·조회·추천·번역 언어)를 보여 주고,
  **그 글 하나만** 공지 지정/해제·이동·복사·삭제한다. 수정·번역은 기존 화면(`/post/{id}/edit`·`/translate`)으로 연결한다.
- **처리 경로는 하나**: 개별 처리도 목록과 같은 `POST /admin/posts`(D-287)를 쓴다 — 규칙·운영 범위 재검증이 두 갈래가
  되지 않게. 폼의 `detail` 값으로 돌아갈 곳만 정한다(`bulk_return_path`, 순수 함수): 처리 대상이 정확히 그 글 하나이고
  삭제가 아니면 상세로, 그 밖에는 목록으로. `detail` 이 처리 대상과 다르면 믿지 않는다.
- **범위**: 가드는 목록과 같은 `BoardDesk`. 운영 가능한 게시판의 글이 아니면 목록으로 돌려보낸다(존재 여부를 드러내지
  않는다). 비밀글·임시저장도 보인다 — 운영 대상이고 범위는 이미 게시판 운영 권한으로 좁혀져 있다.
- 아이콘은 인라인 SVG(`partials/icon_external.html`)다 — 코어 관리 화면에는 아이콘 폰트가 없고, AdminLTE 테마에서도 같게 보인다.

**대안**: 목록 행을 펼쳐 미리보기(htmx) — 긴 본문·이미지가 표를 밀어내고 개별 처리 버튼을 둘 자리가 어색하다. 기각.

## D-293: 관리자 글 수정 화면 + 폼에 없던 칸은 지우지 않는다 (2026-11-07)

**결정**
1. **`/admin/posts/{id}/edit`** — 글 상세(D-292)의 수정 버튼이 관리자 레이아웃 안의 수정 화면으로 간다. 가드는
   `BoardDesk`, 운영 범위 밖이면 목록으로. **폼과 저장 경로는 공개 수정과 하나다**: 폼 본문을 `partials/post_form_body.html`
   로 뽑아 두 화면이 함께 쓰고, 저장은 같은 `POST /post/{id}/edit` 에 `?back=admin` 을 붙인다 — 검증·초안 발행·포인트
   규칙(EditPostService)이 두 갈래가 되지 않게. 돌아갈 곳은 순수 함수 `edit_paths` 가 정한다(`admin` 이면 상세
   `?saved=1`·실패 시 관리자 폼, 그 밖의 값은 공개 화면 — 주소창 값을 경로로 쓰지 않는다). 첨부 삭제도 같은 `back` 을 따른다.
2. **버그 수정 — 수정 저장이 태그를 지웠다.** 태그·표지 칸은 블로그형 스킨(`board.skin == "blog"`)에서만 그려지는데,
   저장은 칸이 없어도 빈 값으로 덮어써 **다른 스킨 게시판의 글을 고치면 태그가 사라졌다**(공개 수정 화면도 같음).
   멀티파트에 그 칸이 **있었는지**(`sent_tags`·`sent_cover`)를 기록해, 없던 칸은 기존 값을 유지한다(`keep_unsent`).
   칸이 있었는데 비웠다면 지운 것으로 본다.

**대안**: 관리자 전용 저장 핸들러 — 규칙이 두 곳에 생긴다. 기각.

## D-294: 사이트 아이콘은 테마가 덮어쓰는 조각으로 (2026-11-07)

**결정**: `base.html` 의 기본 아이콘(`/static/favicon.svg`) 선언을 `partials/favicon.html` 로 뺀다. 테마는 같은 이름의
파일로 자기 아이콘(`.ico`·`png`·`apple-touch-icon`)을 선언한다.

**이유**: 테마가 `{% block head %}` 에 아이콘을 더해도 코어 SVG 가 먼저 선언돼 있어, 브라우저는 SVG 를 골라 Ondol
아이콘을 보였다. 또 `head` 블록을 쓰지 않는 코어 화면(번역·로그인 등)에는 테마 아이콘이 아예 없었다. 조각 하나를 테마가
바꾸면 모든 화면이 같은 아이콘을 쓴다.

## D-295: 로그인 복귀 경로는 세션이 아니라 주소에 + 로그인한 채 연 로그인 화면은 넘긴다 (2026-11-07)

**배경 (D-289 보완)**: 관리자 탭 여러 개가 세션 만료로 모두 로그인 화면이 된 상황. 한 탭에서 로그인한 뒤 다른 탭을
새로고침하면 (1) 이미 로그인했는데도 로그인 폼이 다시 나오고, (2) 복귀 경로를 세션 한 칸(`login_return`)에 두었기 때문에
탭끼리 덮어써 먼저 로그인한 탭이 가져가 버려 나머지 탭은 목적지를 잃었다.

**결정**
1. 관리자 로그인 유도는 `/login?next=<인코딩된 경로>` 로 보낸다(`middleware::login_url`). 로그인 폼은 `next` 를 숨은 칸으로
   다시 실어 보낸다. 세션 키 `login_return` 은 없앤다.
2. **이미 로그인한 채 `GET /login`** 이면 폼 대신 `next`(없거나 사이트 밖이면 `/`)로 303 — 다른 탭에서 로그인한 뒤의 새로고침이
   곧 원래 화면이 된다.
3. 검증은 그대로 `login_destination` 하나(사이트 안 경로만, `//`·`/\`·절대 URL 거부). 폼에 다시 넣을 때는 HTML 이스케이프한다.

**대안**: 세션에 탭별 키를 두는 안 — 탭을 식별할 값이 없다. 주소가 곧 탭의 상태다. 기각.


## D-296 ~ D-303: (파생 사이트 결정 — 해당 사이트 저장소에 기록) (2026-12-14)

번호만 예약한다. 공개 화면 개편·국기 언어 전환·디자인 정리 등 한 파생 사이트의 결정이라 그 저장소의 `docs/DECISIONS.md` 에 있다.

## D-304: Ondol 을 로그인 제공자로 — OIDC userinfo · 신원 스코프 · 앱별 로그인 허용 그룹 (2026-12-14)

**배경**: 사내 위키(Outline) 같은 외부 앱이 Ondol 계정으로 로그인하게 하려 한다. Outline 은 OIDC 클라이언트로
`/oauth/authorize`(authorization code) → `/api/oauth/token`(client_secret) → **userinfo**(Bearer GET, `email` 필수,
`sub`·`name`·`preferred_username`)를 쓰고 scope 로 `openid profile email` 을 요청한다. id_token·discovery 문서는 쓰지 않는다
(주소를 직접 설정). 그리고 위키 앱으로는 **지정한 회원(직원)만** 통과해야 한다 — 사용자 결정(2026-12-14): "www 쪽에서 막는다".

**결정**
1. **`GET|POST /api/oauth/userinfo`** (OIDC Core 1.0 §5.3). 토큰 검증은 `/api/v1` 과 **같은 `require_api` 미들웨어**에 맡긴다
   (만료·철회·앱 정지·기기 폐기·레이트리밋·감사로그) — 검증 경로를 둘로 만들지 않는다. 그 뒤:
   - 앱 토큰(client_credentials, `user_id` 없음) → `403 user_token_required`. `openid` 없이 발급된 토큰 → `403 insufficient_scope`.
   - 응답 `{sub, name, preferred_username, email, email_verified}`. `sub` = 회원 id 문자열(아이디·이메일은 바뀔 수 있다).
     `profile` → `name`(닉네임)·`preferred_username`(아이디), `email` → `email`·`email_verified`. 스코프에 없는 클레임과 빈 이메일은 **키째 뺀다**.
   - **회원 상태는 기존 로그인 규칙(`evaluate_login`) 순서로 본다**: 정지 → 탈퇴 유예(D-175) → 휴면 → 이메일 미인증이면 `401 invalid_token`.
     휴면은 사이트에 직접 로그인해야 풀린다(userinfo 가 휴면을 풀면 안 된다). 이메일 미인증을 막는 이유: 비밀번호 로그인이 이미 막는
     상태이고, 외부 앱은 이메일로 계정을 잇는 경우가 많아(Outline) 확인 안 된 이메일을 신원으로 내주면 남의 계정에 이어질 수 있다.
   - 판정은 `domain/oauth.rs`(`userinfo_access`·`userinfo_claims`, 단위 테스트).
2. **신원 스코프 `openid profile email`** 은 앱별 허용 스코프(`api_clients.scopes`)에 적지 않아도 **사용자 위임(authorize)에서 항상 부여**한다
   (`delegated_scopes`). 내주는 것은 동의하는 **그 회원 자신의** 식별자·이름·이메일뿐이고 본인이 동의 화면에서 허락한다 —
   남의 대화가 섞이는 채팅(D-207)과 달리 관리자 승인이 지킬 것이 없다. 앱 토큰(client_credentials)에는 "나"가 없으므로
   종전 필터(`:read` 만)대로 부여되지 않는다. 그 밖의 모르는 스코프는 종전처럼 조용히 뺀다(RFC 6749 §3.3).
3. **앱별 로그인 허용 그룹** — 새 표 `api_client_login_groups(client_id, group_id)`(마이그레이션 0054). 그룹은 **D-048 의 `member_groups` 그대로**.
   - 행이 없으면 제한 없음(기존 동작). 있으면 회원이 그 중 **하나 이상**에 속해야 한다(`login_group_allowed`, 순수 함수).
   - **슈퍼관리자도 예외 없음** — 요구가 "지정한 회원만"이다. 관리자도 그룹에 넣어야 들어온다(D-048 의 `is_admin` 단축은 관리 권한 판정용).
   - 거는 자리: `GET /oauth/authorize`(동의 화면 대신 i18n 안내 403 + 앱으로 돌아가는 `error=access_denied` 링크),
     `POST /oauth/authorize`(화면을 건너뛴 직접 POST 도 코드 없이 `error=access_denied`), 코드 교환(그 사이 빠졌으면 `invalid_grant`),
     **refresh**(`invalid_grant`), userinfo(`401`). refresh 를 막는 이유: 안 막으면 그룹에서 뺀 직원의 외부 앱 세션이
     refresh 토큰 만료(30일)까지 이어진다. 옛 refresh 토큰은 철회하지 않는다 — 어차피 못 쓰고, 그룹에 다시 넣으면 이어 쓴다.
     **한계**: 외부 앱이 자기 세션을 따로 두면(Outline 은 로그인 뒤 userinfo·refresh 를 다시 부르지 않는 것으로 안다 — 확인 필요)
     그 세션은 여기서 끊을 수 없다. 그룹에서 뺀 직원은 외부 앱에서도 정지해야 즉시 막힌다.
   - **그룹 FK 는 RESTRICT, 그룹 삭제 화면도 쓰이는 그룹은 지우지 않는다.** CASCADE 면 허용 그룹이 지워질 때 행이 사라져
     "행 없음 = 제한 없음"이 되어 직원 전용 앱이 모든 회원에게 열린다(fail-open). 앱 쪽 FK 는 CASCADE(D-005).
   - 조회 실패는 500 으로 전파한다 — 빈 목록으로 뭉개면 DB 장애가 "제한 없음"이 된다(D-101).
   - 설정 저장 때 고른 그룹이 **하나라도** 없으면(그 사이 삭제·폼 변조) 롤백하고 안내한다 — 조용히 빼면 0행이 되어 열린다.
4. **관리 화면 `/admin/api/{id}/settings`**(`Capability::Api`, 목록의 "설정" 버튼): redirect_uri(한 줄에 하나)와 로그인 허용 그룹을
   **한 트랜잭션으로** 저장한다. redirect_uri 는 `parse_redirect_uris` 로 검증 — `http(s)://` 절대 주소, 호스트 필수, `#`·사용자정보(`user@`) 금지
   (RFC 6749 §3.1.2), `\`·숫자 아닌 포트 금지, **평문 `http` 는 루프백(`localhost`·`127.0.0.1`·`[::1]`)만**(RFC 9700 §2.1).
   하나라도 틀리면 아무것도 저장하지 않고 틀린 값을 짚어 다시 그린다. 지금까지 redirect_uri 를 넣는 화면이 없어
   사용자 위임 앱은 DB 를 직접 고쳐야 했다.
5. **토큰 엔드포인트가 `client_secret_basic` 도 받는다** (RFC 6749 §2.3.1 — 인가 서버는 MUST). 본문에 client_id/secret 이 없으면
   `Authorization: Basic base64(urlencode(id):urlencode(secret))` 에서 채우고(`parse_basic_client_auth`), 그 뒤는 본문 방식과 **같은 검증**을 지난다.
   한 요청에 두 방식을 섞으면(헤더 + 본문 `client_secret`, 또는 client_id 불일치) `invalid_request`(§2.3 MUST NOT).
   많은 OAuth 라이브러리가 설정에 따라 이 방식으로 보낸다.
6. **기밀 클라이언트는 PKCE 를 써도 시크릿을 함께 확인한다** (RFC 6749 §4.1.3). 예전 코드 교환은 "code_challenge 가 있으면 시크릿 생략"이라,
   이번에 관리 화면에서 redirect_uri 를 바꿀 수 있게 되면서 redirect_uri 만 손에 넣으면 기밀 앱 토큰을 시크릿 없이 받는 길이 됐다.
   공개 클라이언트(`client_type=public`)는 종전대로 PKCE 만. userinfo 401 에는 `WWW-Authenticate: Bearer error="invalid_token"`(RFC 6750 §3),
   성공에는 `Cache-Control: no-store`.

**확인 필요 (미정)**: 회원이 `/profile` 에서 이메일을 바꿔도 `email_verified` 가 그대로 남는다(기존 동작). userinfo 가 그 값을 신원 주장으로
내보내므로, 이메일로 계정을 잇는 외부 앱에서 다른 사람의 이메일로 바꿔 그 사람 계정에 들어갈 수 있다. 로그인 허용 그룹이 있으면 그룹
안 회원(직원)으로 좁혀지지만 막히지는 않는다. 고치는 방법(이메일 변경 시 재인증 / 인증된 이메일 따로 기록 / 직원 이메일 변경 잠금)은
로그인 동작을 바꾸므로 사용자 결정 뒤에 한다. → **D-306 에서 해소**(확인 대기 방식, 사용자 지시 2026-12-15).

**대안**: ① 외부 앱(Outline) 쪽에서 이메일 도메인으로 거르기 — 사내 메일 도메인이 없고, 직원 판정의 원본은 Ondol 회원 그룹이다. 기각.
② 앱별 새 "허용 회원 목록" — D-048 그룹과 겹치는 개념이 하나 더 생긴다. 기각. ③ 신원 스코프를 앱 생성 때 고르는 일반 스코프로 —
본인 정보에 관리자 승인 단계를 두는 셈이라 얻는 것이 없고, 기존 앱마다 다시 등록해야 한다. 기각. ④ id_token(JWT) 발급 —
서명 키 관리·JWKS 가 따라오는데 지금 쓰는 클라이언트(Outline)는 userinfo 로 충분하다. 필요해지면 그때(미정).

## D-305: 앱별 "동의 생략" — 관리자가 켠 기밀 앱은 동의 화면 없이 바로 code (2026-12-15)

**배경**: D-304 로 사내 위키(Outline)가 Ondol 로 로그인하게 됐는데, 위키에 들어갈 때마다 `/oauth/authorize` 동의 화면이 뜬다.
사용자 결정(2026-12-15): **관리자가 앱 설정에서 "동의 생략"을 체크한 앱은 동의 화면 없이 바로 code 를 발급해 redirect_uri 로 보낸다.**
"한 번 허용하면 기억하는 방식"은 채택하지 않는다.

**결정**
1. `api_clients.skip_consent BOOLEAN NOT NULL DEFAULT FALSE` (마이그레이션 0055). 기본 꺼짐 = 기존 동작.
2. **관리자만 켠다** — `/admin/api/{id}/settings`(`Capability::Api`)의 체크박스. 회원 셀프서비스 `/developer/apps` 에는 노출하지 않는다.
   저장 검증(`skip_consent_setting`, 순수 함수): **기밀 클라이언트(`client_type='confidential'` + 시크릿 보유) + redirect_uri 1개 이상**일 때만
   켤 수 있다. 아니면 아무것도 저장하지 않고 i18n 안내로 다시 그린다. 끄는 것은 언제나 된다.
3. **`GET /oauth/authorize` 판정은 `domain::oauth::authorize_step`**(순수 함수, 단위 테스트). 핸들러는 지금과 같은 순서로
   로그인 확인(안 했으면 로그인 → 복귀) → 클라이언트·활성·redirect_uri 정확 일치(`load_authz_client`) → 로그인 허용 그룹을 본 뒤
   값만 넘긴다. 자동 발급(`IssueCode`)은 **다음을 모두** 만족할 때만:
   - 로그인 허용 그룹 안 — **그룹 판정이 언제나 먼저**다. 그룹 밖은 플래그와 상관없이 D-304 안내 화면(403) + `error=access_denied`.
   - `skip_consent` 켜짐, 그리고 런타임에도 **기밀 클라이언트**(설정 뒤 앱 종류·시크릿이 바뀌어도 자동 승인하지 않는다).
   - `response_type=code`.
   - 회원 상태가 로그인 가능(정지·탈퇴 유예·휴면·이메일 미인증이 아님 — `userinfo_access` 재사용). 아니면 종전처럼 동의 화면.
   - 앱이 `prompt=consent` 를 보내지 않음(OIDC Core 1.0 §3.1.2.1 — 앱이 동의를 명시적으로 요구하면 화면을 보인다).
   - 부여 스코프가 `openid` 를 포함한 **신원 스코프(openid·profile·email)뿐**. 쓰기·주문 같은 그 밖의 권한은 관리자가 앱에 허용했더라도
     회원 본인이 화면에서 허락한다 — "동의 생략"은 로그인(신원 확인) 용도로 좁힌다.
4. code 발급은 동의(POST)와 같은 `issue_code` 를 쓴다(중복 없음). 자동 발급 코드도 교환 규칙이 같다 — 기밀 클라이언트는 시크릿 필수(D-304 §6),
   그룹을 코드 교환·refresh·userinfo 에서 다시 본다.
5. **`prompt=none`**(OIDC Core §3.1.2.1 — 화면을 띄우면 안 된다)도 함께 처리: 동의가 필요하면 `error=consent_required`, 그룹 밖이면
   `error=access_denied`, 로그인 안 했으면 클라이언트·redirect_uri 를 확인한 뒤 `error=login_required` 로 redirect_uri 에 돌려보낸다.
   `prompt=login`·`select_account`·`max_age` 는 지원하지 않는다(무시, 종전과 같음).

**근거 (표준)**
- RFC 6749 §10.2: 클라이언트를 인증하지 않거나 다른 수단 없이 반복 인가 요청을 자동 처리하지 말라(SHOULD NOT).
  → 기밀 클라이언트만 + 등록 redirect_uri 정확 일치 + 코드 교환 시 시크릿 필수. 남이 만든 authorize 주소로 코드를 받아도 코드는 등록된 주소로만 가고, 시크릿 없이는 못 바꾼다.
- RFC 9700 §4.1.1: 자동 승인은 공개 클라이언트에는 권하지 않는다 → 공개 앱은 저장도, 런타임 자동 승인도 막는다. §2.1 redirect_uri 정확 일치(기존 D-059·D-304).
- RFC 9700 §4.11.2: 인가 서버는 먼저 사용자를 인증해야 하고(MUST), 신뢰하는 redirect_uri 로만 자동 리다이렉트(SHOULD) → 로그인 뒤에만,
  관리자가 등록한 주소로만 보낸다. `login_required` 는 등록 주소 확인 뒤에만 보낸다(열린 리다이렉터가 되지 않게).
- OIDC Core 1.0 §3.1.2.4: 동의는 "사전 관리자 동의" 등 다른 방법으로 성립할 수 있다 → 관리자 체크가 그 동의다.
- RFC 9700 §2.1.1: 기밀 클라이언트도 PKCE 를 권한다(RECOMMENDED) — 강제하지 않는다. Outline 등 기존 클라이언트가 PKCE 없이 오기 때문(확인 필요). 켜면 그대로 검증한다.

**대안**: ① 회원별 동의 기억(한 번 허용하면 다음부터 생략) — 사용자가 채택하지 않음(2026-12-15). ② 모든 신원 스코프 요청을 자동 승인 —
서드파티 앱이 회원 모르게 신원을 받는다. 기각. ③ 동의 생략 앱이면 모든 스코프 자동 — 관리자 실수 한 번에 쓰기 권한이 조용히 나간다. 기각(신원 스코프만).

**남은 위험**: 동의 생략 앱의 시크릿이 새면, 공격자가 로그인한 직원 브라우저를 authorize 주소로 보내는 것만으로(클릭 없이) 그 직원의 code 를
등록된 위키 주소로 흘려보낼 수 있다 — 다만 code 는 위키 주소로만 가므로 공격자가 받으려면 redirect_uri 도 장악해야 한다. 시크릿 유출 시 즉시 재발급할 것.
D-304 의 "이메일 변경 시 email_verified 유지" 위험은 그대로(확인 필요). → **D-306 에서 해소**.

## D-306: 이메일 변경은 확인 대기 — 새 주소의 링크를 눌러야 바뀐다 (2026-12-15)

**배경**: D-304 의 "확인 필요". 회원이 `/profile` 에서 이메일을 바꾸면 `users.email` 이 바로 바뀌고 `email_verified` 는 true 로 남았다.
userinfo 가 그 값을 신원으로 내보내므로, 직원 A 가 이메일을 직원 B 의 주소로 바꾸면 이메일로 계정을 잇는 외부 앱(Outline 위키)에서
B 의 계정에 들어갈 수 있었다. 사용자 지시(2026-12-15): **새 이메일은 확인 대기로 두고, 새 주소로 보낸 확인 링크를 눌러야 실제 email 로 바뀐다.
그 전까지 기존 이메일·인증 상태는 그대로**(로그인이 끊기거나 잠기지 않게).

**결정**
1. **저장은 기존 `email_tokens` 표를 재사용** (마이그레이션 0056): `new_email TEXT NULL`·`created_at` 컬럼 추가. `new_email` 이 있는 행이 변경 토큰,
   없는 행은 종전 가입 인증 토큰(D-022). 원본 토큰은 메일로만, DB 에는 sha256(D-059). 만료 24시간(가입 인증과 같음), 정리는 기존 maintenance 작업.
   `users` 에 대기 컬럼을 따로 두지 않는다 — 대기 상태 = 유효한 변경 토큰. 회원당 대기는 하나(새 요청·다시 보내기는 앞의 것을 지운다).
2. **판정은 순수 함수** `domain::member::email_change(current, requested)` → `Keep` / `SetNow`(비우기·대소문자만 변경) / `Verify`(새 주소) / `InvalidEmail`.
   비우기는 즉시: 빈 이메일은 userinfo 에서 키째 빠지므로 사칭 수단이 아니다. 대소문자만 다른 주소는 같은 우편함(유니크 인덱스도 lower 기준)이라 즉시.
   형식 검사(`is_plausible_email`)는 최소한 — 진짜 검증은 링크(우편함 소유)가 한다.
3. **중복은 두 번 본다**: 요청 때(`UpdateProfileService` — 닉네임 등도 저장하지 않고 거부)와 확인 때. 확인은 **한 트랜잭션**:
   `UPDATE email_tokens SET used … WHERE NOT used AND expires_at>=now() RETURNING`(원자적 소비 — 같은 링크 동시 클릭도 한 번) →
   회원 행 `FOR UPDATE` → 다른 회원 사용 여부 재검사 → `UPDATE users SET email, email_verified=TRUE`. 두 확인이 같은 순간 겹치면
   부분 유니크 인덱스(`uq_users_email_ci`, D-147)가 막고 그 위반(23505)도 "그 사이 다른 계정이 씀"으로 답한다.
4. **링크 경로는 `/profile/email/confirm?token=`** — 가입 인증 `/verify-email` 과 분리한다. `/verify-email` 은 `new_email IS NULL` 토큰만 받는다
   (변경 토큰을 가입 인증으로 쓰지 못하게). 로그인은 요구하지 않는다: 토큰은 본인이 로그인해 만든 것이고 링크 클릭이 새 우편함 소유 증명이다.
5. **확인 뒤 옛 주소로 변경 알림** (OWASP ASVS 계정 변경 알림) — 기존 메일 인프라(`render_template` + `Mailer`, D-151 언어 폴백) 사용.
   새 시나리오 `email_change`(링크)·`email_changed`(알림, 새 주소는 `k***@domain` 으로 가림 — `mask_email`). 발송 실패는 변경을 되돌리지 않는다.
6. **프로필 화면**: "확인 대기 중: xxx (~만료 시각) [다시 보내기] [변경 취소]". 다시 보내기는 1분 간격(남의 우편함으로 메일 폭탄 방지).
7. **관리자 경로(`/admin/members/{id}`)는 즉시 변경 유지** — 관리자의 변경이 곧 보증이다(오타 정정·우편함 분실 지원, 링크를 받을 수 없는 경우).
   `email_verified` 도 건드리지 않는다(false 로 내리면 로그인이 막힌다 — `evaluate_login`). 대신
   - **자기 이메일은 관리 화면에서 못 바꾼다**(`?error=email_self`) — 회원관리 권한자가 관리 화면으로 위 구멍을 우회하지 못하게. 본인은 `/profile` 의 확인 절차로.
   - 감사 로그 `member_email_change`(이전 → 이후, D-138) — 확인 없이 바뀌는 유일한 경로를 누가 썼는지 남긴다.
   - 그 회원의 확인 대기를 지운다 — 관리자가 정한 주소를 옛 요청 링크가 뒤엎지 않게.
8. **소셜 로그인**: 연결·로그인은 `users.email` 을 덮어쓰지 않는다(`user_identities.email` 만). 다만 **소셜 자동 가입**이 제공자 이메일로
   `email_verified=true` 회원을 만든다 — 확인 안 된 이메일이면 같은 구멍이다. 그래서 카카오(`is_email_valid` && `is_email_verified`)·구글(`email_verified`)이
   **true 일 때만** 이메일을 받는다(아니면 빈 이메일로 가입, 나중에 `/profile` 에서 확인 절차로 등록). Apple 은 이미 같은 규칙(`usable_email`).
   **네이버는 프로필 API 에 확인 여부 필드가 없어 종전대로 받는다 — 확인 필요**(네이버 계정의 연락처 이메일이 확인된 주소인지).

**기존 데이터**: 마이그레이션은 컬럼 추가뿐 — 기존 회원의 `email`·`email_verified` 와 기존 가입 인증 토큰은 바뀌지 않는다.
이미 남의 주소로 바꿔 둔 계정이 있다면 이 변경으로 드러나지 않는다(운영 DB 점검은 별도).

**남은 위험**: ① 회원관리 권한(`Capability::Members`)을 가진 스태프는 **다른 계정**(자기 부계정 포함)의 이메일을 확인 없이 바꿀 수 있다 —
감사 로그로 추적만 된다. 회원관리 권한은 신뢰하는 사람에게만. ② SMTP 가 꺼진 사이트(`LogMailer`)에서는 확인 메일이 나가지 않아 회원이 이메일을
바꿀 수 없다(관리자 변경으로 대신). ③ 메일 보안 스캐너가 링크를 미리 열면 확인이 성립한다 — 요청자는 이미 로그인한 본인이라 위험은 낮다.

**대안**: ① 바꾸면 `email_verified=false` — 다음 로그인부터 막혀 사용자가 잠긴다(요구 위반). 기각. ② 대기 이메일을 `users.pending_email` 컬럼으로 —
토큰 표와 상태가 둘로 갈라져 어긋날 수 있다. 기각. ③ 확인 링크에 로그인 요구 — 다른 기기의 메일 앱에서 누르면 실패한다. 기각.

## D-307: 시크릿을 보여 주는 생성 폼은 Post/Redirect/Get — 시크릿은 세션 1회 표시 (2026-12-15)

**배경**: `/admin/api/apps` 에서 앱을 만든 뒤 새로고침하면 브라우저가 POST 를 다시 보내 앱이 또 생겼다(운영에서 실제 중복 2개).
POST 응답에서 바로 시크릿 화면을 그렸기 때문이다. 같은 모양: `/developer/apps` 생성, `/developer/apps/{id}/rotate`(새로고침하면 재발급이 또 일어나
방금 받은 시크릿이 prev 로 밀린다), `/developer/apps/{id}/webhooks` 등록. 사용자 지시(2026-12-15): PRG 로 고친다.

**결정**
1. 성공한 POST 는 결과(소유 회원 id·화면 범위·client_id·시크릿)를 세션 키 `api_once_secret` 에 두고 **303** 으로 목록 GET 에 보낸다.
2. 목록 GET 은 그 값을 **꺼내면서 지운다**(`session.remove`) — 소유자·화면 범위("app" / "webhook:{app_id}")가 맞을 때만 보이고, 안 맞아도 지운다.
   새로고침·뒤로 가기에는 시크릿이 다시 나오지 않는다. 시크릿이 담긴 응답은 `Cache-Control: no-store`.
3. 관리자 화면에서 재발급하면 숨은 칸 `from=admin` 으로 `/admin/api/apps` 로 돌아간다. 목적지는 고정 두 곳뿐(열린 리다이렉트 없음).
4. 검증 오류(이름 없음 등)는 종전처럼 POST 응답에서 다시 그린다 — 아무것도 만들지 않으므로 재전송해도 중복이 생기지 않는다.

**남은 위험**: 시크릿은 리다이렉트 직후 GET 까지 세션 저장소(PostgresStore)에 평문으로 머문다(보통 수 ms, 리다이렉트를 따라가지 않으면 세션 만료까지).
운영 DB 에 이미 생긴 중복 앱은 이 변경으로 지워지지 않는다 — 관리 화면에서 직접 정리.

**대안**: ① 멱등 키(폼 hidden nonce) — 중복은 막지만 새로고침 때 "양식 다시 제출" 경고와 시크릿 재노출 문제가 남는다. 기각.
② 시크릿을 쿼리스트링으로 넘김 — 브라우저 기록·로그·Referer 에 남는다. 기각.

## D-308: "완성된 절"은 한 목록, "이어가기"는 사람 글을 다시 쓰지 않는다 (2026-12-25)

**배경**: 완성된 절의 상태 목록이 코드·SQL 여러 곳에 따로 적혀 있었고, 일부에 AI 퇴고 완료(`reviewed`)가 빠져 있었다.
그래서 퇴고를 마친 절과 그 뒤 절이 독자 화면·공개 API 에서 사라지고, 퇴고한 절의 요약이 다음 집필 문맥에서 빠졌다.
또 앞 절을 고치면 뒤 절이 `stale` 이 되고(D-105) "이어가기"가 `stale` 을 다시 쓰는데(D-106), 사람이 고친 절도 함께 다시 썼다.

**결정**
1. 목록은 `book::COMPLETE_STATUSES`(drafted·approved·reviewed) 하나다. SQL 에는 `status = ANY($n)` 로 묶는다. 독자 공개는 여기에 `reviewing` 을 더한다(D-149).
2. 하류 stale 도 이 목록을 따른다 — 퇴고한 절도 앞이 바뀌면 `stale` 이 된다(종전에는 빠져 있었다).
3. **불변식: 사람이 쓴 글은 콕 집어 재생성할 때만 AI 가 새로 쓴다.** 글의 출처는 "누가 처음 썼는가"이고 판정은 `book::HUMAN_TEXT_SQL` 하나다.
   - 지금 본문과 내용이 같은 버전 중 **가장 먼저 생긴 것**을 본다 — 바꾸지 않고 저장하거나 퇴고가 글을 그대로 돌려줘도 출처는 그대로다.
   - **AI 퇴고는 출처를 물려받는다** — 퇴고본이면 바탕글로 거슬러 올라간다. 사람 글은 몇 번을 퇴고해도 사람 글이다.
   - AI 가 새로 집필한 버전이 나오면 그때부터 AI 글이다. AI 버전으로 되돌려도 AI 글이다. 승인은 출처를 바꾸지 않는다.
   - 되돌리기·비우기·초기화가 남긴 버전은 조작의 기록이라, 원래 버전이 있으면 그쪽을 따른다.
   - 줄바꿈 표기(CRLF·LF)만 다르면 같은 글이다. 브라우저 폼은 CRLF 로 보내므로 저장할 때 LF 로 맞추고(`domain::text::normalize_newlines`), 이미 CRLF 로 저장된 글은 비교할 때 맞춘다.
4. "이어가기"는 사람 글을 적재하지 않고, 이미 대기 중이던 잡도 선점 단계에서 건너뛴다. AI 가 쓴 `stale` 절과 빈 절은 종전대로 쓴다.
5. 건너뛴 사람 글은 `stale` 이어도 뒤 절의 집필 문맥(롤링 요약·관련 절)에 들어간다 — 빼면 뒤 절이 그 내용을 모른 채 쓰인다.
6. 집필 지시는 그 절의 **대기 중인** 퇴고를 대신한다. 재생성은 퇴고 잡을 집필 잡으로 바꾸고, "이어가기"는 퇴고할 수 없게 된 절의 퇴고 잡을 걷어낸다.
7. 앞 절을 되돌려 `stale` 이 풀리면 퇴고본은 `reviewed` 로 돌아온다. 승인(`approved`)은 기록이 없어 초고로 돌아온다(종전과 같음).

**남은 위험**: 건너뛴 사람 글은 `stale` 로 남아 독자에게 보이지 않는다(D-149) — 작가가 읽고 승인해야 풀린다.
퇴고본의 바탕글은 "바로 앞 버전"으로 추정한다(따로 기록하지 않는다). 버전 이력 없이 DB 에 직접 넣은 원고는 AI 글로 판정된다.

**대안**: ① `book_nodes` 에 출처 컬럼 추가 — 본문을 바꾸는 모든 경로가 함께 갱신해야 하고 기존 행을 채워야 한다. 기각.
② 가장 최근 버전의 `source` 로 판정 — 바꾸지 않은 저장·퇴고가 출처를 뒤집고, 되돌리기는 언제나 `human` 이고 늦은 결과(D-309)가 최신 버전이 될 수 있어 틀린다. 기각.

## D-309: AI 결과는 잡이 절을 쥐고 있을 때만 본문이 된다 (2026-12-25)

**배경**: 워커의 저장이 무조건 UPDATE 라서, "종료"한 뒤 도착한 응답이 그 사이 사람이 고친 본문을 덮었다. 실패 처리도 절 상태를 바꿨고,
대기 중 사람이 고친 절은 선점 UPDATE 가 0행인데도 생성을 계속했다.

**결정**
1. 선점은 잡과 절을 한 트랜잭션으로 바꾼다. 절을 선점하지 못하면 모델을 부르지 않고 잡을 닫는다.
2. 저장은 `잡이 running` 이고 `절이 그 잡의 작업 상태(generating|reviewing)` 일 때만 본문이 된다. 아니면 버전 이력에만 남기고(`st.rev.late`)
   캐논·복선·임베딩 후처리를 하지 않는다. 집필·퇴고가 같은 함수를 쓴다.
3. 실패도 잡이 running 일 때만 절 상태를 바꾼다. 재시도할 실패는 절을 대기 상태로 돌려 다음 시도가 다시 선점하게 한다.
4. 목차 생성도 같다 — 선점하지 못하면 모델을 부르지 않고, 종료 뒤 도착한 목차는 **버린다**. 목차 교체는 원고와 버전 이력을 함께 지우므로 이력에 남길 자리가 없다.
5. 콕 집은 재생성은 상태 변경과 잡 적재가 한 트랜잭션이다. 그 사이 워커가 절을 집었으면 "진행 중"으로 거부한다 — 따로 하면 잡 없는 `pending` 절이 남는다.
6. 화면의 "현재" 표시는 최신 버전이 아니라 **지금 본문과 같은 버전**에 붙는다 — 늦은 결과도 되돌리기로 꺼낼 수 있다.

**남은 위험**: 종료해도 이미 보낸 모델 호출은 끝까지 돌고 비용이 든다.

**대안**: 늦은 결과를 버린다 — 이미 비용을 낸 글이라 이력에는 남긴다. 기각.

## D-310: 사람이 고친 절의 요약은 비우고 본문 발췌로 대신한다 (2026-12-25)

**배경**: 본문을 고쳐도 요약은 옛 내용으로 남아, 다음 집필·퇴고가 없어진 사건을 사실로 알았다.

**결정**
1. 저장할 때 본문이 바뀌면 요약을 비운다. **AI 를 부르지 않는다.** 옛 요약은 앞 버전에 남아 있고, 그 버전으로 되돌리면 함께 돌아온다.
2. 집필(롤링 요약·키워드·임베딩 검색)·퇴고·일관성 리포트·게시판 요약본은 요약이 빈 절을 본문 앞뒤 150자 발췌로 대신한다(`book::summary_or_excerpt`).
3. 이 결정 전에 고친 절에 남은 옛 요약은 마이그레이션 0057 이 한 번 비운다. 버전 이력으로 확실히 가려지는 행만 비우고,
   요약 원문이 어느 버전에도 남지 않는 행은 건너뛴다.

**남은 위험**: 발췌는 절 중간의 사건을 담지 못한다. 고친 절의 임베딩은 옛 글 기준이라 검색 순위가 어긋날 수 있다(내용은 지금 글의 발췌다) —
AI 가 그 절을 다시 집필하면 새로 만들어진다. 0057 은 버전 이력을 고치지 않으므로, 예전에 고친 뒤 퇴고한 버전으로 되돌리면 옛 요약이 돌아온다.

**대안**: ① 저장할 때 요약 재생성 — 실행 전에 비용을 알 수 없고 일일 예산(D-149)을 쓴다. 기각.
② 다음 집필 때 요약 재생성 — 절 하나를 쓰는 데 앞 절 수만큼 호출이 늘 수 있다. 발췌로 부족하면 다시 본다.

## D-311: 책의 공개 여부는 공개하는 동작만 바꾼다 (2026-12-25)

**배경**: `book_projects.status='published'` 는 독자에게 보인다는 뜻(D-149)인데 다른 동작이 함께 건드렸다. 게시판·연재로 초안만 보내도
책이 공개됐고, 반대로 공개 중인 책에서 "이어가기"를 누르면 `writing` 이 되어 독자 화면에서 사라졌다(다 써도 `drafted` 라 돌아오지 않았다).

**결정**
1. 게시판·연재 초안 발행은 책 상태를 바꾸지 않는다.
2. "이어가기"는 공개 중인 책을 공개로 둔다. 새로 쓰는 절은 완성될 때까지 독자에게 보이지 않는다(D-149 의 접두사 규칙). 진행률은 절 상태로 계산하므로 영향이 없다.
3. 위키 발행은 종전대로 `published` 로 만든다 — 초안이 아니라 누구나 읽는 위키 문서를 바로 쓰기 때문이다.

**남은 위험**: 이 변경 전에 초안 발행으로 잘못 공개된 책은 그대로다 — "리더 공개" 설정에서 꺼야 한다.
완료 보존 초기화는 본문을 비우는 동작이라 종전대로 공개를 끈다.

**대안**: 공개 여부를 별도 컬럼으로 분리 — 옳은 방향이지만 상태를 읽는 모든 곳과 파생 사이트가 바뀐다. 이번에는 하지 않는다.

## D-312: AI 퇴고 결과는 가려낼 수 있을 때만 다듬고, 아니면 거부한다 (2026-12-25)

**배경**: 모델이 머리말·수정 메모·여러 안을 본문에 섞어 보낼 때가 있다. 구분선(`---`·`***`)은 장면 전환이기도 하고 안을 나눈 자리이기도 해서,
구분선에서 자르면 원고 뒤가 사라지고 구분선을 남기면 두 번째 안과 메모가 본문이 된다.

**결정**
1. 기준은 원문이다. 원문에 이름표처럼 보이는 줄("개선점: …")이 있으면 그 이름표는 원고다 — 퇴고가 내용을 다듬어도 이름과 개수로 견준다.
   원문에 있던 것보다 많거나 이름이 다르면 거부한다. 결과의 구분선은 원문에 있던 수까지만 장면 전환으로 본다.
2. 이름표가 분명한 것("버전 2"·"Version 2"·"バージョン2"·"수정한 부분:"·"아래는 다듬은 본문입니다.")은 걷어내고 첫 안만 남긴다.
   원문의 제목이 모두 그대로 있고 맨 앞에 제목 한 줄이 더 붙었으면 그 줄만 걷어낸다.
3. 구분선이 원문보다 많거나, 원문에 없던 제목이 중간에 있거나, 번호가 다른 "버전 1 담백한 톤"·"버전 2 …" 줄이 새로 생겼거나, 원문과 목표 분량 중 큰 쪽의 두 배를 넘으면 **자르지 않고 거부한다**.
   기존 퇴고 실패와 같은 길이다 — 재시도 뒤에도 같으면 원문이 그대로 남고 절 화면에 이유가 보인다.

**남은 위험**: 이름표 없는 끝인사가 원문의 장면 구분선 자리에 들어오면(구분선 수가 같다) 본문에 남는다.
원고의 이름표 줄을 모델이 빼고 같은 이름의 메모를 붙여도 개수가 같아 본문에 남는다. 두 배 넘게 늘려 달라는 퇴고는 목표 분량을 올려야 통과한다.

**대안**: 언제나 첫 토막만 남기기 — 여러 장면인 원고를 말없이 자른다. 기각.

## D-313: 절 본문은 읽은 판 그대로일 때만 바뀐다 (2026-12-25)

**배경**: 쓰기에 "내가 본 글이 맞는가"라는 조건이 없었다. 두 탭에서 같은 절을 저장하면 늦은 쪽이 앞의 글을 말없이 덮었고,
편집기가 글을 못 불러온 채 저장하면 본문이 0자가 됐다.

**결정**
1. `book_nodes.content_version` 은 본문이 바뀔 때마다 1 오른다. 올리는 것은 **DB 트리거**다(이 저장소의 첫 트리거). 본문을 바꾸는 UPDATE 가 네 곳이라 코드로 올리면 다음에 생기는 쓰기가 빠뜨린다.
2. 본문을 바꾸는 모든 UPDATE 는 자기가 읽은 판을 조건으로 건다 — 사람의 확정 저장·비우기·되돌리기, AI 결과(D-309 의 조건에 더해), 완료 보존 초기화.
   초기화는 계획을 세운 뒤 한 절이라도 바뀌었으면 전부 거부한다.
3. 낡은 판의 사람 글은 버리지 않는다. 본문은 그대로 두고 보낸 글을 버전 이력에 남긴다(`st.rev.conflict`). 같은 글이 이미 이력에 있으면 다시 남기지 않는다.
   이 버전은 본문이었던 적이 없으므로 퇴고본의 바탕글(D-308)로 치지 않는다. 절마다 최근 50개만 남긴다 — 멈추지 않는 탭이 저장할 때마다 전문을 쌓지 못하게 한다.
4. 내용이 있는 절에 빈 글(공백뿐)은 저장하지 않는다. 비우기는 "본문 비우기"만 한다.
5. 본문과 같은 글을 저장하면 아무것도 바꾸지 않는다 — 버전도, 절 상태도, 뒤 회차 stale 도. 낡은 판이어도 같은 글이면 충돌이 아니다. `stale` 을 푸는 것은 승인이다.
6. 판을 보내지 않는 폼은 서버가 방금 읽은 판을 쓴다(파생 사이트의 템플릿 오버레이 호환). 이때 다른 탭과의 충돌은 알 수 없다. 이 길을 타면 서버 로그에 경고를 남긴다.
7. 확정과 뒤 회차 `stale` 표시는 한 트랜잭션이다.

**남은 위험**: "진행 중"으로 거절된 폼 제출은 보낸 글을 남기지 않는다 — fetch 화면은 쓰던 글을 그대로 둔다.

**대안**: ① `updated_at` 비교 — 상태만 바뀌어도 어긋나고 같은 순간을 구별하지 못한다. 기각. ② 본문 해시 비교 — A→B→A 를 놓친다. 기각.

## D-314: 자동 저장은 본문이 아니라 초안 표에 쓴다 (2026-12-25)

**배경**: `book_nodes.content` 는 독자가 보는 글이다. 자동 저장이 여기에 쓰면 저장마다 버전과 뒤 회차 stale 이 생기고, 공개 중인 책에서는 쓰다 만 글이 바로 보인다.

**결정**
1. 초안은 `book_node_drafts`(절마다 하나)에 산다. 자동 저장은 `book_nodes`·잡·뒤 회차를 바꾸지 않고, 워커가 그 절을 쓰는 중에도 받는다. 버전 이력에는 충돌로 거절된 글만 남는다.
2. 초안을 읽는 곳은 집필 화면뿐이다. 독자 화면·공개 API·내보내기·프롬프트는 이 표를 조회하지 않는다.
3. 본문의 판과 초안의 판이 모두 내가 본 것일 때만 저장한다. 아니면 충돌이고, 화면은 자동 저장을 멈추고 사람에게 묻는다.
4. 초안의 판은 시퀀스다. 1부터 다시 세면 "지우고 새로 만든 초안"에 옛 탭의 번호가 우연히 들어맞아 덮는다.
5. 확정은 그 확정에 쓰인 초안과, 확정한 글과 같은 초안을 같은 트랜잭션에서 지운다. 응답을 잃고 다시 보낸 글이 이미 초안이나 본문으로 저장돼 있으면 충돌이 아니라 저장됨으로 답한다.
6. 빈 글은 초안으로도 저장하지 않는다. 지우려면 버리기를 쓴다.
7. 목차를 다시 만들 때 묻는 "집필된 절"에 초안만 있는 절도 센다.

**대안**: ① 본문에 직접 저장하고 버전을 합치기 — 뒤 회차 stale 과 쓰다 만 글의 공개를 막지 못한다. 기각.
② 브라우저 저장소만 쓰기 — 기기를 옮기면 잃고, 두 탭의 충돌을 알 수 없다. 기각.

## D-315: 작가는 저장할 때 "뒤 회차에 영향 없음"을 고를 수 있다 (2026-12-25)

**배경**: 앞 절을 고치면 뒤 절이 모두 `stale` 이 되고(D-105) 독자 화면에서 내려간다(D-149). 공개 중인 책에서 오탈자 하나를 고쳐도 뒤 회차가 전부 사라졌다.

**결정**
1. 확정 저장에 `no_downstream_impact` 를 켜면 뒤 절의 상태를 바꾸지 않는다. **기본은 종전대로 stale** 이고 D-149 는 그대로다. 고친 절 자신의 요약은 이때도 비운다(D-310).
2. 화면이 저장 전에 물을 수 있게, 확정하면 독자 화면에서 내려가는 뒤 절의 수를 절 화면이 함께 준다. 독자 공개와 같은 규칙(`readable_for_viewer`)으로 세므로 이미 안 보이는 절은 빠진다.

**남은 위험**: 영향이 있는데 "없음"을 고르면 뒤 회차가 앞과 어긋난 채 공개된다. 판단은 작가의 것이다.

**대안**: 바뀐 글자 수로 자동 판정 — 한 글자로도 뜻이 뒤집힌다. 기각.

## D-316: 목차를 만드는 사이 저장된 글이 있으면 목차를 바꾸지 않는다 (2026-12-25)

**배경**: 목차 생성은 몇 분 걸리고, 교체는 절을 지우면서 버전 이력과 초안까지 함께 지운다. 지워도 되는지는 누르는 순간의 원고로만 물었으므로,
그사이 저장한 글은 묻지 않고 사라졌다. 원고가 없던 책은 아예 묻지도 않았다.

**결정**
1. 목차 잡은 넣는 순간 글이 있던 절의 판(본문·초안·마지막 버전)을 잡의 `directive` 에 함께 적는다. 목차 잡의 `directive` 는 원래 생성 조건 JSON 이고 작가의 지시가 들어가지 않아 칸을 따로 만들지 않았다.
2. 교체 트랜잭션은 절과 초안을 잠근 다음 다시 읽어, 기록에 없거나 판이 달라진 절이 하나라도 있으면 아무것도 지우지 않는다. 충돌로 거절돼 버전 이력에만 있는 글도 센다. 모델을 부르기 전에도 한 번 견준다.
3. 이때 잡은 재시도 없이 `failed` 로 닫고 목차 화면에 이유를 보인다. 다시 만들려면 사용자가 새로 확인하고 누른다.

**남은 위험**: 기록이 없는 잡(배포 전에 대기 중이던 것)은 종전처럼 바꾼다. 만들어진 목차는 버려지므로 모델 비용은 든다.

**대안**: ① 목차를 만드는 동안 저장을 막기 — 몇 분 동안 글을 못 쓰고 자동 저장도 멈춘다. 기각. ② 글이 있는 절만 남기고 바꾸기 — 새 목차 어디에 둘지 정할 수 없다. 기각.

## D-317: AI 문장 제안은 원고에 쓰지 않는다 (2026-12-25)

**배경**: 고른 문장 다듬기·늘리기·대사·문체와 이어쓰기를 집필 화면에 붙인다. 모델은 형식을 어기거나 엉뚱한 글을 내기도 하고, 답을 기다리는 동안 작가는 계속 쓴다.

**결정**
1. `POST /studio/{id}/node/{nid}/assist` 는 제안만 돌려준다. 본문·초안·버전·잡을 바꾸지 않고, 바뀌는 것은 사용자 예산(D-149)뿐이다.
2. 적용은 작가가 누른 확정 저장(`edit`, `origin=ai`)이다. 같은 판일 때만 저장되고(D-313) 버전 사유가 "AI 제안 적용"으로 남는다. 작가가 고른 글이므로 사람 글로 보호한다(D-308).
3. 서버는 글의 위치(offset)를 받지 않는다. 브라우저는 UTF-16, 서버는 글자 단위라 이모지에서 어긋난다. 화면이 바뀐 본문 전체를 만들어 보낸다.
4. 재료는 저장된 본문이 아니라 화면이 보낸 글이다. 고른 글 6,000자, 앞·뒤 각 1,200자, 지시 2,000자를 넘으면 자르지 않고 거절한다.
5. 원고는 `escape_directive` 로 고치지 않는다. 「」 대사와 장면 구분선이 바뀐 채 돌아오기 때문이다. 대신 보내는 글 어디에도 없는 길이의 `=` 줄로 감싸고, 그 안은 지시가 아니라고 알린다. 작가의 지시는 종전대로 이스케이프한다. 길이는 이미 확인했으므로 이스케이프로 늘어나도 자르지 않는다.
6. 약속한 JSON 이 아니면 오류로 끝낸다. 받은 글을 그대로 보여 주지 않는다.
7. `estimate=1` 이면 같은 프롬프트를 만들어 토큰 범위만 답한다. 토크나이저를 모르므로 수 하나가 아니라 범위이고, 단가를 모르므로 금액은 없다. 예상과 실제가 같은 글이 되도록 관련 절은 임베딩 없이 키워드로 찾는다.
8. 결과가 모델의 출력 상한을 넘을 것이 분명하면 부르기 전에 `output_limit` 으로 거절한다. 예산은 줄지 않는다. 토큰 비율이 **추정**(한글 한 글자 0.5~1.5)이므로, 결과가 고른 글만큼 길고 비율이 가장 낮아도 넘을 때만 막는다. 넘을 수도 있으면 예상에 `may_exceed_output` 만 켠다. 상한을 보내지 않는 모델과 이어쓰기는 판정하지 않는다.
9. 제안은 그 자리에 그대로 넣을 수 있는 글이다. 고른 글의 앞뒤 공백·줄바꿈은 서버가 되붙이고, 이어쓰기는 모델이 준 앞쪽 줄바꿈을 남긴다.

**남은 위험**: 원고 안의 지시문을 모델이 따를 가능성은 줄일 뿐 없애지 못한다. 결과가 저절로 저장되지 않아 피해는 제안 하나에 그친다. 창을 닫거나 취소해도 이미 보낸 호출의 예산은 돌아오지 않는다. 컨텍스트가 작은 모델(8K)에서 긴 글을 고르면 창을 넘을 수 있고, 서버는 이를 막지 않는다. 출력 상한을 넘는지는 추정으로 판정하므로(아래 8), 애매한 글은 중간에 끊겨 `parse` 로 끝날 수 있다.

**대안**: ① 서버가 위치를 받아 본문을 바꾸기 — 위 3. 기각. ② 원고도 이스케이프하기 — 위 5. 기각. ③ 형식을 어긴 답에서 본문을 짐작해 꺼내기(퇴고 방식) — 짧은 문장에서는 머리말과 본문을 가를 근거가 없다. 기각.

## D-318: 모델에 보내는 설정 자료는 `PromptBible` 한 곳에서 읽는다 (2026-12-25)

**배경**: 캐논·인물·세계관·플롯·복선을 프롬프트에 넣는 조회가 집필·퇴고·비평·리포트·제안·목차에 흩어져 있었다. "이 항목은 AI 에게 보내지 않는다" 같은 조건을 넣으려면 모두 고쳐야 하고, 하나만 빠져도 샌다.

**결정**
1. 프롬프트용 조회는 `book/bible.rs` 의 `PromptBible::load` 뿐이다. 필드가 비공개라 다른 곳에서 만들 수 없다. 작가가 보는 화면과 발행 전 확인은 이 타입을 쓰지 않는다.
2. 집필 문맥(설정·앞 줄거리·관련 절)은 `book/context.rs` 의 `load_writing_context` 가 모은다. 집필과 문장 제안이 함께 쓴다.
3. 상한을 넘거나 믿을 수 없어 뺀 자료의 수를 `Omitted` 로 돌려준다. 화면이 없는 워커는 로그로 남긴다.
4. 옮기기 전 코드가 보낸 글을 `tests/fixtures/studio_prompts.txt` 에 기록해 두고 견준다. 프롬프트를 일부러 바꿀 때만 이 파일을 고친다.
5. 재시도용 짧은 퇴고 프롬프트도 D-158 을 지킨다. 지시를 이스케이프하고, 모델이 쓴 지시는 참고로만 싣는다.

**남은 위험**: 비평은 장 전문을 그대로 보내므로, 설정 항목을 숨겨도 원고에 적힌 내용은 모델이 본다.

## D-319: 버전 비교는 서버가 문단 단위로 견준다 (2026-12-25)

**배경**: 버전 기록은 옛 글 전문만 보여 줬다. 작가는 되돌리기 전에 무엇이 달라지는지 두 글을 눈으로 견줘야 했다.

**결정**
1. 비교는 순수 함수 `domain::text_diff::diff_paragraphs` 다. 빈 줄로 나눈 문단의 최장 공통 부분 수열이고 의존성을 더하지 않는다. 조각 하나가 문단 하나라 `same`+`del` 을 이으면 옛 글, `same`+`add` 를 이으면 새 글이 된다.
2. `GET …/revision/{rev}/diff` 는 고른 버전(옛 글)과 지금 본문(새 글)을 견준다. `with=draft` 면 저장된 초안이 있을 때 초안과 견준다. 응답에 견준 두 판(`content_version`·`draft_version`)을 싣는다.
3. 바뀐 곳의 수(`changed`)는 서버가 센다. 이어진 변경에서 지운 문단과 더한 문단을 앞에서부터 짝지어 하나로 센다.
4. 앞뒤 공통 문단을 뗀 뒤 문단 수의 곱이 400만을 넘으면 견주지 않고 두 글을 그대로 준다.
5. 남의 절·버전 번호는 404 다.

**대안**: ① 화면에서 비교 — 규칙을 시험하기 어렵다. 기각. ② 글자 단위 비교 — 긴 글에서 비싸고, 문단이 조각나 읽기 어렵다. 문단 안의 표시는 화면이 한다. 기각.

## D-320: 되돌리기는 화면이 본 판일 때만 되고, 초안을 버전으로 남긴다 (2026-12-25)

**배경**: 되돌리기는 방금 읽은 판을 조건으로 썼다. 다른 탭이 저장한 글을 작가가 보지 못한 채 덮을 수 있었다. 확정하지 않은 초안은 되돌린 뒤에도 남아, 옛 판의 글로 충돌을 일으켰다.

**결정**
1. 되돌리기도 `base_version` 을 받는다. 다르면 아무것도 바꾸지 않고 충돌로 답한다. 판을 보내지 않는 옛 폼은 종전대로 방금 읽은 판을 쓴다.
2. 되돌리는 트랜잭션에서 초안을 지우고 그 글을 버전 이력에 남긴다(`st.rev.draft`, 화면에는 "덮이기 전 초안"). 지우면서 읽으므로 되돌리는 순간 저장된 글도 남는다. 같은 글이 이미 이력에 있으면 새로 남기지 않고 그 버전을 가리킨다.
3. 이 버전은 본문이었던 적이 없다. 퇴고본의 바탕글(D-308)과 되돌리기의 stale 해제에서 뺀다.
4. 응답은 새 판, 되돌린 글, 초안이 남은 버전(`draft_revision_id`)이다. 화면은 이것으로 이어 쓰고, 되돌리기를 취소할 수 있다.

**남은 위험**: 아직 자동 저장되지 않은 글은 서버가 모른다. 화면이 되돌리기 전에 자동 저장을 끝내야 한다.

**대안**: 초안이 있으면 되돌리기를 거절하기 — 작가가 초안을 버리거나 확정해야만 되돌릴 수 있다. 기각.

## D-321: 한 책의 목차 조작은 한 줄로 선다 (2026-12-25)

**배경**: 목차 조작은 자리를 계산한 뒤 따로 반영했다. 이동과 삽입이 겹치면 순서 번호가 겹치고, 장을 한꺼번에 더하면 같은 번호가 여럿 생겼다. 장 삭제·목차 비우기는 절을 정하지 않은 순서로 잠가 확정 저장과 교착했다. 모두 겹침 시험으로 재현했다.

**결정**
1. 절 추가·이동·삭제와 목차 비우기는 계산부터 반영까지 한 트랜잭션이다. 첫 문장에서 책마다 하나인 advisory lock 을 잡는다.
2. 잠그는 순서는 advisory lock → 잡 → 절(목차 순) → 초안 → 책이다.
3. 미디어 파일의 삭제 예약도 같은 트랜잭션에 넣는다. 실패한 삭제가 파일만 지우지 않는다.

**남은 위험**: AI 목차 생성은 이 줄에 서지 않는다. 목차를 갈아 끼우는 순간에 추가한 장·절은 순서 번호가 겹칠 수 있다.

**대안**: ① 책 행을 잠그기 — 확정·잡 적재는 절을 잠근 뒤 책을 잠그므로 순서가 엇갈린다. 기각. ② 절만 잠그기 — 빈 책에는 잠글 행이 없다. 기각. ③ `(project_id, order_index)` 유일 제약 — 이미 겹친 책에서 마이그레이션이 실패한다. 기각.

## D-322: 집필은 한 화면에서 한다 (2026-12-25)

**배경**: 절 화면은 본문 칸과 버튼의 세로 나열이었다. 자동 저장·비교·문장 AI(D-314~D-320)를 쓸 화면이 없었다. 사용자가 시안 B(원고 가운데, 필요할 때 여는 패널)를 골랐다.

**결정**
1. 왼쪽 회차 목록, 가운데 원고, 오른쪽 바이블·AI·버전 탭이다. AI 비교·버전 비교·충돌은 원고 자리에 편다.
2. 화면은 "임시 저장됨"과 "저장됨"(확정)을 구분해 보인다. 확정 버튼과 "뒤 회차에 영향 없음"은 확정하지 않은 글이 있을 때만 나온다. 체크는 확정할 때마다 꺼진다(D-315).
3. 본문을 다루는 동작은 먼저 저장한다. 저장이 안 되면 그 동작을 하지 않는다. 목차 모달도 같다.
4. AI 는 예상 토큰을 보인 뒤 작가가 눌러야 부른다. 결과는 글자로만 넣는다.
5. 원고 칸은 textarea 다. 고른 자리는 뒤에 깐 같은 글의 거울층에 CSS Custom Highlight 로 칠한다. 태그로 쪼개 칠하면 줄이 다르게 꺾인다.
6. 동작은 정적 파일 하나(`studio-write.js`)다. 번역은 화면에 숨긴 글로 넘긴다.
7. 저장 규칙은 하나다. **화면의 글과 서버의 초안은, 서버가 본문·초안·버전 어딘가에 갖고 있다고 답한 뒤에만 바꾸거나 떠난다.** 화면의 글을 바꾸는 함수는 하나(`replaceText`)이고 서버가 가진 글과 견준 뒤에만 바꾼다. 내가 이어 고친 글이 내 앞 초안을 대신하는 것은 예외다. 글을 모두 지웠을 때는 초안을 버전에 남기고 버린다.
8. ⌘/Ctrl+S 와 다른 절로 이동은 임시 저장이다. 확정하면 뒤 회차가 재검토가 되고 공개에서 내려갈 수 있다(D-315). 그래서 확정은 확정 버튼과, 본문을 다루는 동작(승인·퇴고·다시 쓰기·AI)을 작가가 누를 때만 한다. 설계 초안의 "이동하면 확정"을 바꾼 것이다.
9. 쉬지 않고 써도 20초마다 임시 저장한다. 그때는 한글 조합 중이라도 보낸다. 값만 읽으므로 조합은 깨지지 않는다.
10. 로그인이 끊긴 것(403)과 너무 긴 글(413)은 네트워크 문제와 나눠 알리고 되풀이해 보내지 않는다. 403 이면 새 토큰으로 한 번만 다시 보내고, 안 되면 작가가 다시 로그인하고 돌아올 때 잇는다.
11. 이 화면은 `Cache-Control: no-store` 다. 뒤로 왔을 때 브라우저가 담아 둔 옛 글이 "저장됨"으로 보이지 않는다.
12. 저장 멈춤·충돌·빈 글·보내는 중·떠나는 중은 따로 둔다. 상태 표시와 버튼, 다음 저장은 여기서 계산만 한다. 하나의 "상태" 값에 겹쳐 쓰면 뒤의 것이 앞의 것을 지워 저장이 멈춘 채 남는다.
13. 답을 못 받은 글을 기억한다. 충돌이 났을 때 서버의 글이 그것이면 내 글이므로 판만 맞추고 다시 저장한다. 이 기억은 저장이 되거나 화면의 글이 다른 글로 바뀌어도 화면을 떠날 때까지 둔다. 늦게 닿는 저장이 있어서다. 충돌에서 고른 글이 다시 충돌했을 때만 비운다. 답을 잃은 뒤에는 서버가 답한 마지막 글과 같은 글도 다시 보낸다.
14. 떠날 때는 먼저 시작한 쓰기를 기다리고, 줄에 남은 쓰기는 시작하지 않는다. 이동이 늦어도 입력을 저절로 풀지 않는다. 작가가 "여기서 계속 쓰기"를 누르면 이동을 멈추고 푼다.
15. 이 규칙은 무작위 순서 시험(`e2e/tests/studio-model.spec.ts`)으로 지킨다. 서버 모형의 판정은 `studio_draft.rs`·`studio_section.rs` 를 옮긴 것이라, 그쪽을 바꾸면 함께 바꾼다.
16. "글 되살리기"가 돌려주는 것은 비우기 직전에 화면에 있던 글이다. 서버로 보낸 글이 아니다 — 저장이 멈춘 동안 더 쓴 글은 화면에만 있었다. 1초 안에 잇따라 지운 것은 한 번에 지운 것으로 보고, 지우기 시작할 때의 글을 돌려준다.
17. "글 되살리기"를 누를 때 서버에 있던 초안은 덮거나 지우기 전에 버전에 남긴다(`keep_replaced=draft`, `st.rev.draft`). 원고 전체를 고른 채 한 글자를 잘못 치고 지우면 그 한 글자가 되살아나, 이어지는 저장이 원고를 덮었다. 되살린 뒤 첫 저장에만 붙이고, 되살린 글이 서버의 초안과 같으면 다시 고칠 때까지 저장도 버전도 없다. 되살릴 때 앞 저장의 답을 몰랐으면 다음 저장까지 붙인다. 충돌 버전(D-323)으로 남기지 않는 까닭은 충돌이 아니고, 충돌 버전은 50개를 넘으면 지워져서다.

**남은 위험**: 저장에 실패한 글은 화면에만 있다. 그 상태로 창을 닫으면(묻기는 한다) 사라진다.
- 원고 전체를 고른 채 한 글자를 잘못 치고 1초 넘게 두면 되살리기를 누르기 전에 자동 저장이 초안을 덮는다. 그 원고는 버전에 없다. 화면을 떠나기 전이면 실행 취소로 돌아온다. 되살리기를 누르기 전에 떠난 저장이 늦게 닿아 덮는 것도 같다.
- 답을 잃은 확정 → 되돌리기 → 다른 기기가 같은 글로 확정 → 내가 새 글을 확정하면 충돌을 묻지 않고 덮는다. 덮인 글은 버전에 남는다 (검수 3바퀴째 사소 1).
- 떠나는 중 안내가 다른 알림에 지워진 뒤 브라우저로 이동을 멈추면 입력이 잠긴 채 남을 수 있다. 새로고침하면 풀린다 (검수 3바퀴째 사소 2).
- 답을 잃은 저장 뒤 본문과 같은 글로 되돌리면, 1초 안의 승인이 한 번 멈추고, 서버에 버린 초안이 남아 새로 열 때 보일 수 있다. 본문은 온전하다 (검수 4바퀴째 사소 2·3).
- 무작위 순서 시험이 못 잡는 변이가 있다: `leave()` 의 차례 기다리기, `S.back`, 되돌리기의 `typed` 확인, `beforeunload` 의 충돌 조건, 초안 번호 0 확인, 1초 규칙의 위쪽 경계 (검수 3바퀴째 사소 3, 4바퀴째 사소 4).

- "덮이기 전 초안" 버전에는 개수 상한이 없다. 지우고 되살린 뒤 더 쓰기를 되풀이하면 그때마다 원고 한 벌이 남는다. 오래된 것을 지우면 위 17번이 깨지므로 두었다 (검수 5바퀴째).
- AI 창을 연 사이 더 짧은 글이 불려 온 뒤 Esc 를 누를 때의 오류를 고쳤지만(`studio-write.js` 의 선택 범위 자르기) 이를 지키는 테스트가 없다 (검수 5바퀴째 사소 1).
**대안**: ① contenteditable 편집기 — 한글 조합과 위치 계산이 브라우저마다 다르다. 기각. ② 저장 못 한 글을 localStorage 에 보관 — 언제 되살리고 지울지 규칙이 하나 더 생긴다. 미룸.

## D-323: 충돌을 풀 때 덮이는 초안도 남긴다 (2026-12-25)

**배경**: 거절된 쪽의 글은 버전에 남지만(D-314), 충돌을 풀며 덮는 다른 탭의 초안은 남지 않았다. 화면은 "두 글 모두 남는다"고 알린다.

**결정**: `POST …/draft` 가 `keep_replaced=1` 을 받으면 덮기 전에 지금 초안을 `st.rev.conflict` 버전으로 남긴다. 평소의 자동 저장은 보내지 않는다.

**대안**: 자동 저장마다 남기기 — 입력이 멈출 때마다 버전이 쌓인다. 기각.

## D-324: 설정 자료마다 "AI에 보내지 않기"를 둔다 (2026-12-25)

**배경**: 작가는 결말이나 인물의 비밀처럼 자기만 알아야 하는 설정도 바이블에 적는다. 지금은 적은 것이 모두 집필·퇴고·비평·리포트·제안 프롬프트로 간다. 모델이 그 사실을 알면 앞 회차에서 미리 흘린다.

**결정**
1. 캐논·인물·세계관·플롯 비트·복선에 `ai_hidden`, 인물에 칸별 `ai_hidden_fields`(역할·성격·말투·동기·비밀)를 둔다(마이그레이션 `0059_studio_ai_visibility`). 이름 칸은 따로 숨길 수 없다 — 이름을 숨기려면 인물 전체를 숨긴다.
2. 인물에 `secret`(비밀) 칸을 더한다. 처음부터 숨김이고, 칸이 생기기 전의 인물도 기본값으로 같은 상태가 된다.
3. 거르는 곳은 `PromptBible::load` 하나다(D-318). 숨긴 항목은 조회에서 빠지고 숨긴 칸은 빈 글로 온다. 모델을 부르는 길(집필·이어 쓰기·교정 재생성·후처리·퇴고·비평·리포트·제안·목차·고른 문장 AI)이 모두 이 타입만 쓰는 것은 `hidden_marker_never_reaches_any_model_request` 가, 설정 표를 직접 읽는 파일이 늘지 않는 것은 `bible_tables_are_named_only_where_listed` 가 지킨다(결정 9).
4. 제안은 숨긴 이름을 "이미 있는 항목"으로 모델에 알려 주지 않는다. 그래서 모델이 같은 이름을 다시 낼 수 있고, 서버가 응답에서 뺀다(`PromptBible::without_hidden`, 공백·대소문자만 다른 이름은 같은 이름).
5. 무언가를 숨길 때마다 책의 순번이 하나 오른다(`book_projects.ai_hidden_seq`, 마이그레이션 `0060_studio_ai_hidden_seq`). 비평은 설정 자료를 읽기 **전** 의 순번을 지니고(`book_critiques.hidden_seq`), 비평에서 나온 퇴고 잡은 그 비평의 순번을 지닌다(`book_jobs.hidden_seq`). 순번이 책보다 작은 비평은 퇴고 지시로 쓰지 않고(`?err=crit_hidden`), 그런 잡은 워커가 집을 때 버린다. 비평은 모델이 쓴 글이라 숨긴 내용을 담고 있을 수 있다. D-107 을 좁힌다.
   - 시각으로 견주지 않는다. 숨김이 때를 찍고 커밋하기 전에 비평이 설정을 읽으면 비평의 시각이 더 늦어 통과한다. 순번은 커밋돼야 보이므로 그 틈이 없다. `ai_hidden_at` 은 기록으로만 남긴다.
   - 워커 쪽 확인 하나로 세 길이 막힌다: 숨길 때 기다리던 잡, 돌다가 실패해 대기로 돌아온 잡, 적용 확인과 적재 사이에 숨긴 경우.
   - 버린 잡은 지우지 않는다. `failed` 로 두고 `last_error` 에 문구 키 `st.review.dropped_hidden` 을 남겨 그 절의 화면이 까닭을 말한다. 숨길 때 바로 거둔 건수는 응답의 `dropped_reviews` 로 알린다. 작가가 직접 쓴 지시의 퇴고는 버리지 않는다.
6. 모델의 후처리 답으로 숨긴 복선을 닫지 않고, 숨긴 캐논과 같은 사실을 대기 캐논으로 다시 쌓지 않는다.
7. 스위치는 `POST /studio/{id}/bible/{kind}/{item}/visibility`(`hidden` 은 `1`·`0`, 인물은 `field`)이고 JSON 으로 답한다. 403 `auth`, 404 `not_found`(남의 항목·모르는 종류), 400 `field`·`hidden`. `hidden` 이 빠졌거나 다른 값이면 "보냄"으로 읽지 않고 거절한다 — 그렇게 읽으면 숨긴 것이 풀린다.
8. 화면은 작품 바이블의 "AI에 보내지 않기" 탭이다. 숨긴 항목은 설정 자료 탭·복선 화면·집필 화면의 설정 탭에 그대로 보이고 같은 표시가 붙는다. 집필 화면의 "AI가 함께 읽는 것"은 숨기지 않은 것만 센다.
9. 설정 표의 이름이 나오는 자리 수와 스튜디오의 모델 호출 자리 수를 테스트가 파일마다 세어 견준다(`bible_tables_are_named_only_where_listed`, `model_calls_are_all_covered_by_the_marker_test`). 호출 자리마다 표식 테스트가 지나는 길 이름을 적어 두고, 표식 테스트는 그 길을 실제로 돌렸는지 본다.

**막지 않는 것**
- 원고 본문·절 요지·시놉시스·시드에 작가가 직접 쓴 내용, 그리고 그것으로 만든 요약·임베딩. 기계로 찾으면 오판이 많아 화면에서 알리기만 한다.
- 작가가 직접 쓴 퇴고 지시.
- 이미 돌고 있는 잡의 남은 요청. 집필 잡 하나는 시작할 때 읽은 설정으로 이어 쓰기·교정 재생성·후처리까지 부른다. 도는 중에 숨겨도 그 잡이 끝날 때까지는 실린다. 돌고 있는 비평 퇴고의 지시문도 같다(워커가 집은 뒤 모델을 부르기 전의 짧은 틈 포함). 다음 잡부터는 빠진다.

**대안**: ① 프롬프트를 만든 뒤 숨긴 글자를 지우기 — 문장이 끊기고, 표현만 바꾼 요약은 못 잡는다. 기각. ② 프롬프트 빌더가 `&[String]` 대신 `&PromptBible` 만 받게 바꾸기 — 타입으로 막을 수 있지만 빌더 6개와 그 단위 테스트를 모두 고쳐야 한다. 지금은 소스 검사 테스트로 대신한다. 보류.

**남은 위험**
- 숨기기 전에 만들어진 요약·절 요지·대기 캐논에는 숨긴 내용이 이미 섞여 있을 수 있다.
- 처음부터 숨긴 채로 만들 수 없다(인물의 비밀 칸만 예외). 캐논·세계관·플롯 비트·복선은 보이는 채로 저장된 뒤 다른 탭에서 꺼야 하고, 승인 전 캐논은 탭에 없어 승인한 뒤에만 숨길 수 있다(승인 전에는 모델에 가지 않는다). 자동 집필이 도는 중에 적으면 숨기기 전까지의 절 프롬프트에 실린다. 추가 폼의 "AI에 보내지 않기" 칸은 시안에 없어 넣지 않았다 — 다음 항목에서 시안과 함께 정한다.
- 내용이 빈 인물 칸은 스위치가 없어 미리 숨길 수 없다(비밀 칸은 처음부터 숨김).
- 이름 겹침은 공백·대소문자만 무시한 같은 이름일 때만 거른다. 숨긴 인물의 이름이 보이는 캐논 문장 안에 있으면 그대로 간다.
- 코드만 옛 것으로 되돌리면 숨긴 자료가 다시 모델로 간다(옛 코드는 `ai_hidden` 을 보지 않는다). 마이그레이션은 추가뿐이라 되돌릴 것이 없지만, 숨긴 자료가 있는 책이 있으면 되돌리기 전에 그 항목을 비워야 한다.

## D-325: 원고에서 뽑은 설정은 카드로 보이고, 작가가 누른 것만 바이블에 들어간다 (2026-12-25)

**배경**: 쓰다 보면 원고에 새 인물·용어·사실이 생기는데 바이블에는 손으로 옮겨 적어야 한다. 모델이 대신 찾을 수 있지만, 모델이 찾은 것을 그대로 넣으면 지어낸 설정이 "지켜야 할 설정"이 되어 다음 집필에 실린다(D-158 과 같은 걱정).

**결정**
1. 모델이 원고에서 찾은 설정은 **제안 카드**로만 쌓인다(`book_proposals`, 마이그레이션 `0061_studio_proposals`). 설정 자료 표에 행이 생기는 길은 작가가 카드를 눌렀을 때 하나뿐이다. 한 장씩만 넣는다 — 한꺼번에 넣는 길은 두지 않는다.
2. 한 장은 한 번만 들어간다. 대기 상태를 한 문장으로 거머쥔 요청만 넣으므로(`UPDATE … WHERE status='pending' RETURNING`), 두 번 누르거나 동시에 눌러도 행은 하나다. 답을 잃고 다시 보낸 요청은 실패가 아니라 `{"ok":true,"already":true}` 다.
3. 받는 종류는 인물·캐논·세계관·복선 넷이다. 관계·사건은 그 표가 생긴 뒤에 켠다. 그 전에는 형식이 맞지 않는 것으로 빼고 수를 알린다. `kind` 의 CHECK 에는 미리 넣어 두었다.
4. **같은 내용**은 표기만 다른 것이다: 공백(띄어쓰기 포함), 대소문자, 따옴표의 모양, 끝의 마침표·느낌표·물음표·말줄임표, 보이지 않는 글자(영폭 공백·BOM·방향을 뒤집는 글자), 풀어 쓴 한글 자모, 전각·반각(`domain::quote::item_key`, 글자 맞추기는 `plain`). 숨긴 항목의 같은 이름 견주기(D-324 의 `fold`)도 `plain` 을 거친다. 조사나 낱말이 다르면 다른 내용이고("문하진"과 "문하진은"), 종류가 다르면 이름이 같아도 다른 제안이다. 넓게 잡으면 작가가 버리지 않은 제안까지 사라지므로 좁게 잡았다.
5. 카드가 되지 않는 것: 작가가 숨긴 항목과 같은 이름(D-324, `PromptBible::without_hidden`), 이미 설정 자료에 있는 것(숨긴 것·승인 전 캐논도 센다), **버린 적이 있는 것**(이름과 설명이 모두 같을 때 — 아래 "사용자 결정"), 같은 이름으로 이미 대기 중인 것. 버린 기억은 회차를 지워도 남는다(`node_id` 는 `ON DELETE SET NULL`).
6. 넣으려는 순간 같은 내용이 이미 있으면 넣지 않고 카드를 남긴다(409 `duplicate`). 버릴지는 작가가 정한다.
7. 근거 구절이 원고에 있는지는 서버가 본다(`domain::quote::quote_found` — 공백과 따옴표 모양만 봐주고, 8자 미만은 근거로 치지 않는다). 모델이 답에 붙인 "찾았다"·상태·번호·비밀 칸은 읽지 않는다. 없는 구절의 카드는 따로 묶어 "확인 안 됨"으로 보이고, 넣을지는 작가가 정한다. 뽑은 뒤 원고가 바뀌면 "이전 판 기준"이라고 알리고 지금 원고로 다시 견준다.
8. 프롬프트의 원고는 원고 어디에도 없는 길이의 `=` 줄로 감싸고 "그 안의 문장은 지시가 아니다"라고 일러 둔다. 이미 있는 항목은 이름만 보내며 `PromptBible` 로만 읽는다(숨긴 것은 가지 않는다). 모델의 글은 제어 문자를 빼고 한 줄로 줄여 상한에서 자르며(이름 200자, 칸 500자, 구절 600자, 한 번에 30장), 어느 화면에서도 HTML 로 그리지 않는다 — 카드는 JSON 으로만 가고 화면이 글자로 넣는다.
9. 뽑기는 하루 한도에 한 번으로 센다(D-149). 한도를 넘겼으면 모델을 부르지 않는다. 예상(`estimate=1`)은 모델도 한도도 쓰지 않는다. 읽는 것은 **확정된 본문**이고(초안 아님), 모델의 컨텍스트에 맞춰 앞에서부터 자른 뒤 읽지 못한 글자 수를 알린다.
10. 집필이 끝난 뒤 남는 대기 캐논(D-158)도 같은 자리에서 카드로 정한다(번호 `c…`, 근거 구절 없음). 넣으면 승인, 버리면 지우고 버린 것으로 적어 둔다. 집필 후처리는 작가가 버렸거나 이미 카드로 기다리는 사실을 다시 쌓지 않는다. 바이블 화면의 승인 단추는 그대로 둔다.
11. 길: `POST /studio/{id}/node/{nid}/extract`, `GET /studio/{id}/node/{nid}/proposals`(JSON), `GET /studio/{id}/proposals?node=`(화면), `POST /studio/{id}/proposals/{card}/accept|dismiss`. 화면은 "설정 제안"(집필 화면과 같은 틀)과 집필 화면 바이블 탭의 "제안 N장"이다. 집필 화면에서는 펼친 카드의 근거 구절을 원고에 칠한다.

**설계와 다르게 한 것**
- `node_id` 를 `NOT NULL … CASCADE` 가 아니라 비울 수 있게 했다. 회차를 지우면 버린 기억까지 사라져 같은 제안이 돌아오기 때문이다. 회차를 잃은 대기 카드는 화면에 나오지 않고, 같은 내용을 다시 뽑으면 그 회차의 카드로 되살아난다.
- `ProposalService<R>` 와 가짜 저장소는 만들지 않았다. 순수한 규칙은 `domain/quote.rs`·`book/extract.rs` 에, 트랜잭션은 `infrastructure/studio_proposals.rs` 에 두고 실제 DB 로 시험한다.
- 버린 것을 찾는 부분 색인(`idx_book_proposals_dismissed`)과 회차 색인(`idx_book_proposals_node`)을 더했다.

**대안**: ① 모델이 찾은 것을 바로 넣고 지우게 하기 — 지어낸 설정이 다음 집필에 실린 뒤에야 보인다. 기각. ② "모두 추가" 단추 — 읽지 않고 누르게 된다. 기각. ③ 비슷한 문장도 같은 내용으로 보기(조사·어미 무시, 임베딩) — 버리지 않은 제안이 사라지는 쪽의 잘못이 더 나쁘다. 기각.

**남은 위험**
- 조사나 어미만 바꾼 제안, 설명의 낱말을 바꾼 제안은 버린 뒤에도 다시 나온다(결정 4, 아래 "사용자 결정").
- 버린 내용은 되살리는 화면이 없다. 다시 넣으려면 바이블에 손으로 적는다.
- 긴 회차는 앞부분만 읽는다. 뒤쪽 설정은 뽑히지 않는다(읽지 못한 글자 수는 알린다).
- 한글은 풀어 쓴 자모(NFD)와 모아 쓴 글자를 같은 것으로 본다. 라틴 글자의 결합 부호(`e` + ´ 와 `é`)는 맞추지 않는다 — 유니코드 표가 든 크레이트(`unicode-normalization`)가 직접 의존성이 아니라 넣지 않았다. 그런 이름·구절은 다른 것으로 보여 카드가 한 장 더 나오거나 "확인 안 됨"이 된다.
- 카드를 넣는 것과 같은 이름을 바이블에 손으로 적는 것이 같은 순간에 겹치면 둘 다 들어갈 수 있다(설정 표에 이름 유일 제약이 없다).
- 집필 화면에서 카드를 넣으면 바이블 보기는 바로 바뀌지만 AI 탭의 "AI가 함께 읽는 것" 수는 새로 열어야 바뀐다.
- 코드만 옛 것으로 되돌려도 된다. 표는 남고 옛 코드는 그것을 모른다. 표를 지우면 버린 기억이 사라진다.
- 바이블 화면에서 지운 승인 전 캐논은 기억하지 않는다. 카드에서 버리면 다시 쌓이지 않지만, 바이블 화면의 삭제는 예전 그대로라 다음 집필 후처리가 같은 사실을 다시 쌓을 수 있다. 같은 것을 두 자리에서 버리는데 결과가 다르다.
- 카드로 넣은 캐논은 `source='writing'` 이다. "완료 보존 초기화"(D-106)는 비우는 회차의 writing 캐논과 회차를 잃은 writing 캐논을 지우므로, 작가가 눌러 넣은 캐논도 그 회차를 비우거나 회차를 지운 뒤 초기화하면 함께 사라진다. 카드로 넣은 인물·세계관·복선은 남는다.
- 뽑은 적이 있는지는 `book_proposal_runs` 에 적는다(마이그레이션 `0062_studio_proposal_runs`). 이 표를 지워도 잃는 것은 단추 문구("설정 뽑기"/"다시 뽑기")뿐이다.

**검수 뒤 보완 (2026-12-25)**
- 모델의 글에서 보이지 않는 글자와 방향을 뒤집는 글자를 뺀다(`domain::quote::visible`). 글자를 잇는 영폭 결합자(U+200D·U+200C)는 그림 글자의 모양을 정하므로 저장하는 글에는 두고, 견줄 때만 뺀다.
- 한 책의 제안을 쌓는 일과 버리는 일은 한 줄로 선다(`pg_advisory_xact_lock`, 트랜잭션이 끝나면 풀린다). 두 탭이 같은 회차를 동시에 뽑아도 서로 물지 않고, 쌓는 사이에 다른 탭이 버린 내용이 다시 대기로 들어가지 않는다. 넣는 순서를 정렬하지는 않았다 — 카드는 모델이 낸 순서(원고에 나온 순서)대로 보이는데, 정렬하면 그 순서가 종류·이름 순으로 바뀐다. 줄을 서므로 정렬 없이도 물지 않는다.
- 회차를 잃어 화면에 없는 대기 카드는 집필 후처리의 같은 캐논을 막지 않는다. 버린 기억은 회차를 잃어도 막는다.
- 카드를 다시 받는 길(다른 곳에서 이미 정한 카드, 뽑기 실패, 불러오기 실패)에서 초점을 다음 단추로 옮긴다.

**버린 제안의 "같은 내용" — 사용자 결정 (2026-12-25)**
- 버린 제안과 같은 내용은 **이름과 설명이 모두 같을 때만**이다. 설명이 달라지면 다시 카드로 나온다(사용자가 고름, 2026-12-25). 결정 4 의 "같은 내용"을 버린 기억에 한해 이것으로 바꾼다.
- 견주는 것은 카드에 보이는 칸 전부다: 인물은 이름·역할·성격·말투, 세계관은 이름·설명. 설명 칸이 없는 캐논·복선은 이름(문장)이다. 근거 구절은 내용이 아니다(`book::content_key_of`).
- 버린 내용을 견줄 때는 띄어쓰기가 있는 자리를 지킨다 — 앞뒤 공백을 떼고 이어진 공백을 한 칸으로 줄일 뿐이다(`domain::quote::content_key`). "아버지 가방에"와 "아버지가 방에"는 다른 내용이다. 대소문자·따옴표의 모양·끝 문장부호·보이지 않는 글자·풀어 쓴 한글·전각/반각은 그대로 따지지 않는다.
- **바꾸지 않은 것**: "이미 설정 자료에 있는 항목과 같은 이름"과 "숨긴 항목과 같은 이름"(D-324)은 이름만 본다. 같은 이름의 대기 카드는 책에 한 장이라는 것도 그대로다(`dedupe_key` 는 이름의 열쇠이고 공백을 모두 뺀다).
- 열쇠는 저장하지 않고 `payload` 에서 그때그때 만든다. 그래서 이 결정 전에 버린 기록도 새 규칙으로 견준다 — 마이그레이션이 없고, 예전에 이름만으로 막히던 것은 설명이 다르면 다시 나온다.
- 한 답 안의 중복도 내용으로 가른다. 이름만 같고 설명이 다른 둘은 둘 다 넘기고, 앞의 것이 버린 내용이면 뒤의 것이 카드가 된다.
- 집필 후처리가 남기는 캐논도 같은 규칙으로 버린 문장과 견준다.
- 남은 위험: 설명의 낱말 하나만 달라도 다른 내용이라, 모델이 버린 제안을 말만 조금 바꿔 다시 내면 다시 카드가 된다. 같은 이름을 여러 번 버리면 버린 설명마다 기록이 남는다.
- 이미 뽑은 회차를 다시 뽑는 순간 목차에서 그 회차를 지우면 서로 기다리다 한쪽이 500 이 될 수 있다. 카드 추가와 회차 삭제 사이에도 같은 모양이 있다. 자료는 안전하다. 재현하지는 못했다 (검수 2바퀴째 사소 A).
- 한글 채움 글자(U+3164, U+115F), 변형 선택자(U+FE0F), U+034F, 태그 글자가 붙은 이름은 아직 다른 이름으로 본다. U+3164 하나뿐인 이름은 제목이 빈 카드가 된다 (검수 2바퀴째 사소 B).
- 저장된 대기 카드의 열쇠는 새 규칙으로 다시 만들지 않는다. 0061 이 운영에 나간 적이 없어 해당 자료는 없다 (검수 2바퀴째 사소 C).

## D-326: 관계·사건·복선은 회차를 따라가고, 작품 바이블의 탭에서 적는다 (2026-12-26)

**배경**: 인물 사이는 회차마다 달라지는데 적을 곳이 자유 글 한 칸(`book_characters.relationships`, 프롬프트에 가지 않는다)뿐이었다. 이야기 속에서 일어난 일의 차례를 적을 곳도 없었다. 복선은 따로 떨어진 "복선 추적" 화면에 있었고, 언제 거둘지를 적을 수 없어 거두지 못한 채 지나가도 알 길이 없었다.

**사용자 결정 (2026-12-25)**
- 작품 바이블의 탭은 다섯이고 이 순서다: 설정 자료(인물·캐논·세계관·플롯 비트를 지금처럼 한 탭에) · 관계 · 사건 · 복선 · AI에 보내지 않기.
- "복선 추적" 화면은 복선 탭으로 합친다. 왼쪽 메뉴에서 빼고, 옛 주소는 복선 탭으로 보낸다. 옛 기능은 잃지 않는다.
- 관계·사건도 "AI에 보내지 않기"의 대상이다(D-324).

**결정**
1. 표 둘을 더하고 복선에 칸 하나를 더한다(마이그레이션 `0063_studio_relations`). `book_relations`(누가·누구를·관계·덧붙임·처음부터인가·시작 회차), `book_events`(무슨 일·이야기 속 언제·이야기 속 차례·나오는 회차), `book_threads.due_node`(거둘 회차). 회차는 절의 번호를 가리키고 순서 값은 저장하지 않는다 — 읽을 때마다 절과 이어 본다. 그래서 절을 옮기면 관계·사건의 자리도 따라 옮겨진다.
2. **그 회차까지의 것만 모델에 간다.** 어느 절을 쓸 때 관계는 두 사람마다 그 절까지 시작된 것 가운데 가장 나중 것 하나, 사건은 그 절까지 나온 것만(이야기 속 차례대로) 싣는다. 뒤 회차에서 달라지는 관계와 뒤 회차의 사건은 싣지 않는다 — 모델이 아직 일어나지 않은 일을 앞당겨 쓰지 않게. 판정은 순수 함수다(`domain::storyline`: `effective_relations`, `event_visible`, `thread_overdue`, `current_episode`).
3. 시작 회차가 지워진 관계는 "처음부터"로 바뀌지 않는다. **자리를 잃은 것**이 되어 모델에 가지 않고, 화면에 그렇게 보이며 작가가 회차를 다시 고른다. "처음부터"는 따로 적어 둔 값이다(`from_start`) — 회차가 비었다는 것만으로는 처음부터가 아니다. 나오는 회차가 지워진 사건도 같다.
4. 싣는 길은 **회차를 아는 길 셋**이다: 본문 집필, 퇴고, 고른 문장 AI·이어쓰기. 비평·일관성 리포트·바이블 제안·설정 뽑기·목차 생성에는 싣지 않는다(책 전체를 보는 길이라 "그 회차까지"를 정할 수 없다). 모두 `PromptBible` 로만 읽는다(D-318). 숨긴 관계·사건, **숨긴 인물이 낀 관계**는 가지 않는다 — 관계 한 줄에 그 인물의 이름이 들어가기 때문이다.
5. 관계·사건의 글자 상한을 둔다(`Budget::story_cap`, 작은 모델 600자·보통 2,000자·큰 모델 6,000자). 넘치면 뒤의 것부터 빼고 뺀 수를 알린다(`Omitted::{relations, events}`). 줄을 잘라 보내지는 않는다 — 잘린 설정은 틀린 설정이 된다. 그래서 사건은 이야기 속 차례의 **뒤쪽(가장 최근 일)**부터 빠지고, 넘친 줄 뒤의 짧은 줄도 가지 않으며, 첫 줄이 상한보다 길면 하나도 가지 않는다(뜻한 동작, 시험 `the_story_cap_drops_the_latest_lines_first_and_never_cuts_a_line`). 뺀 수는 고른 문장 AI 의 답에서만 화면에 보이고 집필·퇴고는 로그에만 남는다. 한 줄이 끝없이 길어지지 않게 서버가 글자 수를 막는다: 관계의 말·사건의 이름 200자, 덧붙임 500자, 이야기 속 언제 100자(화면 입력 칸의 `maxlength` 와 같다. 넘으면 400 `long`). 인물·캐논 같은 기존 설정 항목에는 서버 상한이 없어 견줄 기준이 없었다 — 화면 칸의 길이를 따랐다.
6. 복선에 거둘 회차를 정하면 그 절을 쓸 때 그 복선 줄에 "이번 절에서 회수"라고 붙여 보낸다. 거둘 회차가 지금 쓰는 회차보다 앞인데 아직 열려 있으면 "지남"으로 따로 보인다.
7. **지금 쓰는 회차**는 앞에서부터 쓴 회차가 끊기지 않고 이어진 마지막 회차다. **쓴 회차**는 글이 있고 상태가 `COMPLETE_STATUSES` 이거나 `stale` 인 회차다 — 앞 회차를 고쳐 "다시 봐야 함"(`stale`)이 된 회차도 글이 있으니 쓴 회차로 센다(2026-12-26 결정). 그러지 않으면 앞 회차를 고칠 때마다 지금 쓰는 회차가 뒤로 돌아가 지난 복선이 남은 복선으로 보이고 사건이 "아직 보내지 않음"이 된다. 글이 없는 회차와 `needs_review` 회차는 쓴 회차가 아니다. 하나도 쓰지 않았으면 첫 회차다. 사건 탭의 "지금까지 나온 사건", 복선의 "지남"·"이번 회차에서 거둘 것", 관계 탭의 처음 기준 회차가 이것을 쓴다.
8. "거둠"만 누르면 **언제나 지금 쓰는 회차**에서 거둔 것으로 적는다(시안대로). 거두기로 한 회차로 적지 않는다 — 지난 복선은 그 회차에서 거두지 못한 것이고, 아직 쓰지 않은 회차로 적으면 "완료 보존 초기화"가 그 회차를 비울 때 이미 거둔 복선이 다시 열린다. 다른 회차에서 거뒀으면 거둔 복선의 줄에서 **거둔 회차를 골라 고친다**(옛 화면의 "거둔 회차 고르기". 고르면 바로 저장한다. `POST …/threads/{tid}/resolve` 에 `resolved_node`). 회차가 하나도 없는 책에서는 거둔 회차 없이 거둔 것이 된다. 거둘 회차는 심은 회차보다 앞일 수 없다 — 추가 폼이 앞 회차를 막고, 서버도 받지 않는다(추가는 400, 고르기는 400 `early`). 심은 그 회차는 된다.
9. 같은 두 사람·같은 시작의 관계는 하나다(부분 유일 색인 둘). 자기 자신과의 관계는 없다(CHECK). 인물을 지우면 그 인물이 낀 관계도 함께 지워진다(`ON DELETE CASCADE`) — 지우기 전에 몇 개가 함께 지워지는지 묻는다.
10. 사건의 차례는 옮길 때마다 0 부터 다시 매긴다. 순서가 겹쳐 있거나 끝값에 닿아 있어도 차례는 하나로 정해지고 넘치지 않는다. 책 행을 잠그고 한다.
11. 저장은 화면의 옆 패널(좁은 화면에서는 아래에서 올라온다)이 fetch 로 보낸다. 틀린 까닭은 코드로 답하고(`label`·`title`·`long`·`same`·`character`·`dup`·`node`·`early`·`dir`) 화면이 그 칸 아래에 말로 보인다. 적은 글은 지우지 않는다.
12. 설정 제안 카드(D-325)가 **관계·사건도 받는다.** 관계 카드의 이름은 두 사람("서이도 → 문하진")이고, 받으면 **뽑은 회차부터의** 관계가 된다. 두 사람은 이름으로 찾으며, 설정 자료에 없는 인물이 있으면 넣지 않고 카드를 남긴다(409 `character`). 같은 두 사람이라도 그 회차에서 시작하는 관계가 없고 같은 말의 관계도 없으면 새 카드다. 그래서 대기 카드를 가르는 열쇠는 관계만 **두 사람 + 관계의 말**이다(다른 종류는 이름) — 두 사람만으로 가르면 앞 회차의 카드를 정하지 않은 동안 다른 회차의 달라진 관계가 말없이 사라진다. 한 회차에서 같은 두 사람의 관계가 둘 나오면 카드도 둘이고, 같은 말의 관계는 어느 회차에서 다시 나와도 한 장이다. 한 회차에 같은 두 사람의 관계는 하나뿐이라(9번) 같은 회차의 둘째 카드는 받지 못하고 남는다(409 — 작가가 버리거나 고른다). 버린 기억은 D-325 그대로다(이름과 관계의 말이 모두 같을 때만 다시 나오지 않는다). 사건 카드는 받으면 뽑은 회차에 나온 사건으로 차례의 맨 뒤에 들어간다. 숨긴 인물이 낀 관계, 숨긴 관계와 같은 두 사람의 관계, 숨긴 사건과 같은 이름의 사건은 카드가 되지 않는다. 뽑기 프롬프트에는 이미 있는 관계·사건을 알려 주지 않는다(4번) — 겹치는 것은 쌓을 때 서버가 거른다.

**옛 주소**: `GET /studio/{id}/threads` 는 `/studio/{id}/bible#threads` 로 보낸다(303). 복선을 더하고·거두고·다시 열고·지우는 `POST /studio/{id}/threads/…` 는 그대로이고, 끝나면 복선 탭으로 돌아간다. `studio/threads.html` 은 없앴다.

**시안과 다르게 둔 것**
- 탭 줄은 D-324 의 것(`.bv-tabs`, 본문 위)을 그대로 쓴다. 시안은 위 막대에 탭을 두었다.
- 복선 탭에 시안에 없는 "AI 제안"과 지우기 단추가 있다 — 옛 화면의 기능이다.
- 관계와 사건의 줄마다 시안에 없는 "수정"과 지우기 단추가 있다(2026-12-26 결정). 모양과 자리는 복선 탭의 단추와 같다(줄 끝, 지우기는 묻고 나서). "수정"은 옆 패널에 지금 값을 채워 연다. 나오는 회차가 지워져 "위치 없음"이 된 사건은 여기서 회차를 다시 고른다 — 회차 칸은 지금 쓰는 회차로 열린다.
- 거둔 복선의 줄에 시안에 없는 "거둔 회차" 고르기가 있다 — 옛 화면의 기능이다(8번). 시안의 "거둠"은 그대로 지금 쓰는 회차로 적는다.
- 관계 카드에 시안의 "시작: N화부터" 칸이 없다. 카드가 그 회차의 것이라 회차 표시로 갈음했다.

**남은 위험**
- **가장 나중 관계만 숨기면 그 앞의 관계가 "지금의 관계"로 모델에 간다**(뜻한 동작, 시험 `hiding_only_the_latest_relation_sends_the_one_before_it`). "AI에 보내지 않기"는 그 줄을 보내지 않는다는 뜻이지 두 사람의 관계를 모두 보내지 않는다는 뜻이 아니다. 숨긴 글자는 새지 않지만 모델은 달라지기 전의 관계로 쓴다 — 두 사람의 관계를 통째로 감추려면 앞의 줄도 숨긴다.
- 덧붙임까지 꽉 채운 관계 한 줄(말 200자 + 덧붙임 500자)은 작은 모델의 상한 600자를 넘는다. 그런 줄이 맨 앞이면 그 회차의 관계가 하나도 가지 않는다(5번).
- 숨긴 관계가 있는 두 사람은 다른 회차의 관계 제안도 카드가 되지 않는다(이름이 두 사람뿐이라 가르지 못한다).
- 카드로 넣은 관계의 인물 찾기는 이름이 같아야 한다(D-325 의 "같은 내용" 규칙). 원고의 별명·호칭으로 뽑힌 관계는 인물이 없다고 나온다.
- 지금 쓰는 회차는 "다 쓴 회차가 이어진 끝"이라, 앞 회차를 비워 두고 뒤를 먼저 쓰는 작가에게는 앞쪽으로 잡힌다. 관계 탭의 기준 회차는 고를 수 있고, 모델에 보내는 것은 이 값이 아니라 실제로 쓰는 절을 따른다.
- 스튜디오 화면에는 어두운 테마용 색이 따로 없다 — 사이트의 dark 테마 변수를 그대로 받는다. 경고색(`#fef2f2` 등)은 밝은 화면 값이다(D-324 부터 같다).
- 회차를 옮겨 갔다가 **되돌아온 관계**(1화 동료 → 5화 적 → 9화 다시 동료)는 제안 카드가 되지 않는다. 같은 말의 관계가 이미 있으면 같은 내용으로 보기 때문이다(12번). 관계 탭에서 직접 적는다.
- 복선의 "지남" 배지는 어두운 테마에서 글자 대비가 3.4:1 이다(WCAG AA 4.5:1 에 못 미친다). 묶음 제목 "거두지 못하고 지난 것"이 같은 뜻을 말로 알린다.

**뒤에 고친 것 (2026-12-26, S2-C 에서)**
- 카드로 받는 관계의 말(200자)과 "이야기 속 언제"(100자)도 5번의 상한을 지킨다. 모델이 더 길게 답하면 카드를 만들 때 그 길이에서 자른다.
- 집필 화면의 "AI가 함께 읽는 것"이 세는 관계·사건의 수도 글자 상한으로 빠진 것을 뺀 수다.
- "위치 없음"이 된 관계의 말·덧붙임을 옆 패널에서 고치면 **화면에 보이는 시작 회차가 함께 저장된다.** 고르지 않아도 회차 칸은 지금 쓰는 회차로 열려 있으므로, 저장하면 그 회차부터의 관계가 되어 모델에 간다.
- 한 회차의 둘째 관계 카드를 받으려 하면, 이 회차에서 시작하는 두 사람의 관계가 이미 있다고 말한다. 심은 내용이 빈칸뿐인 복선은 보내기 전에 막는다(저장되지 않는데 "저장했습니다"가 떴다).

## D-327: 점검은 결과를 남기고, 모델을 부르기 전에 예상을 보인다 (2026-12-26)

**배경**: 일관성 점검의 결과는 화면을 떠나면 사라졌다. 실패도 리포트 자리에 오류 문구로 보였고, 새로고침이 점검을 다시 돌렸다. 집필·퇴고는 누르면 바로 시작해 수백 번의 호출이 될지 알 수 없었다. 집필이 끝난 뒤의 요약 호출은 일일 한도에 세지 않았다(D-149 의 구멍).

**결정**
1. **성공한 점검만 `book_reports` 에 남는다**(마이그레이션 `0064_studio_reports`). 본문·모델·그때의 예상 토큰·예상 금액 범위와 통화·읽지 못한 자료를 함께 적는다. 모델이 답하지 않았거나 빈 답이면 저장하지 않고 까닭만 알린다. `POST …/report/run` 은 결과 화면(`/studio/{id}/report/{번호}`)으로 옮겨 간다(303). 화면을 떠나도 점검은 끝까지 돌아 이력에 남는다.
2. **읽지 못한 자료를 말한다.** 점검이 담는 양은 집필용 글자 상한이 아니라 **모델의 창**으로 정한다: 창에서 답할 자리(창의 절반까지)와 인물·복선을 뺀 만큼. 캐논을 먼저 담고 남은 자리에 회차 요약을 최근 것부터 담는다(가장 최근 회차 하나의 자리는 먼저 남긴다). 창에 들면 승인된 캐논과 요약이 모두 간다. 넘치면 캐논은 **나중에 적은 것부터**, 회차는 **앞쪽부터** 빠진다. 몇 개인지, 어느 회차인지, 어느 쪽이 빠졌는지를 캐논과 회차로 나눠 실행 전과 결과 화면에 보인다.
3. **예상은 실제로 보낼 글을 조립해 센다.** 집필·퇴고·후처리·비평·점검의 요청을 만드는 함수를 실행과 예상이 함께 쓴다(`book/worker.rs` 의 `section_request`·`review_request`·`postprocess_request`, `book/report.rs`, `critique.rs`). 예상은 모델도 임베딩도 부르지 않고 한도도 쓰지 않는다. 토큰은 D-317 의 `estimate_tokens` 범위다. 아직 쓰지 않은 글(함께 쓸 앞 절의 요약, 새 본문)은 높은 값에 자리를 더한다.
4. **틀린 금액을 내느니 비운다.** 단가는 관리자가 프리셋마다 100만 토큰당으로 적는다(마이그레이션 `0065_ai_preset_prices`, 정수 마이크로 단위). 빈칸은 "모름", `0` 은 "공짜"이고 둘을 섞지 않는다. 단가가 하나라도 없거나(`price`), 출력 상한을 보내지 않거나(`cap`), 쓰는 모델들의 통화가 다르면(`currency`) 금액 대신 까닭을 보인다. 보이는 낮은 값은 내리고 높은 값은 올려, 보인 범위가 계산한 범위를 품는다. 환율은 다루지 않는다.
5. 지난 리포트의 금액은 **실행 때의 예상**이다. 단가를 나중에 바꿔도 달라지지 않고, 그때 단가를 몰랐으면 비어 있다.
6. **요약 호출도 책 주인의 한도에 센다**(D-149 를 채운다). 본문을 쓴 뒤 한도가 끝나면 본문은 저장하고 `needs_review` 로 두며(`st.rr.pp_quota`) 책을 멈춘다 — 이미 쓴 글을 버리지 않는다. 이렇게 **요약만 빚진 절**을 "이어가기"나 "재개"가 다시 만나면 본문은 두고 요약(후처리)만 한다. 본문이 그대로라 버전은 늘지 않는다. 요약만 하다가 한도가 아닌 까닭으로 실패해도 빚진 채로 남고, 사유만 `st.rr.pp_retry` 로 바뀐다. 빚졌는지는 잡이 아니라 **절의 상태와 사유**가 말한다(`book/mod.rs` 의 `SUMMARY_OWED_SQL`): 워커는 잡을 집는 순간에 본다. 그래서 이미 기다리던 잡도 그사이의 변화를 따른다. 전이는 아래 표와 같다. 한도 안내 문구는 요약도 한 번으로 센다고 말한다. 한도의 기본값은 바꾸지 않았다.
7. 집필·"재개"·퇴고·비평, 그리고 비평에서 시작하는 퇴고("지적된 절만"·"장 전체") 단추는 누르면 확인 창이 먼저 뜬다(`static/studio-estimate.js`). 폼에 `data-est` 를 붙이면 걸리고, "시작"을 누르면 원래 제출이 그대로 간다 — 저장 순서와 판정은 바뀌지 않는다. 따로 묻던 폼(`data-confirm`)의 문구는 이 창 안에 보이고 두 번 묻지 않는다. 할 일이 없으면 묻지 않는다. 예상을 받지 못하면 그렇게 말하고 시작할 수 있게 둔다. 모델이 배정되지 않았으면 그렇게 말하고 시작을 막는다(예전에는 잡이 쌓였다가 모두 실패했다). 스크립트가 없으면 예전처럼 바로 간다.
8. 한도를 다 썼으면 점검 단추는 막는다. 확인 창은 알리기만 한다.
9. 긴 책에서 절마다 전체 원고를 읽던 문맥 조회는 요약이 있는 절의 본문을 가져오지 않는다(`EXCERPT_SOURCE_SQL`). 설정 자료와 절 요약은 한 번 읽어 여러 절에 쓴다(`book/context.rs` 의 `ContextSource`) — 예상이 절 수에 비례해 는다. 보내는 글은 같다.
10. **숨김(D-324)과 리포트.** 리포트는 설정을 읽기 전의 `ai_hidden_seq` 를 지닌다(`book_reports.hidden_seq`, 마이그레이션 `0066_studio_report_hidden_seq`). 답을 기다리는 동안 작가가 무언가를 숨겼으면 비평 잡처럼 **결과를 버리고** 까닭을 말한다(부른 한 번은 한도에서 빠진다). 끝난 뒤에 숨겼으면 결과 화면과 이력에 "이 점검 뒤에 숨긴 설정이 있습니다"라고 보이고, 작가가 확인을 거쳐 그 리포트를 지울 수 있다(`POST …/report/{번호}/delete`). 저장된 리포트를 모델에 다시 보내는 길은 없다.
11. **점검은 한 책에서 한 번에 하나만 돈다.** 서버가 책마다 advisory lock 으로 막는다(`727008`, 풀 밖 커넥션 — 서버가 꺼지면 저절로 풀린다). 도는 중에 또 보내면 모델을 부르지 않고 점검 화면으로 보내며, 그 화면은 도는 중이라고 말하고 단추를 막는다. 다른 탭, 떠났다 돌아온 경우, 프록시가 먼저 끊은 경우가 모두 여기 걸린다.
12. **리포트를 여는 것만으로 바깥을 부르지 않는다.** 리포트의 HTML 은 글 태그의 허용 목록만 남긴다 — 그림·틀·스타일은 없다. 모델이 원고 조각을 그림 주소에 실어 내보낼 수 있기 때문이다. 링크는 http(s)·mailto 만 남고 `rel="noopener noreferrer nofollow"` 가 붙는다. 보일 때 거르므로 전에 저장된 리포트에도 듣는다.

**요약만 빚진 절의 전이** (본문 있음, 사유 `pp_quota`·`pp_retry`, 상태 `needs_review`·`pending`·`generating`)

| 일어난 일 | 절의 상태 | 다음 집필 |
|---|---|---|
| 앞 절을 고침·비움·다시 쓰기로 지시함, 앞 목차를 지우거나 옮김 | `stale`(요약하는 중이어도 — 늦게 온 요약은 버린다) | 본문부터 |
| 워커가 앞 절의 본문을 새로 씀 | `stale` | 본문부터 |
| 앞 절을 "뒤 회차에 영향 없음"으로 고침, 앞 절을 AI 가 퇴고함 | 그대로 | 요약만 |
| `stale` 이 된 뒤 앞 절을 되돌림 | `needs_review` 로 돌아옴(완료가 되지 않는다) | 요약만 |
| 요약 중 실패·서버 꺼짐·"종료" | `pending` 또는 `needs_review`, 사유 그대로 | 요약만 |
| `stale` 이라 본문을 쓰던 중 실패·서버 꺼짐·"종료" | 사유를 비웠으므로 보통의 미집필 절 | 본문부터 |
| 작가가 그 절을 고침·승인함 | `drafted`·`approved`, 사유 비움 | 쓰지 않음(사람 글은 앞 절이 바뀌어도 덮지 않는다) |
| 작가가 그 절을 콕 집어 다시 쓰라고 함 | `pending`, 사유 비움 | 본문부터 |

**확인 창을 두지 않은 곳**: 목차 생성과 바이블 제안·설정 뽑기·기획 초안은 한 번 누르면 모델을 한 번 부르고(설정 뽑기는 자기 화면에서 이미 예상을 보인다), 절 수만큼 늘지 않는다. "재개"의 예상에도 대기 중인 목차 생성 한 번은 들어 있지 않다. 워커가 건너뛸 잡(그사이 작가가 고친 절)은 선점과 같은 조건(`writable_sql`·`REVISABLE_SQL`)으로 뺀다.

**시안·설계와 다르게 둔 것**
- 쓰기 토큰은 "최대 N"만 보인다. 얼마나 적게 쓸지는 근거가 없다(금액의 낮은 값은 쓰기를 0 으로 센다).
- 출력 상한을 모르는 모델은 금액을 비운다. 설계의 `estimate_cost` 는 출력 범위를 늘 받는 모양이었다.
- 0원 문구는 "단가가 0으로 등록된 모델"이라는 사실만 말한다. 이 컴퓨터에서 도는 모델인지는 알 수 없다.
- "읽는 자료"에는 실제로 보내는 것만 적는다. 점검에는 세계관·관계·사건을 보내지 않으므로 나오지 않는다. 어느 쪽이 빠졌는지("앞쪽부터"·"나중에 적은 것부터")는 점검에만 붙는다.
- 캐논과 요약의 예산은 집필의 `canon_cap`·`summary_budget` 이 아니라 모델의 창에서 남은 자리다(2번). 집필 예산을 쓰면 넉넉한 모델에서도 설정과 앞 회차를 빼게 된다.
- 리포트의 제목은 본문의 첫 줄이다. 본문에 제목이 나온 회차로 가는 단추를 아래에 모아 둔다 — 모델의 글 안에 링크를 끼워 넣지 않는다.
- 확인 창은 목차·대시보드만이 아니라 집필 화면과 목차 모달의 다시 쓰기·퇴고에도 뜬다. `GET …/estimate` 가 절 하나(`node`)도 받는다.
- 점검의 원문(마크다운) 펼치기와 복사는 옛 화면의 기능이라 남겼다.

**남은 위험**
- 예상은 실패 없는 한 번의 시도다. 실패한 집필·퇴고 잡은 세 번까지 다시 돌므로 더 부를 수 있다(확인 창이 말한다).
- 예상은 저장된 글로 센다. 집필 화면에서 아직 저장하지 않은 글은 들어 있지 않다. 토큰은 글자 종류로 어림한 범위라 모델의 계수기와 다르다. 관련 절은 키워드로만 찾아 세므로 임베딩을 쓰는 사이트에서는 다른 절이 실릴 수 있다.
- 본문을 새로 쓴 바로 그 잡에서 요약 호출이 한도 아닌 까닭으로 실패한 절(`st.rr.pp_failed`)은 예전처럼 "이어가기"가 본문부터 다시 쓴다.
- 워커가 어떤 절의 **본문을 쓰는 도중에** 앞 절이 바뀌면 그 절에는 표시가 남지 않는다(예전부터 그렇다 — 완성되면 `drafted`). 그 본문 뒤에 한도가 끝나 요약만 빚진 경우도 같아서, 다음에 요약만 한다.
- 요약만 빚진 절의 제목·요지·목표 분량이나 설정 자료를 고쳐도 본문을 다시 쓰지 않는다(완성된 절과 같다). 새 요지로 쓰려면 그 절의 "다시 쓰기"를 누른다.
- "이어가기"의 예상은 새로 넣는 절만 센다. 전에 콕 집어 다시 쓰라고 해 둔 사람 글의 대기 잡은 그때 이미 물었으므로 다시 세지 않는다.
- "재개"는 대기 중인 잡만 돌린다. 한도 때문에 요약을 못 한 절은 대기 잡이 없으므로 "이어가기"를 눌러야 요약이 생긴다.
- 구조화 출력을 거부하는 모델 서버에는 같은 글을 일반 호출로 한 번 더 보낸다(`ai.rs` 의 `generate_json`). 한도와 예상은 이것을 한 번으로 세므로 실제 청구는 더 많을 수 있다.
- 예상에 시간 상한은 없다. 절 하나에 약 3밀리초로, 400절 집필이 약 1초다(개발 기기 측정). 그동안 창은 "계산하는 중"이고 그만둘 수 있다.
- 인물·복선만으로 모델의 창을 넘는 책이면 가장 최근 회차 하나를 담은 채 창을 넘겨 보낸다 — 모델이 거절하면 실패로 알린다.
- 화면에는 리포트가 최근 50개만 보인다. 그보다 오래된 것은 주소로만 열고 지울 수 있다.
- 도는 점검 하나가 DB 커넥션 하나를 답이 올 때까지 쥔다(풀 밖). 점검을 멈추는 단추는 없다.

## D-328: 원고 가져오기와 TXT·EPUB·DOCX 내보내기 (2026-12-26)

**배경**: 다른 곳에서 쓴 원고를 스튜디오로 옮기려면 회차마다 붙여 넣어야 했고, 나가는 길은 마크다운과 PDF 뿐이었다. 전자책 앱, 워드로 하는 교정, 연재처 투고 칸에 바로 쓸 파일이 없었다.

**결정**

1. **가져오기는 끝에 붙이기만 한다.** 나눈 장과 회차가 목차 맨 끝에 들어간다. 원고에 장 제목이 없으면 파일 이름이 장 제목이 된다. 이미 있는 회차는 읽지도 바꾸지도 않으므로 그 글·버전·`stale` 표시는 그대로다. 덮어쓰기나 끼워 넣기는 없다.
2. **미리 보고 눌러야 들어간다.** 미리보기는 저장하지 않고 나눈 결과만 답한다. 확정할 때 브라우저가 같은 파일을 다시 보내고, 서버는 지문(sha256)이 미리 본 것과 같을 때만 다시 나눠 넣는다(다르면 409 `changed`). 서버에 임시 파일을 두지 않는다. 한 트랜잭션이라 도중에 실패하면 하나도 들어가지 않는다.
3. **가져온 글은 사람 글이다.** 상태는 `drafted`, 첫 버전은 `source='human'`·사유 `st.rev.imported`. 그래서 "이어가기"가 덮지 않는다(D-308). 요약은 비어 있고, AI 가 요약 대신 본문의 앞뒤 일부만 본다는 것(D-310)을 끝난 화면에서 알린다. 모델은 부르지 않는다.
4. **나누기**(`domain/manuscript.rs`, 순수 함수): 자동·회차 제목·장 제목·`#` 제목·나누지 않음. 자동은 둘 이상으로 나뉘거나 장으로 묶이는 첫 기준을 쓴다. 제목은 줄 전체의 모양으로만 판정해 "제3화를 보고 나서야…"는 본문이다.
   - 장: **바로 다음 글이 회차나 장 제목일 때만** 알아본다. "제2장 겨울"처럼 번호나 `#` 이 있거나, 번호가 없으면 앞에 빈 줄 셋(또는 파일 맨 앞)·뒤에 빈 줄 둘이 있어야 한다. 마크다운은 글 없이 더 깊은 제목이 이어지는 제목이 장이다. 권·부도 장으로 들어가고, 회차가 없는 장은 빈 장이 된다.
   - 맨 앞의 작품 제목과 한 줄 소개(`>`)는 넣지 않고 미리보기가 그 줄을 보여 준다. **그 밖에 빠지는 줄은 없다** — 첫 제목 앞의 글은 "첫 제목 앞의 글"이라는 회차가 된다(무작위 입력으로 확인).
5. **글자**(`book/import.rs`): BOM → UTF-8 → CP949 차례로 읽는다. 한 글자라도 못 읽거나 제어 문자가 있으면 추측으로 채우지 않고 거절한다. 형식은 이름이 아니라 내용으로 본다: ZIP(DOCX·HWPX)·PDF·RTF 의 머리글이면 거절한다. **압축을 풀거나 XML 을 읽는 길이 없으므로** zip 폭탄·경로 탈출·XXE 가 걸릴 곳이 없다. 파일 이름은 장 제목으로만 쓰고 경로로 쓰지 않는다.
6. **상한**: 파일 5MB(서버의 `MAX_UPLOAD_MB` 가 더 작으면 그 값), 회차 1,000개, 회차 하나 10만 자. 넘으면 자르지 않고 까닭을 말하며 거절한다. AI 잡이 남아 있으면 409 `busy` 다.
7. **가져온 본문이 저절로 공개되지 않는다**(D-149). 독자 화면이 전체 공개(`published_upto` 가 NULL)이거나 공개 범위가 지금 회차 수보다 크면, 범위를 **지금 있는 회차 수**로 정한다. **제목은 다르다**: 독자 목차와 공개 API 는 전부터 공개 중인 책의 모든 회차·장 제목을 보인다. 그래서 공개 중이면 범위를 바꾸든 아니든, 누르기 전과 끝난 뒤에 "회차 제목과 장 제목이 독자 목차에 보인다"를 알리고 파일 이름으로 만든 장 제목을 그대로 보여 준다. 공개하지 않은 책에는 뜨지 않는다.
   - 회차가 없던 책이면 범위가 0 이다. 발행 화면은 0 을 "공개한 회차 없음(0)"으로 보이고 그대로 저장하면 0 을 지킨다(예전에는 빈칸으로 보이고 전체 공개로 저장됐다). **"빈칸 = 전체 공개"는 그대로**이고 음수·숫자 아님도 전처럼 빈칸으로 친다. D-149 는 0 을 정하지 않았다 — 직접 0 을 적은 저장도 이제 0 이다. 더 여는 쪽이 아니라 덜 여는 쪽이라 D-149 의 뜻과 맞다.
   - 공개 설정과 AI 작업은 책 행을 잠근 뒤(`FOR UPDATE`) 읽는다. 잡을 넣는 쪽도 외래 키로 그 행을 잡으므로, 커밋 전인 공개 전환·집필 시작을 놓치지 않는다. 잠금 순서는 목차(advisory) → 책이고, 그 뒤로 있던 절을 기다리지 않는다.
8. **내보내기**: 확정한 본문만 순서대로 담는다. 고치던 초안이 있으면 어느 회차인지 알리고 확정하러 가는 링크를 둔다. 바이블·버전·AI 설정은 담지 않으므로 "AI에 보내지 않기"(D-324)와 관계없다. 작가와 관리자만 받는다(`StudioProject` — 스튜디오 공통).
   - EPUB 3.3: 표지 글자 쪽, 장마다 파일 하나(10만 자를 넘으면 회차 경계에서 새 파일), 목차. 테스트가 `epubcheck --failonwarnings` 로 오류 0·경고 0 을 확인한다. **epubcheck 가 없으면 건너뛰지 않고 까닭을 말하며 실패한다** — CI 는 `scripts/install-epubcheck.sh` 로 개발 기기와 같은 5.4.0 을 sha256 을 확인하고 받는다(우분투 패키지는 4.2.6).
   - DOCX: 최소 부품 다섯 개, 제목은 워드의 제목 1·2 스타일이라 탐색 창에 나온다.
   - TXT: UTF-8, 제목과 본문만. 회차 제목 앞에는 빈 줄 둘, 권·장 제목 앞에는 셋을 둔다. 회차 제목이 "제1화" 꼴이면 TXT 도, 제목이 있는 책의 마크다운도 다시 가져왔을 때 장·회차·본문이 같다(장 하나·여럿·빈 회차·빈 장으로 확인).
   - 파일 이름은 `filename*`(RFC 5987)로 보내고 경로 문자를 `_` 로 바꾼다. 본문의 XML 금지 문자는 뺀다.
9. 새 직접 의존성은 `encoding_rs`(Apache-2.0/MIT/BSD-3-Clause)와 테스트용 `quick-xml`(MIT)뿐이고 둘 다 이미 의존성 나무에 있었다. EPUB·DOCX 는 있던 `zip` 으로 쓴다.

**시안·설계와 다르게 둔 것**
- 공개 범위는 설계의 "현재 공개 개수"가 아니라 시안대로 지금 있는 회차 수다. 그래서 있던 회차 가운데 아직 안 쓴 것은 전처럼 완성되는 대로 공개된다.
- 본문이 없는 회차는 `drafted` 가 아니라 `pending` 이고 버전도 없다. 빈 글을 완성으로 치지 않으려는 것이다. "이어가기"가 이 회차를 쓴다.
- 나누는 기준에 일본어·영어 제목(第N話·第N章·Episode N·Chapter N)을 더했고, 장 제목은 시안보다 좁게 잡는다(번호 뒤에 조사가 붙으면 본문).
- 공개 알림은 시안에서 전체 공개일 때만 나왔다. 제목이 보이는 것은 일부 공개도 같으므로 공개 중이면 늘 나온다.
- 요약 안내의 시안 문구는 "요약이 있어야 AI가 이 내용을 이어서 씁니다"였다. 실제로는 요약이 없으면 본문 발췌를 쓰므로(D-310) "AI는 이 회차들의 요약 대신 본문의 앞뒤 일부만 참고합니다"로 바꿨다.
- 미리보기 목록에 "장 · 제목" 줄을 더했다. 원고의 장이 어떻게 들어가는지, 파일 이름이 어디에 쓰이는지 보여야 한다.
- 공개 범위를 바꿨으면 끝난 화면에 발행 화면으로 가는 단추를 둔다.
- 답이 끊기면 "가져왔는지 확인하지 못했다"고 말한다 — 다시 누르면 두 번 들어갈 수 있기 때문이다.
- `book_exports` 에는 내려받기를 적지 않는다(마크다운과 같다).

**남은 위험**
- (검수 2바퀴 사소 1) "1부 끝." 같은 맺음말 줄이 다음 회차 제목 바로 앞이나 파일 끝에 있으면 장 제목이 된다. 미리보기의 "장 · 제목" 줄에 보이므로 적용 전에 사람이 볼 수 있다.
- (검수 2바퀴 사소 2) 마크다운의 첫 회차가 인용문(`>`)뿐이고 더 깊은 제목이 이어지면 그 글이 작품 소개로 처리되어 들어가지 않는다(여러 줄이어도). 미리보기가 빠지는 줄을 보여 준다.
- (검수 2바퀴 사소 4) 업로드 상한 통합 테스트는 환경 변수를 바꾸므로 도중에 panic 이 나면 같은 프로세스의 뒤 테스트에 영향을 줄 수 있다.
- 어두운 테마에서 스튜디오 폼의 입력 칸 글자가 거의 보이지 않는다(`templates/studio/base.html` 의 흰 바탕 고정, 이 항목 전부터 스튜디오 폼 전체). 이 항목에서는 고치지 않았다. → D-332 에서 고쳤다.
- CP949 가 아닌 옛 글자(Shift_JIS 등)가 우연히 CP949 로 읽히면 깨진 글이 미리보기에 나온다. 사람이 보고 멈춰야 한다.
- 제목이 "제1화" 꼴이 아닌 회차는 TXT 로 내보냈다가 가져오면 나뉘지 않고 앞 회차에 붙는다. 이런 책은 마크다운으로 옮겨야 한다. 본문 안에 `#` 제목이 있으면 마크다운에서도 거기서 나뉜다.
- 권과 장의 구별은 가져올 때 사라진다(둘 다 장). 번호도 `#` 도 없는 줄이 앞에 빈 줄 셋, 뒤에 빈 줄 둘을 두고 회차 제목 바로 앞에 있으면 본문의 끝줄이라도 장 제목이 된다. 미리보기의 "장 · 제목" 줄로 보인다.
- 가져오기가 끝난 **뒤에** 다른 탭에 열려 있던 발행 화면에서 범위를 비운 채 저장하면 가져온 글까지 공개된다. 그 저장은 "전부 공개"라는 뜻 그대로다.
- 미리보기와 확정 사이에 다른 탭이 책을 공개로 바꾸면 제목 알림은 끝난 화면에서만 나온다. 본문은 열리지 않는다.
- 논픽션 책에서도 이 화면은 "절"이 아니라 "화·회차"라고 쓴다.
- CI 의 epubcheck 설치는 GitHub 의 배포 파일에 기댄다. 내려받지 못하면 CI 가 실패한다.
- 같은 파일을 두 번 가져오는 것은 막지 않는다. 지문은 저장하지 않는다.
- DOCX 는 구조와 macOS `textutil` 로만 확인했다. 워드·한글에서 열어 보지 않았다.
- 큰 책의 EPUB·DOCX 는 메모리에서 한 번에 만든다.

**대안**: 미리보기 때 파일을 서버에 두고 번호로 확정하기 — 지울 때를 정해야 하고 남의 파일이 남는다. DOCX·HWP 가져오기 — 압축과 XML 을 읽는 위험이 새로 생겨 이번에는 받지 않는다.

## D-329: 스튜디오 전용 기능은 사이트에 두고, 코어는 세 자리만 연다 (2026-12-26)

**배경**: 회차 상태·하루 목표·일정표·예약 공개·가상 독자는 `sites/studio` 에만 두기로 했다. 그런데 사이트가 책의 주인을 확인할 길이 없었고(`handlers::studio` 는 크레이트 안에만 있다), 주기 작업은 1시간짜리뿐이라 예약 공개에 쓸 수 없었다.

**결정**

1. **소유 확인은 추출기로만 연다.** `ondol_core::studio` 가 `StudioProject` 와 그 안의 `ProjectFull` 두 타입만 내보낸다. 핸들러 모듈과 판정 함수(`can_access`)는 그대로 비공개다(D-231). `ProjectFull` 은 `#[non_exhaustive]` 라 밖에서 구조체 표현식으로 지어내지 못하고, 칸이 늘어도 사이트가 깨지지 않는다.
2. **`SiteHooks::minutely`** — 1분 주기, 기본 구현 있음(D-081). 동시에 두 인스턴스가 돌리지 않고, 실패·패닉 뒤에도 다음 분에 다시 돈다. 인스턴스마다 분의 시작이 달라 1분에 여러 번 돌 수 있다(D-330 에서 바로잡음) — 훅은 두 번 돌아도 결과가 같아야 한다.
3. **잠금은 트랜잭션에 건다**(`pg_try_advisory_xact_lock`, 열쇠 727009). 세션 잠금은 훅이 패닉하면 풀리지 않은 채 커넥션이 풀로 돌아가, 다른 인스턴스가 훅을 부르지 못한다. 시험에서 세션 잠금으로 바꾸면 실제로 그렇게 된다(`minutely_runs_again_after_failure_and_panic`).
4. **작품 메뉴의 사이트 자리** — 빈 템플릿 `studio/site_nav.html` 을 작품 메뉴 세 곳(`studio/base.html`·`node.html`·`proposals.html`)이 "내 책 목록" 뒤에 넣는다. 자리는 승인된 3단계 시안의 "작업대" 위치다. 사이트가 채우기 전에는 아무것도 보이지 않는다.
5. **의존은 사이트 → 코어 한쪽이다.** 코어의 소스·마이그레이션·템플릿·번역에 사이트 전용 주소와 표 이름이 나오면 `tests/public_contract.rs` 가 실패한다. 열린 타입이 둘뿐인 것도 거기서 고정한다.

**열지 않은 것**: 프롬프트에 자료를 더하는 자리(필요한 항목이 없다. 가상 독자는 설정 자료를 쓰지 않는다), "저장됨" 훅(하루 기록은 버전 표에서 구한다), AI 호출(`ai::resolve_writer_metered` 가 이미 공개다 — 계약 테스트에 적었다).

**설계와 다르게 둔 것**
- 잠금 열쇠가 설계의 727008 이 아니라 727009 다. 008 은 일관성 점검이 쓴다(D-327).
- 메뉴 자리는 설계의 S3-0 절에 없다. 이것이 없으면 사이트가 메뉴 한 줄 때문에 집필 화면을 통째로 복사해 덮어써야 하고, 그때부터 코어의 화면 수정을 받지 못한다.
- `#[non_exhaustive]` 를 더했다.

**남은 위험**
- 훅이 끝나지 않으면(오류나 패닉이 아니라 멈춤) 다음 분도 시작하지 않는다. → D-330 에서 40초 제한을 두었다.
- 추출기는 책까지만 확인한다. 절 번호는 사이트가 다시 확인해야 하며, 빠뜨려도 컴파일은 된다.
- 파생 사이트가 코어 표를 직접 고치는 것은 막지 못한다. 소스 검사가 보는 것은 설정 자료 표(이 저장소의 `sites/` 전체)와 모델 호출(`sites/studio`)뿐이다. `ProjectFull` 도 sqlx 로 직접 읽으면 소유 확인 없이 얻는다.
- 1시간 주기 `maintenance::run_locked` 와 채팅 보존은 여전히 세션 잠금이라 3번의 약점이 있다. 이 항목에서는 고치지 않았다.
- `studio/base.html`·`node.html`·`proposals.html` 을 덮어쓴 테마에는 메뉴 자리가 없다.

**대안**: `handlers::studio` 를 통째로 공개 — 핸들러 백여 개가 계약이 되고 판정 함수를 따로 부를 수 있게 된다. 사이트가 스스로 주기 태스크를 띄우기 — 잠금과 패닉 격리를 사이트마다 다시 짜야 한다.

## D-330: 작업대 — 회차 상태·하루 목표·기록·일정표는 `sites/studio` 의 것이다 (2026-12-26)

**배경**: 연재 작가가 "오늘 어디까지 썼고 다음에 무엇을 할지"를 보는 화면이 없었다. D-329 가 연 자리에 `sites/studio` 의 화면으로 얹는다(`/desk/{id}`). 모델을 부르지 않는다.

**결정**

1. **회차 상태는 작가의 표시일 뿐이다.** 구상·초고·퇴고·완료 네 가지를 사이트 표 `studio_section_stage` 에 둔다. 어느 상태에서 어느 상태로든 바꿀 수 있고, 코어의 절 상태(`drafted`·`reviewed`·`stale`·`needs_review` 등)와는 서로 읽지도 쓰지도 않는다. "완료"로 두어도 공개되지 않고, `stale` 이 되어도 "완료"가 풀리지 않는다. 화면은 둘을 나란히 보인다(코어 쪽은 재검토·검토 필요·생성 중·퇴고 중일 때만 배지). 고른 적이 없는 회차는 글이 있으면 초고, 없으면 구상으로 **보이기만** 하고 저장하지 않는다.
2. **하루 기록 = 그날 확정한 글이 바꾼 글자 수.** 확정 버전(`st.rev.edited`)마다 바로 앞 본문과의 차이를 더한다. 공백을 포함한 유니코드 문자 수이고(`char_length`, 코어의 글자 수와 같다), 줄이면 음수다. 자동 저장 초안, 가져온 원고, 되돌리기, 거절된 글은 세지 않는다. 본문 비우기·목차 비우기처럼 버전을 만들지 않고 지운 글자는 빼지 않는다.
3. **AI 글은 따로 세고 목표에 넣지 않는다.** AI 제안을 넣어 확정한 것(`st.rev.ai_applied`)은 `ai_applied_chars` 다. 모델이 직접 쓰거나 퇴고한 회차는 어느 쪽에도 넣지 않는다. 화면 도움말에 그대로 적었다.
4. **하루는 `SITE_TIMEZONE`(기본 Asia/Seoul)의 자정에 바뀐다.** 사용자별 시간대는 없다. 서머타임 때문에 자정이 없는 날은 그날의 첫 시각부터 센다.
5. **기록은 더하지 않고 다시 계산한다.** 1분 훅이 지난번에 센 때(D-331 에서 고침 — 전에는 최근 3분)부터 버전이 생긴 책과 날을 버전 표에서 다시 세어 덮어쓴다. 두 인스턴스가 겹쳐 돌아도, 중간에 죽어도 값이 같다. 작업대를 열 때도 오늘을 다시 세므로 방금 확정한 글이 바로 보인다. 지난 날은 다시 세지 않는다 — 버전이 정리되거나 회차가 지워져도 그날의 기록은 남는다. 예외는 자정 직후 3분과 서버가 멈췄다 돌아온 때로, 그 사이에 확정한 글이 있는 날만 다시 센다.
6. **목표는 사람마다 하나, 채운 양은 책마다다**(`studio_goals`). 범위 1~1,000,000.
7. **모든 주소가 책 번호를 거친다.** 핸들러는 전부 `StudioProject` 를 받고, 회차 번호는 `project_id` 와 종류(`section`)로 다시 확인해 아니면 404 다. 쓰기는 POST 이고 `/api/` 밖이라 코어의 CSRF 검사를 받는다.
8. **표 셋은 `init_db` 가 만든다**(IF NOT EXISTS). 코어 마이그레이션은 없다. 되돌리기: `DROP TABLE studio_section_stage, studio_goals, studio_daily_log`. 코어 표를 가리키는 외래 키는 `ON DELETE CASCADE` 다.

**코어에서 고친 것**(예약 공개가 얹히기 전에)
- `SITE_MINUTELY_LIMIT` 40초 — 훅이 멈추면 버리고 오류를 남긴다. 시험하려고 한도를 받는 `run_site_minutely_within` 을 나눴다.
- `StudioProject` 에 `#[non_exhaustive]`. 계약 테스트가 `static/` 도 훑고 `/desk` 로 끝나는 주소도 잡는다.
- `minutely` 설명 정정 — 1분에 여러 번 불릴 수 있다.

**시안과 다르게 둔 것**
- 일정표는 예약 대신 그날의 기록을 보인다. 예약 버튼과 가상 독자 탭은 없다(다음 항목).
- 탭은 주소가 있는 링크다. 목표 패널은 `<dialog>` 라 초점 가두기와 Esc 를 브라우저가 한다. 자바스크립트가 없어도 저장된다.
- 목표 저장 주소는 설계의 `/desk/goal` 이 아니라 `/desk/{id}/goal` 이다 — 책 주인 확인을 건너뛰는 주소를 만들지 않는다.
- 설계는 시간대를 상수로 두었으나 사이트 설정을 쓴다.
- "이어 쓰기"는 가장 최근 초안이 있는 회차, 없으면 글이 없는 첫 회차, 그것도 없으면 마지막 회차다.

**남은 위험**
- 임시 저장만 하고 자정을 넘기면 확정한 날의 기록이 된다.
- 직접 고친 글을 확정하지 않은 채 AI 제안을 넣으면 그 글자도 AI 쪽으로 센다.
- 본문은 있는데 버전이 없는 회차(시드·옛 자료)는 첫 확정에서 전체 길이가 그날 쓴 것으로 잡힌다.
- 서버가 멈춘 사이의 기록은 돌아온 뒤 이어 센다(D-331).
- 오늘 쓴 회차를 지우면 오늘 숫자가 준다.
- 최근 버전을 찾는 조회는 `created_at` 인덱스가 없어 버전 표를 훑는다. 버전 10만 개(본문 3천2백 자)에서 10ms, 책 하나의 하루를 다시 세는 데 2ms 다. 버전이 수백만 개가 되면 코어에 인덱스를 더할 것.
- 시간 제한으로 버린 훅이 보낸 SQL 은 서버가 30초(잠금 기다림은 10초)에서 끊는다(D-331).

**대안**: 확정할 때마다 기록에 더하기 — 코어에 "저장됨" 훅이 필요하고, 두 번 불리면 값이 틀어진다. 초안까지 세기 — 자동 저장은 이력이 남지 않아 다시 계산할 수 없다. 코어 절 상태에 "완료"를 더하기 — 공개 판정과 이어가기가 함께 바뀐다.

## D-331: 공개 범위는 목차를 고쳐도 넓어지지 않는다, 예약 공개와 가상 독자 (2026-12-26)

**배경**: 공개 범위(`published_upto`)는 앞에서부터 센 절의 개수다. 공개한 절을 지우거나 비공개 절을 앞으로 옮기면 같은 수가 다른 절을 가리켜, 작가가 공개한 적 없는 절이 독자 화면과 공개 API 에 열렸다. 예약 공개는 이 개수를 바꾸는 일이라 먼저 고쳤다.

**코어의 결정**

1. **전에 비공개이던 절은 목차 편집으로 열리지 않는다.** 삭제·이동·삽입과 같은 트랜잭션에서 `book::boundary_after` 가 범위를 다시 센다. 새 순서를 앞에서부터 보다가 비공개이던 절을 만나면 멈추고, 그때까지 남아 있는 마지막 공개 절에서 끊는다. 줄어드는 쪽으로만 틀린다: 비공개 절을 공개 구간 가운데로 옮기면 그 뒤의 공개 절도 닫힌다.
2. **새로 끼운 절은 공개 절 사이에 있을 때만 센다.** 빼면 뒤의 공개 절이 닫히기 때문이다. 마지막 공개 절 뒤나 맨 끝에 더한 절은 세지 않는다.
3. **목차를 새로 만들거나 비우면 범위는 0 이다**(정해 둔 책만). 정하지 않은 책(`NULL`, 제한 없음)은 그대로 제한 없음이다.
4. **1분 훅은 자기 커넥션을 쓴다.** 시간 제한으로 훅을 버려도 SQL 은 서버에서 계속 돌아 커넥션이 풀로 돌아오지 않았다. 훅에는 커넥션 셋짜리 풀을 따로 주고, 문장 30초·잠금 기다림 10초에서 서버가 끊게 한다. 잠금을 얻고 돌려주는 데까지 모두 40초 안이다.
5. **발행 화면의 빈자리** `studio/site_publish.html` — D-329 의 메뉴 자리와 같은 방식이다. 코어에서는 비어 있다.

**예약 공개**(`sites/studio`, `src/release.rs`)

1. 예약은 회차에 건다. 때가 되면 **그때의 순서로** 그 회차까지 공개 범위를 넓힌다. 범위를 줄이는 일은 없다.
2. **정확히 한 번.** 예약 하나마다 트랜잭션 하나이고 `FOR UPDATE SKIP LOCKED` 로 집는다. 공개와 완료 기록이 함께 커밋되므로 중간에 죽으면 다음 분에 다시 한다. 한 번에 20건까지, 한 책의 오류가 다른 책을 막지 않는다.
3. **공개할 수 없으면 막힌다.** 그 회차나 앞 회차에 글이 없거나 독자에게 보일 수 없는 상태(재검토 등)면 `blocked` 로 끝내고 까닭을 남긴다. 나중에 정리해도 저절로 공개되지 않는다 — 작가가 다시 예약한다.
4. **앞뒤가 뒤집힌 예약은 양쪽 모두 받지 않는다.** 앞 회차가 더 늦게, 또는 뒤 회차가 같거나 이르게 예약되어 있으면 거절한다. 같은 책의 예약은 책 행을 잠가 한 줄로 세운다. 예약한 뒤 목차를 바꿔 뒤집혔으면 실행할 때 `order` 로 막는다.
5. **제한 없이 공개하는 책은 예약할 수 없다.** 완성하는 대로 보이기 때문이다. 발행 화면에서 회차 수를 먼저 정하게 안내한다.
6. 시각은 `SITE_TIMEZONE` 의 벽시계다. 서머타임으로 없는 시각은 받지 않는다. 정한 때보다 먼저 열리지 않고, 1분쯤 늦을 수 있다.
7. 예약이 있는데 발행 화면에서 직접 바꾸면 막지 않고 확인만 받는다. 확인하지 못했을 때도 그렇다고 말하고 묻는다.
8. 하루 기록과 예약은 함께 돌고 각자 25초 제한이다. 한쪽이 실패하거나 멈춰도 다른 쪽은 끝까지 하고, 오류는 둘 다 알린다.

**가상 독자**(`src/reader.rs`)

1. 보내는 것은 고른 회차의 제목과 본문, 앞 회차의 요약(없으면 앞뒤 150자, 모두 12,000자까지 가까운 회차부터)뿐이다. 기획·설정 자료·지난 평은 읽지 않는다. 생성 중이거나 검토가 필요한 앞 회차는 뺀다.
2. 모델은 비평 배정, 없으면 스튜디오 배정이다. 한도를 세는 `resolve_writer_metered` 로 부르고, 누르기 전에 코어의 확인 창(`studio-estimate.js`, `studio/estimate.html`)으로 예상을 보인다. 코어를 더 열지 않았다.
3. 평은 저장해 보이기만 한다. 퇴고 지시로 넘기는 단추도 없다(D-158). 화면에는 글자로만 나온다.
4. 화면을 떠나도 답은 끝까지 받아 저장한다. 읽은 판이 지금과 다르면 "이전 판 기준"을 붙인다.

**표**: `studio_releases`, `studio_reader_reviews`, `studio_daily_cursor`. 되돌리기는 `DROP TABLE studio_releases, studio_reader_reviews, studio_daily_cursor`. 코어 마이그레이션은 없다.

**설계와 다르게 둔 것**
- 마지막 공개 절 뒤에 끼운 절을 세지 않는다. 설계는 세는 쪽이었으나 작가가 공개하기로 한 적이 없는 글이다.
- 비공개인 책에 남아 있는 옛 범위를 쓰지 않는다. 예약한 회차까지만 연다.
- 목차 비우기도 범위를 0 으로 한다.
- 앞 회차에 때가 되지 않은 예약이 남아 있으면 실행할 때 막는다(목차 이동으로 뒤집힌 경우).

**시안과 다르게 둔 것**
- 이미 공개 범위 안인 회차는 고르는 목록에 없다. 비공개 책이 함께 공개된다는 안내, 이대로면 막힌다는 안내, 발행 화면의 확인 문구를 더했다.
- 함께 공개되는 회차는 "10, 11화"가 아니라 "10~11화"로 적는다. 완료한 예약은 시각 없이 "3화 공개함"이다.
- 일정표에 그날의 기록이 함께 나온다. 날짜를 누르면 그날로 예약 패널이 열린다.
- 평을 받은 때는 "오늘 11:32"가 아니라 날짜로 적는다.
- 하루 목표 패널도 휴대폰에서 아래에서 올라온다(시안이 그렇다).

**남은 위험**
- 앞 절을 고쳐 뒤가 재검토가 되면 예약이 막힌다. 알림은 일정표와 회차 목록에만 있고 메일이나 앱 알림은 없다.
- 절을 지우거나 옮긴 커밋과 뒤 절의 재검토 표시는 따로다. 그 짧은 사이에 예약이 실행되면 재검토가 될 회차가 열릴 수 있다. 공개 뒤 재검토가 되면 독자 화면에서 내려간다.
- 발행 화면의 확인은 스크립트가 묻는다. 스크립트가 꺼져 있으면 안내 문구만 보인다.
- 작가가 본문에 설정을 풀어 적었으면 그 글은 모델에 간다.
- `studio/publish.html` 을 덮어쓴 테마에는 확인 창이 없다.
- 예약은 본문만 가린다. 제목은 책을 공개한 때부터 차례와 공개 API 에 보인다(D-332 에서 화면에 적었다).

**대안**: 공개 범위를 개수 대신 절 번호로 저장하기 — 공개 판정·API·가져오기를 모두 바꿔야 한다. 예약을 화 번호에 걸기 — 목차를 바꾸면 다른 글이 열린다. 막힌 예약을 정리되는 대로 여는 것 — 작가가 모르는 때에 공개된다.

## D-332: 일일 AI 한도 "한도 없음", 공개 설정을 덮어쓰지 않는다 (2026-12-26)

**결정**(1·2 는 사용자 결정 2026-12-26)

1. **`AI_DAILY_LIMIT` 를 적지 않으면 한도가 없다.** `unlimited`(대소문자 무시)와 빈 값도 같다. 숫자는 그대로 하루 호출 수, `0` 은 그대로 AI 금지다. 한도가 없어도 `ai_usage_daily` 에 센다 — 나중에 숫자를 적으면 그날 쓴 수부터 견준다. 예상 비용 창은 그대로다.
   - 타입은 `config::AiDailyLimit { Unlimited, Calls(u32) }` 다. `u32::MAX` 같은 약속된 숫자를 쓰지 않는다.
   - **읽을 수 없는 값이면 기동하지 않는다**(`REDIS_URL` 과 같은 원칙). 한도 없음으로 읽으면 요금이, 금지로 읽으면 기능이 조용히 바뀐다. 기동을 지나지 않고 `Config::from_env` 만 부르는 도구에서는 금지로 읽는다.
2. **스튜디오 폼의 입력 칸은 테마 색을 쓴다.** 바탕 `--c-surface`, 글자 `--c-text`, 안내 글자 `--c-muted`, 잠긴 칸은 `--c-surface-2` 에 `--c-muted`. `templates/studio/base.html` 의 `.studio-form` 과 AI 제안 창의 `.sg-edit` 에만 건다. 네 화면에서 잰 가장 낮은 대비는 어두운 테마 글자 1.21 → 13.67, 안내 글자 1.21 → 6.69, 잠긴 칸 1.14 → 5.83, 밝은 테마 안내 글자 4.61 → 5.19, 잠긴 칸 4.76 이다(기준 4.5).
3. **발행 화면은 그릴 때의 공개 설정을 함께 보낸다.** 저장할 때 지금 값과 다르면 쓰지 않고, 지금 값과 저장하려던 값을 나란히 보이며 다시 묻는다. 견주기와 쓰기는 SQL 한 문장이다. 이미 저장하려던 값과 같으면 그대로 된다(두 번 누른 저장).
4. **목차를 고쳐 공개 범위가 줄면 목차 화면이 말한다.** 지우기와 옮기기만 해당한다. 끼워 넣기는 줄이지 않는다. 숫자는 주소(`upto_from`·`upto_to`)로 넘긴다.
5. **완료 보존 초기화로 책이 비공개가 되면 대기 예약을 취소한다.** 코어는 사이트의 표를 모르므로 `sites/studio` 의 1분 훅과 예약 실행이 판정한다. 예약에 "그 책이 공개 중이었는가"(`studio_releases.book_public`)를 적어 두고, 공개이던 책이 `outlined`·`writing` 이 되었으면 취소한다. 발행 화면에서 비공개로 바꾼 책은 `drafted` 라 예약이 남는다 — 그 화면이 그렇게 말한다.
6. **예약 패널에 제목은 이미 보인다고 적는다.** 제목을 가리는 것은 하지 않았다(사용자 결정 대기).

**대안**: 코어 표에 트리거를 달아 바로 취소하기 — 사이트가 코어의 표를 바꾸지 않는다는 원칙(D-330)과 부딪친다. 초기화를 알리는 훅을 `SiteHooks` 에 더하기 — 쓰는 곳이 하나뿐이다. 바뀌었을 때 확인 창으로 그대로 덮어쓰게 하기 — 무엇을 덮는지 보지 않고 누르게 된다.

**남은 위험**
- 기본값이 한도 없음이라, 가입이 열린 사이트가 숫자를 적지 않으면 회원의 호출이 막히지 않는다.
- 5의 판정은 1분마다 본다. 발행 화면에서 비공개로 바꾸고 다음 훅 전에 "이어가기"를 누르면 살아 있어야 할 예약이 취소된다(공개하지 않는 쪽으로 틀린다). 초기화하고 다음 훅 전에 발행 화면에서 다시 공개하면 예약이 남는다.
- 위키로 발행하면 공개 범위는 그대로 두고 책을 공개로 바꾼다. 그때는 3의 견주기를 거치지 않는다(S3-B 검수 4번의 나머지).
- 독자 화면과 공개 API 는 공개 범위와 절 순서를 따로 읽는다. 그 사이에 목차가 바뀌면 한 번의 응답이 어긋날 수 있다(검수 5번).
- 1분 훅의 풀을 닫을 때 돌아오지 않은 커넥션을 기다린다(`maintenance.rs`, 검수 7번).
- `studio/publish.html` 을 덮어쓴 테마가 숨은 칸을 넣지 않으면 예전처럼 덮어쓴다(경고 로그만 남는다).

## D-333: 의존성 권고와 새 clippy 로 막힌 CI (2026-12-26)

**결정**

1. **권고(RUSTSEC)는 판을 올려 푼다.** `zip` 2 → 9, `quick-xml`(테스트 전용) 0.37 → 0.41 은 `Cargo.toml` 을, 나머지(ammonia·rustls·rustls-webpki·webpki-roots·tokio·lettre·url·cookie·serde_json)는 `Cargo.lock` 만 올렸다.
   - `zip` 9 의 `name()` 은 `Result` 를 돌려주지만, UTF-8 이 아닌 이름은 예전처럼 CP437 로 읽으므로 패키지 설치 동작은 그대로다.
2. **`chrono`·`chrono-tz` 의 "관리 중단" 권고 둘만 `deny.toml` 에서 넘긴다.** 취약점이 아니고 고친 판이 없으며, sea-orm 1·sqlx 0.8·tera 1 이 함께 의존해 직접 의존만 걷어서는 사라지지 않는다. 번호로만 넘기므로 취약점 권고가 새로 나오면 그대로 막힌다. 재검토 기한 2027-03-31.
3. **`handlers/api` 는 `clippy::result_large_err` 를 모듈 단위로 끈다.** Err 에 완성된 응답을 담는 것이 이 계층의 관례이고, 동기 함수에는 전부터 같은 이유로 하나씩 꺼 두었다. clippy 1.101 이 async 함수 78개까지 보기 시작했다.

**대안**: Err 를 `Box<Response>` 로 바꾸기 — 모든 호출부가 바뀌는데 얻는 것이 없다. `clippy.toml` 의 크기 기준 올리기 — 다른 모듈까지 느슨해진다. chrono 를 jiff·time 으로 바꾸기 — ORM·템플릿 엔진의 큰 판 올리기와 함께 할 일이다.

**남은 위험**
- CI 는 `stable` 을 고정하지 않는다. 새 Rust 나 새 권고가 나오면 코드가 그대로여도 다시 빨개질 수 있다.
- 기본값이 아닌 feature `objectstore` 는 `object_store` 0.11 을 거쳐 `quick-xml` 0.37 을 쓴다. CI 의 deny 는 기본 feature 만 보므로 드러나지 않는다.

## D-334: Anthropic 응답은 글 조각만 모아 읽는다 (2026-12-26)

**결정**

1. **`AnthropicWriter` 는 `content` 에서 `type == "text"` 인 조각을 모두 이어 읽는다.** 생각을 하는 모델(Opus 5.6 등)은 첫 조각이 `thinking` 이라, 첫 조각만 읽던 코드는 어려운 요청(캐논에서 인물 추출)에서만 실패했다. 글이 하나도 없으면 `stop_reason` 을 오류에 적는다.
2. **`extract_json` 은 앞뒤에 설명 글이 붙어도 첫 여는 괄호부터 짝의 마지막 닫는 괄호까지만 본다.**
3. **설정 제안의 실패는 로그에 남긴다.** 호출 실패는 까닭을, 해석 실패는 답의 글자 수만 남긴다(원고·설정이 섞일 수 있어 본문은 남기지 않는다).

**남은 위험**
- 운영에서 처음 드러난 문제이고 실제 모델로 다시 불러 확인한 것은 아니다. 로그가 없던 때라 원인은 코드와 응답 시간으로 추정했다.
- 예약 패널 시험이 20시(한국 시간) 뒤에는 실패하던 것도 함께 고쳤다(시험만).

## D-335: 스튜디오의 틀을 하나로 (2026-12-26)

**결정**(1~6 은 사용자 결정 2026-12-26, 시안 기준)

1. **목차의 옆 패널을 없앤다.** 같은 글을 고치는 곳이 둘(패널·집필 화면)이면 저장·충돌·되살리기를 두 벌로 지켜야 했다. 패널의 길·템플릿·스크립트를 지우고 "집필 화면 열기"만 둔다. 글이 없는 절에도 나온다.
2. **AI 가 쓰는 단추는 "AI로 쓰기"다.** "집필"이 화면 이름과 AI 의 일 양쪽에 쓰이던 것을 가른다.
3. **왼쪽 메뉴 띠 하나를 모든 스튜디오 화면이 쓴다.** 목차·집필·찾기 화면은 그 옆에 회차 목록이 있다. 집필 화면은 같은 창에서 연다.
4. **"설정 제안"은 "원고에서 설정 찾기"이고 작품 바이블의 탭이다.** 주소는 그대로다. 표·길·코드의 이름(proposal·extract)도 그대로 둔다 — 바꾸면 공개된 길이 깨진다.
5. **칸은 접으면 완전히 숨는다.** "메뉴"·"회차"·"도구"·"원고만"(⌘/Ctrl+\). 글줄 폭은 그대로다. 집필 화면과 다른 화면이 따로 기억한다(기기마다 `localStorage`).
6. **좁은 화면(1240px 이하)에서 도구 칸을 열면 회차 목록이 저절로 접힌다.** 이 접힘은 저장하지 않는다. 휴대폰은 서랍 그대로다.
7. **접힌 칸은 `display: none` 이다.** 초점과 화면 낭독기에서 함께 빠진다. 초점이 있던 칸을 접으면 다시 펴는 단추로 옮긴다.
8. **목차·바이블 같은 화면은 문서가 스크롤하고, 집필·찾기 화면은 칸이 스크롤한다.** 앞의 화면은 폼 저장 뒤 스크롤 자리와 `#` 링크를 브라우저에 맡긴다.

**대안**: 메뉴를 아이콘 띠로 접기 — 원고 폭이 덜 넓어지고 이름 없는 아이콘을 외워야 한다. 패널을 남기고 저장 코드를 합치기 — 화면이 둘인 문제는 그대로다. 옛 `/panel` 을 집필 화면으로 돌려보내기 — 조각을 받던 길이라 사람이 여는 주소가 아니다.

**남은 위험**
- `studio/base.html`·`node.html`·`outline.html` 을 덮어쓴 테마는 새 틀을 받지 못한다. 덮어쓴 `outline.html` 의 "본문 보기"는 패널 대신 집필 화면으로 간다(링크였으므로).
- 접은 상태는 스크립트가 붙인다. 스크립트가 꺼져 있으면 접기 단추가 없고 칸이 모두 보인다.
- 브라우저가 ⌘/Ctrl+\ 를 먼저 쓰면 단축키가 듣지 않는다. 단추는 늘 있다.

**고침**(2026-12-27): 집필 화면은 스크립트가 시작할 때 화면에 있던 글을 서버의 글로 여겨, 그 전에 친 글을 저장하지 않고 "저장됨"으로 보였다(D-322 부터, CI E2E 가 잡음). 서버의 글은 `ta.defaultValue` 로 읽고, 다르면 바로 저장을 잡는다. 이 구분은 원고 폼의 `autocomplete="off"` 에 기댄다.
