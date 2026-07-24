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
use std::collections::BTreeMap;
use std::fmt;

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
}
