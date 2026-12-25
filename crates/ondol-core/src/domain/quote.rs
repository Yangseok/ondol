//! 설정 제안의 근거 구절과 "같은 내용" 판정 (D-325) — DB·HTTP 를 모르는 순수 함수.
//!
//! 모델은 근거 구절을 지어낼 수 있다. 원고에 있는지는 모델의 말이 아니라 여기서 본다.

/// 근거 구절로 받는 가장 짧은 길이(견줄 때의 글자 수). 이보다 짧으면 어디에나 있는 말이라 근거가 못 된다.
pub const QUOTE_MIN: usize = 8;

/// 원고에 그 구절이 있는가. 공백·줄바꿈과 따옴표의 모양은 따지지 않는다 — 모델은 줄을 이어 붙이고
/// 따옴표를 바꿔 적는다. 그 밖의 글자는 하나도 봐주지 않는다.
pub fn quote_found(manuscript: &str, quote: &str) -> bool {
    let quote = squash(quote);
    quote.chars().count() >= QUOTE_MIN && squash(manuscript).contains(&quote)
}

/// 견줄 때의 모양 — 공백을 모두 빼고 따옴표를 한 가지로 맞춘다.
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '“' | '”' | '„' | '‟' | '「' | '」' | '『' | '』' | '＂' => '"',
            '‘' | '’' | '‚' | '‛' | '＇' => '\'',
            c => c,
        })
        .collect()
}

/// 두 제안이 "같은 내용"인지 견주는 열쇠 — 버린 제안이 다시 나오지 않게 하고, 이미 있는 항목을 또 넣지 않게 한다.
///
/// 같다고 보는 것은 **표기 차이뿐**이다: 공백(띄어쓰기 포함), 대소문자, 따옴표의 모양, 끝의 마침표·느낌표·물음표.
/// 조사나 낱말이 다르면 다른 내용이다("문하진" 과 "문하진은") — 넓게 잡으면 작가가 버리지 않은 제안까지 사라진다.
pub fn item_key(s: &str) -> String {
    let squashed = squash(s).to_lowercase();
    squashed.trim_end_matches(['.', '。', '!', '?', '！', '？', '…']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORY: &str = "이도는 꼬리표를 뒤집었다.\n\n\"네. 내일 잃어버릴 거거든요.\"\n\n안내등이 한 번 깜박였다.";

    #[test]
    fn quote_match_ignores_whitespace_and_quote_style() {
        assert!(quote_found(STORY, "\"네. 내일 잃어버릴 거거든요.\""));
        // 따옴표 모양, 줄바꿈을 이어 붙인 것, 띄어쓰기를 달리한 것.
        assert!(quote_found(STORY, "“네. 내일 잃어버릴 거거든요.”"));
        assert!(quote_found(STORY, "「네. 내일  잃어버릴 거거든요.」 안내등이 한 번"));
        assert!(quote_found(STORY, "이도는 꼬리표를\n뒤집었다."));
        assert!(quote_found(STORY, "이도는꼬리표를뒤집었다"));
    }

    #[test]
    fn missing_quote_is_flagged() {
        // 글자 하나가 다르면 없는 구절이다 — 조사, 낱말, 문장부호.
        assert!(!quote_found(STORY, "이도가 꼬리표를 뒤집었다."));
        assert!(!quote_found(STORY, "이도는 꼬리표를 뒤집었다!"));
        assert!(!quote_found(STORY, "윤 역장은 끝내 딸의 이름을 부르지 못했다."));
        assert!(!quote_found("", "이도는 꼬리표를 뒤집었다."));
        // 대소문자는 봐주지 않는다.
        assert!(quote_found("The Red Key opens it.", "Red Key opens"));
        assert!(!quote_found("The Red Key opens it.", "red key opens"));
    }

    #[test]
    fn too_short_quote_is_flagged() {
        // 경계: 공백을 뺀 8자부터 받는다.
        assert!(!quote_found(STORY, ""));
        assert!(!quote_found(STORY, "   \n "));
        assert!(!quote_found(STORY, "꼬리표를 뒤집었")); // 7자
        assert!(quote_found(STORY, "꼬리표를 뒤집었다")); // 8자
        assert!(!quote_found(STORY, "꼬 리 표 를 뒤 집 었")); // 공백으로 늘려도 7자
    }

    #[test]
    fn the_same_item_differs_only_in_notation() {
        for (a, b) in [
            ("문하진", " 문하진 "),
            ("미수령 장부", "미수령장부"),
            ("미수령 장부", "미수령\n 장부"),
            ("Red Key", "red  KEY"),
            ("그림자는 불빛 쪽으로 눕는다", "그림자는 불빛 쪽으로 눕는다."),
            ("그림자는 불빛 쪽으로 눕는다", "그림자는 불빛 쪽으로 눕는다…!"),
            ("“내일” 꼬리표", "\"내일\" 꼬리표"),
        ] {
            assert_eq!(item_key(a), item_key(b), "{a:?} / {b:?}");
        }
        for (a, b) in [
            ("문하진", "문하진은"),
            ("문하진", "문하진 씨"),
            ("그림자는 불빛 쪽으로 눕는다", "그림자는 불빛 쪽으로 누웠다"),
            ("3번 승강장", "4번 승강장"),
            ("가.나", "가나"),
        ] {
            assert_ne!(item_key(a), item_key(b), "{a:?} / {b:?}");
        }
        assert_eq!(item_key(" \n"), "");
        assert_eq!(item_key("..."), "");
    }
}
