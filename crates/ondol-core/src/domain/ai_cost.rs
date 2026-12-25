//! AI 호출 전에 보여 줄 토큰 수 어림 (D-317) — 순수 함수.
//!
//! 토크나이저는 모델마다 다르고 우리는 어떤 모델이 붙을지 모른다. 그래서 하나의 수 대신 범위를 낸다.
//! 금액은 내지 않는다 — 단가를 모른다.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenRange {
    pub low: i64,
    pub high: i64,
}

/// 한글·한자·이모지는 글자당 0.5~1.5, 그 밖(라틴 글자·공백·문장부호)은 0.2~0.5 토큰으로 본다.
pub fn estimate_tokens(text: &str) -> TokenRange {
    let ascii = text.chars().filter(char::is_ascii).count() as i64;
    let wide = text.chars().count() as i64 - ascii;
    TokenRange { low: (wide * 5 + ascii * 2 + 9) / 10, high: (wide * 15 + ascii * 5 + 9) / 10 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_is_an_ordered_range_that_only_grows() {
        assert_eq!(estimate_tokens(""), TokenRange { low: 0, high: 0 });
        assert_eq!(estimate_tokens("가"), TokenRange { low: 1, high: 2 });
        assert_eq!(estimate_tokens(&"가".repeat(1000)), TokenRange { low: 500, high: 1500 });
        assert_eq!(estimate_tokens(&"word ".repeat(200)), TokenRange { low: 200, high: 500 });
        // 어떤 글을 이어 붙여도 순서가 뒤집히거나 줄지 않는다.
        let pieces = ["가나다", "hello, world", "『漢字』", "\n\n", "👩‍👩‍👧", "é", "123"];
        for a in pieces {
            for b in pieces {
                for n in [1, 7, 300] {
                    let one = estimate_tokens(&a.repeat(n));
                    let both = estimate_tokens(&(a.repeat(n) + b));
                    assert!(0 < one.low && one.low <= one.high, "{a:?}×{n}");
                    assert!(one.low <= both.low && one.high <= both.high, "{a:?}×{n} + {b:?}");
                }
            }
        }
    }
}
