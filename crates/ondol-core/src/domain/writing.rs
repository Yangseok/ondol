//! 집필 품질 판정 (D-070/D-105, D-162 이관) — 순수 규칙, DB·LLM 무의존.
//!
//! 원래 `book/worker.rs` 안에 있었다. 워커의 나머지(잡 큐·advisory lock·LLM 호출)와 달리
//! 여기는 **문자열만 보고 판정**하므로 도메인 층이 제자리다.
//!
//! 판정 결과가 예전에는 한국어 문자열(`"길이 부족"`)이었다. 그 문자열이 두 갈래로 갈렸는데
//! (프롬프트의 교정 요청 문구 / 화면 표시용 i18n 키), 문자열 매칭이라 **한쪽만 고치면 조용히
//! 어긋났다** — 실제로 "매핑 누락을 잡는 테스트"가 따로 있어야 했다. 열거형으로 바꾸니
//! 컴파일러가 그 일을 대신한다(match 누락 = 컴파일 실패).

use std::collections::HashSet;

/// 집필 결과에서 고칠 수 있는 품질 문제. 표시 문구는 이 열거형에서 파생한다 —
/// 화면은 [`QualityIssue::i18n_key`], 프롬프트는 `book::prompts::quality_issue_phrase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityIssue {
    /// 목표 분량의 절반 미만(최소 200자)
    TooShort,
    /// brief 키워드가 본문에 하나도 없음
    OffTopic,
    /// 직전 절과 12자+ 동일 문장 3개 이상
    DuplicatePrev,
    /// 같은 12자+ 문장이 이 절 안에서 2회 이상
    SelfRepeat,
    /// 같은 3어절이 이 절 안에서 5회 이상
    PhraseRepeat,
    /// 비인접 절 포함, 앞선 절들과 12자+ 동일 문장 3개 이상
    DuplicatePrior,
}

impl QualityIssue {
    /// 검토 사유 표시용 i18n 카탈로그 키 (D-105).
    /// `review_reason` 에는 `st.rr.quality␟@키` 형태로 저장돼 표시 시점에 번역된다.
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::TooShort => "st.rr.q.length",
            Self::OffTopic => "st.rr.q.offtopic",
            Self::DuplicatePrev => "st.rr.q.dup_prev",
            Self::SelfRepeat => "st.rr.q.self_repeat",
            Self::PhraseRepeat => "st.rr.q.phrase_repeat",
            Self::DuplicatePrior => "st.rr.q.dup_prior",
        }
    }
}

/// 문장 분리 — 종결부호와 줄바꿈 기준. 빈 조각은 버린다.
pub fn sentences(s: &str) -> impl Iterator<Item = &str> {
    s.split(['.', '!', '?', '\n', '。'])
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
}

/// 2글자 이상 토큰 추출 — RAG 관련 절 검색의 질의어로 쓴다.
pub fn keywords(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .map(|w| w.to_string())
        .collect()
}

/// 새 본문에서 12자+ 문장 중 앞선 절들(prior)에 이미 나온 것의 개수(비인접 절 반복 탐지, B-2).
pub fn repeated_against_prior(content: &str, prior: &HashSet<String>) -> usize {
    sentences(content)
        .filter(|s| s.chars().count() >= 12 && prior.contains(*s))
        .count()
}

/// 앞선 절들과의 반복이 이 개수 이상이면 문제로 본다.
pub const PRIOR_REPEAT_LIMIT: usize = 3;

/// 절 하나의 품질 판정. 문제가 없으면 `None`.
///
/// 순서가 곧 우선순위다 — 길이가 모자라면 반복을 따질 의미가 없다.
pub fn quality_check(
    content: &str,
    brief: &str,
    prev: &str,
    target_chars: i64,
) -> Option<QualityIssue> {
    let cc = content.chars().count() as i64;
    // ① 길이: 목표의 절반 미만(최소 200자)
    if cc < (target_chars / 2).max(200) {
        return Some(QualityIssue::TooShort);
    }
    // ② 주제 이탈: brief의 키워드(2글자+)가 본문에 하나도 안 나오면
    let kws: Vec<&str> = brief
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .collect();
    if !kws.is_empty() && !kws.iter().any(|k| content.contains(k)) {
        return Some(QualityIssue::OffTopic);
    }
    // ③ 직전 절과 과도 중복: 12자+ 동일 문장이 3개 이상
    if !prev.trim().is_empty() {
        let prev_sents: HashSet<&str> =
            sentences(prev).filter(|s| s.chars().count() >= 12).collect();
        let dup = sentences(content)
            .filter(|s| s.chars().count() >= 12 && prev_sents.contains(*s))
            .count();
        if dup >= 3 {
            return Some(QualityIssue::DuplicatePrev);
        }
    }
    // ④ 절 내 자기 반복: 같은 12자+ 문장이 이 절 안에서 2번 이상
    let mut seen: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    for s in sentences(content).filter(|s| s.chars().count() >= 12) {
        let n = seen.entry(s).or_insert(0);
        *n += 1;
        if *n >= 2 {
            return Some(QualityIssue::SelfRepeat);
        }
    }
    // ⑤ 표현 반복 과다: 같은 3어절(각 2글자+)이 이 절 안에서 5번 이상
    let toks: Vec<&str> = content
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .collect();
    let mut grams: std::collections::HashMap<[&str; 3], u32> = std::collections::HashMap::new();
    for w in toks.windows(3) {
        let n = grams.entry([w[0], w[1], w[2]]).or_insert(0);
        *n += 1;
        if *n >= 5 {
            return Some(QualityIssue::PhraseRepeat);
        }
    }
    None
}

/// 집필 결과 전체 판정 — 절 내부 규칙 + 앞선 절들과의 반복.
/// 워커가 교정 재생성과 최종 상태 판정 **양쪽에서 같은 함수**를 쓰도록 하나로 모았다.
pub fn assess(
    content: &str,
    brief: &str,
    prev: &str,
    target_chars: i64,
    prior: &HashSet<String>,
) -> Option<QualityIssue> {
    quality_check(content, brief, prev, target_chars).or_else(|| {
        (repeated_against_prior(content, prior) >= PRIOR_REPEAT_LIMIT)
            .then_some(QualityIssue::DuplicatePrior)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_extracts_two_char_tokens() {
        assert_eq!(keywords("서린과 노아의 첫 대화"), vec!["서린과", "노아의", "대화"]);
    }

    #[test]
    fn quality_check_rules() {
        // 정상(다양한 문장 + brief 키워드 포함 — 반복 없음)
        let body = "서린은 절벽 위 등대로 천천히 올라갔다. 파도가 검은 바위를 거세게 두드렸다. \
            낡은 나무 계단이 발밑에서 삐걱거렸다. 희미한 등불이 바람에 흔들리고 있었다. \
            차가운 새벽 공기가 뺨을 스치고 지나갔다. 그는 멀리 잿빛 수평선을 오래 바라보았다. \
            짙은 안개가 서서히 걷히기 시작했다. 갈매기 한 마리가 길게 울며 날아올랐다. \
            녹슨 철문이 무겁게 열리며 소리를 냈다. 방 안에는 오래된 종이 냄새가 가득했다.";
        assert_eq!(quality_check(body, "서린 등대", "", 300), None);
        // 길이 부족
        assert_eq!(quality_check("짧다", "서린", "", 2000), Some(QualityIssue::TooShort));
        // 주제 이탈(brief 키워드 미반영)
        let off = "전혀 다른 이야기. ".repeat(60);
        assert_eq!(
            quality_check(&off, "용가리트랜스포머", "", 200),
            Some(QualityIssue::OffTopic)
        );
        // 직전 절과 중복 과다(동일 문장 3개+)
        let dupe = "서린은 등대를 지켰다 매우 길게도 그렇게 적었다.\n".repeat(10);
        assert_eq!(
            quality_check(&dupe, "서린", &dupe, 200),
            Some(QualityIssue::DuplicatePrev)
        );
        // ④ 절 내 자기 반복(같은 12자+ 문장이 절 안에서 2회+)
        let selfrep = "이 문장은 충분히 길어서 열두 자가 넘는 문장이다.\n".repeat(8);
        assert_eq!(
            quality_check(&selfrep, "문장", "", 200),
            Some(QualityIssue::SelfRepeat)
        );
        // ⑤ 표현 반복 과다(같은 3어절이 5회+; 문장은 서로 달라 ④는 피함)
        let mut phrase = String::new();
        for n in 0..6 {
            phrase.push_str(&format!(
                "그는 빠르게 앞으로 달려서 멀리 도망쳤다 그리고 {n}번 크게 외쳤다. "
            ));
        }
        assert_eq!(
            quality_check(&phrase, "도망쳤다", "", 200),
            Some(QualityIssue::PhraseRepeat)
        );
    }

    #[test]
    fn cross_section_repetition_detected() {
        let prior: HashSet<String> = [
            "민준은 입술을 깨물며 깊은 생각에 잠겼다 정말로",
            "이것은 마법이 아니라 물리 법칙의 계산이었다 분명히",
            "거대한 에너지가 주변 공간을 가득 메우고 있었다 역시",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        // 새 본문이 앞선 절 문장 3개를 그대로 반복 → 3 이상
        let content = "민준은 입술을 깨물며 깊은 생각에 잠겼다 정말로. 새로운 전개. \
            이것은 마법이 아니라 물리 법칙의 계산이었다 분명히. 또 다른 전개. \
            거대한 에너지가 주변 공간을 가득 메우고 있었다 역시.";
        assert_eq!(repeated_against_prior(content, &prior), 3);
        // 겹치지 않으면 0
        assert_eq!(
            repeated_against_prior("완전히 새로운 문장들로만 이루어진 본문이다.", &prior),
            0
        );
    }

    #[test]
    fn assess_falls_through_to_prior_repetition() {
        // 절 내부 규칙은 통과하지만 앞선 절들과 겹치는 경우 — 두 판정이 한 함수로 합쳐졌는지 확인.
        let prior: HashSet<String> = [
            "서린은 절벽 위 등대로 천천히 올라갔다",
            "파도가 검은 바위를 거세게 두드렸다",
            "낡은 나무 계단이 발밑에서 삐걱거렸다",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let content = "서린은 절벽 위 등대로 천천히 올라갔다. 파도가 검은 바위를 거세게 두드렸다. \
            낡은 나무 계단이 발밑에서 삐걱거렸다. 희미한 등불이 바람에 흔들리고 있었다. \
            차가운 새벽 공기가 뺨을 스치고 지나갔다. 그는 멀리 잿빛 수평선을 오래 바라보았다. \
            짙은 안개가 서서히 걷히기 시작했다. 갈매기 한 마리가 길게 울며 날아올랐다. \
            녹슨 철문이 무겁게 열리며 소리를 냈다. 방 안에는 오래된 종이 냄새가 가득했다.";
        assert_eq!(quality_check(content, "서린 등대", "", 200), None, "절 내부 규칙은 통과");
        assert_eq!(
            assess(content, "서린 등대", "", 200, &prior),
            Some(QualityIssue::DuplicatePrior),
            "앞선 절들과의 반복은 assess가 잡는다"
        );
    }

    /// 예전에는 "사유 문자열 → i18n 키" 매핑 누락을 잡는 테스트가 필요했다(D-105).
    /// 열거형이 되면서 컴파일러가 그 일을 하므로, 여기서는 **키가 겹치지 않는지**만 본다.
    #[test]
    fn every_issue_has_a_distinct_key() {
        let all = [
            QualityIssue::TooShort,
            QualityIssue::OffTopic,
            QualityIssue::DuplicatePrev,
            QualityIssue::SelfRepeat,
            QualityIssue::PhraseRepeat,
            QualityIssue::DuplicatePrior,
        ];
        let keys: HashSet<&str> = all.iter().map(|i| i.i18n_key()).collect();
        assert_eq!(keys.len(), all.len(), "사유별 i18n 키가 겹치면 화면에서 구분되지 않는다");
        assert!(keys.iter().all(|k| k.starts_with("st.rr.q.")));
    }
}
