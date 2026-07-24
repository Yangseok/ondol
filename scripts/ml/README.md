# scripts/ml — ML 분류 학습 파이프라인 (D-136 Phase 3)

이 CMS의 콘텐츠/회원 데이터를 학습해 스팸·어뷰저를 분류한다. **학습은 여기(Python), 추론은 Rust**
(`crates/ondol-core/src/domain/classify.rs`)에서 한다 — Rust는 학습 생태계가 약하기 때문(D-136).

의존성 없음(순수 파이썬 3). numpy/sklearn 불필요.

## 판정 방식은 3가지 — 관리자가 고른다

**관리자 ▸ AI 모델 관리 ▸ "콘텐츠 판정 방식"** 드롭다운에서 선택(site_setting `classify_method`, 기본 `off`).
정확도·비용·데이터유출 트레이드오프라 사용자 결정사항이다:

| 방식 | 정확도 | 비용 | 데이터유출 | 전제 |
|---|---|---|---|---|
| `off` | — | — | — | (판정 안 함, 기본) |
| `hashing` | 보통 | 무료 | 없음(오프라인) | `models/spam.json` (train_spam.py) |
| `embedding` | 높음 | 임베딩 호출 | 로컬이면 없음 | embedder 프리셋 + `models/spam_embed.json` (train_spam_embed.py) |
| `llm` | 최고 | 건당 과금 | API면 유출 | classify 프리셋 (학습 불요) |

`llm`은 학습이 필요 없다(프리셋만 배정). `hashing`/`embedding`은 아래 스크립트로 모델을 만든다.

## 구성

| 파일 | 역할 |
|---|---|
| `features.py` | 특징 추출 사양 — 문자 n-gram + FNV-1a 해싱. **Rust와 바이트 단위로 동일**(골든 테스트가 강제) |
| `sgd.py` | 순수 파이썬 로지스틱 회귀(SGD) + 평가 지표 |
| `gen_dummy.py` | 더미 라벨 데이터 생성 → `data/*.csv` |
| `train_spam.py` | 스팸 텍스트 분류기 학습 → `models/spam.json` |
| `train_signup.py` | 가입 위험(어뷰저) 표형 분류기 학습 → `models/signup_risk.json` |

`data/`·`models/`(리포 루트)는 산출물이라 `.gitignore` 대상. 스크립트만 커밋한다.

## 사용

```bash
cd scripts/ml
python3 gen_dummy.py        # 더미 데이터 생성 (실데이터 있으면 생략)

# 방식 1: 해싱 (오프라인, 의존성 0)
python3 train_spam.py       # 학습 + held-out 정확도 + models/spam.json
python3 train_signup.py     # 표형(가입위험) 학습 + models/signup_risk.json

# 방식 2: 임베딩 (embedder 엔드포인트 필요 — 로컬 ollama 또는 API)
EMBED_BASE_URL=http://localhost:11434/v1 EMBED_MODEL=nomic-embed-text \
  python3 train_spam_embed.py   # → models/spam_embed.json
```

앱은 `classify_method` 설정에 따라 해당 모델/프리셋으로 새 글을 판정한다.
**전제(모델 파일·프리셋)가 없으면 그 방식은 조용히 skip**(기본 OFF). 임베딩은 관리자에서 embedder 프리셋을
학습에 쓴 것과 **같은 base_url/model**로 배정해야 추론이 일치한다.

## 실데이터로 전환 (더미 → 운영)

Phase 0(D-136)가 `moderation_events`에 라벨을 축적한다. 충분히 쌓이면 더미 대신 이걸 CSV로 뽑아 학습한다:

```sql
-- 스팸(정답=1): 사람이 실제 조치했거나(확실) 관리자가 검토로 확정한 AI 플래그
SELECT 'spam' AS label, title || ' ' || body AS text
  FROM moderation_events
  WHERE action IN ('admin_delete','report_spam')   -- 사람 조치 = 확실한 정답
     OR review = 'confirmed'                         -- AI 플래그를 관리자가 "스팸 맞음"으로 확정
UNION ALL
-- 정상(정답=0): 기각된 신고 + "오탐"으로 검토된 AI 플래그
SELECT 'ham' AS label, title || ' ' || body
  FROM moderation_events
  WHERE action = 'report_dismiss' OR review = 'rejected';
```

> ⚠️ 미검토 AI 플래그(`ml_spam`/`llm_spam` with `review='pending'`)는 **라벨로 쓰지 않는다** — 모델 자신의
> 추측을 정답 삼으면 순환학습이 된다. 관리자 ▸ 판정 기록에서 검토를 거친 것(`confirmed`/`rejected`)만 정답이다.

이 결과를 `data/spam_dummy.csv` 형식(`label,text`)으로 저장 후 `train_spam.py`를 재실행하면 된다.

## 특징 파리티 (중요)

`features.py`의 상수(`DIM`/`NGRAM_MIN`/`NGRAM_MAX`)나 FNV-1a 로직을 바꾸면 **반드시**:
1. `crates/ondol-core/src/domain/classify.rs`의 대응 상수·`fnv1a_64`·`hashed_text_features`도 동일하게 수정
2. `cargo test -p ondol-core --lib fnv1a_matches_python_golden` 로 파리티 확인 (`python3 features.py` 출력과 대조)
3. 모델 재학습

## 업그레이드 경로

- **임베딩**: 문자 n-gram → 의미 임베딩(`ai.rs::embed`, pgvector). 뜻 기반 유사도로 정확도↑. Rust 추론은
  임베딩 호출(비동기)만 추가되고 선형 분류는 동일.
- **GBDT**: 표형(어뷰저·이상주문)은 선형 대신 그래디언트 부스팅이 정석. Rust 추론에 트리 순회 추가 필요.
