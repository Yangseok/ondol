//! 메시지 보존 (§11-6, D-205 / D-136 연결) — 기간이 지난 메시지를 어떻게 지우는가.
//!
//! `chat_retention.rs` 워커가 읽는 정본. 모르는 값은 **덜 파괴적인 쪽**으로 떨어진다.

/// 보존 기간이 지난 메시지를 어떻게 지우는가. `hard`는 행을 없애고, `anonymize`는 본문만
/// 비우고 시각·발신자는 남긴다 — 앱 `types.ts::RetentionMode`와 같은 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionMode {
    Hard,
    Anonymize,
}

impl RetentionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            RetentionMode::Hard => "hard",
            RetentionMode::Anonymize => "anonymize",
        }
    }
    /// 모르는 값은 **덜 파괴적인 쪽**으로 — 오타 때문에 복구 불가능한 하드 삭제가 도는 쪽이
    /// 훨씬 위험하다(그룹·1:1 권한 파싱이 "가장 약한 쪽"으로 떨어지는 것과 같은 이유).
    pub fn parse(raw: &str) -> Self {
        if raw == "hard" {
            RetentionMode::Hard
        } else {
            RetentionMode::Anonymize
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_retention_mode_falls_back_to_anonymize() {
        assert_eq!(RetentionMode::parse("hard"), RetentionMode::Hard);
        assert_eq!(RetentionMode::parse("anonymize"), RetentionMode::Anonymize);
        assert_eq!(RetentionMode::parse("Hard"), RetentionMode::Anonymize);
        assert_eq!(RetentionMode::parse(""), RetentionMode::Anonymize);
    }
}
