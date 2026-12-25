//! 두 글의 문단 비교 (D-319) — DB·HTTP 를 모르는 순수 함수.
//!
//! 문단은 빈 줄(`"\n\n"`)로 나눈다 — 발행할 때 문단을 나누는 규칙과 같다. 조각 하나가 문단 하나라,
//! `same`+`del` 을 `"\n\n"` 로 이으면 옛 글, `same`+`add` 를 이으면 새 글이 된다.

use std::collections::HashMap;

const SEPARATOR: &str = "\n\n";
/// 앞뒤 공통 문단을 뗀 뒤 남은 문단 수의 곱이 이보다 크면 견주지 않는다 — 표가 이만큼 커진다.
const MAX_CELLS: usize = 4_000_000;
/// 두 글의 문단 수의 합이 이보다 많으면 견주지 않는다 — 조각마다 글을 한 벌 만든다.
const MAX_PARAGRAPHS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffOp {
    Same,
    /// 옛 글에만 있다.
    Del,
    /// 새 글에만 있다.
    Add,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DiffPart {
    pub op: DiffOp,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffResult {
    /// 한 곳이 바뀌었으면 `del` 들이 먼저, `add` 들이 뒤에 온다.
    Parts(Vec<DiffPart>),
    TooLarge,
}

pub fn diff_paragraphs(old: &str, new: &str) -> DiffResult {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.split(SEPARATOR).collect(), new.split(SEPARATOR).collect());
    if a.len() + b.len() > MAX_PARAGRAPHS {
        return DiffResult::TooLarge;
    }
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (mid_a, mid_b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    if mid_a.len().saturating_mul(mid_b.len()) > MAX_CELLS {
        return DiffResult::TooLarge;
    }

    let part = |op, text: &str| DiffPart { op, text: text.to_string() };
    let mut parts: Vec<DiffPart> = a[..head].iter().map(|t| part(DiffOp::Same, t)).collect();
    let mut added = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (x, y) in common(mid_a, mid_b).into_iter().chain([(mid_a.len(), mid_b.len())]) {
        parts.extend(mid_a[i..x].iter().map(|t| part(DiffOp::Del, t)));
        added.extend(mid_b[j..y].iter().map(|t| part(DiffOp::Add, t)));
        parts.append(&mut added);
        parts.extend(mid_a.get(x).map(|t| part(DiffOp::Same, t)));
        (i, j) = (x + 1, y + 1);
    }
    parts.extend(a[a.len() - tail..].iter().map(|t| part(DiffOp::Same, t)));
    DiffResult::Parts(parts)
}

/// 가장 긴 공통 부분 수열 — 짝이 되는 (a 자리, b 자리).
fn common<'t>(a: &[&'t str], b: &[&'t str]) -> Vec<(usize, usize)> {
    // 문단을 번호로 바꿔 견준다 — 긴 문단을 칸마다 다시 비교하지 않는다.
    let mut ids = HashMap::new();
    let mut number = |t: &'t str| {
        let next = ids.len();
        *ids.entry(t).or_insert(next)
    };
    let a: Vec<usize> = a.iter().map(|t| number(t)).collect();
    let b: Vec<usize> = b.iter().map(|t| number(t)).collect();
    // len[i][j] = a[i..] 와 b[j..] 의 공통 길이.
    let width = b.len() + 1;
    let mut len = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            len[i * width + j] = if a[i] == b[j] {
                len[(i + 1) * width + j + 1] + 1
            } else {
                len[(i + 1) * width + j].max(len[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            pairs.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if len[(i + 1) * width + j] >= len[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// 바뀐 문단이 몇 곳인가 — 한 곳에서 지운 문단과 더한 문단은 앞에서부터 짝지어 하나로 센다.
pub fn changed_paragraphs(parts: &[DiffPart]) -> usize {
    parts
        .split(|p| p.op == DiffOp::Same)
        .map(|run| {
            let deleted = run.iter().filter(|p| p.op == DiffOp::Del).count();
            deleted.max(run.len() - deleted)
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(old: &str, new: &str) -> Vec<DiffPart> {
        match diff_paragraphs(old, new) {
            DiffResult::Parts(p) => p,
            DiffResult::TooLarge => panic!("견줄 수 있는 크기다"),
        }
    }

    fn join(parts: &[DiffPart], drop: DiffOp) -> String {
        parts.iter().filter(|p| p.op != drop).map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n\n")
    }

    /// 재현되는 난수 (xorshift) — 새 의존성 없이 입력을 만든다.
    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// 짧은 두 수열의 공통 길이를 정의대로 센다.
    fn longest(a: &[&str], b: &[&str]) -> usize {
        match (a, b) {
            ([x, a_rest @ ..], [y, b_rest @ ..]) if x == y => 1 + longest(a_rest, b_rest),
            ([_, a_rest @ ..], [_, b_rest @ ..]) => longest(a_rest, b).max(longest(a, b_rest)),
            _ => 0,
        }
    }

    #[test]
    fn diff_reconstructs_both_sides() {
        let words = ["", "가", "나", "다", "\n", "가\n", " ", "👩‍👩‍👧"];
        let mut rng = Rng(20261225);
        for _ in 0..3000 {
            let mut text = || {
                let n = rng.below(8);
                (0..n).map(|_| words[rng.below(words.len())]).collect::<Vec<_>>().join("\n\n")
            };
            let (old, new) = (text(), text());
            let got = parts(&old, &new);
            assert_eq!(join(&got, DiffOp::Add), old, "{old:?} → {new:?}: {got:?}");
            assert_eq!(join(&got, DiffOp::Del), new, "{old:?} → {new:?}: {got:?}");
            // 같은 문단을 놓치지 않는다 — 다 지우고 다 더해도 위 둘은 성립한다.
            let (a, b): (Vec<&str>, Vec<&str>) = (old.split("\n\n").collect(), new.split("\n\n").collect());
            assert_eq!(got.iter().filter(|p| p.op == DiffOp::Same).count(), longest(&a, &b), "{old:?} → {new:?}");
            // 한 곳에서는 지운 문단이 먼저다.
            assert!(!got.windows(2).any(|w| w[0].op == DiffOp::Add && w[1].op == DiffOp::Del), "{got:?}");
            assert_eq!(changed_paragraphs(&got) == 0, old == new);
        }
    }

    #[test]
    fn diff_handles_empty_identical_and_oversized() {
        let ops = |old: &str, new: &str| parts(old, new).iter().map(|p| p.op).collect::<Vec<_>>();
        use DiffOp::*;
        for (old, new, expected, changed) in [
            ("", "", vec![Same], 0),
            ("가\n\n나", "가\n\n나", vec![Same, Same], 0),
            ("", "가", vec![Del, Add], 1),
            ("가", "", vec![Del, Add], 1),
            ("가", "가\n\n나", vec![Same, Add], 1),
            ("가\n\n나\n\n다", "가\n\n다", vec![Same, Del, Same], 1),
            // 한 줄바꿈은 같은 문단 안이다.
            ("가\n나", "가\n다", vec![Del, Add], 1),
            ("가\n\n나\n\n다\n\n라", "마\n\n나\n\n바\n\n사\n\n라", vec![Del, Add, Same, Del, Add, Add, Same], 3),
        ] {
            assert_eq!(ops(old, new), expected, "{old:?} → {new:?}");
            assert_eq!(changed_paragraphs(&parts(old, new)), changed, "{old:?} → {new:?}");
        }
        let many = |c: &str, n: usize| (0..n).map(|i| format!("{c}{i}")).collect::<Vec<_>>().join("\n\n");
        assert_eq!(parts(&many("가", 2000), &many("나", 2000)).len(), 4000, "곱이 딱 400만이면 견준다");
        assert_eq!(diff_paragraphs(&many("가", 2001), &many("나", 2000)), DiffResult::TooLarge);
        // 크기는 앞뒤 공통 문단을 뗀 뒤에 잰다.
        let long = many("가", 50_000);
        assert_eq!(changed_paragraphs(&parts(&long, &long.replace("가25000\n", "고침\n"))), 1);
        // 같은 글이어도 문단이 너무 많으면 조각을 만들지 않는다 — 빈 줄만 이어진 1MB 글이 수백 MB 를 쓴다.
        let blanks = |n: usize| "\n\n".repeat(n - 1);
        assert_eq!(parts(&blanks(50_000), &blanks(50_000)).len(), 50_000);
        assert!(matches!(diff_paragraphs(&blanks(50_001), &blanks(50_000)), DiffResult::TooLarge));
    }
}
