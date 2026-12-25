//! 설정 제안의 근거 구절과 "같은 내용" 판정 (D-325) — DB·HTTP 를 모르는 순수 함수.
//!
//! 모델은 근거 구절을 지어낼 수 있다. 원고에 있는지는 모델의 말이 아니라 여기서 본다.

/// 근거 구절로 받는 가장 짧은 길이(견줄 때의 글자 수). 이보다 짧으면 어디에나 있는 말이라 근거가 못 된다.
pub const QUOTE_MIN: usize = 8;

/// 원고에 그 구절이 있는가. 공백·줄바꿈과 따옴표의 모양, 보이지 않는 글자, 한글을 풀어 썼는지는 따지지 않는다 —
/// 모델은 줄을 이어 붙이고 따옴표를 바꿔 적는다. 그 밖의 글자는 하나도 봐주지 않는다(전각·반각도 다른 글자다).
pub fn quote_found(manuscript: &str, quote: &str) -> bool {
    let quote = squash(&visible(quote));
    quote.chars().count() >= QUOTE_MIN && squash(&visible(manuscript)).contains(&quote)
}

/// 눈에 보이지 않으면서 글의 모양을 바꾸는 글자 — 방향을 뒤집거나 가두는 글자, 영폭 공백, BOM, 부드러운 붙임표.
fn unseen(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}'
        | '\u{feff}' | '\u{fff9}'..='\u{fffb}')
}

/// 저장하고 보여 줄 글 — 보이지 않는 글자를 빼고, 풀어 쓴 한글 자모를 모아 쓴다. 보이는 글자는 바꾸지 않는다.
///
/// 방향을 뒤집는 글자(U+202E)가 남으면 카드와 바이블의 글이 거꾸로 보인다. 글자를 잇는 영폭 결합자(U+200D·U+200C)는
/// 그림 글자와 몇몇 문자에서 모양을 정하므로 둔다.
///
/// 한글만 모은다(NFC 의 한글 부분). 라틴 글자의 결합 부호까지 모으려면 유니코드 표가 있어야 한다 —
/// 그 표를 가진 크레이트는 직접 의존성이 아니라 쓰지 않았다.
pub fn visible(s: &str) -> String {
    // 첫소리·가운뎃소리의 처음, 끝소리의 바로 앞, 모아 쓴 글자의 처음.
    const L0: u32 = 0x1100;
    const V0: u32 = 0x1161;
    const T0: u32 = 0x11a7;
    const S0: u32 = 0xac00;
    let mut out = String::with_capacity(s.len());
    let mut last: Option<char> = None;
    for c in s.chars().filter(|c| !unseen(*c)) {
        let (code, prev) = (c as u32, last.map(|l| l as u32));
        let joined = match prev {
            // 첫소리 + 가운뎃소리
            Some(l) if (L0..L0 + 19).contains(&l) && (V0..V0 + 21).contains(&code) => Some(S0 + ((l - L0) * 21 + (code - V0)) * 28),
            // 받침 없는 글자 + 끝소리
            Some(sy) if (S0..S0 + 11172).contains(&sy) && (sy - S0).is_multiple_of(28) && (T0 + 1..T0 + 28).contains(&code) => Some(sy + (code - T0)),
            _ => None,
        };
        match joined.and_then(char::from_u32) {
            Some(syllable) => {
                out.pop();
                out.push(syllable);
                last = Some(syllable);
            }
            None => {
                out.push(c);
                last = Some(c);
            }
        }
    }
    out
}

/// 이름을 견줄 때의 글 — [`visible`] 에 더해 영폭 결합자를 빼고 전각 글자를 반각으로 본다.
/// 설정 제안의 "같은 내용"(D-325)과 숨긴 항목의 "같은 이름"(D-324)이 함께 쓴다.
pub fn plain(s: &str) -> String {
    visible(s)
        .chars()
        .filter(|c| !matches!(c, '\u{200c}' | '\u{200d}'))
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            c => c,
        })
        .collect()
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

/// 두 제안이 "같은 이름"인지 견주는 열쇠 — 이미 있는 항목을 또 넣지 않게 하고, 같은 이름의 대기 카드를 한 장으로 둔다.
/// 버린 제안을 견줄 때는 이것이 아니라 [`content_key`] 를 쓴다(이름과 설명, 띄어쓰기 자리까지).
///
/// 같다고 보는 것은 **표기 차이뿐**이다: 공백(띄어쓰기 포함), 대소문자, 따옴표의 모양, 끝의 마침표·느낌표·물음표,
/// 보이지 않는 글자, 풀어 쓴 한글 자모, 전각·반각([`plain`]).
/// 조사나 낱말이 다르면 다른 내용이다("문하진" 과 "문하진은") — 넓게 잡으면 작가가 버리지 않은 제안까지 사라진다.
pub fn item_key(s: &str) -> String {
    let squashed = squash(&plain(s)).to_lowercase();
    squashed.trim_end_matches(['.', '。', '!', '?', '！', '？', '…']).to_string()
}

/// 버린 제안이 "같은 내용"인지 견줄 때 칸 하나의 모양 (2026-12-25 사용자 결정).
///
/// [`item_key`] 와 달리 **띄어쓰기가 있는 자리는 지킨다** — 앞뒤 공백을 떼고 이어진 공백을 한 칸으로 줄일 뿐이다.
/// 공백을 모두 빼면 "아버지 가방에"와 "아버지가 방에"가 같은 내용이 되어, 버리지 않은 제안이 막힌다.
/// 대소문자, 따옴표의 모양, 끝 문장부호, 보이지 않는 글자·풀어 쓴 한글·전각/반각은 여기서도 따지지 않는다.
pub fn content_key(s: &str) -> String {
    let marks = plain(s)
        .chars()
        .map(|c| match c {
            '“' | '”' | '„' | '‟' | '「' | '」' | '『' | '』' => '"',
            '‘' | '’' | '‚' | '‛' => '\'',
            c => c,
        })
        .collect::<String>();
    let spaced = marks.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    spaced.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '。' | '!' | '?' | '…')).to_string()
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

    /// 눈에 같은 이름은 같은 이름이다 — 보이지 않는 글자, 풀어 쓴 한글 자모, 전각 글자 (D-325 검수 1).
    #[test]
    fn invisible_and_decomposed_letters_do_not_make_a_new_name() {
        // 풀어 쓴 한글(NFD): 맥에서 붙여 넣은 글이 이렇게 온다.
        let nfd = "\u{1106}\u{116e}\u{11ab}\u{1112}\u{1161}\u{110c}\u{1175}\u{11ab}";
        for (a, b) in [
            ("문하진", "문하진\u{200b}"),         // 영폭 공백
            ("문하진", "\u{feff}문하진"),         // BOM
            ("문하진", "문\u{200d}하\u{200c}진"), // 영폭 결합·비결합
            ("문하진", "문\u{00ad}하진"),         // 부드러운 붙임표
            ("문하진", "문하\u{2060}진"),         // 낱말 이음표
            ("문하진", "\u{202e}문하진\u{202c}"), // 방향 뒤집기
            ("문하진", "\u{2066}문하진\u{2069}"), // 방향 가두기
            ("문하진", nfd),
            ("미수령 장부", "미수령\u{3000}장부"), // 전각 공백
            ("Red Key 7", "Ｒｅｄ　Ｋｅｙ　７"),     // 전각 영문·숫자
            ("a-b", "ａ－ｂ"),
            ("끝났다", "끝났다\u{200b}。"),
        ] {
            assert_eq!(item_key(a), item_key(b), "{a:?} / {b:?}");
        }
        // 경계: 자모 조합의 처음과 끝, 받침만 따로 온 것.
        assert_eq!(item_key("\u{1100}\u{1161}"), item_key("가"));
        assert_eq!(item_key("\u{1112}\u{1175}\u{11c2}"), item_key("힣"));
        assert_eq!(item_key("가\u{11a8}"), item_key("각"));
        // 이미 받침이 있는 글자 뒤의 받침, 홀로 온 자모는 붙이지 않는다.
        assert_ne!(item_key("각\u{11a8}"), item_key("각"));
        assert_ne!(item_key("\u{1100}"), item_key("가"));
        // 보이는 글자가 다르면 여전히 다른 이름이다.
        assert_ne!(item_key("문하진"), item_key("문하전"));
        assert_ne!(item_key("Ａ"), item_key("b"));
        // 보이지 않는 글자뿐이면 이름이 없는 것이다.
        assert_eq!(item_key("\u{200b}\u{feff}\u{202e}"), "");
    }

    /// 버린 내용을 견줄 때는 띄어쓰기가 있는 자리를 지킨다 — 공백의 수와 모양만 봐준다 (2026-12-25 사용자 결정).
    #[test]
    fn content_keeps_where_the_spaces_are() {
        for (a, b) in [
            ("주인이 찾아가지 않은 물건", "  주인이   찾아가지\n않은 물건 "),
            ("주인이 찾아가지 않은 물건", "주인이\u{3000}찾아가지 않은 물건."),
            ("Red Key", "red  KEY"),
            ("“내일” 꼬리표", "\"내일\" 꼬리표"),
            ("눕는다", "눕는다 …!"),
            ("문하진", "문하진\u{200b}"),
            ("문하진", "\u{1106}\u{116e}\u{11ab}\u{1112}\u{1161}\u{110c}\u{1175}\u{11ab}"),
            ("Ｒｅｄ　Ｋｅｙ", "red key"),
        ] {
            assert_eq!(content_key(a), content_key(b), "{a:?} / {b:?}");
        }
        for (a, b) in [
            ("아버지 가방에 들어가신다", "아버지가 방에 들어가신다"),
            ("미수령 장부", "미수령장부"),
            ("문 하진", "문하진"),
            ("문하진", "문하진은"),
            ("가.나", "가나"),
        ] {
            assert_ne!(content_key(a), content_key(b), "{a:?} / {b:?}");
        }
        assert_eq!(content_key(" \n\u{200b}"), "");
        assert_eq!(content_key(" . "), "");
    }

    #[test]
    fn quote_is_found_across_decomposed_and_invisible_letters() {
        // 원고가 풀어 쓴 한글이고 모델이 모아 쓴 구절을 냈다(또는 그 반대).
        let nfd_story = "\u{110b}\u{1175}\u{1103}\u{1169}\u{1102}\u{1173}\u{11ab} 꼬리표를 뒤집었다.";
        assert!(quote_found(nfd_story, "이도는 꼬리표를 뒤집었다."));
        assert!(quote_found(STORY, "\u{110b}\u{1175}\u{1103}\u{1169}\u{1102}\u{1173}\u{11ab} 꼬리표를 뒤집었다."));
        assert!(quote_found(STORY, "이도는\u{200b} 꼬리표를 뒤집었다."));
        // 보이지 않는 글자로 길이를 늘려도 8자가 되지 않는다.
        assert!(!quote_found(STORY, "꼬리표를 뒤집었\u{200b}\u{200b}"));
        // 전각·반각은 구절에서는 봐주지 않는다 — 다른 글자다.
        assert!(!quote_found("The Red Key opens it.", "Ｒｅｄ Ｋｅｙ opens"));
    }

    #[test]
    fn stored_text_drops_what_cannot_be_seen_but_keeps_the_letters() {
        assert_eq!(visible("\u{202e}문하진\u{202c}"), "문하진");
        assert_eq!(visible("\u{feff}문\u{200b}하진"), "문하진");
        assert_eq!(visible("\u{1106}\u{116e}\u{11ab}"), "문");
        // 전각 글자와 글자를 잇는 영폭 결합자는 작가의 표기다 — 그대로 둔다.
        assert_eq!(visible("Ｒｅｄ"), "Ｒｅｄ");
        assert_eq!(visible("👨\u{200d}👩"), "👨\u{200d}👩");
    }
}
