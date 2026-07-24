//! 콘텐츠 분류·위험 탐지 추상화 — ML Phase 1 (D-136 후속).
//!
//! `ai.rs`의 [`AiWriter`](crate::ai::AiWriter)와 동일한 PSA 방식(dyn 호환, async 미사용)으로
//! 판정기의 **자리**를 확보한다. Phase 1은 규칙 기반·비활성 구현만 두고, LLM 제로샷(Phase 2)·
//! 임베딩/GBDT(Phase 3)는 같은 트레이트 뒤에 나중에 추가한다.
//!
//! 두 계열로 나뉜다(상세는 `docs/ML-CONTENT-CLASSIFICATION.md`):
//! - [`TextClassifier`] — 글 내용을 받는다(스팸·악성·자동태깅).
//! - [`RiskScorer`] — 구조화 특징을 받는다(가입 위험·이상 주문).
//!
//! 순수(DB 무의존)라 단위 테스트 대상이다(D-035/D-103).
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

/// 판정 대상 작업. 하나의 판정기가 작업별로 다르게 동작할 수 있도록 넘긴다.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Task {
    Spam,
    Toxicity,
    AutoTag,
    SignupRisk,
    OrderAnomaly,
}

/// 판정 라벨. 다중 클래스(자동 태깅)는 [`Verdict::detail`]에 범주를 담는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Label {
    /// 플래그됨(스팸·악성·고위험). 차단/검토 후보.
    Flagged,
    /// 정상.
    Clean,
    /// 판단 불가(비활성·근거 부족) — 절대 차단하지 말 것.
    Uncertain,
}

/// 판정 결과. `score`는 0.0~1.0 신뢰도, `source`는 어느 구현이 냈는지, `detail`은 근거/범주.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub label: Label,
    pub score: f32,
    pub source: &'static str,
    pub detail: String,
}

impl Verdict {
    pub fn uncertain(source: &'static str) -> Self {
        Verdict { label: Label::Uncertain, score: 0.0, source, detail: String::new() }
    }
    pub fn flagged(source: &'static str, score: f32, detail: impl Into<String>) -> Self {
        Verdict { label: Label::Flagged, score, source, detail: detail.into() }
    }
    pub fn clean(source: &'static str) -> Self {
        Verdict { label: Label::Clean, score: 0.0, source, detail: String::new() }
    }
    /// 이 판정이 차단/검토를 유발하는가(플래그됨만 true).
    pub fn is_flagged(&self) -> bool {
        self.label == Label::Flagged
    }
}

/// 판정 실패(모델 호출 오류 등). Phase 1 구현은 실패하지 않지만, 이후 LLM/임베딩 구현이 쓴다.
#[derive(Debug)]
pub enum ClassifyError {
    Unavailable,
    Backend(String),
}

impl fmt::Display for ClassifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClassifyError::Unavailable => write!(f, "classifier unavailable"),
            ClassifyError::Backend(m) => write!(f, "classifier backend error: {m}"),
        }
    }
}
impl std::error::Error for ClassifyError {}

/// 텍스트 계열 판정기(스팸·악성·자동태깅). dyn 호환.
pub trait TextClassifier: Send + Sync {
    fn classify(&self, task: Task, text: &str) -> Result<Verdict, ClassifyError>;
}

/// 표 계열 위험 점수기(가입 위험·이상 주문). dyn 호환.
pub trait RiskScorer: Send + Sync {
    fn score(&self, task: Task, features: &Features) -> Result<Verdict, ClassifyError>;
}

/// 표 계열 입력 — 숫자 특징 모음(가입 경과초·IP 재사용 횟수·주문액 등). 범용 맵으로 두어
/// 도메인별 특징을 Phase 3에서 자유롭게 채운다(투기적 필드 미리 두지 않음).
#[derive(Clone, Debug, Default)]
pub struct Features {
    pub numeric: BTreeMap<String, f64>,
}

impl Features {
    pub fn get(&self, key: &str) -> Option<f64> {
        self.numeric.get(key).copied()
    }
    pub fn set(&mut self, key: impl Into<String>, value: f64) -> &mut Self {
        self.numeric.insert(key.into(), value);
        self
    }
}

/// 비활성 판정기 — 항상 Uncertain. 파생 사이트 기본값(뼈대 성격 D-026). AiWriter::Disabled과 동형.
pub struct Disabled;

impl TextClassifier for Disabled {
    fn classify(&self, _task: Task, _text: &str) -> Result<Verdict, ClassifyError> {
        Ok(Verdict::uncertain("disabled"))
    }
}
impl RiskScorer for Disabled {
    fn score(&self, _task: Task, _features: &Features) -> Result<Verdict, ClassifyError> {
        Ok(Verdict::uncertain("disabled"))
    }
}

/// 규칙 기반 텍스트 판정기 — 기존 금칙어 목록에 위임(오늘도 동작하는 1차 필터).
/// 스팸/악성만 의미 있고, 자동 태깅은 규칙으로 못 하므로 Uncertain.
pub struct RuleBased {
    /// 쉼표 구분 금칙어(site_settings의 banned_words와 동일 포맷).
    pub banned_csv: String,
}

impl RuleBased {
    pub fn new(banned_csv: impl Into<String>) -> Self {
        RuleBased { banned_csv: banned_csv.into() }
    }
}

impl TextClassifier for RuleBased {
    fn classify(&self, task: Task, text: &str) -> Result<Verdict, ClassifyError> {
        match task {
            Task::Spam | Task::Toxicity => match find_banned_word(&self.banned_csv, &[text]) {
                Some(word) => Ok(Verdict::flagged("rule", 1.0, word)),
                None => Ok(Verdict::clean("rule")),
            },
            // 규칙만으론 범주 분류 불가 → 상위 계층이 다른 구현으로 폴백.
            Task::AutoTag => Ok(Verdict::uncertain("rule")),
            // 표 계열 작업을 텍스트 판정기에 물으면 판단 불가.
            Task::SignupRisk | Task::OrderAnomaly => Ok(Verdict::uncertain("rule")),
        }
    }
}

// ----- LLM 제로샷 판정 (Phase 2) — 프롬프트·응답 파싱은 순수, 실제 호출은 서비스 계층 -----
//
// AiWriter는 비동기 I/O라 위 동기 트레이트로 감싸지 않는다. 대신 프롬프트 구성과 응답→Verdict
// 파싱만 도메인 순수 함수로 두어 단위 테스트하고, 네트워크 호출은 moderation::classify_and_record가 한다.

/// 스팸 제로샷 판정 시스템 프롬프트. 한 단어(spam/ham) 응답을 강제한다. AI 집필 언어와 무관하게
/// 라벨은 영어 고정(파싱 안정성). 대상 언어는 무엇이든 판정 가능.
pub fn spam_system_prompt() -> &'static str {
    "You are a spam classifier for a community website. \
     Read the user's post and reply with EXACTLY one word: \
     \"spam\" if it is spam, advertising, or malicious; otherwise \"ham\". \
     No explanation, no punctuation."
}

/// LLM 응답(한 단어 기대, generate가 이미 <think> 제거)을 Verdict로. 애매하면 Uncertain(차단 안 함).
pub fn parse_spam_verdict(response: &str) -> Verdict {
    let head: String = response.trim().to_lowercase().chars().take(24).collect();
    let says_ham = head.starts_with("ham")
        || head.starts_with("ok")
        || head.contains("not spam")
        || head.contains("no spam")
        || head.contains("clean")
        || head.contains("normal");
    let says_spam = head.starts_with("spam") || (head.contains("spam") && !says_ham);
    if says_spam && !says_ham {
        Verdict::flagged("llm", 0.8, "llm:spam")
    } else if says_ham {
        Verdict::clean("llm")
    } else {
        Verdict::uncertain("llm")
    }
}

// ----- 가입 위험(어뷰저) 특징 추출 (Phase 3 표 계열) — 가입 시점 신원(이메일·아이디)만 사용 -----
// `scripts/ml/gen_dummy.identity_features`와 동일 계산. IP 기반 신호는 signup_ip 컬럼 필요로 후속.

const DISPOSABLE_DOMAINS: &[&str] = &[
    "mailinator.com",
    "guerrillamail.com",
    "10minutemail.com",
    "tempmail.com",
    "throwaway.email",
    "yopmail.com",
];

fn digit_ratio(s: &str) -> f64 {
    let n = s.chars().count();
    if n == 0 {
        return 0.0;
    }
    let d = s.chars().filter(|c| c.is_ascii_digit()).count();
    d as f64 / n as f64
}

/// 가입 시점 신원 특징(이메일·아이디 문자열만). 표 계열 위험 모델(signup_risk.json)의 입력.
/// Python 학습 데이터와 특징명·계산이 동일해야 한다(score_tabular가 이름으로 정렬).
pub fn signup_features(username: &str, email: &str) -> Features {
    let (local, domain) = email.rsplit_once('@').unwrap_or((email, ""));
    let mut f = Features::default();
    let disposable = DISPOSABLE_DOMAINS.contains(&domain.to_lowercase().as_str());
    f.set("disposable_email", if disposable { 1.0 } else { 0.0 });
    f.set("email_digit_ratio", digit_ratio(local));
    f.set("email_local_len", local.chars().count() as f64);
    f.set("username_digit_ratio", digit_ratio(username));
    f.set("username_len", username.chars().count() as f64);
    f
}

/// 이상 주문(사기 의심) 특징. 주문 시점 계산 가능한 신호. `scripts/ml/gen_dummy.ORDER_FEATURES`와 동일 특징명.
pub fn order_features(
    order_total: f64,
    account_age_days: f64,
    item_count: f64,
    orders_prior: f64,
) -> Features {
    let mut f = Features::default();
    f.set("order_total", order_total);
    f.set("account_age_days", account_age_days);
    f.set("item_count", item_count);
    f.set("orders_prior", orders_prior);
    f
}

/// 쉼표 구분 금칙어 목록에서 `texts` 중 하나라도 포함하는 첫 단어를 찾는다(대소문자 무시).
/// 콘텐츠 분류의 도메인 규칙 → 여기(domain)에 둔다. 핸들러는 재수출본을 쓴다(D-084 단일 경로).
pub fn find_banned_word(banned_csv: &str, texts: &[&str]) -> Option<String> {
    for word in banned_csv.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let lower = word.to_lowercase();
        if texts.iter().any(|t| t.to_lowercase().contains(&lower)) {
            return Some(word.to_string());
        }
    }
    None
}

// ----- 선형 모델 추론 (Phase 3) — Python(scripts/ml)이 학습해 낸 계수를 로드해 판정 -----
//
// 특징 추출은 Python과 **바이트 단위로 동일**해야 한다(FNV-1a 골든 테스트가 강제). 추론은 순수·동기·
// 네트워크 무의존 → 위 TextClassifier/RiskScorer 트레이트에 그대로 맞는다. 학습은 Rust에서 하지 않는다(D-136).

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = FNV_OFFSET;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

fn sigmoid(z: f64) -> f64 {
    if z >= 0.0 {
        1.0 / (1.0 + (-z).exp())
    } else {
        let e = z.exp();
        e / (1.0 + e)
    }
}

/// 텍스트 → {버킷: 카운트}. `scripts/ml/features.py`와 동일 사양(소문자·문자 n-gram·FNV-1a %dim).
pub fn hashed_text_features(
    text: &str,
    dim: usize,
    ngram_min: usize,
    ngram_max: usize,
) -> BTreeMap<usize, f64> {
    let mut feats: BTreeMap<usize, f64> = BTreeMap::new();
    if dim == 0 {
        return feats;
    }
    let lower = text.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    for n in ngram_min..=ngram_max {
        if chars.len() < n {
            continue;
        }
        for i in 0..=(chars.len() - n) {
            let gram: String = chars[i..i + n].iter().collect();
            let bucket = (fnv1a_64(gram.as_bytes()) % dim as u64) as usize;
            *feats.entry(bucket).or_insert(0.0) += 1.0;
        }
    }
    feats
}

fn default_threshold() -> f64 {
    0.5
}

/// 학습된 선형 모델(로지스틱 회귀 계수). `scripts/ml/train_*.py`가 JSON으로 내보낸다.
/// 텍스트('text': 해싱 특징) / 표('tabular': 표준화된 명명 특징) 둘 다 같은 구조로 담는다.
#[derive(Clone, Debug, Deserialize)]
pub struct LinearModel {
    pub kind: String,
    pub featurizer: String, // "text" | "tabular"
    #[serde(default)]
    pub dim: usize,
    #[serde(default)]
    pub ngram_min: usize,
    #[serde(default)]
    pub ngram_max: usize,
    #[serde(default)]
    pub feature_names: Vec<String>,
    #[serde(default)]
    pub means: Vec<f64>,
    #[serde(default)]
    pub stds: Vec<f64>,
    pub bias: f64,
    #[serde(default = "default_threshold")]
    pub threshold: f64,
    pub weights: Vec<f64>,
}

impl LinearModel {
    pub fn from_json(s: &str) -> Result<Self, ClassifyError> {
        serde_json::from_str(s).map_err(|e| ClassifyError::Backend(e.to_string()))
    }

    /// 파일에서 로드. 없거나 파싱 실패면 None(분류기 비활성 → 상위는 폴백/skip).
    pub fn load(path: &Path) -> Option<Self> {
        let s = std::fs::read_to_string(path).ok()?;
        Self::from_json(&s).ok()
    }

    /// 텍스트 확률(0~1). featurizer가 text가 아니면 의미 없음(0 반환).
    pub fn score_text(&self, text: &str) -> f64 {
        let feats = hashed_text_features(text, self.dim, self.ngram_min, self.ngram_max);
        let mut z = self.bias;
        for (i, v) in feats {
            if let Some(w) = self.weights.get(i) {
                z += w * v;
            }
        }
        sigmoid(z)
    }

    /// 임베딩(밀집 벡터) 확률(0~1). featurizer="embedding" 모델용. means/stds 있으면 표준화 후 내적.
    pub fn score_vector(&self, v: &[f32]) -> f64 {
        let mut z = self.bias;
        for (i, w) in self.weights.iter().enumerate() {
            let mut x = v.get(i).copied().unwrap_or(0.0) as f64;
            if let (Some(&m), Some(&s)) = (self.means.get(i), self.stds.get(i)) {
                if s != 0.0 {
                    x = (x - m) / s;
                }
            }
            z += w * x;
        }
        sigmoid(z)
    }

    /// 표 형태 확률(0~1). 학습 때의 mean/std로 표준화 후 내적.
    pub fn score_tabular(&self, features: &Features) -> f64 {
        let mut z = self.bias;
        for (i, name) in self.feature_names.iter().enumerate() {
            let raw = features.get(name).unwrap_or(0.0);
            let mean = self.means.get(i).copied().unwrap_or(0.0);
            let std = self.stds.get(i).copied().unwrap_or(1.0);
            let x = if std != 0.0 { (raw - mean) / std } else { 0.0 };
            z += self.weights.get(i).copied().unwrap_or(0.0) * x;
        }
        sigmoid(z)
    }

    fn verdict(&self, p: f64) -> Verdict {
        // source는 &'static str이라 kind별 분기(모델 kind는 detail에 담는다).
        if p >= self.threshold {
            Verdict::flagged("linear", p as f32, format!("{}:{:.2}", self.kind, p))
        } else {
            Verdict::clean("linear")
        }
    }
}

/// 학습된 선형 모델을 텍스트 판정기로. 스팸/악성만 의미(다른 작업은 Uncertain).
pub struct LinearTextClassifier {
    pub model: LinearModel,
}

impl TextClassifier for LinearTextClassifier {
    fn classify(&self, task: Task, text: &str) -> Result<Verdict, ClassifyError> {
        match task {
            Task::Spam | Task::Toxicity => Ok(self.model.verdict(self.model.score_text(text))),
            _ => Ok(Verdict::uncertain("linear")),
        }
    }
}

/// 학습된 선형 모델을 표 형태 위험 점수기로(가입 위험·이상 주문).
pub struct LinearRiskScorer {
    pub model: LinearModel,
}

impl RiskScorer for LinearRiskScorer {
    fn score(&self, task: Task, features: &Features) -> Result<Verdict, ClassifyError> {
        match task {
            Task::SignupRisk | Task::OrderAnomaly => {
                Ok(self.model.verdict(self.model.score_tabular(features)))
            }
            _ => Ok(Verdict::uncertain("linear")),
        }
    }
}

/// 텍스트 다중 클래스 모델(자동 태깅) — one-vs-rest 로지스틱. `scripts/ml/train_autotag.py` 산출.
/// 특징 추출은 스팸과 동일(해싱). 추론은 최고 점수 클래스 선택.
#[derive(Clone, Debug, Deserialize)]
pub struct MultiClassTextModel {
    pub kind: String,
    pub dim: usize,
    pub ngram_min: usize,
    pub ngram_max: usize,
    pub labels: Vec<String>,
    pub biases: Vec<f64>,
    pub weights: Vec<Vec<f64>>,
}

impl MultiClassTextModel {
    pub fn from_json(s: &str) -> Result<Self, ClassifyError> {
        serde_json::from_str(s).map_err(|e| ClassifyError::Backend(e.to_string()))
    }

    pub fn load(path: &Path) -> Option<Self> {
        Self::from_json(&std::fs::read_to_string(path).ok()?).ok()
    }

    /// 최고 점수 (라벨, 확률). 라벨 없거나 가중치 불일치면 None.
    pub fn predict_top(&self, text: &str) -> Option<(String, f32)> {
        if self.labels.is_empty() {
            return None;
        }
        let feats = hashed_text_features(text, self.dim, self.ngram_min, self.ngram_max);
        let mut best: Option<(String, f32)> = None;
        for (i, label) in self.labels.iter().enumerate() {
            let w = self.weights.get(i)?;
            let mut z = self.biases.get(i).copied().unwrap_or(0.0);
            for (&b, &v) in &feats {
                if let Some(wi) = w.get(b) {
                    z += wi * v;
                }
            }
            let p = sigmoid(z) as f32;
            if best.as_ref().map(|(_, bp)| p > *bp).unwrap_or(true) {
                best = Some((label.clone(), p));
            }
        }
        best
    }
}

/// 스팸 판정 방식 — 관리자가 고른다(site_settings `classify_method`). 정확도·비용·데이터유출 트레이드오프.
/// - `Off`: 판정 안 함(기본).
/// - `Hashing`: 로컬 문자 n-gram + 로지스틱(무료·오프라인·데이터 미유출). `models/spam.json` 필요.
/// - `Embedding`: 의미 임베딩 + 로지스틱(정확도↑). embedder 프리셋 + `models/spam_embed.json` 필요.
/// - `Llm`: LLM 제로샷(가장 똑똑·건당 과금·학습 불요). classify 프리셋 필요.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ClassifyMethod {
    Off,
    Hashing,
    Embedding,
    Llm,
}

impl ClassifyMethod {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "hashing" => Self::Hashing,
            "embedding" => Self::Embedding,
            "llm" => Self::Llm,
            _ => Self::Off,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Hashing => "hashing",
            Self::Embedding => "embedding",
            Self::Llm => "llm",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_banned_word_case_insensitive() {
        assert_eq!(find_banned_word("스팸,광고", &["이건 광고입니다"]), Some("광고".to_string()));
        assert_eq!(find_banned_word("Spam", &["this is SPAM!"]), Some("Spam".to_string()));
        assert_eq!(find_banned_word("스팸", &["정상 글"]), None);
        assert_eq!(find_banned_word("", &["아무거나"]), None);
    }

    #[test]
    fn disabled_is_always_uncertain_and_never_blocks() {
        let d = Disabled;
        let v = TextClassifier::classify(&d, Task::Spam, "비아그라 최저가").unwrap();
        assert_eq!(v.label, Label::Uncertain);
        assert!(!v.is_flagged());
        let r = RiskScorer::score(&d, Task::SignupRisk, &Features::default()).unwrap();
        assert_eq!(r.label, Label::Uncertain);
    }

    #[test]
    fn rulebased_flags_banned_spam() {
        let c = RuleBased::new("비아그라,카지노");
        let v = c.classify(Task::Spam, "비아그라 팝니다").unwrap();
        assert!(v.is_flagged());
        assert_eq!(v.detail, "비아그라");
        assert_eq!(v.source, "rule");
    }

    #[test]
    fn rulebased_clean_when_no_banned_word() {
        let c = RuleBased::new("비아그라,카지노");
        let v = c.classify(Task::Spam, "오늘 회의 정리 공유합니다").unwrap();
        assert_eq!(v.label, Label::Clean);
        assert!(!v.is_flagged());
    }

    #[test]
    fn rulebased_cannot_autotag_or_score_tabular() {
        let c = RuleBased::new("스팸");
        assert_eq!(c.classify(Task::AutoTag, "무엇이든").unwrap().label, Label::Uncertain);
        assert_eq!(c.classify(Task::SignupRisk, "무엇이든").unwrap().label, Label::Uncertain);
    }

    #[test]
    fn parse_spam_verdict_reads_one_word() {
        assert!(parse_spam_verdict("spam").is_flagged());
        assert!(parse_spam_verdict("Spam.").is_flagged());
        assert_eq!(parse_spam_verdict("ham").label, Label::Clean);
        assert_eq!(parse_spam_verdict("HAM").label, Label::Clean);
    }

    #[test]
    fn parse_spam_verdict_handles_negation_and_garbage() {
        // "not spam"을 스팸으로 오판하지 않는다.
        assert_eq!(parse_spam_verdict("This is not spam").label, Label::Clean);
        // 알 수 없는 응답은 Uncertain(차단 안 함).
        assert_eq!(parse_spam_verdict("hmm, maybe?").label, Label::Uncertain);
        assert_eq!(parse_spam_verdict("").label, Label::Uncertain);
    }

    #[test]
    fn features_get_set() {
        let mut f = Features::default();
        f.set("signup_age_sec", 30.0).set("ip_reuse", 5.0);
        assert_eq!(f.get("signup_age_sec"), Some(30.0));
        assert_eq!(f.get("missing"), None);
    }

    // 아래 골든값은 `python3 scripts/ml/features.py` 출력과 동일해야 한다(Python↔Rust 특징 파리티).
    #[test]
    fn fnv1a_matches_python_golden() {
        assert_eq!(fnv1a_64(b""), 14695981039346656037);
        assert_eq!(fnv1a_64("spam".as_bytes()), 10051397858587626440);
        assert_eq!(fnv1a_64("비아그라".as_bytes()), 7201491104155111071);
        assert_eq!(fnv1a_64("hello world".as_bytes()), 8618312879776256743);
    }

    #[test]
    fn hashed_features_match_python_buckets() {
        // "spam" → 3-gram "spa","pam" + 4-gram "spam" = 3개 버킷, 각 카운트 1.
        let f = hashed_text_features("spam", 4096, 3, 4);
        assert_eq!(f.len(), 3);
        assert_eq!(f.get(&373), Some(&1.0));
        assert_eq!(f.get(&453), Some(&1.0));
        assert_eq!(f.get(&3016), Some(&1.0));
    }

    #[test]
    fn linear_text_classifier_uses_weights() {
        // spam의 버킷 373에 큰 양의 가중치 → "spam"은 플래그, 무관 텍스트는 clean.
        let mut w = vec![0.0f64; 4096];
        w[373] = 5.0;
        let model = LinearModel {
            kind: "spam".into(),
            featurizer: "text".into(),
            dim: 4096,
            ngram_min: 3,
            ngram_max: 4,
            feature_names: vec![],
            means: vec![],
            stds: vec![],
            bias: -1.0,
            threshold: 0.5,
            weights: w,
        };
        let c = LinearTextClassifier { model };
        assert!(c.classify(Task::Spam, "spam").unwrap().is_flagged());
        assert_eq!(c.classify(Task::Spam, "무관한 정상 문장").unwrap().label, Label::Clean);
        // 텍스트 판정기는 표 작업엔 Uncertain.
        assert_eq!(c.classify(Task::SignupRisk, "x").unwrap().label, Label::Uncertain);
    }

    #[test]
    fn score_vector_dots_embedding_weights() {
        // featurizer=embedding: 3차원 벡터, 표준화 없음.
        let model = LinearModel {
            kind: "spam".into(),
            featurizer: "embedding".into(),
            dim: 0,
            ngram_min: 0,
            ngram_max: 0,
            feature_names: vec![],
            means: vec![],
            stds: vec![],
            bias: 0.0,
            threshold: 0.5,
            weights: vec![2.0, -2.0, 0.0],
        };
        // [1,0,9] → z=2>0 → 플래그, [0,1,9] → z=-2<0 → clean.
        assert!(model.verdict(model.score_vector(&[1.0, 0.0, 9.0])).is_flagged());
        assert_eq!(model.verdict(model.score_vector(&[0.0, 1.0, 9.0])).label, Label::Clean);
    }

    #[test]
    fn signup_features_match_identity_spec() {
        let f = signup_features("bob", "bob@gmail.com");
        assert_eq!(f.get("disposable_email"), Some(0.0));
        assert_eq!(f.get("email_local_len"), Some(3.0));
        assert_eq!(f.get("username_digit_ratio"), Some(0.0));
        assert_eq!(f.get("username_len"), Some(3.0));
        // 어뷰저스러운 신원: 일회용 도메인 + 숫자 많은 아이디.
        let f2 = signup_features("xk9284", "xk9284@mailinator.com");
        assert_eq!(f2.get("disposable_email"), Some(1.0));
        assert!(f2.get("username_digit_ratio").unwrap() > 0.5);
        // '@' 없는 값도 크래시 없이 처리.
        let f3 = signup_features("nouser", "noatsign");
        assert_eq!(f3.get("disposable_email"), Some(0.0));
        assert_eq!(f3.get("email_local_len"), Some(8.0));
    }

    #[test]
    fn multiclass_predicts_highest_scoring_label() {
        // 버킷 373('spam'의 3-gram)에 A만 큰 가중치 → "spam"은 A로 분류.
        let mut wa = vec![0.0f64; 4096];
        wa[373] = 5.0;
        let model = MultiClassTextModel {
            kind: "autotag".into(),
            dim: 4096,
            ngram_min: 3,
            ngram_max: 4,
            labels: vec!["A".into(), "B".into()],
            biases: vec![-1.0, -1.0],
            weights: vec![wa, vec![0.0; 4096]],
        };
        let (label, p) = model.predict_top("spam").unwrap();
        assert_eq!(label, "A");
        assert!(p > 0.5);
    }

    #[test]
    fn order_features_named() {
        let f = order_features(500000.0, 1.0, 5.0, 0.0);
        assert_eq!(f.get("order_total"), Some(500000.0));
        assert_eq!(f.get("account_age_days"), Some(1.0));
        assert_eq!(f.get("item_count"), Some(5.0));
        assert_eq!(f.get("orders_prior"), Some(0.0));
    }

    #[test]
    fn classify_method_parses() {
        assert_eq!(ClassifyMethod::parse("hashing"), ClassifyMethod::Hashing);
        assert_eq!(ClassifyMethod::parse("EMBEDDING"), ClassifyMethod::Embedding);
        assert_eq!(ClassifyMethod::parse("llm"), ClassifyMethod::Llm);
        assert_eq!(ClassifyMethod::parse("nonsense"), ClassifyMethod::Off);
        assert_eq!(ClassifyMethod::parse(""), ClassifyMethod::Off);
        assert_eq!(ClassifyMethod::Embedding.as_str(), "embedding");
    }

    #[test]
    fn linear_model_parses_json_and_risk_scores() {
        let json = r#"{"kind":"signup_risk","featurizer":"tabular",
            "feature_names":["age","ip"],"means":[100.0,1.0],"stds":[50.0,1.0],
            "bias":0.0,"threshold":0.5,"weights":[-2.0,2.0]}"#;
        let m = LinearModel::from_json(json).unwrap();
        let s = LinearRiskScorer { model: m };
        // 낮은 age + 높은 ip = 위험(플래그).
        let mut risky = Features::default();
        risky.set("age", 10.0).set("ip", 6.0);
        assert!(s.score(Task::SignupRisk, &risky).unwrap().is_flagged());
        // 높은 age + 낮은 ip = 정상.
        let mut ok = Features::default();
        ok.set("age", 5000.0).set("ip", 1.0);
        assert_eq!(s.score(Task::SignupRisk, &ok).unwrap().label, Label::Clean);
    }
}
