//! 운영자 입력 이름의 표시 언어 선택 (D-244) — 순수 규칙.
//!
//! 화면에 나오는 이름에는 두 출처가 있다.
//! - **카탈로그**(`i18n/*.json`): 코어가 쓴 문구. 언어를 완전히 따라간다.
//! - **DB**(`menus.title`·`boards.name` …): 운영자가 지은 이름. 여기가 이 모듈의 대상이다.
//!
//! 규칙은 하나다: **번역이 있으면 쓰고, 없으면 원본**. 원본은 곧 기본 언어의 값이다.
//! 비어 있는 번역은 "번역하지 않았다"는 뜻이지 "빈 이름으로 보여라"가 아니다.

/// 번역값과 원본 중 화면에 쓸 것을 고른다.
///
/// 공백만 있는 번역은 없는 것으로 본다 — 관리 화면에서 칸을 만들어 두면 실수로 스페이스가
/// 들어가고, 그러면 메뉴 이름이 통째로 사라진다.
pub fn pick<'a>(translated: Option<&'a str>, original: &'a str) -> &'a str {
    match translated.map(str::trim) {
        Some(t) if !t.is_empty() => t,
        _ => original,
    }
}

/// `|` 로 이어진 카테고리 목록을 (저장값, 표시값) 쌍으로 만든다.
///
/// 저장값은 **절대 번역하지 않는다** — `posts.category` 에 그 문자열이 그대로 들어가 있고
/// 목록 필터가 `?cat=` 로 같은 값을 되돌려 보낸다. 번역하면 필터가 아무것도 못 찾는다.
///
/// **개수가 다르면 번역을 통째로 버린다.** 부분만 맞춰 짝지으면 "정보"에 "Review" 가 붙는
/// 식으로 조용히 어긋나는데, 그건 번역이 없는 것보다 나쁘다.
pub fn category_pairs(original: &str, translated: Option<&str>) -> Vec<(String, String)> {
    let split = |s: &str| {
        s.split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let base = split(original);
    let tr = translated.map(split).unwrap_or_default();
    if tr.len() == base.len() {
        base.into_iter().zip(tr).collect()
    } else {
        base.into_iter().map(|c| (c.clone(), c)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{category_pairs, pick};

    #[test]
    fn translation_wins_but_blank_does_not() {
        assert_eq!(pick(Some("Free board"), "자유게시판"), "Free board");
        assert_eq!(pick(None, "자유게시판"), "자유게시판");
        // 빈 칸·공백은 "번역 안 함"이다 — 이름을 지우라는 뜻이 아니다
        assert_eq!(pick(Some(""), "자유게시판"), "자유게시판");
        assert_eq!(pick(Some("   "), "자유게시판"), "자유게시판");
    }

    #[test]
    fn category_values_never_change_only_labels_do() {
        let p = category_pairs("잡담|정보|후기", Some("Chat|Info|Review"));
        assert_eq!(p, vec![
            ("잡담".into(), "Chat".into()),
            ("정보".into(), "Info".into()),
            ("후기".into(), "Review".into()),
        ]);
        // 저장값(왼쪽)은 항상 원본이다 — ?cat= 이 이 값으로 되돌아온다
        assert!(p.iter().all(|(v, _)| "잡담정보후기".contains(v.as_str())));
    }

    #[test]
    fn a_mismatched_count_throws_the_whole_translation_away() {
        // 2개로 번역했는데 원본이 3개 — 부분 매칭하면 "정보"에 "Review" 가 붙는다
        let p = category_pairs("잡담|정보|후기", Some("Chat|Review"));
        assert_eq!(p, vec![
            ("잡담".into(), "잡담".into()),
            ("정보".into(), "정보".into()),
            ("후기".into(), "후기".into()),
        ]);
        // 번역이 아예 없을 때도 같다
        assert_eq!(category_pairs("잡담", None), vec![("잡담".into(), "잡담".into())]);
        assert!(category_pairs("", None).is_empty());
        // 빈 칸이 섞여 있어도 개수는 유효한 것만 센다
        assert_eq!(category_pairs("A||B", Some("가|나")).len(), 2);
        assert_eq!(category_pairs("A||B", Some("가|나"))[0].1, "가");
    }
}
