//! 글 정규화 — DB·HTTP 를 모르는 순수 함수.

/// 줄바꿈을 LF 하나로 맞춘다. 브라우저 폼은 여러 줄 글을 CRLF 로 보내서, 그대로 저장하면
/// 고치지 않은 글도 다른 글이 된다.
pub fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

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
