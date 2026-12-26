# Ondol 아키텍처

> 그누보드 스타일 CMS. 의사결정 배경은 [DECISIONS.md](DECISIONS.md) 참고.
> 구조가 바뀌면 이 문서를 갱신한다.
>
> **이 저장소는 여러 서비스의 뼈대(베이스 스켈레톤)로 쓰인다 (D-026)** — 파생 서비스가 복제해 시작하는
> 기반이므로, 서비스 특화 하드코딩을 피하고 설정·확장 지점으로 일반화한다.
> 파생 사이트 제작·머지·배포 절차는 [DERIVED-SITES.md](DERIVED-SITES.md) 참고 (D-030/D-031).
>
> **설계 원칙은 [DESIGN-PRINCIPLES.md](DESIGN-PRINCIPLES.md)에 Spring 의미체계로 정리돼 있다 (D-034/D-090)** —
> IoC/DI(AppState 주입, env는 컴포지션 루트에서만), POJO(도메인 층 프레임워크 무의존), PSA(서비스 추상화),
> AOP(미들웨어 + 가드 추출기), SOLID 5원칙 매핑, CoC, OCP/확장(SiteHooks). 새 코드는 이 원칙을 따른다.

## 스택 한눈에

| 영역 | 선택 | 비고 |
|------|------|------|
| 언어/런타임 | Rust + Tokio | edition 2021 |
| 웹 프레임워크 | Axum 0.8 (multipart) | 경로 문법 `{id}`, 본문 크기는 MAX_UPLOAD_MB |
| 설정 | .env (dotenvy) + src/config.rs | D-015, 키 목록은 .env.example |
| DB | PostgreSQL 16 | 개발은 docker-compose |
| 데이터 접근 | SeaORM(단순) + sqlx(복잡) | 풀 공유 (D-003) |
| 스키마 관리 | 마이그레이션 러너 + `migrations/*.sql` | 기동 시 미적용분만 적용·`schema_migrations` 기록 (D-073) |
| 템플릿 | Tera (SSR) | `templates/**/*.html`, 한국어 UI |
| 에디터 | Toast UI Editor (로컬 vendor·3.2.2 고정) | HTML 저장 + ammonia 정화 (D-008), static/vendor (D-076) |
| 프런트 상호작용 | htmx 아일랜드(로컬 vendor) | SSR 유지, 목록 검색·페이지 부분 갱신 (D-076) |
| 세션 | tower-sessions + PostgresStore | 재시작에도 유지, 자동 로그인 30일 (D-017) |
| CSRF | src/security/csrf.rs 미들웨어 (D-085 분해) | 전체 POST 검사 (D-016) |
| 보안 헤더 | src/security/headers.rs `security_headers` (최외곽) | 모든 응답에 nosniff·X-Frame-Options·Referrer-Policy, HTTPS 시 HSTS, `SECURITY_CSP` 설정 시 CSP (D-122) |
| WAF | src/security/waf.rs `waf_guard` (보안헤더 안쪽, 규칙은 D-085 캐시) | 봇/스캐너 차단 — 허니팟·UA·레이트리밋, `site_settings` 규칙, `waf_events` 로그 (D-040) |
| 업로드 서빙 | `/uploads` ServeDir + `uploads_disposition` 레이어 | 미디어만 `inline`, 나머지는 **`attachment`** 강제. 업로드 시 실행 가능 확장자 거부(`media::is_dangerous_upload_ext`)와 **두 겹** Stored XSS 방어 (D-142) |
| 패키지 서빙 | `/themes`·`/skins` ServeDir + `assets_only` 레이어 | `<id>/assets/**` 만 공개 — 매니페스트·템플릿·빌드 소스 비노출 (D-144) |
| i18n | 코어 카탈로그(`include_dir!`) + **사이트 오버레이** | `SITE_I18N_DIR/<lang>.json` 이 키 단위로 덮어씀. 조회: 오버레이(요청 언어) → 코어(요청) → 오버레이(기본) → 코어(기본) → 키 원문 (D-093/D-146) |
| 시간대 | `SITE_TIMEZONE`(IANA, 기본 Asia/Seoul) + chrono-tz | 표시(`date(timezone=tz)`)와 **업무일 계산**(`today_in`, 예약)이 같은 값을 쓴다. 해석 실패 시 서울로 폴백 (D-006/D-146) |
| 감사 로그 | src/audit.rs + `admin_audit_log` | 권한·금전 조작 5종의 행위자 추적. best-effort 기록(본 작업을 막지 않되 실패는 로그) — `/admin/audit`(cap: Roles) (D-138) |
| SEO | base.html 중앙 렌더 + seo.rs + 핸들러 og_*/jsonld | OG/Twitter/canonical 전 페이지 자동 + Article/Product/WebSite/Breadcrumb JSON-LD + robots/sitemap + 사적페이지 noindex + 검색엔진 인증 (D-041/D-042) |
| GEO | domain/geo.rs(카탈로그·정책·분류 순수) + `/admin/geo` + feed.rs | AI 크롤러 차단 정책 → robots.txt + `/llms.txt` + WAF 강제 연동 + sameAs/FAQPage/TL;DR/`/post/{id}.md` + 접속자 AI 세그먼트·GEO 점검기 (D-110) |
| 메일 | `Mailer` 트레이트(PSA) — SmtpMailer/LogMailer | AppState 주입, D-013/D-034 |
| 비밀번호 | bcrypt | DEFAULT_COST |

## 요청 흐름

```
브라우저 → Axum Router (build_app) — 미들웨어 바깥→안:
  → security_headers 보안 응답 헤더 부착 (최외곽, 모든 응답: nosniff·X-Frame-Options·Referrer-Policy·HSTS·CSP, D-122)
  → waf_guard      봇/스캐너 차단 (허니팟·UA·레이트리밋, D-040)
  → ip_guard       IP/CIDR 차단·관리자 IP 제한 (D-021/D-025)
  → DefaultBodyLimit
  → SessionManagerLayer (tower-sessions, D-017)
  → visitor_track  접속 통계 (D-029)
  → csrf_protect   POST 토큰 검사 (D-016)
  → setup_guard    설치 마법사 대기 중이면 전 요청을 /setup으로 유도 (최초 기동 랜덤 비밀번호일 때만, 인메모리 플래그, D-124)
  → error_page     4xx/5xx 응답을 친절한 HTML 페이지로 변환(웹 한정, D-060)
  → handler (src/handlers/*)
      ├ 정적 서빙에는 전용 레이어가 붙는다:
      │   /uploads       → uploads_disposition (미디어 inline / 그 외 attachment, D-142)
      │   /themes,/skins → assets_only        (<id>/assets/** 만 통과, D-144)
      └ 매칭 라우트 없음 → fallback not_found (웹=HTML 404 / API=JSON 404, D-060)
      ├─ auth::current_user(db, session)      세션의 user_id → CurrentUser
      ├─ handlers::page_context(state, user)  공통 컨텍스트: user/메뉴/테마/알림배지
      ├─ SeaORM (state.db)    단순 CRUD
      ├─ sqlx   (state.pool)  조인/집계/검색/페이지네이션
      └─ Tera 렌더 (handlers::render) → Html 응답 또는 Redirect(303)
```

## 디렉터리 (D-031: 워크스페이스 — 코어 라이브러리 + 사이트 크레이트)

```
Cargo.toml         워크스페이스 (default-member = sites/main → 루트 cargo run 그대로)
sites/main/        레퍼런스 사이트 (bin "ondol") — **기능을 전부 켠 종합 데모**(D-238).
                   src/demo/(콘텐츠 로더) + content/**.toml(글 73·상품 12·위키 14·책 3·사진 21)
                   + src/about.rs(/about 파생 소개). 파생을 시작하면 init_db() 의
                   `demo::seed_all` 한 줄과 함께 지운다 — docs/DERIVED-SITES.md §1
sites/<id>/        파생 포트폴리오 스타터 ×10 (D-111: community/forum/blog/magazine/wiki/
                   shop/jobs/realestate/reserve/studio) — 각각 SiteHooks로 시드+테마 활성만.
                   시드 골격은 코어 `demo` 툴킷(D-286)이라 사이트 파일에는 **데이터**와
                   사이트 전용 도메인(채용 지원·매물 좌표 등)만 남는다.
                   members에만 등록(default 아님) → `cargo run -p <id>`. scripts/catalog.sh 참고
themes/<id>/       유형별 트랙 A 테마 패키지 (D-066 포맷: theme.toml+assets/, 화면별
                   templates/ 오버라이드 + assets/photos/ 실사진). themes/main 은 메인의
                   편집형 홈·헤더·푸터·about (D-237). 파생 10테마는 Tailwind
                   정적 빌드(D-116): src/input.css → themes/build.mjs → assets/style.css
                   커밋(런타임 node 불요). 수정 시 `cd themes && npm i && npm run build`
fronts/            유형별 트랙 B 헤드리스 프런트 (Next.js, pnpm workspace) ×10 +
                   공유 lib/(@ondol/front-lib: 토큰·API 클라이언트). /api/v1/* 를
                   client_credentials(사이트가 시드하는 고정 데모 클라이언트)로 소비 (D-111/D-112)
crates/ondol-core/  뼈대 라이브러리 (아래 src/ = crates/ondol-core/src/)
src/
  lib.rs           pub run<S: SiteHooks>() 진입점, build_app()(라우터+계층 조립만 —
                   워커 spawn 없음·백그라운드 워커는 전부 run() 소유, D-034/D-100.
                   run()과 통합 테스트가 공유), core_router()(각 핸들러 모듈의
                   routes()를 merge만 — 라우트 정의는 핸들러와 같은 파일, D-080),
                   AppState(db/pool/tera/config/**mailer**/**files**/**공유 http 클라이언트** 주입
                   — IoC/DI, D-034/D-090. AI 일일 예산은 ai_usage_daily DB 카운터(D-149)이고
                   인메모리 `ai_quota` 필드는 유예 만료로 제거했다(D-286). http는 리다이렉트 추종 금지 +
                   **기본 타임아웃 15초/연결 5초**(요청별 .timeout()이 우선, D-138) —
                   아웃바운드 호출은 새 Client 생성 금지·state.http 재사용),
                   SiteHooks(name/routes/init_db/hourly/minutely), 템플릿 오버레이 +
                   **i18n 오버레이 적재**(SITE_I18N_DIR, D-146),
                   주요 의존성 재노출(axum/sea_orm/chrono_tz/...)
  config.rs        .env/환경변수 → Config (D-015)
  db.rs            마이그레이션 러너(migrate) + pgvector best-effort + 시드 (D-073)
migrations/        NNNN_*.sql — 버전드 스키마(include_dir 임베드). 0000_baseline=기준선 (D-073)
i18n/              <lang>.json — i18n 카탈로그(include_dir 임베드, ko/en/ja). 템플릿 {{ t(key,lang) }} (D-075)
  i18n.rs          translate(lang,key) 폴백 체인(lang→ko→키) + Tera t() + 카탈로그 키 동등성 테스트 (D-075/D-093)
                   언어 전환은 세션 기반 GET /lang/{code}(헤더 전환기) — 규약·커버리지는 docs/I18N.md (D-093)
  auth.rs          CurrentUser, current_user() + 권한 판정 순수 함수(level_of/has_cap/is_board_admin, D-143 테스트)
  error.rs         AppError(status+안전메시지+source) 예외 변환 — 기본 500, 생성자로 4xx 명시 (D-034)
  domain/          순수 도메인 (DDD, D-035~D-040) — shop/order/post/comment/member/point/promotion/profile/blog/wiki/waf/geo
                   **chat/ 은 디렉터리다** (D-230) — 애그리거트별 7모듈(friend/moderation/message/
                   settings/invite/retention/push) + mod.rs(대화 코어 + 전부 재수출).
                   응용·어댑터·핸들러가 이미 같은 경계로 갈려 있어 도메인만 맞춘 것
                   (값 객체·애그리거트·불변식, DB/HTTP 무의존). wiki.rs: 제목 정규화·[[링크]] 파싱/렌더(D-038). waf.rs: 봇 판정 규칙(D-040).
                   geo.rs: AI 봇 카탈로그·차단 정책·robots/llms 렌더(D-110)
  application/     유스케이스 — 리포지토리 **포트(트레이트) + 서비스**. sqlx·AppState 무의존 (D-159 전수 적용)
                   place_order(ShopRepository) / reserve_booking(BookingRepository) /
                   promote_member(PromotionRepository) / merge_member(MergeRepository) /
                   social_publish(SocialRepository — 문구 확정·승인 게이트, D-263) 등 14벌
  infrastructure/  어댑터 — 포트별 Sqlx*Repository. 트랜잭션·advisory lock·행 매핑이 여기 산다.
                   조립은 `AppState::bookings()/promotions()/merges()` 등 컴포지션 루트 한 곳
  points.rs        포인트 적립/차감 단일 경로 (D-012) — give(잔액+원장을 한 트랜잭션) /
                   spend(잔액 충분할 때만 차감, 검사·차감을 한 UPDATE 로 — TOCTOU 차단). D-152
                   회수액은 지급 시점 스냅샷 기준(posts/comments.points_earned)
  moderation.rs    조정 이벤트 아카이브 + AI 스팸 판정 (D-136). 삭제/신고 시 본문 스냅샷(라벨 보존),
                   classify_and_record: 로컬 학습모델(Phase 3) 우선 → LLM 폴백(Phase 2), 기록만/차단 없음
  domain/classify.rs  콘텐츠 분류 추상화 (D-136) — TextClassifier/RiskScorer 트레이트 + Disabled/RuleBased/
                   LinearModel(로지스틱 회귀 추론). FNV-1a 특징이 scripts/ml(Python 학습)과 바이트 단위 동일
  pwhash.rs        비밀번호 bcrypt 해시/검증을 spawn_blocking으로 격리 (D-062)
  media.rs         업로드 이미지 서버측 정규화 백스톱 (D-099) — shrink_to_jpeg(긴 변 2048·JPEG q82,
                   EXIF 방향 보정). write.rs·upload.rs 두 저장 지점이 spawn_blocking으로 호출.
                   클라 1차 축소는 static/upload-optim.js(Canvas, 전송량↓)
  security/        보안 (D-085 분해) — csrf(D-016)·captcha(D-021→D-091 프로바이더 3종:
                   산술/이미지 SVG(/captcha/image)/Turnstile, 선택은 관리자·키는 .env)·ip(XFF 복원+차단)·
                   throttle(레이트리밋 D-040+로그인 잠금 D-059)·rules(**규칙 캐시 D-085** —
                   waf/ip 규칙을 요청마다 DB 조회하지 않음, 관리자 저장 시 무효화+TTL 60s)·waf(D-040)
  seo.rs           SEO 유틸 (D-041) — JSON-LD XSS 안전 직렬화(ld_json) + 절대 URL(abs_url)
  permissions.rs   권한 등급 라벨 (D-046) — TIERS(5단계) + level_label 필터(숫자 1~10 위 이름)
  domain/access.rs 통합 그룹 권한 (D-048) — Capability enum + Access 값객체(has/has_key/is_staff/rank_at_least)
  domain/board_audience.rs 게시판 공개 대상 (D-246) — site/staff 판정(등급 축과 직교)
  domain/board_admin.rs 게시판 운영 판정 (D-287) — 운영 가능 게시판(관리자 ∧ audience)·일괄 처리 대상 선별.
                   유스케이스는 `application/post_bulk.rs`, 어댑터는 `infrastructure/post_bulk_repository.rs`
  domain/social.rs SNS 마케팅 발행 판정 (D-253) — 채널별 렌더(링크는 절대 안 자름)·UTM 부착·
                   실패 분류(Transient/Auth/Invalid)·백오프·발행 전 점검. DB/HTTP 무의존
  socialpub/       SNS 발행 어댑터 + 워커 (D-253) — SocialChannel 트레이트 + telegram/discord/
                   slack/instagram/threads, worker.rs(예약 승격 → claim → 전송 → 분류별 재시도).
                   어댑터가 정하는 것은 **호스트·페이로드·자격증명 자리**뿐이다(D-286): 전송·오류
                   분류·토큰 가리기는 `graph.rs`(Meta 2단계 발행 + error.code 분류)와
                   `webhook.rs`(SSRF 재검증 + JSON POST), `mod.rs::redact` 가 한 번씩만 든다
                   ※ AI 초안은 별도 모듈 없이 ai.rs 재사용 — 용도 키 "social" 배정(/admin/ai)
                   ※ 이름이 social 이 아닌 것은 handlers/social/ 이 소셜 로그인(D-087)이기 때문
                   ※ 채널별 문구 확정은 `application/social_publish::render_for` **한 곳**이다 —
                     미리보기·즉시 발행·승인 발행이 같은 함수를 쓴다(갈라져서 승인만 UTM
                     source 를 빠뜨린 적이 있다, D-263)
  storage.rs       FileStore 트레이트(PSA, D-082) + LocalFileStore — 업로드 파일 save/read/delete/copy,
                   AppState.files 주입 (상대 경로 = DB stored_name, 추후 S3 교체 지점)
  mail.rs          Mailer 트레이트(PSA, D-034) + SmtpMailer/LogMailer + 대량 발송 큐 워커 (D-027)
                   + render_template(시나리오×언어 mail_templates → {{변수}} 치환, D-068/D-151 —
                   폴백: 요청 언어 행 → 공통 행(lang='') → i18n 카탈로그 기본값)
  ai.rs            AiWriter 트레이트(PSA) — OpenAiCompat(로컬 LLM 포함)/Anthropic/Disabled.
                   모델 설정은 DB(ai_presets/ai_assignments) — resolve_preset(purpose)로 로드, writer_from_preset로 생성 (D-071)
                   MeteredWriter 데코레이터 = 사용자 일일 예산(ai_usage_daily DB 카운터) — generate 호출마다 차감, 소진 시 QuotaExceeded (D-149)
                   handlers/ai/: assist(/ai/assist task별 생성)·compose(묶음 작성기)·models(/admin/ai 프리셋·배정) (D-085 분해). 위젯은 static/ai-assist.js
  crypto.rs        민감정보(AI API 키) AES-256-GCM 암호화 — .env APP_SECRET 파생 (D-071)
                   (.ai-bar data 속성 → textarea/Toast 에디터). ai_enabled는 page_context 공통 주입
  entities/        SeaORM 엔티티 25개 (users/boards/posts/comments/menus/
                   notifications/point_history/attachments/site_settings/
                   scraps/reports/messages/polls/popups/banners 등 — 단순 CRUD 경로용)
  handlers/        ※ 각 모듈이 자기 라우트를 pub fn routes()로 노출, core_router가 merge (D-080)
    mod.rs         page_context() / render() 공통 헬퍼
    render.rs      패키지 캐시 — 스킨 매니페스트(D-144) + **테마 자산 존재 여부**(D-263).
                   `page_context` 는 코어에서 110곳이 부르는 가장 뜨거운 경로라 요청마다
                   테마 디렉터리를 stat 하지 않는다. 무효화는 `invalidate_package_caches()`
                   **한 함수**가 둘을 함께 비운다(`reload_tera_local` 이 부른다) — 지점이
                   갈라지면 새 캐시를 더할 때 한쪽만 부르고, 그 실패는 "재기동하면 낫는다"로
                   나타나 원인을 찾기 어렵다
    guard.rs       인증/인가 추출기 — RequireCap<caps::X>/Staff(관리, 실패=홈)·Member(로그인 필수,
                   실패=/login)·AdminEntry(/admin)·BoardDesk(/admin/posts, 담당자 포함 D-287).
                   시그니처에서 강제 (D-080/D-084, AOP)
                   ※ 스튜디오는 같은 방식의 전용 추출기 `StudioProject`(handlers/studio/mod.rs, D-231)
    home.rs        / (그룹별 게시판 목록 + 최근 글)
    user.rs        가입(+포인트)/로그인/로그아웃, /profile 수정·탈퇴, **/user/{id} 공개 회원 프로필**(작성자별 공개 글, D-133), /profile/email/* 이메일 변경 확인 대기(D-306)
    social.rs      소셜 **로그인** (D-087) — 카카오/네이버/구글 OAuth2, /auth/{p}(+callback),
                   키 미설정 제공자는 미노출. 계정 연결은 user_identities
    post/          게시물 (D-084 분해) — list(목록/태그/임시저장/스크랩)·view(보기+댓글 트리)·
                   write(멀티파트 쓰기·수정·삭제)·attach(첨부 다운로드·삭제)·
                   actions(추천·스크랩·신고)·translate(언어별 번역 화면 + AI 초안, D-290). 공용(HTML 정화 등)은 mod.rs
    comment.rs     댓글/대댓글 작성(+알림·포인트), 삭제
    notification.rs 알림 목록 / 읽음+이동 / 모두 읽음
    message.rs     쪽지 (받은/보낸/보내기/읽음/삭제)
    page.rs        자유 페이지 보기 (/page/{slug})
    search.rs      통합검색 + 인기검색어 + 강조 (/search) — ILIKE는 pg_trgm GIN 인덱스로 가속 (D-083)
    setup.rs       설치 마법사 (D-124) — /setup 최초 기동 초기 설정(사이트명·admin 새 비밀번호,
                   콘솔 출력 초기 비밀번호로 인증) + setup_guard 미들웨어. 완료 시 admin 자동 로그인
    feed.rs        RSS(/rss/{slug}) / 사이트맵(/sitemap.xml) / robots.txt (D-041) / llms.txt (D-110)
    faq.rs         FAQ 공개 페이지 (/faq)
    inquiry.rs     1:1 문의 (/inquiry)
    poll.rs        설문 투표 (/poll/{id}/vote)
    shop.rs        상점 (D-032): 상품 목록/상세, 장바구니(비회원 가능 — 로그인·가입 시
                   CTE 한 문장으로 병합 D-153), 무통장 주문. 금액은 도메인 값 객체
                   `Money`(times/checked_add = Result, 오버플로 차단) + `Quantity::MAX=999`
    reserve.rs     예약·예매 (D-104): 회차 목록/대기실/좌석맵/수량 신청/내 예매 + 관리자 회차 관리
  realtime.rs      채팅 실시간 팬아웃 PSA (D-169) — PgListenNotifyBus(기본, LISTEN/NOTIFY,
                   새 의존 0)/RedisPubSubBus(REDIS_URL + feature redis). 봉투의 origin 으로
                   자기 메아리를 버리고, WS 루프는 트레이트만 의존한다. 전달 미보장(재조회로 흡수)
  reserve.rs       ReservationStore PSA (D-104) — InMemory(기본)/Redis(REDIS_URL) 경합 중재:
                   대기열 ZSet(ZADD NX/ZRANK/ZCARD/ZPOPMIN)·좌석 SET NX EX·Lua(EVALSHA) 4종.
                   admission_tick(1초 워커) 포함. 원장은 PG bookings(부분 UNIQUE가 이중예매 최종 방어)
  maintenance.rs   백그라운드 유지보수 (휴면/탈퇴유예/토큰 정리, D-023) +
                   로그성 테이블 보존정리(D-157 — 기간은 site_settings `retain_*_days`, 0=보존)
  file_jobs.rs     파일 삭제 잡큐 (D-065) — 게시판/회원 삭제가 남긴 첨부·에디터 이미지를
                   30초 주기로 물리 삭제(에디터 이미지는 미참조 시에만). 실패는 잡을 남겨
                   재시도하되 5회 후 데드레터(status='failed') — 영구 실패가 배치 창을
                   점유해 뒤의 정상 잡을 굶기지 않게 (D-150)
  chat_retention.rs 채팅 메시지 보존 워커 (§11-6, D-205, feature chat) — site_settings
                   `chat_retention_days`(기본 0=무제한)/`chat_retention_mode`(hard|anonymize)를
                   1시간 주기로 적용, 한 틱 최대 500건. hard는 첨부를 file_delete_jobs에
                   먼저 적재 후 행 삭제, anonymize는 본문만 비움. 대화별 상한 축은 아직 없음
                   (domain::chat::effective_retention_days가 두 축 합성을 이미 지원)
  chat_push.rs     채팅 푸시 발송 워커 (§5-E, D-137/D-208, feature chat) — 웹훅 전송 큐와
                   같은 골격(`chat_push_deliveries`, 20초 주기, advisory lock 없음). 메시지
                   저장 시 큐에 적재만 하고, 수신자 계산(안읽음·뮤트, domain::chat::should_push)
                   은 발송 시점에 한다. 수신자 언어를 몰라 DEFAULT_LANG으로 보냄.
                   DeviceNotRegistered 티켓만 토큰 삭제. Expo 왕복은 자동 테스트로 안 닫힘
  audit.rs         관리자 감사 로그 (D-138) — AuditAction 열거 + best-effort record().
                   권한(is_admin/역할권한)·금전(포인트)·파괴(삭제/병합) 조작만 기록
  demo.rs          파생 포트폴리오 데모 시드 **툴킷** (D-142 → D-286) — 사이트 크레이트는 데이터만 들고
                   골격은 여기서 가져간다: ensure_group/ensure_board(BoardSpec)·board_is_empty·
                   admin_id·seed_member·insert_posts(PostSeed)·insert_comments·backfill_covers·
                   set_setting_once/activate_theme_once·seed_headless_api_client(시크릿은
                   HEADLESS_DEMO_SECRET) + `/profile.json` 회원 프로필 핸들러(D-132, 사이트가 마운트).
                   사이트 10벌이 복붙해 들던 골격이라 `tests/demo_seed.rs` 가 한 번에 덮는다
    admin/         관리자 — overview(대시보드/접속통계)·structure(게시판/그룹/메뉴)·
                   members(회원/RBAC/등업)·content(페이지/FAQ/설문/팝업·배너/신고/문의/글관리)·
                   settings(환경설정/메일/WAF)·shop(상품/주문). 공용(가드 매크로·헬퍼)은 mod.rs (D-080)
      social/      SNS 마케팅 (D-253) — **화면 단위 9파일** (D-263 분해): calendar(캘린더 홈)·
                   posts(목록·상세·재시도·취소)·compose(작성·미리보기·AI 초안)·accounts(채널
                   자격증명, 여기만 `Settings` 권한)·rules·review(승인)·campaigns·queue(슬롯·
                   재활용·반자동 브리지) + mod.rs(routes() + 공용 행 타입·플래시 화이트리스트).
                   발행 **판정**은 여기 없다 — `application/social_publish.rs` 가 갖는다
    api/           외부 연동 API (D-057) — oauth(토큰)·public(v1 읽기/쓰기)·developer(콘솔)·
                   webhooks. 공용 인증 인프라는 mod.rs (D-080)
    studio/        AI 저작 스튜디오 (D-070) — projects·outline·bible·publish·nodes (D-080)
                   + **outline_edit**(목차 구조 추가·삭제·이동)·**write**(집필 시작·퇴고·
                   정지) — D-263 에서 `nodes.rs` 748줄을 셋으로. 절의 **내용**·목차의
                   **구조**·프로젝트의 **진행**은 서로 다른 관심사다
    localize.rs    운영자 입력 이름의 표시 언어 (D-244) — 조회 SQL 조각·저장·시드 헬퍼.
                   글·태그 번역 덧씌우기(overlay_posts·tag_items, D-290) — 기본 언어면 쿼리하지 않는다.
                   규칙(폴백·카테고리 짝짓기)은 domain/localize.rs 에 순수 함수로
    home/          홈 — mod.rs(조립) + sections.rs(편집형 홈 섹션 9종 쿼리, D-235).
                   읽기 전용 쿼리 모델이라 application 층을 두지 않는다
templates/         Tera. base.html(헤더는 {% block header %}로 교체 가능)
                   본문 셸의 클래스는 {% block main_class %} — 기본 `container`(읽기 폭·--page-top),
                   자체 사이드바로 화면 전체를 쓰는 화면은 `workspace` 를 골라 컨테이너를
                   아예 상속하지 않는다 (D-254, 현재 스튜디오만 사용)
  admin/base.html  관리자 전용 레이아웃 — 헤더 블록을 관리자 헤더+메뉴 바로 교체 (D-052)
                   관리자 페이지는 admin/base.html 상속, _nav.html은 헤더 바에 포함
static/style.css   CSS 변수 기반 (D-014) + 편집형 컴포넌트 11종 (D-234) —
                   .section-head/.hero-split/.cover/.hot/.card-grid/.card/.row-list/
                   .read-list/.chip-row/.banner-strip/.duo. 카탈로그는
                   docs/design-preview/components.html (실제 이 파일을 읽어 렌더한다)
static/themes/     default.css, dark.css, forest.css
uploads/           업로드 저장소 (gitignore, uuid 파일명) — 용도별 하위 폴더 (D-027):
  attach/          게시판 첨부파일
  avatar/          프로필 이미지
  editor/          에디터 본문 이미지 (POST /upload/editor-image, 회원 전용)
                   ※ /uploads ServeDir는 fallback으로 '삭제된 이미지' SVG 플레이스홀더 제공 (D-069)
                   ※ 관리자 업로드 관리: /admin/uploads (handlers/files.rs) — 갤러리+삭제,
                     에디터=파일+행 삭제(본문은 플레이스홀더), 첨부=소프트삭제(deleted_at) (D-069)
docker-compose.yml 개발용 PostgreSQL 16
themes/<id>/       테마 패키지 (theme.toml + templates/ + assets/) — default/dark/forest (D-066)
skins/<id>/        게시판 스킨 패키지 (skin.toml + templates/) — blog/gallery/magazine/photo (D-066/D-097)
                   스킨은 목록(board.html)·상세(post_view.html) 등 여러 화면을 한 패키지로 커버.
                   skin.toml의 features=[...]로 코어 데이터 필요를 선언(코어는 skin_has()로 분기, 개방-폐쇄).
                   게시판별 boards.skin_opts(불투명 문자열)로 스킨 옵션 전달(예: photo의 "dark"=다크룸). D-097
examples/next-starter/  공식 헤드리스 Next 스타터 (/api/site 소비 + ISR revalidate, D-066 P3)
e2e/               Playwright E2E 테스트 (실 브라우저 액션 검증, D-067) — README.md 참고
```

## DB 스키마 (27 테이블 + 세션 테이블)

- `users` (id, username UNIQUE, password_hash, nickname, email, is_admin, **level 1~10**, **point**, created_at)
- `board_groups` (id, name, sort_order)
- `boards` (id, slug UNIQUE, name, description, **group_id FK SET NULL**, **categories** `|`구분, **skin** list/gallery/blog, **audience** site/staff + **staff_cap**(D-246), **list/read/write/comment/download_level**, **point_write/comment/download**, **manager_id FK SET NULL**(대표; 다중은 `board_managers`, D-049), created_at)
- `posts` (id, board_id FK, user_id FK, title, content(HTML), hit, **category**, created_at, updated_at)
- `comments` (id, post_id FK, user_id FK, content, **parent_id 자기참조 FK**, **depth**, created_at)
- `menus` (id, title, url, sort_order, **parent_id self FK CASCADE** — 2뎁스 트리, D-050). `page_context`가 `MenuNode` 트리로 빌드 → 헤더 드롭다운
- `notifications` (id, user_id FK, message, post_id FK, is_read, created_at)
- `point_history` (id, user_id FK, amount, reason, created_at)
- `attachments` (id, post_id FK, filename, stored_name, size, created_at)
- `site_settings` (key PK, value) — theme, site_name, site_description, footer_text
- `post_votes` (post+user UNIQUE, value ±1) — 추천/비추천 (D-020)
- `password_resets` (token PK, user_id, expires_at, used)
- `pages` (slug UNIQUE, title, content HTML) — 자유 페이지
- `scraps` (user+post UNIQUE), `reports` (post_id/comment_id 택1, resolved, resolution: pending|spam|dismissed — D-136)
- `moderation_events` (조정 아카이브 + AI 판정 기록, ML 라벨 — D-136): target_kind/target_id(FK 없음)·action·본문
  스냅샷·review(pending|confirmed|rejected). 관리자 검토 화면 `/admin/moderation`에서 confirmed/rejected가 재학습 정답
- `messages` (sender, receiver, is_read) — 쪽지
- `visitor_log` (visit_date+visitor_key UNIQUE) — 방문자 통계 (D-021)
- `email_tokens` (token PK) — 가입 이메일 인증 (D-022)
- `comment_votes` (comment+user UNIQUE) — 댓글 좋아요 (D-022)
- `search_log` (keyword, created_at) — 인기검색어 (D-022)
- `faqs`, `inquiries` (1:1 문의 + 답변) — D-022
- `polls`/`poll_items`/`poll_votes` — 설문조사 (D-023)
- `popups`, `banners` — 레이어 팝업/홈 배너 (D-023)

posts: is_notice/is_secret/likes/dislikes (D-020), user_id NULL+guest_* (D-021), reply_root/reply_depth (D-022), **is_draft** (D-023), **summary/cover_image** (블로그 스킨, D-037).
- `post_tags` (post_id FK, tag, PK(post_id,tag)) — 블로그 태그 (D-037). 태그 페이지 `/board/{slug}/tag/{tag}`
- `post_translations` (post_id FK CASCADE, lang, title, summary, content, updated_at, PK(post_id,lang)) — 글 번역 (D-290). 원문은 기본 언어의 값이자 폴백. 편집 `/post/{id}/translate`
- `tag_translations` (tag, lang, label, PK(tag,lang)) — 태그 표시 이름 (D-290). 태그 값(주소·필터)은 번역하지 않는다. 관리 `/admin/tags`
- `wiki_pages` (title UNIQUE, content, updated_at, **is_locked**) / `wiki_revisions` (page_id FK, content, editor_id/name, comment, **pending**) — 위키 (D-038/D-047). `/wiki`, `/wiki/{title}`(+/edit /history /rev/{id} /revert/{id} /lock), `[[위키링크]]`. 접근제어: 작성/편집 레벨 분리(`wiki_create_level`/`wiki_edit_level`)·문서 잠금·승인 큐(`/admin/wiki`)
- `waf_events` (ip, user_agent, path, rule, action, created_at) — WAF 차단 로그 (D-040). 규칙은 `site_settings`(`waf_ua_block`/`waf_honeypots`/`waf_rate_limit`), 관리 `/admin/waf`
- `member_groups` (name UNIQUE, rank, is_system, sort_order) / `member_group_caps` (group_id FK, capability) / `user_groups` (user_id FK, group_id FK) — 통합 그룹 권한 (D-048). 관리 `/admin/roles`, 배정은 회원 상세
- `promotion_rules` (target_group_id FK UNIQUE, min_points/posts/comments/days, auto, is_active) / `promotion_history` (user_id FK, group_id FK, kind auto|manual|demote) — 자동 등업 (D-058). 등업=`user_groups` 행 추가(rank 무변경). 판정 `domain/promotion.rs`(순수)+`application/promote_member.rs::evaluate`(단일 진입점). 트리거: 글/댓글 작성·로그인·관리자 재평가. 관리 `/admin/promotions`
- `board_managers` (board_id FK, user_id FK) — 게시판 다중 관리자 (D-049). `boards.manager_id`는 대표 표시용으로만 유지, 권한 판단은 이 테이블(→ `CurrentUser.managed_boards`)
comments: 비회원 지원 + likes/is_secret (D-022). users: avatar, is_blocked, email_verified, **last_login_at/is_dormant/deleted_at** (D-023).
site_settings 키: theme, site_name, site_description, footer_text, write_interval_sec, banned_words, banned_ips, admin_ips, require_email_verification, **dormant_days, withdraw_grace_days**, **setup_pending**(설치 마법사 대기, D-124 — 랜덤 admin 비밀번호로 시드된 최초 기동만 '1').

## 채팅 (D-137 기획 / D-169 구현) — 모바일 앱 백엔드

feature `chat`. 기존 쪽지(`messages`, 고정 1:1)와 **별개 스키마**다 — 그룹이 기본이고 1:1은
참여자 2명인 대화의 특수 케이스다.

- 대화 테이블 4: `chat_conversations`(kind/title/`direct_key` UNIQUE) · `chat_participants`(role/읽음 커서)
  · `chat_messages` · `chat_push_tokens`
- 계층: `domain/chat/`(권한·승계·읽음 규칙, 순수 — 애그리거트별 모듈, D-230) → `application/chat.rs`(`ChatRepository` 포트)
  → `infrastructure/chat_repository.rs`(sqlx 어댑터) → `handlers/api/public/chat.rs`(REST + WS)
- **핸들러는 `ChatService` 만 본다** (D-263): 예전엔 `ChatService::repo()` 가 `&R` 을 그대로 돌려줘 핸들러가 리포지토리 36개 메서드에 닿을 수 있었고(4곳이 실제로 우회), 인가를 서비스가 건다는 약속이 우회 가능한 채였다. 지금은 좁은 `is_participant()` 하나만 열려 있다 — 핸들러가 `ChatRepository` 를 임포트해야 하는 순간이 곧 우회가 시작된 순간이다 (D-231 과 같은 규칙)
- API: `/api/v1/chat/*` + `/api/v1/users/search`. 스코프 `message:read` / `message:write`,
  **사용자 위임 토큰 전용**(앱 토큰은 403 — 대화의 주체가 될 수 없다)
  - 이 스코프로 앱을 만드는 것은 **관리자만** 가능하다(`/admin/api/apps`, D-207) — 회원
    셀프서비스(`/developer/apps`)에는 선택지가 없다. 동의하지 않은 제3자의 대화가 나가는
    경로였기 때문이다(D-198 프라이버시 경계와 같은 이유)
- 실시간: `/api/v1/chat/ws`는 **읽기 전용**(쓰기 경로를 REST 하나로 유지). 팬아웃은 `realtime.rs`
  — `send_message`가 **HTTP 응답을 만들기 전에** 소켓 발행부터 한다, 그래서 클라이언트는
  REST 응답보다 소켓 이벤트가 먼저 오는 순서를 전제로 짜야 한다(D-214, `apps/chat` 이 실제로
  이 순서에 걸려 낙관적 업데이트와 중복됐다)

### 친구·차단 (D-197) — **포트가 따로다**

- 테이블 2: `chat_friends`(`pair_key` UNIQUE) · `chat_blocks`
- 계층: 판정은 `domain/chat/friend.rs` → `application/friends.rs`(`FriendRepository` 포트)
  → `infrastructure/friend_repository.rs` → `handlers/api/public/friends.rs`
- **왜 `ChatRepository` 에 넣지 않았나**: 대화는 "누가 참여하는가", 친구는 "누가 서로를 아는가"의
  문제다(D-160). 한 트레이트면 대화를 고칠 때 친구 리포지토리까지 다시 구현해야 한다.
- **관계는 행 하나**이고 방향은 `requester_id` 가 갖는다 — 미러링하면 한쪽만 고쳐지는 순간
  "나는 친구인데 상대는 아니다"가 생긴다. `outgoing` 계산은 SQL 한 곳에만 있다.
- `actor`·`infra_500` 은 `handlers/api/public/mod.rs` 에 있다(대화·친구 공용)

### 신고·차단 (D-198) — **스냅샷이 원본보다 오래 산다**

- 테이블 1: `chat_reports`(`snapshot` JSONB) — `chat_blocks` 는 위 친구 절과 공유
- 계층: `application/moderation_chat.rs`(`ChatModerationRepository`)
  → `infrastructure/moderation_chat_repository.rs` → `handlers/api/public/moderation.rs`
- **`message_id` 에 FK 가 없다**: 원본 삭제가 신고를 지우면 지우고 도망가는 것이 통한다.
  스냅샷도 참조가 아니라 **값**으로 저장한다.
- 스냅샷은 **원본이 지워져도 판단할 수 있어야 한다**는 목적은 그대로 유지한다 — 삭제된
  메시지는 실시간 화면에서도 본문이 비므로, 신고 시점 원문은 지금도 스냅샷에만 남는다.
  다만 "관리자는 대화 전체를 열람하지 않는다"는 경계는 **D-213 이 번복**했다
  (`/admin/chat/conversations/{id}`, 아래 참고) — 신고 상세는 여전히 스냅샷을 그대로
  보여주고, 그 옆에 전체 대화로 가는 링크만 추가됐다
- 차단은 **친구 관계를 해제한다**(애그리게이트를 넘는 효과라 유스케이스가 조율).
  차단 사실은 상대·목록·그룹 어느 쪽으로도 새지 않는다

### 관리자 채팅 내역 열람 (D-213) — 되돌린 프라이버시 경계

- `handlers/admin/content/chat_history.rs` → `/admin/chat/conversations`(목록·검색, 아바타) /
  `/admin/chat/conversations/{id}`(아바타 + 참여자 + 메시지 전체 + 첨부, 삭제된 메시지는 배지만)
- 권한은 신고 큐와 같은 `"reports"` 캡. `admin/uploads?tab=chat`의 대화명과
  `/admin/chat/reports/{id}`의 스냅샷 옆에서 이 화면으로 링크되고, 대화 상세에서도 반대로
  "첨부 파일 관리"·"신고 내역" 버튼이 `conversation_id` 쿼리 파라미터로 두 화면을 그 대화
  하나로 필터링해 되돌아간다(`UploadsQuery.conversation_id`, `ListQuery.conversation_id`)
- 열람 자체가 되돌린 경계라 **상세를 열 때마다(페이지 이동 포함) `admin_audit_log`**
  (`AuditAction::ChatConversationView`)에 남는다 — D-203 이 신고 처리에 붙인 것과 같은 최소
  안전장치

### 메시지 기능 (D-199) — 첨부·소프트 삭제·멱등키·레이트리밋

- 테이블 1 + 컬럼: `chat_attachments` / `chat_messages.deleted_at·deleted_by·client_message_id`
  / `chat_conversations.history_visibility`
- **멱등키는 선점**(`ON CONFLICT DO NOTHING`) — 나중 확인으로는 동시 요청이 둘 다 쓴다(D-148).
  재시도는 기존 메시지를 200 으로 돌려주고 **팬아웃하지 않는다**
- **레이트리밋 카운터가 메시지 그 자체다** — 별도 저장소 없이 창 안의 건수를 센다.
  인스턴스가 늘어도 답이 갈리지 않는다(D-179 의 함정을 만들지 않는 쪽)
- 삭제된 본문 비우기는 `From<MessageRow>` **한 곳**에 있다 — 경로마다 지우면 하나가 빠진다
- 첨부는 2단계(업로드 → 전송)이고 `uploader_id = 나 AND message_id IS NULL` 로 좁혀 붙인다
- 열람 범위(2-11)는 **도메인이 자른다**(SQL 아님) — 판정이 두 곳에 살지 않게

### 대화별 설정·검색 (D-200) — **시각이지 불리언이 아니다**

- 컬럼 3 + 인덱스: `chat_participants.muted_until·pinned_at·hidden_at` / `content` pg_trgm GIN
- 세 값 모두 **시각**이다: `muted_until` 은 시각 비교라 스스로 풀리고(워커가 비우는 방식이면
  워커가 멈춘 동안 계속 꺼져 있다), 무기한은 `NULL` 이 아니라 **먼 미래**(`NULL` 은 이미 "켬")
- **숨김은 나가기가 아니다** — 판정이 "숨긴 뒤로 새 메시지가 없었는가"라서 조건이 저절로 풀린다.
  값을 비우는 방식이면 메시지마다 참여자 전원의 행을 고쳐야 한다(D-156 의 함정)
- 부분 갱신은 **두 겹 `Option`** — `null`(비움)과 "안 보냄"이 구분되어야 한다. SQL 도
  `COALESCE` 가 아니라 `CASE WHEN $n THEN ... ELSE 기존값 END`
- 정렬은 서버 쿼리 · 도메인 `list_sort_key` · 앱 `sortConversations` **셋이 같은 규칙**이다 —
  어긋나면 새로고침마다 목록 순서가 바뀐다
- 검색은 세 겹으로 좁힌다(참여자 **조인**·삭제분 제외·열람 범위). 목록은 도메인이 자르지만
  검색은 **SQL 이** 자른다 — 전체를 훑으므로 나중에 걸러내면 `LIMIT` 이 무의미해진다

### 초대 링크·공개 채널 (D-201) — 모으는 두 경로

- `application/chat_invites.rs`(포트 + `InviteService`) · `infrastructure/chat_invite_repository.rs`
  · `handlers/api/public/invites.rs`. **대화와 다른 애그리게이트**라 파일도 포트도 따로 (D-160) —
  대화는 "안에 있는 사람들의 것"이고 링크는 "아직 안에 없는 사람"을 다룬다
- `handlers/chat_invite.rs` → `GET /chat/invite/{code}`(D-215) — `invite_url()`이 만드는
  **사람이 읽는 주소**의 목적지. API 미리보기(`/api/v1/chat/invites/{code}`)는 앱 전용 토큰이
  있어야 하지만 이 웹 페이지는 로그인·토큰 없이 열린다 — 같은 `InviteService::preview()`를
  세션 인증 없이 직접 부른다. "앱에서 열기" 버튼의 스킴은 `.env` `CHAT_APP_SCHEME`(기본
  `ondolchat`)에서 온다 — 파생 사이트마다 앱 번들이 다르므로 하드코딩하지 않는다(D-026)
- 테이블: `chat_invites`(`used_count` 는 파생 캐시가 아니라 **경합을 막는 카운터**)
  + `chat_invite_uses`(누가 썼는가는 여기에만; PK 가 (invite, user) 라 재입장이 자리를 또 먹지 않는다)
  + `chat_conversations.visibility·slug·read_only`
- **거부 방식이 경로마다 다르다** — 링크는 만료·폐기·상한·차단을 한 코드로(410) 답하고
  채널 참여는 차단을 차단이라 말한다(403). 숨길 것이 다르기 때문이다
- **만료·폐기·상한의 판정은 어댑터의 한 문장에만 있다**(`UPDATE ... WHERE used_count < max_uses`).
  응용 층에 같은 판정을 두었다가 지웠다 — 답을 내는 것은 언제나 뒤쪽이라 앞의 검사가 시험되지
  않은 채 남았고, 사보타주에서 SQL 조건을 지워도 통합 테스트가 전부 통과했다 (D-147)
- 응용이 보는 것은 **차단 하나**다 — SQL 이 볼 수 없는 사실이라 거기 둘 수 없다
- `Kind::Channel` 을 더하면서 종류 분기를 전부 `match` 로 바꿨다 — `if kind == Direct` 형태는
  새 값을 **조용히 그룹으로** 다룬다 (D-191)
- 미리보기는 채팅에서 **유일하게 `actor` 를 부르지 않는다**(앱은 로그인 전에 링크를 연다).
  대신 응답이 대화명·인원수·만료·사용 가능 여부로 좁다
- 링크 도메인은 `.env` 의 `SITE_URL` — 하드코딩하면 파생 사이트가 이 저장소 주소로 초대를 뿌린다

### 앱 인증 (D-194~D-196) — 세션 없는 클라이언트

- `domain/app_auth.rs`(캡차 챌린지·1st-party 판정) · `domain/apple_auth.rs`(id_token 클레임)
  · `security/apple.rs`(서명 검증·client_secret 서명 — **네트워크를 타지 않는다**)
  · `handlers/api/app_auth.rs`(로그인·복구·탈퇴·Apple)
- 테이블: `captcha_challenges`(앱에 세션이 없어 정답을 `id` 로 묶는다) + `api_clients.first_party`
- 판정·휴면·유예는 **웹의 `LoginService`·`WithdrawService` 를 그대로** 쓴다 — 정책을 둘로 나누지 않는다

## 백그라운드 스케줄러 (D-023)

`src/maintenance.rs` — main에서 tokio::spawn, 기동 직후 1회 + 1시간 주기:
휴면 전환 / 탈퇴 유예 만료 영구삭제(첨부 파일 정리 포함) / 만료 토큰 정리 /
에디터 고아 이미지 정리(업로드 24시간 경과 + 본문 미참조, D-028).
진입점은 `run_locked()` — advisory lock(727002)을 잡은 인스턴스만 실행 (D-025).

## AI 저작 스튜디오 (D-070) — 독립 저작 서비스

게시판과 분리된 독립 도메인. `/studio/**`(권한 `Capability::Studio` — 관리자 자동 + RBAC '작가 그룹').
- 도메인 테이블 `book_*`(projects/model_config/characters/lore/plot_beats/canon/threads/nodes/node_revisions/jobs/exports).
- `application/studio_draft.rs`: 절 초안의 자동 저장 (D-314) — 본문과 다른 표(`book_node_drafts`)에 쓰고, 본문 판·초안 판이 어긋나면 충돌로 거절해 글을 버전 이력에 남긴다. 본문의 판(`book_nodes.content_version`)은 DB 트리거가 올린다 (D-313).
- `domain/text_diff.rs`: 버전 비교의 문단 diff (D-319) — 순수 함수.
- `handlers/studio/outline_edit.rs`: 목차 조작의 잠금 순서 — `edit_outline`(책마다 advisory lock) → 잡 → `lock_nodes`(절, 목차 순) → 초안 → 책 (D-321). 목차 행을 더하거나 옮기거나 지우는 핸들러는 이 순서를 따른다.
- `application/studio_section.rs`: 절 하나의 생애주기 (D-263) — 편집·재생성·비우기·되돌리기·승인이 공유하는 불변식 셋(①워커가 쓰는 중이면 손대지 않는다 ②본문 변경 전 리비전 ③하류 완료 절은 stale, 단 되돌리기만 stale **해제**). 다섯 경로에 흩어져 있을 때 되돌리기에는 ①이 없었다. `project_busy` 판정 SQL 도 여기(어댑터) 한 곳이고, 화면 일곱 곳은 `state.sections()` 를 경유한다.
- `handlers/studio/`: 프로젝트/기획/목차(AI 생성)/섹션 검토·버전/발행 (D-080 분해). 프로젝트 접근 인가는 **시그니처의 `StudioProject` 추출기**(D-231) — 세션→`Capability::Studio`→프로젝트→소유를 추출 단계에서 확인, 실패는 홈/`/studio`로. `can_access`·`load_project`는 모듈 밖으로 나가지 않아 우회 경로가 없다. fetch 응답 모양이 클라이언트 계약인 5개 엔드포인트만 `guard_project()`를 직접 부른다. 전용 워크스페이스 셸 `templates/studio/base.html`(공개 헤더 숨김·왼쪽 메뉴 띠·접기·휴대폰 서랍, Ondol `--c-*` 토큰 재사용). 집필·원고에서 설정 찾기 화면도 같은 틀 조각(`rail.html`·`left_head.html`·`folds.html`, `static/studio-frame.{css,js}`)을 쓴다(D-335). 풀블리드는 `{% block main_class %}workspace{% endblock %}`(D-254)로 얻는다 — 컨테이너를 음수 마진으로 상쇄하지 않는다. 진입은 헤더/관리자 네비에서 **새 탭**.
- `handlers/books.rs`: 책 리더 (D-108) — 서재(/books)·표지·절 읽기, 사이트 공통 레이아웃. 접근 범위는 `book::readable_for_viewer` 순수 함수 단일 분기점 — 작가·관리자는 본문 있는 절 전부, 공개 독자는 **완성 구간의 접두사 ∩ `published_upto` 연재 경계**(D-149). 헤드리스 `/api/v1/books/*` 도 같은 함수를 경유한다.
- `src/book/`: 집필 엔진 (D-080에서 서브모듈 분할) — `mod.rs`(잡 적재=큐 재구성 D-106·토큰 예산·프리셋 해석) + `worker.rs`(백그라운드 워커: 10초·advisory lock 727005·heartbeat reclaim·paused 스킵, **서사 순서 처리**(order_index) D-106, 품질 게이트·RAG, needs_review 사유 저장·검토 정지 D-105, 목차 생성 잡 kind='outline' 틱당 1건 선처리 D-109) + `prompts.rs`(컨텍스트 조립 순수 함수 — `build_section_prompt`: 캐논 원문+롤링요약+직전꼬리+brief, 응답 파싱) + `compile.rs`(책 컴파일: md/게시판 요약본) + `outline_ops.rs`(목차 편집 순수 함수 — 이동 `plan_move`, 완료 보존 초기화 `reset_plan`, D-105/D-106) + `outline_gen.rs`(목차 AI 생성 코어 D-109 — 핸들러는 잡 적재만, 워커가 `generate_outline` 실행·성공 시에만 목차 교체).
  `bible.rs`(모델에 보내는 설정 자료를 읽는 유일한 곳) · `context.rs`(집필 문맥 조립, 빠진 자료의 수) (D-318) · `assist.rs`(고른 문장·이어쓰기 프롬프트, D-317 — 토큰 어림은 `domain/ai_cost.rs`).
- 모델은 **관리자 ▸ AI 모델 관리(/admin/ai)**에서 프리셋 등록 후 `studio` 용도에 배정한 단일 모델을 목차·본문·요약·퇴고에 공용(D-071, 프로젝트별·역할별 설정 폐지). 키는 DB에 암호화 저장. 발행은 md·인쇄HTML(PDF)·게시판(요약본 글 초안 + 전문 md 첨부, D-069 재사용).
- 상세: `docs/BOOK-STUDIO.md`, 목업 `docs/BOOK-STUDIO-MOCKUP.html`.

## 다중 인스턴스 배포 (D-024/D-025)

> 실배포 절차(빌드·`.env`·systemd·nginx 정적 오프로드·백업·용량 튜닝)는 [DEPLOY.md](DEPLOY.md) 참고.

- **세션**: PostgreSQL 공유(D-017) → sticky session 불필요
- **업로드**: `storage::from_config`가 `STORAGE_BACKEND`로 고른다 (D-173) — `local`(디스크) 또는
  `s3`(S3 호환 오브젝트 스토리지, feature `objectstore`). 원격이면 `/uploads`도 함께 옮겨가
  공개 base URL이 있으면 302, 없으면 앱이 읽어 스트리밍한다. NFS 마운트도 여전히 가능
- **advisory lock**: `db::init`=727001(블로킹, 순차 기동), `maintenance`=727002(try-lock, 1개만 실행),
  `book::worker`=727005(풀 밖 전용 커넥션, D-154), `reserve-admit`=727006, `chat_retention`=727007(D-205),
  일관성 점검=727008(책마다, D-327), 사이트의 `minutely`=727009(트랜잭션 잠금, D-329).
  잠금/해제는 같은 커넥션에서(`pool.acquire()`).
  **키는 DB 전역**이라 겹치면 서로를 막는다 — 유일성은 `tests/workers.rs` 가 소스에서 긁어 고정한다(D-180)
- **잡 큐는 잠그지 않는다** (D-180): 메일·파일 삭제 큐는 `FOR UPDATE SKIP LOCKED` 로 상태를 바꾸며
  집고(claim), 처리는 트랜잭션 밖에서 한다 → 인스턴스를 늘리면 처리량이 는다. 크래시로 갇힌 claim 은
  `claimed_at` 경과분을 되돌린다. **집필 큐는 서사 순서 때문에 직렬 유지**(D-106)
- **타입 팬아웃** (`cluster::Fanout<T>`, D-181): 이벤트를 인스턴스 너머로 나르는 범용 PG LISTEN/NOTIFY.
  `origin` 봉투로 자기 메아리를 거른다. 현재 사용처는 스튜디오 진행(`book_progress`) — 파생 도메인도 그대로 쓴다.
  채팅은 별도 버스(`realtime`, Redis 분기·참여자 필터가 얹혀 있어 통합하지 않는다)
- **설정 전파** (`cluster`, D-174): 테마/스킨 핫스왑·보안 규칙 변경을 전 인스턴스가 따라간다.
  `reload_tera`가 `site_settings.config_version`을 올리고 `pg_notify('ondol_config')` →
  각 인스턴스의 리스너가 번호를 비교해 반영. **30초 폴링 백스톱**이 알림 유실을 흡수한다
  (NOTIFY는 전달 미보장인데 설정은 재조회하는 사용자가 없어 유실이 영구 발산이 된다)
- **클라이언트 IP**: `security::client_ip()` — 접속 IP가 `TRUSTED_PROXIES`에 속할 때만 XFF 신뢰(오른쪽부터 비신뢰 IP 채택). ip_guard·waf_guard에 적용
- **WAF (D-040)**: `waf_guard` 최외곽 미들웨어 — 허니팟 경로·악성 UA·IP 레이트리밋(인메모리, 단일 서버 전제)으로 봇/스캐너 차단, fail-open. 외부 WAF가 있으면 `TRUSTED_PROXIES`로 협력(모델 A)
- **`GET /metrics`** (D-123): Prometheus 지표(요청량/지연/에러율) — `METRICS_ENABLED=1` 옵트인(기본 404), 가드 면제. `observability` 모듈(전역 recorder) + `request_timing`이 기록
- **`GET /health`**: DB ping 포함 LB 헬스체크, ip_guard 면제. **graceful shutdown**: SIGINT/SIGTERM
- **운영 수칙**: 인스턴스 수 × `DB_MAX_CONNECTIONS` ≤ PG max_connections, HTTPS 종단 시 `SESSION_SECURE=1`

FK는 모두 `ON DELETE CASCADE`(boards.group_id만 SET NULL). 삭제 정합성은 DB에 의존(D-005).

## 권한 모델 (D-019 레벨 → D-048 통합 그룹/RBAC)

- **통합 그룹 (D-048)**: "사람은 그룹에 속하고, 권한은 그룹에 준다". 그룹은 **순위(rank)**(콘텐츠 접근, 계단식) + **권한(Capability)**(관리, 평면·배타) 두 면. `member_groups`/`member_group_caps`/`user_groups`. 회원 실효 = 그룹 rank 최댓값 + capability 합집합. `is_admin`=슈퍼관리자 단축.
  - 관리 검사: 핸들러 **시그니처의 추출기** `RequireCap<caps::X>`/`Staff`(handlers/guard.rs, D-080 — 구 `require_cap()`/`require_staff()` 헬퍼 대체). 추출 단계에서 세션→회원→권한을 확인해 부족하면 홈으로 리다이렉트, 본문은 실행되지 않는다. 판정 순수 로직은 `domain/access.rs`(`Access::has`). 네비/대시보드는 보유 권한 메뉴만.
  - 관리 화면: `/admin/roles`(그룹·권한 CRUD), 회원 상세에서 그룹 배정.
- **레벨(콘텐츠 접근)**: 비로그인=1, 가입 기본=2, 관리자=10. `CurrentUser.level` = max(users.level, 그룹 rank). 관리 UI는 등급 이름 표시 (D-046 `level_label`)
- **위키 (D-047)**: 작성(새 문서)=`wiki_create_level`(기본 5) ≥ 편집(기존)=`wiki_edit_level`(기본 2). 문서 잠금(`is_locked`)은 관리자 전용. `wiki_require_approval` 시 비관리자의 기존 편집은 승인 큐(`/admin/wiki`) 경유
- **비회원 작성** (D-021): write/comment_level이 1인 게시판은 비회원도 작성 가능 (캡차+이름/비밀번호). 작성자 조인은 반드시 LEFT JOIN + `COALESCE(u.nickname, x.guest_name || ' (손님)')`
- **캡차** (D-091): 가입·비회원 작성 폼은 `{% include "partials/captcha.html" %}` + 핸들러에서 `ctx.insert("captcha", &security::captcha_challenge(..))`, 검증은 `security::captcha_verify(state, session, input, turnstile_token)` 단일 경로. 프로바이더(산술/이미지/Turnstile)는 관리자 ▸ 환경설정, Turnstile 키는 .env(`TURNSTILE_SITE_KEY/SECRET_KEY`)
- **차단**: is_blocked 회원은 로그인 거부+세션 무력화. banned_ips는 전체 403, admin_ips는 /admin 한정 허용 목록
- **게시판별 필요 순위**: `boards.{list,read,write,comment,download}_level`(=요구 rank) — 관리 UI는 그룹 드롭다운(순위값 저장, D-048 #2). 부족하면 목록은 홈으로, 읽기는 목록으로 안내 리다이렉트. 홈 게시판 목록·최근 글도 list_level 필터
- **관리자 전용(내부) 게시판 (D-246)**: `boards.audience`(`site`|`staff`) — 등급과 **직교하는 축**. `staff` 는 등급을 보지 않고 관리 권한(Capability)만 본다(`staff_cap` 이 비면 스태프 전원, 채우면 그 권한 보유자만). 판정은 `domain/board_audience.rs::can_enter` 순수 함수, 게이트는 조회 함수 `post::find_board(state,slug,user)`/`post::load_board(state,id,user)` 시그니처가 강제. 공개 노출면(홈·검색·RSS·사이트맵·llms.txt·공개 API·프로필·스튜디오/AI 발행 대상)은 전부 `audience='site'` 화이트리스트. 화면은 URL(`/board/{slug}`) 그대로 두고 `base.html` 이 관리자 헤더(`admin/_header.html`)로 크롬만 교체하며, 진입점은 관리 헤더의 "내부 게시판" 드롭다운(`page_context.staff_boards` — 들어갈 수 있는 것만)
- **게시판별 포인트**: `point_write/point_comment` 적립, `point_download` 차감(작성자/관리자 무료, 세션 중복 차감 방지, 잔액 부족 403)
- **게시판 관리자 (D-049)**: `board_managers`로 게시판당 **여러 명** 지정(로그인 시 `CurrentUser.managed_boards` 적재 → `is_board_admin` 동기 유지). 또는 `boards` 권한 보유자(전체 게시판). `auth::is_board_admin()`
- **글 상세 `/admin/posts/{id}` (D-292)**: 목록 제목이 여기로 온다. 본문·정보·댓글을 보고 그 글 하나만 처리한다 — 처리는 같은 `POST /admin/posts` 에 `detail` 을 실어 상세로 돌아온다. 공개 글은 목록의 새 창 아이콘
- **글 운영 `/admin/posts` (D-287)**: 일괄 삭제·이동·복사·공지. `boards` 권한자와 담당자가 쓰며, 범위는 **운영 가능 = 게시판 관리자 ∧ audience 통과**(`domain/board_admin.rs`, `auth::can_manage_board`). 가드 `BoardDesk` 가 운영 가능 게시판을 건네고 `application/post_bulk.rs` 가 요청 ids·대상을 그 범위로 재검증한다. 담당자에게 열리는 관리 화면은 `/admin`(`AdminEntry`)과 이 화면뿐이고, `Staff` 는 넓히지 않았다. 공지는 여기서만 바뀐다 — 글 수정은 `is_notice` 를 쓰지 않는다
- **전체 관리자**: `is_admin`(슈퍼관리자 단축) 또는 `superadmin` 권한 그룹 — 모든 권한. 본인 계정 강등·삭제 불가
- 판단은 반드시 공통 경로 사용: 콘텐츠=`auth::level_of()`/`is_board_admin()`, 관리=핸들러 시그니처의 `RequireCap<caps::X>`/`Staff` 추출기(또는 로직 내부는 `auth::has_cap()`)

## 코딩 컨벤션

- 핸들러 반환: 페이지는 `Html<String>`/`Response`, 폼 처리 후엔 `Redirect`(PRG)
- 모든 페이지 핸들러는 `page_context(&state, &session, &user)`로 컨텍스트 시작 (메뉴/테마/알림 배지/CSRF 토큰이 base.html과 폼에 필요)
- **새 POST 폼에는 반드시 `{% include "partials/csrf.html" %}`** — 멀티파트 폼은 action에 `?csrf_token={{ csrf_token }}` (D-016)
- **관리자 목록 페이지네이션/검색** (D-043): 핸들러는 `handlers::paginate()`(+`ListQuery`)로 `COUNT` 후 `LIMIT/OFFSET`, 템플릿은 `base_url`(필터+`page=`) set 후 `{% include "partials/pager.html" %}`. 검색어는 `$n` 바인딩(ILIKE)으로만
- sqlx 쿼리는 `$n` 바인딩 + `FromRow` 구조체를 핸들러 파일 상단에 정의
- **`SUM(BIGINT)`은 NUMERIC을 반환** — i64로 받으려면 `::BIGINT` 캐스팅 필수 (COUNT는 BIGINT라 캐스팅 불필요)
- 글 본문 저장 전 반드시 `post::sanitize_html()` 통과, 출력은 `| safe`
- 포인트 변동은 반드시 `points::give()` 사용 (D-012)
- **DDD 계층 (D-035, 상점이 레퍼런스)**: 새 복잡 도메인은 `domain/`(순수 규칙·값 객체)→`application/`(유스케이스, 리포지토리 포트)→`infrastructure/`(sqlx 어댑터)→얇은 핸들러 순으로. 도메인/유스케이스는 TDD(테스트 먼저, 가짜 리포지토리로 DB 없이). 단순 CRUD는 기존 핸들러 직결 방식 유지(과설계 금지)
- **코어의 확장점은 `SiteHooks` 다 (D-164)**: 결제 게이트웨이·소셜 로그인 제공자·관리 권한은 파생 사이트가 코어 수정 없이 추가한다(`payment_gateways()`/`oauth_providers()`/`extra_capabilities()`). 코어 목록 뒤에 붙고, 같은 id 는 사이트가 이긴다. 레지스트리는 기동 시 1회 조립해 `AppState` 에 싣는다 — 요청 경로에서 만들지 않는다
- **선택 도메인은 Cargo feature 로 켠다 (D-163)**: `shop`/`studio`/`reserve`/`wiki`/`chat`. 기본은 전부 켬(기존 배포 무변경). 파생 사이트는 `default-features = false` 후 필요한 것만 고른다 — 라우트·관리자 화면·워커·**스키마 테이블**이 함께 빠진다(80 → 53). 새 도메인 스키마를 추가하면 `db.rs`의 `required_feature()` 매니페스트에 한 줄 등록한다. 절감은 사이트 단독 빌드(`cargo build -p <site>`)에서 생긴다 — 워크스페이스 빌드는 feature 를 합집합한다
- **공개 표면은 `tests/public_contract.rs` 가 정의한다 (D-161)**: 파생 사이트가 쓸 수 있는 것 = 그 파일이 임포트하는 것. 새 심볼이 파생에 필요하면 **거기에 먼저 추가**한다. 그 파일이 깨지는 변경은 파생을 깨는 변경이므로 D-081 유예 절차를 따르고, 안 깨지면 좁혀도 되는 내부 구현이다. 새 모듈은 기본을 `pub(crate)` 로 두고 필요할 때만 연다
- **`application/`에 sqlx·`AppState`를 쓰지 않는다 (D-159)**: 유스케이스가 DB를 알면 테스트에 실 PostgreSQL이 필요해지고, 오케스트레이션 규칙(보상·분기·스냅샷)이 통합 테스트로만 지켜진다. 새 유스케이스는 포트 트레이트를 먼저 정의하고 `infrastructure/`에 어댑터를 두며, 조립은 `AppState`의 접근자 메서드 한 곳에서 한다
- 메일 발송은 반드시 주입된 `state.mailer.send(...)` 사용, 발송 가능 여부는 `state.mailer.is_enabled()` (PSA, D-034) — `mail::config_from_env()`/구현체 직접 호출 금지
- 업로드 파일 I/O는 반드시 주입된 `state.files`(save/read/delete/copy, PSA D-082) 사용 — `tokio::fs` + `config.upload_dir` 직접 조작 금지 (경로는 DB `stored_name`과 같은 상대 경로). 테마/스킨 설치 등 업로드가 아닌 서버 파일은 예외
- 아웃바운드 HTTP는 반드시 공유 `state.http` 사용 — 호출 지점에서 `reqwest::Client` 새로 만들지 말 것(커넥션 재사용, D-090). 타임아웃은 요청별 `.timeout()`. 공유 클라이언트는 리다이렉트 추종 금지가 기본(SSRF 방어) — 추종이 꼭 필요한 새 용도만 별도 클라이언트
- 환경변수(`std::env::var`)는 `config.rs`와 기동 1회 조립 코드(컴포지션 루트)에서만 — 요청 처리 경로에서 직접 읽기 금지 (IoC, D-090 / DESIGN-PRINCIPLES §2.1)
- **모든 사용자 노출 문구는 하드코딩 대신 i18n 카탈로그 키로** (D-093) — 템플릿은 `{{ t(key=..., lang=lang) }}`, 핸들러의 얼럿·플래시·에러 응답 본문은 `i18n::translate(&ui_lang(&state,&session).await, "키")`. 저장 데이터(포인트 사유·알림)는 `key\u{1f}params`로 저장 후 표시 시점 `humanize`(Tera `humanize(raw, lang)`). 공개 API(api/*) 메시지는 영어 고정(관례). 키는 ko/en/ja 세 카탈로그에 함께 추가(동등성 테스트가 강제). CI 게이트 2종(`templates_have_no_hardcoded_korean`, `handler_response_sinks_have_no_hardcoded_korean`)이 한국어 재유입을 차단. 규약·커버리지는 [I18N.md](I18N.md). 방문자 기본 언어는 `.env DEFAULT_LANG`(미설정 시 en, D-095)
- 의도된 클라이언트 오류는 `AppError::{forbidden,not_found,bad_request,unauthorized}(..)`로 명시(예외 변환, D-034). 내부 오류는 `?`로 전파(자동 500). 서버 오류 상세는 응답에 노출하지 말 것(로그로만)
- 날짜는 템플릿에서 `| date(format=..., timezone="Asia/Seoul")` (D-006)
- 글쓰기/수정 폼은 multipart — curl 테스트 시 `<`로 시작하는 값은 `--form-string` 사용

## 실행/검증

```bash
cp .env.example .env          # 최초 1회: 설정 파일 생성 후 값 수정
docker compose up -d          # PostgreSQL
cargo run                     # http://127.0.0.1:3000 — 최초 기동이면 브라우저 접속 시 /setup 설치 마법사
                              # (콘솔 출력 초기 비밀번호로 인증 후 사이트명·admin 새 비밀번호 설정, D-027/D-124)
```

설정(.env): `DATABASE_URL`, `BIND_ADDR`, `SITE_URL`, `MAX_UPLOAD_MB`, `UPLOAD_DIR`, `DB_MAX_CONNECTIONS`, `TRUSTED_PROXIES`, `SESSION_SECURE`, `SMTP_*` — 상세는 `.env.example`.

자동 테스트 (D-034): `cargo test` — 단위(순수 함수, 코어 모듈 내 `#[cfg(test)]`)와 기능(통합)이 함께 돈다.
기능 테스트는 **Spring식 구조**다: 공유 컨텍스트 `tests/common/mod.rs`(TestApp 하네스 + 픽스처,
`@SpringBootTest`+`TestRestTemplate` 격)와 기능별 슬라이스(`tests/auth.rs`·`posts.rs`·`comments.rs`·
`permissions.rs`·`shop.rs`·`admin_content.rs`·`extras.rs`·`site_settings.rs`·`workers.rs`). 실제 PostgreSQL+HTTP
서버를 띄워 전 기능을 end-to-end로 검증한다(로컬은 DB 없으면 skip, **CI(`TEST_DATABASE_URL`/`CI`)에서는 패닉** — D-147). 스키마 부트스트랩은 프로세스당 1회
(OnceCell, 데드락 방지). **고정 키를 가진 전역 상태**(활성 테마·결제 설정·AI 용도 배정·설치 스로틀·
파일삭제 잡큐·**SNS 발행 큐**)를 만지는 테스트는 `common::lock_shared(LOCK_*)` **DB advisory lock**(729xxx 대역)으로
직렬화한다 — 인프로세스 Mutex는 한 바이너리 안에서만 통해, `cargo test` 두 벌(Stop 훅 + preflight)이
동시에 돌면 그대로 깨진다(D-182).
**`#[serial_test::serial]`은 이 목적에 쓰지 않는다** — cargo는 테스트 파일마다 별도 프로세스를
병렬로 돌리므로, 같은 전역 상태를 두 파일이 만지는 순간 `#[serial]`은 조용히 무력해진다.
실제로 `social.rs`/`social_queue.rs`가 같은 워커 큐를 집어가며 그렇게 깨졌고, 증상은
"단독 실행은 통과, 전체 실행만 실패"였다(D-263). 작업을 마칠 때마다
Stop 훅(`scripts/hooks/run-tests.sh`, Claude Code/Codex 공용)이 자동 실행한다 — 감지 대상은 `.rs`뿐 아니라 템플릿/스킨/정적
자산/i18n JSON/마이그레이션 SQL까지다(D-103). **새 기능 추가 시 해당 슬라이스(또는 새 `tests/<기능>.rs`)에 흐름을 더한다.**

테스트 규율 (D-035/D-036/D-103): 도메인 규칙(불변식·분기·계산)이 2개 이상인 기능은 domain/application에
**테스트 먼저**(가짜 리포지토리, DB 무의존). 미들웨어·워커·서비스의 판단 로직도 순수 함수로 분리 가능하면
분리해 단위 테스트한다(예: `merge_member::check_preconditions`, `promotion::next_target`,
`csrf::contains_token`, `book/compile::render_*`). 판단이 SQL에 있는 워커(maintenance/file_jobs)는
통합 슬라이스(`tests/workers.rs`)가 커버한다. CI는 clippy·전체 테스트에 더해 **라인 커버리지 하한**
(`cargo llvm-cov --fail-under-lines`, 래칫 방식)과 E2E 잡을 게이트로 둔다.

브라우저 관점 E2E (D-067): `e2e/`의 **Playwright** 스위트가 실제 렌더 화면 + 폼 제출 + JS(에디터·AI 모달)까지 포함해
사용자 액션(등록·작성·수정·삭제)을 끝까지 검증한다(126 테스트). cargo 통합 테스트와 상보적이며, 멀티파트 CSRF 같은
렌더/실폼 경로 버그를 잡는다. 실행은 `cd e2e && npm test`(서버 자동 기동) — 자세한 건 `e2e/README.md`.
CI에서도 매 push/PR마다 돈다(D-103) — IMAP 의존 테스트는 IMAP_* 미설정 시 자체 skip.

수동 스모크 테스트는 curl로도 가능: 로그인(쿠키 jar) → 멀티파트 글쓰기(`--form-string` + `-F files=@`) →
대댓글(parent_id) → 알림 배지/이동 → 포인트 → 관리자 페이지들 → 권한 차단 순.
