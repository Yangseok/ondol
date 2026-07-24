# ML 분류·탐지 — 구현 계획

> 상태: **계획(미구현)** · 작성 2026-07-24 · 확정 시 `docs/DECISIONS.md` D-136으로 기록
> 범위: 스팸, 악성글(신고), 사전 차단, 가입 시점 위험(어뷰저), 이상 주문 탐지, 자동 태깅 — **6개 유스케이스 전부**

이 문서는 "이 CMS의 데이터를 머신러닝으로 학습해 분류·탐지한다"를 실제로 착수하기 위한 계획이다.
핵심 결론을 먼저 못박는다: **모델이 아니라 라벨(정답 데이터)이 병목이고, 일부 라벨은 지금 삭제로 증발하고 있다.**
따라서 1순위는 모델 만들기가 아니라 **증발하는 라벨의 보존**이다.

---

## 0. 6개 유스케이스 카탈로그

여섯 가지를 하나의 표로 정렬한다. 이게 이 계획의 중심이다.

| # | 유스케이스 | 무엇을 맞히나 | 라벨 원천 | 라벨 보존 상태 | 입력 성격 | 계열 |
|---|---|---|---|---|---|---|
| A | **스팸 판별** | 글/댓글이 스팸인가 | 관리자 삭제 + `reports` | ❌ **하드 삭제로 증발** | 텍스트 | 텍스트 분류 |
| B | **악성글 탐지** | 신고당한 글/댓글이 실제 악성인가 | `reports.resolution` | △ 신고는 남으나 **결과 라벨 없음** | 텍스트 | 텍스트 분류 |
| C | **사전 차단** | 새 글을 게시 전에 막을까 | A·B와 동일(부정 라벨) | ❌ A와 동일 | 텍스트 | 텍스트 분류(A·B의 적용) |
| D | **가입 시점 위험(어뷰저)** | 이 가입자가 어뷰저가 될까 | `users.is_blocked`/`is_dormant`/`deleted_at` | ✅ **보존됨**(소프트 상태) | 표(구조화) | 표 형태 탐지 |
| E | **이상 주문 탐지** | 이 주문이 이상 거래인가 | `orders.status='cancelled'` 등 | ✅ **보존됨**(상태값) | 표(구조화) | 표 형태 탐지 |
| F | **자동 태깅** | 이 글의 카테고리는 | `boards`/`category`(사람이 고른 값) | ✅ **자연 라벨** | 텍스트 | 텍스트 분류(다중 클래스) |

### 두 가지 큰 함의

1. **보존이 급한 건 A·B·C(글/댓글)뿐이다.** D·E·F의 라벨은 이미 안전하게 남아있다.
   → 즉시 조치가 필요한 건 콘텐츠 조정 계열의 **Phase 0** 하나.
2. **모델 계열이 둘로 갈린다.**
   - **텍스트 분류(A·B·C·F)**: 글 내용이 입력. → 임베딩(의미 벡터) + 분류기.
   - **표 형태 탐지(D·E)**: 텍스트가 아니라 **숫자·범주 특징**이 입력(가입 후 경과시간, IP 재사용 횟수, 주문액, 배송지-결제지 불일치 등). → 임베딩이 아니라 **그래디언트 부스팅(예: 표 형태 이상탐지)**.
   두 계열은 같은 트레이트 뒤에 두되 내부 구현·학습 방식이 다르다.

---

## 1. 현황 실측 (2026-07-24, 코드 기준)

| 항목 | 실측 | 함의 |
|---|---|---|
| 글 삭제 | **하드 삭제** (`admin/content.rs:847` `DELETE FROM posts`) | A·B·C 라벨 증발 |
| `posts` 소프트삭제 컬럼 | 없음 | 삭제 이력 복구 불가 |
| `reports` | `reason`+`resolved: bool`, **결과 라벨 없음** | B의 라벨이 약함 |
| `users` | `is_blocked`·`is_dormant`·`deleted_at`·`level` **보존** | D 라벨 살아있음 |
| `orders` | `OrderStatus::Cancelled` 등 **상태 보존** | E 라벨 살아있음 |
| `boards`/`category` | 사람이 고른 값 | F 자연 라벨 |
| 비동기 인프라 | `book_jobs`(`kind`+워커) **있음** | 판정 큐 재사용 |
| AI 추상화 | `ai.rs` `AiWriter`(dyn 호환, `Disabled` 기본) **있음** | 분류기 트레이트 템플릿 |
| 프로젝트 성격 | 뼈대(D-026), 코어 수정 금지 | ML은 **트레이트 뒤 + 기본 OFF** |

---

## 2. 라벨이 전부다 — 원칙

"ML 학습"의 작업량 8할은 **정답 붙은 예시 모으기**다. 라벨 품질 등급:

- **강한 라벨**: 관리자 실제 조치(삭제·차단·환불). 신뢰도 최상.
  - A·C: 관리자 삭제 → **증발 중, 보존 최우선**
  - D: 차단·휴면 → 보존됨
  - E: 취소·환불 → 보존됨
- **약한 라벨**: 신고(B). 오신고·악의 신고 혼입 → 관리자 처리 결과를 붙여 강한 라벨로 승격.
- **자연 라벨**: 카테고리(F). 별도 수집 없이 그대로 정답.

---

## 3. 공통 아키텍처 — 하나의 트레이트, 두 계열

`ai.rs`의 `AiWriter`와 동일한 PSA(dyn 호환) 방식. 유스케이스가 6개라도 추상화는 두 개면 된다.

```rust
// domain 계층 — 순수, DB 무의존, TDD 대상 (D-035)

pub struct Verdict { pub label: String, pub score: f32, pub source: &'static str }

// 텍스트 계열 (A·B·C·F): 글 내용을 받는다
pub trait TextClassifier: Send + Sync {
    fn classify(&self, task: Task, text: &str) -> Result<Verdict, ClassifyError>;
}

// 표 계열 (D·E): 구조화 특징을 받는다
pub trait RiskScorer: Send + Sync {
    fn score(&self, task: Task, features: &Features) -> Result<Verdict, ClassifyError>;
}

pub enum Task { Spam, Toxicity, AutoTag, SignupRisk, OrderAnomaly }

// 구현체 (각 트레이트마다)
//   Disabled     — 항상 Uncertain (파생 사이트 기본값)
//   RuleBased    — 기존 금칙어·WAF·간단 규칙 위임 (텍스트 계열)
//   LlmZeroShot  — AiWriter 재사용, 라벨 0개로 판정 (텍스트 계열)
//   EmbeddingClf — 임베딩 + 경량 분류기 (텍스트 계열, 라벨 축적 후)
//   GbdtScorer   — 그래디언트 부스팅 (표 계열, 라벨 축적 후)
```

- 기본값 **`Disabled`** — 뼈대 성격(D-026)상 파생 사이트가 ML을 안 켤 수 있어야 함.
- 프로바이더 선택은 `.env`/`site_settings` (D-091 캡차 선택제와 동형).
- 비동기 판정은 `book_jobs` 워커 패턴 재사용(`kind='classify'`, `INSERT ... WHERE NOT EXISTS` 중복 방지).
- 판정 규칙·임계값은 `domain/` 순수 함수 → TDD(D-035/D-103). I/O(임베딩·모델 호출)는 infrastructure.

---

## 4. 단계별 계획 (유스케이스별 진입 시점 명시)

정확도 순서가 아니라 **필요한 라벨 수 순서**. 각 Phase가 어떤 유스케이스에 해당하는지 표기.

### Phase 0 — 라벨 보존 🚩 (A·B·C 전용, ML 아님, 최우선)

D·E·F는 라벨이 이미 보존되므로 **이 Phase가 필요 없다.** 오직 글/댓글 조정용.

- **관리자 조치 아카이브** `moderation_events` 신설:
  `target_kind`('post'|'comment'), `target_id`, `action`('delete'|'restore'|'dismiss'), `actor_id`,
  `snapshot`(삭제된 본문 텍스트), `reason`, `created_at`. 삭제 핸들러에서 **삭제 직전 적재**.
- **`reports.resolution` 추가**: `resolved: bool` → `'spam'|'dismissed'|'pending'`. B의 약한 라벨을 강한 라벨로 승격.
- 산출물: "본문 + 사람 판정"이 며칠~몇 주면 축적 → A·B·C의 Phase 3 학습 데이터.

### Phase 1 — 트레이트 자리 확보 (전 유스케이스, ML 아님) ✅ 완료

- `domain/classify.rs`: `TextClassifier`/`RiskScorer` 트레이트(dyn 호환) + `Disabled` + `RuleBased`.
- `RuleBased`는 기존 금칙어(`find_banned_word`, domain으로 이전)를 감싼 것 → 오늘도 스팸 1차 필터로 유용(A·C).
- 아직 핸들러에 배선하지 않음(자리만 확보). 실제 판정 호출은 Phase 2에서.

### Phase 2 — LLM 제로샷 "기록만" (A 스팸, 라벨 0개로 시작) ✅ 완료(A)

- 관리자 AI 용도 `classify` 추가 → 로컬/API 프리셋 배정(기본 미배정=OFF, D-071 재사용).
- 글 작성 후 `tokio::spawn` best-effort로 `moderation::classify_and_record` 호출: `AiWriter`로 spam/ham 판정
  (`domain/classify.rs`의 순수 프롬프트·파서). **차단하지 않고** 플래그 시에만 `moderation_events(action='llm_spam')` 기록.
- 목적: (a) 실전 판정 관찰, (b) 이 판정이 곧 Phase 3 라벨 후보. 로컬 LLM 사용 시 데이터 미유출.
- **잔여**: B(악성/댓글)·F(자동 태깅)로 확장은 같은 서비스에 Task 분기 추가하면 됨(프롬프트만 교체).
- **D·E는 Phase 2 없음** — LLM 제로샷은 표 형태 이상탐지에 부적합. 라벨이 이미 있으니 바로 Phase 3.

### Phase 3 — 실모델 학습 (계열별로 갈림) ⭐ 실용 최적점 ✅ 완료(레퍼런스)

**레퍼런스 구현 = 문자 n-gram 해싱 + 로지스틱 회귀.** 외부 임베딩/GPU 없이 오프라인·재현 가능하고,
Rust 추론이 동기·네트워크 무의존이라 기존 `TextClassifier`/`RiskScorer`에 그대로 맞음. 임베딩·GBDT는 후속 업그레이드.

- **학습(Python, `scripts/ml/`)**: 순수 파이썬(numpy/sklearn 불필요). `gen_dummy.py`(더미) → `train_spam.py`/
  `train_signup.py` → `models/*.json`(계수). held-out 정확도 출력. 실데이터 전환은 `moderation_events`를 CSV로
  뽑아 교체(README의 SQL).
- **추론(Rust, `domain/classify.rs`)**: `LinearModel`(JSON 로드) + `LinearTextClassifier`(텍스트) +
  `LinearRiskScorer`(표형). **FNV-1a를 Python과 바이트 단위 동일**하게 구현 + 골든 테스트로 강제.
- **판정 방식은 3종 중 관리자가 선택**(정확도·비용·데이터유출 트레이드오프 = 사용자 결정사항, site_setting
  `classify_method`, 기본 off, 캡차 선택제 D-091과 동형):
  - `hashing`: 로컬 해싱 모델(무료·오프라인·미유출) — `models/spam.json`
  - `embedding`: 의미 임베딩+분류기(정확도↑) — embedder 프리셋 + `models/spam_embed.json`, `train_spam_embed.py`
  - `llm`: LLM 제로샷(가장 똑똑·건당 과금) — classify 프리셋(학습 불요)
  `moderation::classify_and_record`가 설정에 따라 분기하고, 전제(모델·프리셋)가 없으면 조용히 skip.
  관리자 ▸ AI 모델 관리에 드롭다운. `ML_MODEL_DIR`(기본 `models/`).
- **텍스트 계열(A·B·C·F)**: 해싱+로지스틱. 부산물로 임베딩(pgvector, 개발 DB에 준비됨) 업그레이드 시 유사글/중복도 무료.
- **표 계열(D 가입위험) 라이브 배선 완료**: 가입 직후 `score_signup_and_record` — 가입 시점 신원 특징
  (이메일 일회용 도메인·숫자비율·길이, 아이디 숫자비율·길이)으로 `signup_risk.json` 점수 → 플래그 시
  `moderation_events(action='ml_risk')` 기록, 검토 화면 표시. `signup` on/off 토글(기본 off). `train_signup.py`.
  IP 재사용 신호는 signup_ip 컬럼 필요로 후속. **E(이상 주문)는 같은 메커니즘으로 확장 가능(미배선).**
  GBDT가 표형 정석이나 레퍼런스는 선형모델로 통일.

### Phase 4 — 파인튜닝 (거의 안 씀)

Phase 3로도 부족함이 **데이터로 확인됐을 때만**. 라벨 수천~수만 + GPU + 비용. 대부분 과함. 선택지로만 존재.

---

## 5. Rust 제약 — 학습과 추론의 경계

Rust는 **학습** 생태계가 약하다. 억지로 Rust에서 학습하지 않는다.

| | 도구 | 위치 | 실행 |
|---|---|---|---|
| **학습(오프라인)** | Python | `scripts/ml/` (배포 밖) | 수동/주기. PostgreSQL에서 라벨 추출 → 모델 산출물 생성 |
| **추론(온라인)** | Rust | `crates/ondol-core/src/` | 요청/워커 중. 산출물 로드해 판정 |

- 로지스틱 회귀·GBDT 추론은 가벼운 수치 연산 → Rust 의존성 최소.
  계수/트리를 JSON 등으로 내보내 `domain/` **순수 함수**로 두면 D-035 TDD에 부합.
- 임베딩 추론만 별도 결정: 로컬 임베딩 모델을 Rust에서 직접 돌릴지, 사이드카로 뺄지는 Phase 3 진입 시.

---

## 6. 결정 사항 (2026-07-24 확정)

1. **Phase 0(A·B·C 라벨 보존) 즉시 구현** ✅ — ML 무관, 미룰수록 라벨 증발. 지금 착수.
2. **우선순위는 위임** — 아래 착수 순서(§7)를 따른다.
3. **로컬 + API 모두 호환** ✅ — 그리고 **이미 충족됨**. D-071의 프리셋/용도 시스템을 그대로 재사용한다:
   - `ai_presets`(provider/model/키) + `ai_assignments`(purpose→preset) 구조가 이미 존재.
   - `writer_from_preset()`이 **로컬(빈 키 → ollama)과 API(anthropic/openai)를 이미 분기 처리** → 3번 요구 구조적으로 충족.
   - 용도(purpose) 화이트리스트: `handlers/ai/models.rs`에 `studio|admin_assist|embedder|…`. **여기에 `classify`(텍스트 판정용) 한 줄 추가 + 템플릿 셀렉트 하나**면 관리자 UI에서 로컬/API 프리셋을 골라 배정 가능.
   - **`embedder` 용도는 이미 존재** → Phase 3 임베딩 단계는 관리자 UI 자리가 준비돼 있음.
   - 결론: **새 관리자 UI를 만들 필요 없음.** 기존 "AI 모델 관리" 화면에 용도 항목만 추가.

---

## 7. 권장 착수 순서

1. **Phase 0** — `moderation_events` + `reports.resolution`. (A·B·C 라벨 증발 차단)
2. **Phase 1** — `TextClassifier`/`RiskScorer` 트레이트 + `Disabled`/`RuleBased`. (전 유스케이스 자리 확보)
3. **Phase 2** — `LlmZeroShot` 잡 큐로 A·B·F **기록만**. 동시에 D·E는 보존된 라벨로 Phase 3 파일럿.
4. 2~4주 후 — 축적된 판정 vs 관리자 실제 조치 비교 → 유스케이스별 **Phase 3 진입을 데이터로 결정**.

---

## 부록 — 실측 근거 파일

- 하드 삭제(A·B·C 라벨 증발): `crates/ondol-core/src/handlers/admin/content.rs:847`
- 신고 스키마(B): `crates/ondol-core/src/entities/reports.rs`
- 회원 상태(D): `crates/ondol-core/src/entities/users.rs` (`is_blocked`/`is_dormant`/`deleted_at`)
- 주문 상태(E): `crates/ondol-core/src/domain/order.rs` (`OrderStatus::Cancelled`)
- 잡 큐 패턴: `crates/ondol-core/src/book/mod.rs` (`book_jobs`, `kind`)
- PSA 트레이트 템플릿: `crates/ondol-core/src/ai.rs` (`AiWriter`, `Disabled`)
- 결정 기록 규약: `docs/DECISIONS.md` (다음 번호 D-136)
