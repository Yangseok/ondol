//! 권한 등급 라벨 (D-046) — 숫자 레벨(1~10) 위에 사람이 읽는 이름을 입힌다.
//!
//! 숫자 엔진은 그대로 둔다(게시판 write_level/read_level, 회원 level, 위키 레벨 등
//! 모든 비교 로직 무변경 — 기존 기능 무파괴). 관리 화면의 입력/표시만 직관화한다.
//! - 입력: `TIERS`로 이름 드롭다운 (`{% for t in tiers %}`)
//! - 표시: Tera 필터 `level_label` (`{{ b.write_level | level_label }}`)

/// 관리 드롭다운에 쓰는 5단계 등급 (레벨값, 이름). 숨은 숫자는 그대로다.
pub const TIERS: [(i64, &str); 5] = [
    (1, "누구나"),
    (2, "회원"),
    (5, "우수회원"),
    (8, "운영진"),
    (10, "관리자"),
];

/// 레벨값 → 등급 이름. 정확히 일치하면 그 이름, 아니면 이하 최대 등급 이름 + 레벨 표기.
pub fn level_label(level: i64) -> String {
    if let Some((_, name)) = TIERS.iter().find(|(v, _)| *v == level) {
        return name.to_string();
    }
    let base = TIERS
        .iter()
        .rev()
        .find(|(v, _)| *v <= level)
        .map(|(_, n)| *n)
        .unwrap_or("누구나");
    format!("{base}(레벨 {level})")
}

#[cfg(test)]
mod tests {
    use super::level_label;

    #[test]
    fn exact_tier_names() {
        assert_eq!(level_label(1), "누구나");
        assert_eq!(level_label(2), "회원");
        assert_eq!(level_label(10), "관리자");
    }

    #[test]
    fn between_tiers_falls_back_with_level() {
        assert_eq!(level_label(3), "회원(레벨 3)");
        assert_eq!(level_label(9), "운영진(레벨 9)");
    }
}
