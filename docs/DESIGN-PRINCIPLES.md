# Ondol 설계 원칙 (Spring 의미체계 정렬) — D-034

> Ondol는 여러 파생 서비스의 뼈대(베이스 스켈레톤)다 (D-026). 뼈대가 오래 유지되고
> 파생 사이트가 코어를 고치지 않고 확장하려면, "왜 이렇게 짰는가"를 흩어진 결정(D-번호)이
> 아니라 **하나의 원칙 체계**로 가질 필요가 있다. 이 문서는 그 원칙을 **Spring 프레임워크의
> 설계 철학과 동일한 의미**로 정리하고, Ondol의 현 상태와 목표를 매핑한다.
>
> 표기: ✅ 충족 · 🟡 부분 충족 · ⬜ 미충족(계획 있음). 구현 계획은 [ROADMAP.md](ROADMAP.md) Phase 8.

---

## 1. Spring이 표방하는 5대 설계 철학 → Ondol

Spring 레퍼런스의 "Design Philosophy"를 그대로 가져와 뼈대 프로젝트의 언어로 옮긴 것이다.

| Spring 철학 | 의미 | Ondol 적용 | 상태 |
|---|---|---|---|
| **모든 계층에서 선택권 제공** (Provide choice) | 특정 구현에 묶지 않고 결정을 늦춘다 | 서비스는 트레이트 뒤에 두고 구현체를 주입 (PSA) — 메일(D-034)·파일 저장소(D-082)·AI 작가(D-071)·리포지토리 포트(D-035/D-036) | ✅ |
| **다양한 관점 수용** (Accommodate perspectives) | 하나의 정답을 강요하지 않는 유연성 | SiteHooks·템플릿 오버레이로 파생 사이트가 자기 방식대로 확장 | ✅ |
| **강한 하위 호환성** (Backward compatibility) | 버전 간 마이그레이션 부담 최소화 | 업스트림 머지 모델 + 태그(semver) + 멱등 부트스트랩 마이그레이션 (D-030) | ✅ |
| **API 설계에 신경** (Care about API design) | 공개 인터페이스를 직관적이고 오래가게 | `SiteHooks`가 파생 사이트 대상 공개 API — 전부 기본 구현, 경로 충돌은 기동 패닉으로 즉시 발견 (D-031) | ✅ 폐기 정책 명문화 (D-081, [DERIVED-SITES.md §4](DERIVED-SITES.md)) |
| **높은 코드 품질** (High code quality) | 의미 있는 문서화, 순환 의존성 없음, 테스트 | docs/ 완결성, 크레이트 경계, 3층 테스트(단위·통합 `cargo test` + Playwright E2E, D-067) + Stop 훅 자동 실행 + CI clippy 게이트(D-089) | ✅ |

---

## 2. Spring이 구현으로 체화한 핵심 원칙 → Ondol

Spring을 Spring답게 만드는 기술적 기둥들. 각 항목에 Ondol의 현 위치를 명시한다.

### 2.1 IoC / DI (제어의 역전 / 의존성 주입) — ✅
- **의미**: 객체가 자기 의존성을 직접 생성하지 않고 외부에서 주입받는다. 결합도를 낮추는 핵심.
- **Ondol**: `AppState`가 Ondol의 "애플리케이션 컨텍스트"다 — 기동 시(`run()` = 컴포지션 루트) 조립해
  Axum `with_state`로 전 핸들러에 주입한다. 현재 구성: `db`/`pool`(데이터 접근), `tera`(템플릿),
  `config`(설정), **`mailer: Arc<dyn Mailer>`**(PSA), **`files: Arc<dyn FileStore>`**(PSA),
  인메모리 상태 `waf_rate`/`rules_cache`/`login_throttle`(보안), `book_progress`(스튜디오).
- **규칙 — 환경변수는 컴포지션 루트에서만**: `std::env::var`는 `config.rs`(`Config::from_env`)와
  기동 시 1회 실행되는 조립 코드(`run()`의 로깅 초기화, `mail/storage::from_env`, `db` 시드)에서만 읽는다.
  **요청 처리 경로의 코드가 env를 직접 읽으면 위반**이다(설정 출처가 흩어져 파생 사이트가 키를 발견 못 함, D-026).
- 요청 경로의 env 직접 읽기(AI 한도/타임아웃, typst 경로)와 전역 싱글턴(AI 쿼터 저장소)이 마지막 갭이었고
  D-090에서 해소했다(§5) — 상태를 ✅로 올리는 대신, 위 규칙을 새 코드 체크리스트로 유지한다.

### 2.2 POJO 중심 / 비침투성 (Non-invasive) — ✅
- **의미**: 프레임워크 클래스를 상속·구현하도록 강제하지 않는다. 비즈니스 코드가 프레임워크에 종속되지 않는다.
- **Ondol**: 핸들러는 평범한 async 함수다. 도메인 로직(`points::give`, 금지어 검사 등)은 프레임워크 타입 없이 순수하게 호출 가능하다.

### 2.3 PSA (Portable Service Abstraction, 이식 가능한 서비스 추상화) — ✅
- **의미**: 트랜잭션·메일·캐시·저장소 같은 서비스를 **추상 인터페이스 뒤에 숨겨** 구현체를 갈아 끼울 수 있게 한다. Spring의 가장 큰 특징.
- **Ondol 적용**:
  - **메일** (D-034): `mail::Mailer` 트레이트 + `SmtpMailer`(lettre/SMTP) + `LogMailer`(미설정 폴백). 기동 시 환경에 맞는 구현체를 `AppState.mailer`로 주입. 호출부는 전송 수단을 모른 채 `state.mailer.send(...)`만 호출 — 추후 SES/SendGrid 등 외부 API로 바꿔도 호출부는 불변.
  - **파일 저장소** (D-082): `storage::FileStore` 트레이트(save/read/delete/copy) + `LocalFileStore`. `AppState.files`로 주입 — 추후 S3 전환이 호출부 수정 없이 가능(D-009 추후안 실현).
  - **AI 작가** (D-064/D-071): `ai::AiWriter` 트레이트 + `OpenAiCompatWriter`(로컬 LLM 포함)/`AnthropicWriter`/`DisabledWriter`. 모델 프리셋은 DB에서 해석해 구현체 생성.
  - **데이터 접근** (D-035/D-036): 로직 있는 컨텍스트(상점/글/댓글/회원/위키/주문)는 **리포지토리 포트**(트레이트, RPITIT) + sqlx 어댑터 — Spring Data Repository에 해당. 단순 CRUD는 의도적으로 미적용(과설계 방지).

### 2.4 AOP (관심사의 분리) — ✅
- **의미**: 로깅·트랜잭션·보안 같은 횡단 관심사를 비즈니스 로직에서 떼어낸다.
- **Ondol — 두 가지 메커니즘**:
  - **미들웨어** (tower/axum): `waf_guard`(봇 차단, D-040) → `ip_guard`(접근 제어) → 본문제한 → 세션 →
    `visitor_track`(접속 기록) → `csrf_protect`(CSRF) → `error_page`(4xx/5xx 변환, D-060) + 요청 지연 계측(D-074).
    핸들러는 이들을 의식하지 않는다. 계층 순서는 lib.rs `build_app()`에 명시.
  - **가드 추출기** (handlers/guard.rs, D-080): `RequireCap<caps::X>`/`Staff`/`Member`를 핸들러 **시그니처**에
    선언하면 추출 단계에서 인증/인가를 검사하고 부족 시 본문을 실행하지 않는다 —
    Spring의 `@PreAuthorize` 메서드 시큐리티에 해당하는 선언적 인가.

### 2.5 Convention over Configuration — ✅
- **의미**: 합리적 기본값으로 설정을 최소화한다.
- **Ondol**: `IF NOT EXISTS` 멱등 부트스트랩(별도 마이그레이션 명령 불필요), `.env` 키마다 기본값, `mail::from_env()`가 SMTP 유무로 구현체 자동 선택, SiteHooks 전 메서드 기본 구현.

### 2.6 Template Method (반복 골격의 추상화) — 🟡
- **의미**: 반복되는 보일러플레이트를 골격으로 묶고 변하는 부분만 끼운다 (Spring의 `JdbcTemplate`).
- **Ondol**: `page_context()`(공통 컨텍스트)/`render()`(렌더), `points::give()`(포인트 단일 경로 —
  단, 트랜잭션 참여 불가로 계정 병합은 동등 SQL을 명시 예외로 사용, D-088), `handlers::paginate()`+`ListQuery`
  (관리자 목록 공통, D-043), `mail::render_template`(메일 템플릿 치환, D-068). 권한검사는 가드 추출기(§2.4)로
  시그니처에 흡수됨(구 `require_cap()` 헬퍼는 D-080에서 대체). 남은 "조회→처리→PRG 리다이렉트" 골격은
  손으로 반복 — 추가 추출 여지.

---

## 3. 그 밑에 깔린 보편 설계 원칙

Spring 위 원칙들의 이론적 근거. 변경 시 체크리스트로 쓴다.

### 3.1 SOLID — 5원칙 전개

| 원칙 | 의미 | Ondol 매핑 | 상태 |
|---|---|---|---|
| **SRP** 단일 책임 | 모듈이 변경돼야 할 이유는 하나 | 갓 파일 분해 캠페인(D-080/D-084/D-085): 핸들러는 도메인별 모듈 + 자기 라우트(`routes()`)만 소유, 순수 규칙은 `domain/`, 유스케이스는 `application/`, SQL은 `infrastructure/`로 각자 분리. 미들웨어·가드는 보안만, 핸들러는 요청/응답만 | ✅ |
| **OCP** 개방-폐쇄 | 수정 없이 확장 | 파생 사이트는 코어 무수정 — `SiteHooks`(라우트/DB/시간별 훅) + 템플릿 오버레이(D-031) + 테마/스킨 패키지(D-066). 새 관리 권한은 `caps` 마커 타입 추가만(guard.rs 매크로) | ✅ |
| **LSP** 리스코프 치환 | 구현체를 바꿔도 계약 유지 | `LogMailer`↔`SmtpMailer`, `DisabledWriter`↔실제 AI 작가, `LocalFileStore`↔(추후 S3) — 폴백 구현체도 같은 시그니처·오류 계약을 지켜 호출부 분기 없음(`is_enabled()`로만 가용성 노출) | ✅ |
| **ISP** 인터페이스 분리 | 안 쓰는 메서드에 의존 강제 금지 | 트레이트를 작게 유지 — `Mailer`(send/is_enabled), `FileStore`(save/read/delete/copy), `AiWriter`(generate). `SiteHooks`는 전 메서드 기본 구현이라 필요한 것만 재정의(D-031). 가드도 목적별 분리(`RequireCap`/`Staff`/`Member`) | ✅ |
| **DIP** 의존성 역전 | 상위 정책이 하위 구현에 의존하지 않음 | 핸들러/유스케이스는 추상에 의존: `Arc<dyn Mailer>`·`Arc<dyn FileStore>`(PSA), 리포지토리 포트(`ShopRepository` 등 트레이트)를 응용 층이 정의하고 인프라가 구현(포트-어댑터, D-035). 도메인 층은 프레임워크 무의존(§2.2) | ✅ |

### 3.2 기타 보편 원칙

- **결합도↓ 응집도↑** — 크레이트 경계(core/site)로 결합을 끊고, 모듈(handlers/entities/...)로 응집을 모은다.
- **관심사의 분리(SoC)** — 미들웨어(횡단)/핸들러(요청)/엔티티(데이터)의 분리. 로직 있는 컨텍스트는 표현/응용/도메인/인프라 4계층(D-035/D-036), 단순 CRUD는 의도적으로 핸들러 직결(과설계 방지).
- **DRY / KISS / YAGNI** — 단일 경로 강제(`points::give`, `auth::level_of`), 의존성 최소화(D-026), 현 규모에 맞는 단순함(예: 재귀 CTE 대신 DFS, UA 파싱 크레이트 대신 간이 분류).

---

## 4. 적용 현황과 단계 계획

| 원칙 | 상태 | 다음 행동 |
|---|---|---|
| AOP(미들웨어), POJO, CoC, OCP/확장, 하위 호환 | ✅ | 유지 |
| PSA — 메일 | ✅ (D-034) | — |
| DI — Mailer 주입 | ✅ (D-034) | — |
| 예외 변환(일관된 오류 계층) | ✅ (D-034) | 핸들러에서 의미 있는 곳에 점진 채택 |
| DDD 계층 + 값 객체/애그리거트(도메인 모델) | ✅(로직 컨텍스트) | 상점·댓글·글·포인트·회원 적용. 단순 CRUD는 의도적 미적용. 이행: [DDD-MIGRATION.md](DDD-MIGRATION.md) |
| 서비스/리포지토리 계층(SoC, 포트/어댑터) | ✅(로직 컨텍스트) | 상점·댓글·글·회원 핵심 유스케이스 domain/application/infrastructure 분리(D-035/D-036) |
| PSA — 파일 저장소(`FileStore`) | ✅ | D-082: `storage.rs` 트레이트(save/read/delete/copy) + LocalFileStore, `AppState.files` 주입, 호출부 8곳 이관 |
| 자동 테스트(코드 품질) + TDD | ✅ | 단위 100(도메인/유스케이스 포함) + 통합 51(전 기능) + Stop 훅 자동 실행. 도메인/유스케이스는 TDD(D-034~D-036) |
| 공개 API 폐기(deprecation) 정책 | ✅ | D-081: `#[deprecated]` 표시 후 한 버전 유예, SiteHooks 추가는 기본 구현 필수 — [DERIVED-SITES.md §4](DERIVED-SITES.md) |
| IoC/DI 잔여 위반 해소 | ✅ | D-090: AI 쿼터 `AppState.ai_quota` 주입(→ D-149 에서 DB 카운터로 대체, D-286 에서 필드 제거) / AI 한도·타임아웃·typst 경로 `Config`로 / 공유 `AppState.http` 클라이언트 — §5 |

> 원칙은 **점진 적용**한다. 동작하는 뼈대를 한 번에 갈아엎지 않고 컨텍스트 단위로 도입한다.
> 완료: 예외 변환·PSA(메일)·자동 테스트(D-034), DDD 계층+TDD 로직 컨텍스트 전체(D-035/D-036),
> PSA(파일 저장소, D-082), SiteHooks 폐기 정책(D-081) — **Phase 8 전 항목 완료**.
> 매 단계 `cargo test`로 검증하고 새 추상화를 도입할 때마다 이 표를 갱신한다.

---

## 5. 원칙 렌즈 점검 백로그 (2026-07-07, D-090) — 전 항목 해소 완료

IoC/DI/POJO/AOP/SOLID 관점으로 전수 점검한 결과. 도메인 층 순수성(POJO)·AOP·SOLID 대부분은
충족이었고, 남은 위반은 전부 **IoC/DI 계열** 3건이었다 — 같은 날 전부 수정(테스트 408건 그린).

| # | 위반(수정 전) | 원칙 | 수정 결과 |
|---|---|---|---|
| 1 | AI 사용량 쿼터가 **전역 싱글턴**(`OnceLock<Mutex<..>>`) — 같은 성격의 `waf_rate`/`login_throttle`은 AppState 주입인데 혼자 전역이라 비일관 + 테스트 격리 불가 | IoC/DI | ✅ `AiQuota` 구조체로 승격해 `AppState.ai_quota`로 주입 (LoginThrottle과 동형). 이후 D-149 가 `ai_usage_daily` DB 카운터로 대체했고 D-286 에서 유예 만료로 제거 |
| 2 | **요청 경로의 env 직접 읽기** — `AI_DAILY_LIMIT`(요청마다), `AI_TIMEOUT_SECS`(작가 생성마다), `TYPST_BIN`(발행마다). §2.1 규칙 위반 | IoC (CoC) | ✅ `Config.ai_daily_limit`/`ai_timeout_secs`/`typst_bin`으로 이동, 호출부는 `state.config`에서 읽음 (키는 `.env.example`에 기등재) |
| 3 | `reqwest::Client`를 **호출 지점마다 생성** — 소셜 로그인 콜백마다, AI 작가 생성마다 새 커넥션 풀 (Spring이라면 `RestTemplate` 빈 주입) | DI | ✅ `AppState.http` 공유 주입(`shared_http_client()` — **리다이렉트 추종 금지 기본**, SSRF 방어). 소셜/AI/웹훅/테마설치가 공용, 타임아웃은 요청별 `.timeout()`. AI 작가는 `writer_from_preset(preset, http, timeout)`으로 주입받음 |

**점검했지만 위반이 아닌 것 (의도된 트레이드오프)**:
- `application/merge_member.rs`의 포인트 직접 SQL — `points::give` 단일 경로의 명시 예외(트랜잭션 원자성, D-088에 기록).
- 기동 조립 코드의 env 읽기(`LOG_*`, `ADMIN_INITIAL_PASSWORD`, `SMTP_*`) — 컴포지션 루트라 §2.1 규칙상 허용.
- 대형 관리자 핸들러 파일(content.rs 등) — D-080 캠페인에서 도메인 응집 단위로 확정한 그룹 CRUD, 추가 분해는 과설계.
- 단순 CRUD의 핸들러 직결 — D-036의 의도된 결정(과설계 방지).
