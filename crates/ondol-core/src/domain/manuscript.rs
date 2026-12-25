//! 가져온 원고를 회차로 나눈다 (D-328) — 파일·DB 를 모르는 순수 함수.
//!
//! 지키는 것 하나: 나눈 결과를 모두 이으면 원문의 글이 있는 줄이 순서대로 다 있다.

/// 한 줄 제목으로 볼 최대 글자 수 — 이보다 길면 본문이다.
const MAX_HEADING: usize = 200;
/// 회차·장 번호 뒤에 붙는 제목의 최대 글자 수.
const MAX_AFTER_NUMBER: usize = 40;

/// 나누는 기준.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitRule {
    Auto,
    /// "제3화 막차", "3화. 막차", "第3話", "Episode 3"
    Episode,
    /// "제3장", "2부", "第3章", "Chapter 3"
    Chapter,
    /// "# 제목" ~ "### 제목"
    MarkdownHeading,
    None,
}

impl SplitRule {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => Self::Auto,
            "episode" => Self::Episode,
            "chapter" => Self::Chapter,
            "markdown" => Self::MarkdownHeading,
            "none" => Self::None,
            _ => return None,
        })
    }
}

/// 나눈 한 토막. 제목 줄에서 시작하지 않은 토막(첫 제목 앞의 글, 나누지 않은 글)은 `title` 이 비어 있다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportSection {
    pub title: String,
    pub body: String,
}

/// 회차를 묶는 장. 원고에 장 제목이 없으면 `title` 이 비어 있다 — 맨 앞 하나뿐이다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportChapter {
    pub title: String,
    pub sections: Vec<ImportSection>,
}

/// 나눈 원고.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SplitManuscript {
    /// 맨 앞의 작품 제목과 한 줄 소개(`>`) — 회차도 장도 아니라서 넣지 않는다. 화면이 그대로 보여 준다.
    pub left_out: Vec<String>,
    pub chapters: Vec<ImportChapter>,
}

impl SplitManuscript {
    pub fn sections(&self) -> impl Iterator<Item = &ImportSection> {
        self.chapters.iter().flat_map(|c| &c.sections)
    }
}

/// 원고를 장과 회차로 나눈다. 글이 하나도 없으면 회차가 없다. `text` 의 줄바꿈은 LF 여야 한다.
///
/// 회차의 앞뒤 빈 줄은 뺀다(제목과 본문 사이의 빈 줄이다). 자동은 회차 → 장 → `#` 순서로, 둘 이상으로 나뉘거나
/// 장으로 묶이는 첫 기준을 쓴다.
pub fn split_manuscript(text: &str, rule: SplitRule) -> SplitManuscript {
    if rule == SplitRule::Auto {
        return [SplitRule::Episode, SplitRule::Chapter, SplitRule::MarkdownHeading]
            .into_iter()
            .map(|r| split_manuscript(text, r))
            .find(|m| m.sections().count() > 1 || m.chapters.iter().any(|c| !c.title.is_empty()))
            .unwrap_or_else(|| split_manuscript(text, SplitRule::None));
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let marks = match rule {
        SplitRule::MarkdownHeading => markdown_marks(&lines),
        SplitRule::None => vec![Mark::Text; lines.len()],
        _ => text_marks(&lines, rule),
    };
    let mut out = SplitManuscript { left_out: vec![], chapters: vec![ImportChapter::default()] };
    // 아직 넣지 않은 회차 — 제목 줄이 있었는지, 제목, 본문.
    let (mut open, mut title, mut body) = (false, String::new(), Vec::new());
    for (line, mark) in lines.iter().zip(marks) {
        match mark {
            Mark::Text => body.push(*line),
            Mark::LeftOut(t) => out.left_out.push(t),
            Mark::Section(t) => {
                close(&mut out, open, std::mem::replace(&mut title, t), &mut body);
                open = true;
            }
            Mark::Chapter(t) => {
                close(&mut out, open, std::mem::take(&mut title), &mut body);
                open = false;
                out.chapters.push(ImportChapter { title: t, sections: vec![] });
            }
        }
    }
    close(&mut out, open, title, &mut body);
    if out.chapters[0].sections.is_empty() {
        out.chapters.remove(0);
    }
    out
}

fn close(out: &mut SplitManuscript, open: bool, title: String, body: &mut Vec<&str>) {
    let first = body.iter().position(|l| !l.trim().is_empty());
    let last = body.iter().rposition(|l| !l.trim().is_empty());
    let text = first.zip(last).map(|(a, b)| body[a..=b].join("\n")).unwrap_or_default();
    body.clear();
    if open || !text.is_empty() {
        out.chapters.last_mut().expect("처음에 하나 넣었다").sections.push(ImportSection { title, body: text });
    }
}

/// 줄 하나가 하는 일.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Mark {
    Text,
    LeftOut(String),
    Section(String),
    Chapter(String),
}

/// 글로 된 원고 — 회차 제목은 번호로, 장 제목은 **바로 다음 글이 회차나 장 제목일 때만** 알아본다.
///
/// 장 제목은 "제2장 겨울" 같은 번호나 `#` 이 있거나, 번호가 없으면 [`crate::book::render_txt`] 가 두는 자리에
/// 있어야 한다: 앞에 빈 줄 셋(또는 파일 맨 앞), 뒤에 빈 줄 둘. 본문의 마지막 줄을 장 제목으로 잘못 보지 않으려는 것이다.
fn text_marks(lines: &[&str], rule: SplitRule) -> Vec<Mark> {
    let mut marks = vec![Mark::Text; lines.len()];
    // 장을 나누는 기준에서는 "1부"·"1권"이 장을 묶는다.
    let part = |line: &str| rule == SplitRule::Chapter && numbered(line, &["부", "部", "권", "巻", "卷"], "part");
    let written: Vec<usize> = (0..lines.len()).filter(|i| !lines[*i].trim().is_empty()).collect();
    // 다음 글이 제목인가 — 아니면 None, 제목이면 (그 줄이 "부"인가).
    let mut next: Option<bool> = None;
    for (at, &i) in written.iter().enumerate().rev() {
        let line = lines[i].trim();
        let after = written.get(at + 1).map(|n| n - i - 1);
        let before = at.checked_sub(1).map(|p| i - written[p] - 1);
        let last = after.is_none();
        let section = heading(line, rule);
        let chapter = if section.is_some() {
            section.clone().filter(|_| part(line) && next == Some(false))
        } else if next.is_some() || last {
            let marked = is_numbered(line).then(|| line.to_string());
            let hashed = || heading(line, SplitRule::MarkdownHeading).filter(|_| !last);
            let placed = || {
                let apart = before.is_none_or(|n| n >= 3) && after.is_some_and(|n| n >= 2);
                (apart && line.chars().count() <= MAX_HEADING).then(|| line.to_string())
            };
            marked.or_else(hashed).or_else(placed)
        } else {
            None
        };
        next = match (&chapter, &section) {
            (Some(_), _) => Some(false),
            (None, Some(_)) => Some(part(line)),
            (None, None) => None,
        };
        if let Some(t) = chapter {
            marks[i] = Mark::Chapter(t);
        } else if let Some(t) = section {
            marks[i] = Mark::Section(t);
        }
    }
    if !marks.iter().any(|m| matches!(m, Mark::Section(_))) {
        return vec![Mark::Text; lines.len()]; // 회차가 하나도 없으면 장도 아니다.
    }
    // 맨 앞 제목 바로 뒤에 또 장 제목이 오면 작품 제목이다.
    if let [first, second, ..] = written[..] {
        if let (Mark::Chapter(t), Mark::Chapter(_)) = (&marks[first], &marks[second]) {
            if !is_numbered(t) {
                marks[first] = Mark::LeftOut(t.clone());
            }
        }
    }
    marks
}

/// `#` 제목으로 된 원고. 글 없이 더 깊은 제목이 바로 이어지는 제목은 장이다. 그런 제목이 있는 깊이에서는
/// 글 없는 제목이 모두 장이다(빈 장).
fn markdown_marks(lines: &[&str]) -> Vec<Mark> {
    struct Head {
        at: usize,
        level: usize,
        title: String,
        /// 제목 아래의 글이 있는 줄.
        under: Vec<usize>,
    }
    let mut heads: Vec<Head> = Vec::new();
    let mut opening = true;
    for (i, line) in lines.iter().enumerate() {
        if let Some(title) = heading(line, SplitRule::MarkdownHeading) {
            let level = line.trim().chars().take_while(|c| *c == '#').count();
            heads.push(Head { at: i, level, title, under: vec![] });
        } else if !line.trim().is_empty() {
            match heads.last_mut() {
                Some(h) => h.under.push(i),
                None => opening = false, // 첫 제목보다 앞에 글이 있다.
            }
        }
    }
    let grouping: Vec<usize> =
        heads.windows(2).filter(|w| w[0].under.is_empty() && w[1].level > w[0].level).map(|w| w[0].level).collect();
    let chapter = |h: &Head| h.under.is_empty() && grouping.contains(&h.level);
    let mut marks = vec![Mark::Text; lines.len()];
    for h in &heads {
        marks[h.at] = if chapter(h) { Mark::Chapter(h.title.clone()) } else { Mark::Section(h.title.clone()) };
    }
    if let [first, second, ..] = &heads[..] {
        // 작품 제목 — 바로 뒤에 장이 오거나, 한 줄 소개만 있고 더 깊은 제목이 이어진다.
        let intro = !first.under.is_empty() && first.under.iter().all(|i| lines[*i].trim_start().starts_with('>'));
        let book = if intro { chapter(second) || second.level > first.level } else { chapter(first) && chapter(second) };
        if opening && book && !is_numbered(&first.title) {
            marks[first.at] = Mark::LeftOut(first.title.clone());
            for i in &first.under {
                marks[*i] = Mark::LeftOut(lines[*i].trim().to_string());
            }
        }
    }
    marks
}

/// "제2장", "1부 겨울", "1권" — 번호가 있어 작품 제목이 아니라 묶음의 제목임이 분명한 줄.
fn is_numbered(line: &str) -> bool {
    line.chars().count() <= MAX_HEADING
        && (heading(line, SplitRule::Chapter).is_some() || numbered(line, &["권", "巻", "卷"], "part"))
}

/// 제목 줄이면 제목을 준다.
fn heading(line: &str, rule: SplitRule) -> Option<String> {
    let line = line.trim();
    if line.chars().count() > MAX_HEADING {
        return None;
    }
    let found = match rule {
        SplitRule::Episode => numbered(line, &["화", "話"], "episode"),
        SplitRule::Chapter => numbered(line, &["장", "부", "章", "部"], "chapter"),
        SplitRule::MarkdownHeading => {
            let rest = line.trim_start_matches('#');
            let level = line.len() - rest.len();
            let title = rest.trim();
            return ((1..=3).contains(&level) && rest.starts_with(char::is_whitespace) && title.contains(|c| c != '#'))
                .then(|| title.trim_start_matches(|c: char| c == '#' || c.is_whitespace()).to_string());
        }
        SplitRule::Auto | SplitRule::None => false,
    };
    found.then(|| line.to_string())
}

/// 번호로 시작하는 제목인가 — "제3화", "3화 막차", "Episode 3: Rain". 번호 바로 뒤에 조사가 붙거나 뒤가 길면 문장이다.
fn numbered(line: &str, units: &[&str], word: &str) -> bool {
    let digits = |s: &str| s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let rest = if line.get(..word.len()).is_some_and(|w| w.eq_ignore_ascii_case(word)) {
        let number = &line[word.len()..];
        let start = number.trim_start();
        let after = &start[start.len() - digits(start)..];
        if start.len() == number.len() || after.len() == start.len() {
            return false;
        }
        after
    } else {
        let start = line.strip_prefix(['제', '第']).unwrap_or(line).trim_start();
        let after = &start[start.len() - digits(start)..];
        if after.len() == start.len() {
            return false;
        }
        let after = after.trim_start();
        match units.iter().find_map(|u| after.strip_prefix(u)) {
            Some(rest) => rest,
            None => return false,
        }
    };
    match rest.chars().next() {
        None => true,
        Some(c) if c.is_whitespace() || ".:-–—".contains(c) => {
            rest[c.len_utf8()..].trim().chars().count() <= MAX_AFTER_NUMBER
        }
        Some(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, seq::SliceRandom, Rng, SeedableRng};

    fn titles(text: &str, rule: SplitRule) -> Vec<String> {
        split_manuscript(text, rule).sections().map(|s| s.title.clone()).collect()
    }

    /// 제목 표시(`#`)와 앞뒤 공백을 뺀, 글이 있는 줄.
    fn lines(text: &str) -> Vec<String> {
        text.split('\n').map(|l| l.trim().trim_start_matches('#').trim().to_string()).filter(|l| !l.is_empty()).collect()
    }

    /// 속성 시험 — 어떤 글을 어떤 기준으로 나눠도 글이 있는 줄은 하나도 빠지거나 자리를 바꾸지 않는다.
    #[test]
    fn split_keeps_every_line() {
        const PIECES: &[&str] = &[
            "", " ", "\u{3000}", "제1화 막차", "제 2 화", "3화. 분실물", "제3화를 보고 나서", "10화가 끝났다.", "제1장", "2부 겨울",
            "chapter 3", "Chapter 4 Rain", "第5話 雨", "# 제목", "### 셋째", "#### 넷째", "#해시태그", "# ", "#", "---", "  들여 쓴 줄",
            "\t탭", "> 인용", "1권", "제2장 겨울", "\n\n", "\n\n\n봄\n\n", "이도는 장부를 덮었다.", "\u{feff}", "😀", "화", "제화", "제1", "99999999999999999999화",
        ];
        const RULES: [SplitRule; 5] =
            [SplitRule::Auto, SplitRule::Episode, SplitRule::Chapter, SplitRule::MarkdownHeading, SplitRule::None];
        let mut rng = StdRng::seed_from_u64(328);
        for round in 0..4_000 {
            let n = rng.gen_range(0..14);
            let text = (0..n).map(|_| *PIECES.choose(&mut rng).unwrap()).collect::<Vec<_>>().join("\n");
            for rule in RULES {
                let m = split_manuscript(&text, rule);
                let mut joined = m.left_out.clone();
                for c in &m.chapters {
                    joined.push(c.title.clone());
                    joined.extend(c.sections.iter().map(|s| format!("{}\n{}", s.title, s.body)));
                }
                assert_eq!(lines(&joined.join("\n")), lines(&text), "{round} {rule:?} {text:?}");
                let parts: Vec<_> = m.sections().collect();
                assert!(parts.iter().all(|s| !s.title.is_empty() || !s.body.trim().is_empty()), "빈 토막 {rule:?} {text:?}");
                assert!(parts.iter().skip(1).all(|s| !s.title.is_empty()), "제목 없는 토막은 맨 앞뿐이다 {rule:?} {text:?}");
                assert!(m.chapters.iter().skip(1).all(|c| !c.title.is_empty()), "제목 없는 장은 맨 앞뿐이다 {rule:?} {text:?}");
                assert_eq!(parts.is_empty(), text.trim().is_empty(), "글이 있으면 회차가 있다 {rule:?} {text:?}");
            }
        }
    }

    #[test]
    fn split_by_episode_chapter_and_markdown_heading() {
        let text = "작가의 말\n\n제1화 막차\n\n비가 왔다.\n\n  들여 쓴 줄\n\n\n제2화\n끝.";
        let parts = split_manuscript(text, SplitRule::Episode);
        assert_eq!(
            parts.sections().cloned().collect::<Vec<_>>(),
            [("", "작가의 말"), ("제1화 막차", "비가 왔다.\n\n  들여 쓴 줄"), ("제2화", "끝.")]
                .map(|(t, b)| ImportSection { title: t.into(), body: b.into() }),
        );
        assert_eq!(titles("제1장 여름\n글\n2부\n글\nCHAPTER 3: Rain\n글\n第4章\n글", SplitRule::Chapter), ["제1장 여름", "2부", "CHAPTER 3: Rain", "第4章"]);
        assert_eq!(titles("# 하나\n글\n## 둘\n글\n#### 넷은 아니다\n#셋도 아니다", SplitRule::MarkdownHeading), ["하나", "둘"]);
        assert_eq!(titles("1화. 가\n2화: 나\n 3 화 다\n第4話 라\nEpisode 5\nepisode 6 - 마", SplitRule::Episode), ["1화. 가", "2화: 나", "3 화 다", "第4話 라", "Episode 5", "episode 6 - 마"]);
        assert_eq!(split_manuscript("제1화\n글\n제2화\n글", SplitRule::None).sections().count(), 1, "나누지 않음");
        assert!(split_manuscript(" \n\u{3000}\n\t", SplitRule::Auto).chapters.is_empty(), "글이 없다");
        // 제목만 있는 회차도 남긴다.
        assert_eq!(split_manuscript("제1화\n\n제2화", SplitRule::Episode).sections().count(), 2);
    }

    /// 자동은 회차 → 장 → `#` 순서로, 둘 이상으로 나뉘는 첫 기준을 쓴다.
    #[test]
    fn auto_uses_the_first_rule_that_splits() {
        for (text, expected) in [
            ("# 1부\n제1화 가\n글\n제2화 나\n글", vec!["제1화 가", "제2화 나"]),
            ("제1장 가\n글\n제2장 나\n# 글", vec!["제1장 가", "제2장 나"]),
            ("# 가\n글\n# 나\n글", vec!["가", "나"]),
            ("제목이 없는 글\n둘째 줄", vec![""]),
            ("제1화 하나뿐\n글", vec![""]),
        ] {
            assert_eq!(titles(text, SplitRule::Auto), expected, "{text:?}");
        }
    }

    #[test]
    fn numbers_inside_sentences_are_not_headings() {
        for line in [
            "제3화를 보고 나서야 알았다.", "3화가 끝났다", "제3장을 넘기며 웃었다", "2부터 센다", "1장짜리 계약서", "그는 제3화 라고 말했다",
            "10화음", "제화 공장", "제 화가 났다", "제3 화면", "episodes 3", "chapter", "chapter three",
        ] {
            for rule in [SplitRule::Episode, SplitRule::Chapter] {
                assert_eq!(titles(line, rule), [""], "{rule:?} {line:?}");
            }
        }
        // 번호 뒤가 길면 문장이다.
        let at = |n: usize| format!("제3화 {}", "가".repeat(n));
        assert_eq!(titles(&at(MAX_AFTER_NUMBER), SplitRule::Episode).concat(), at(MAX_AFTER_NUMBER));
        assert_eq!(titles(&at(MAX_AFTER_NUMBER + 1), SplitRule::Episode), [""]);
        assert_eq!(titles(&format!("# {}", "가".repeat(MAX_HEADING + 1)), SplitRule::MarkdownHeading), [""]);
    }

    /// 화면에 보일 모양 — "-" 은 넣지 않은 줄, "[장]", 나머지는 회차 제목.
    fn shape(text: &str, rule: SplitRule) -> Vec<String> {
        let m = split_manuscript(text, rule);
        let mut out: Vec<String> = m.left_out.iter().map(|t| format!("-{t}")).collect();
        for c in &m.chapters {
            out.push(format!("[{}]", c.title));
            out.extend(c.sections.iter().map(|s| s.title.clone()));
        }
        out
    }

    #[test]
    fn chapter_titles_group_the_episodes_after_them() {
        for (text, expected) in [
            ("제1장 여름\n제1화\n글\n\n제2장 겨울\n\n제2화\n글", vec!["[제1장 여름]", "제1화", "[제2장 겨울]", "제2화"]),
            ("1권\n\n제1장\n제1화\n글\n제2장", vec!["[1권]", "[제1장]", "제1화", "[제2장]"]),
            ("작가의 말\n\n제1장\n제1화\n글\n제2화\n글", vec!["[]", "", "[제1장]", "제1화", "제2화"]),
            // 장 제목 뒤에 글이 있으면 본문이다.
            ("제1화\n글\n제2장 겨울\n눈이 왔다.\n제2화\n글", vec!["[]", "제1화", "제2화"]),
        ] {
            assert_eq!(shape(text, SplitRule::Auto), expected, "{text:?}");
        }
        assert_eq!(shape("1부\n제1장\n글\n2부\n글\n제2장\n글", SplitRule::Chapter), ["[1부]", "제1장", "2부", "제2장"], "글이 있는 부는 회차다");
    }

    /// 번호 없는 장 제목은 앞에 빈 줄 셋, 뒤에 빈 줄 둘일 때만 — 하나라도 모자라면 앞 회차의 글이다.
    #[test]
    fn unnumbered_chapter_title_needs_its_place() {
        let text = |before: usize, after: usize| format!("제1화\n글{}겨울{}제2화\n글", "\n".repeat(before + 1), "\n".repeat(after + 1));
        assert_eq!(shape(&text(3, 2), SplitRule::Episode), ["[]", "제1화", "[겨울]", "제2화"]);
        for (before, after) in [(2, 2), (3, 1), (0, 0)] {
            let m = split_manuscript(&text(before, after), SplitRule::Episode);
            assert!(m.sections().next().unwrap().body.ends_with("겨울"), "{before} {after}");
        }
        // 파일 맨 앞.
        assert_eq!(shape("책\n\n\n제1화\n글", SplitRule::Episode), ["[책]", "제1화"]);
        assert_eq!(shape("책\n\n제1화\n글", SplitRule::Episode), ["[]", "", "제1화"]);
        assert_eq!(shape("책\n\n\n\n첫 장\n\n\n제1화\n글", SplitRule::Episode), ["-책", "[첫 장]", "제1화"]);
    }

    #[test]
    fn markdown_titles_without_text_become_chapters() {
        for (text, expected) in [
            ("# 책\n\n> 소개\n\n## 첫 장\n### 가\n글\n### 나\n## 빈 장\n## 둘째 장\n### 다\n글\n## 끝", vec!["-책", "-> 소개", "[첫 장]", "가", "나", "[빈 장]", "[둘째 장]", "다", "[끝]"]),
            ("# 책\n# 1권\n## 첫 장\n### 가", vec!["-책", "[1권]", "[첫 장]", "가"]),
            ("# 1부\n## 첫 장\n### 가", vec!["[1부]", "[첫 장]", "가"]),
            ("# 책\n### 가\n글\n### 나", vec!["[책]", "가", "나"]),
            // 모두 같은 깊이면 글 없는 제목도 회차다.
            ("# 가\n# 나\n글\n# 다", vec!["[]", "가", "나", "다"]),
            // 앞에 글이 있으면 작품 제목이 아니다. 인용 아닌 글이 있으면 회차다.
            ("머리말\n# 책\n## 장\n### 가", vec!["[]", "", "[책]", "[장]", "가"]),
            ("# 여는 글\n글\n## 장\n### 가", vec!["[]", "여는 글", "[장]", "가"]),
        ] {
            assert_eq!(shape(text, SplitRule::MarkdownHeading), expected, "{text:?}");
        }
    }
}
