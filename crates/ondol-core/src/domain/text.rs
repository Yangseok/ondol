//! 글 정규화 — DB·HTTP 를 모르는 순수 함수.

/// 줄바꿈을 LF 하나로 맞춘다. 브라우저 폼은 여러 줄 글을 CRLF 로 보내서, 그대로 저장하면
/// 고치지 않은 글도 다른 글이 된다.
pub fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// 원고 분량.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextCounts {
    /// 공백 포함 — `book_nodes.char_count` 와 같은 값.
    pub with_spaces: i64,
    pub without_spaces: i64,
}

pub fn text_counts(s: &str) -> TextCounts {
    let mut counts = TextCounts::default();
    for c in s.chars() {
        counts.with_spaces += 1;
        if !c.is_whitespace() {
            counts.without_spaces += 1;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_counts_are_in_characters() {
        for (s, with_spaces, without_spaces) in [
            ("", 0, 0), (" \n\t\u{3000}", 4, 0), ("가 나", 3, 2), ("가\n나", 3, 2), ("abc", 3, 3),
            // 이모지 하나는 한 글자 — 화면은 `Array.from(s).length` 로 세야 값이 같다.
            ("😀글", 2, 2),
        ] {
            assert_eq!(text_counts(s), TextCounts { with_spaces, without_spaces }, "{s:?}");
        }
    }

    #[test]
    fn newlines_become_lf() {
        for (input, expected) in [
            ("", ""),
            ("한 줄", "한 줄"),
            ("a\nb", "a\nb"),
            ("a\r\nb\rc\nd", "a\nb\nc\nd"),
            ("a\r\n\r\nb", "a\n\nb"),
            ("a\r\r\nb", "a\n\nb"),
        ] {
            assert_eq!(normalize_newlines(input), expected, "{input:?}");
            assert_eq!(normalize_newlines(expected), expected, "두 번 해도 같다");
        }
    }
}
