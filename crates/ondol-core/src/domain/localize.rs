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

// ───────────────────── 게시글 번역 (D-290) ─────────────────────

/// 에디터가 낸 HTML 이 **사실상 비었는가** — 태그·`&nbsp;`·공백만 있으면 빈 것이다.
///
/// 에디터는 아무것도 안 써도 `<p><br></p>` 를 낸다. 그걸 "번역 본문"으로 저장하면
/// 영어 화면에 빈 본문이 나오고 원문 폴백이 막힌다.
pub fn html_is_blank(html: &str) -> bool {
    let mut in_tag = false;
    let mut text = String::new();
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    text.replace("&nbsp;", " ").trim().is_empty()
}

/// 저장할 번역이 하나도 없는가 — 그러면 행을 지운다("번역 안 함"과 "빈 번역"을 구분하지 않는다).
pub fn post_translation_is_empty(title: &str, summary: &str, content: &str) -> bool {
    title.trim().is_empty() && summary.trim().is_empty() && html_is_blank(content)
}

/// 번역 뒤에 원문이 고쳐졌는가 — 번역 화면이 "다시 확인" 표시를 띄우는 조건.
///
/// 저장 직후의 미세한 시계 차이로 경고가 뜨지 않도록 1분 여유를 둔다. 원문 수정 시각이 없으면
/// (한 번도 고치지 않은 글) 낡을 수 없다.
pub fn translation_is_stale(
    post_updated: Option<chrono::DateTime<chrono::Utc>>,
    translated_at: chrono::DateTime<chrono::Utc>,
) -> bool {
    match post_updated {
        Some(u) => u > translated_at + chrono::Duration::minutes(1),
        None => false,
    }
}

#[cfg(test)]
mod post_tests {
    use super::{html_is_blank, post_translation_is_empty, translation_is_stale};
    use chrono::{Duration, TimeZone, Utc};

    #[test]
    fn editor_placeholder_html_counts_as_blank() {
        assert!(html_is_blank(""));
        assert!(html_is_blank("<p><br></p>"));
        assert!(html_is_blank("<p>&nbsp;</p>\n<p> </p>"));
        assert!(!html_is_blank("<p>Hello</p>"));
        // 이미지만 있는 본문은 글자가 없지만 비어 있지 않다 — 태그 속성은 보지 않으므로 빈 것으로 본다.
        // 번역은 원문의 이미지를 그대로 쓰므로 이 판정이 맞다.
        assert!(html_is_blank("<p><img src=\"/a.png\"></p>"));
    }

    #[test]
    fn translation_needs_at_least_one_field() {
        assert!(post_translation_is_empty(" ", "", "<p><br></p>"));
        assert!(!post_translation_is_empty("Title", "", ""));
        assert!(!post_translation_is_empty("", "", "<p>Body</p>"));
    }

    #[test]
    fn edits_after_translation_mark_it_stale() {
        let t = Utc.with_ymd_and_hms(2026, 11, 7, 0, 0, 0).unwrap();
        assert!(!translation_is_stale(None, t), "고친 적 없는 원문");
        assert!(!translation_is_stale(Some(t + Duration::seconds(30)), t), "저장 직후 시계 차이");
        assert!(translation_is_stale(Some(t + Duration::hours(1)), t));
        assert!(!translation_is_stale(Some(t - Duration::hours(1)), t), "번역이 더 최신");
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
