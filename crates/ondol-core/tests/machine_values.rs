//! 기계가 읽는 값에 사람용 서식이 섞이지 않게 하는 게이트 (D-243).
//!
//! `| num` 은 `18000` 을 `18,000` 으로 만든다 — **사람이 보는 자리에서만** 옳다.
//! 같은 값이 폼 입력값·메타 태그·데이터 속성에 들어가면 받는 쪽이 정수로 못 읽는다:
//! `<input value="18,000">` 은 서버 파싱이 깨지고, `<meta content="18,000">` 은
//! 크롤러가 가격을 못 읽는다.
//!
//! 전 화면에 `| num` 을 적용하다 실제로 밟았다 — 상품 상세의
//! `<meta property="product:price:amount">` 에 콤마가 들어갔다. 화면에는 아무 변화가 없어
//! 눈으로는 못 찾는다. 그래서 파일을 읽어 검사한다.

use std::path::{Path, PathBuf};

/// 값이 기계로 넘어가는 속성들. 여기 안에서는 서식 필터를 쓰지 않는다.
const MACHINE_ATTRS: &[&str] = &["value", "content", "style", "datetime", "min", "max", "step"];

/// 사람이 읽는 문자열로 바꾸는 필터들.
const HUMAN_FILTERS: &[&str] = &["| num", "|num", "| ago", "|ago"];

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "node_modules") {
                continue;
            }
            collect(&p, out);
        } else if p.extension().is_some_and(|x| x == "html") {
            out.push(p);
        }
    }
}

/// `attr="..."` 의 따옴표 안 내용을 뽑는다 (같은 줄에 여러 개 있을 수 있다).
fn attr_values<'a>(line: &'a str, attr: &str) -> Vec<&'a str> {
    let needle = format!("{attr}=\"");
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(i) = rest.find(&needle) {
        let after = &rest[i + needle.len()..];
        match after.find('"') {
            Some(j) => {
                out.push(&after[..j]);
                rest = &after[j + 1..];
            }
            None => break,
        }
    }
    out
}

#[test]
fn human_formatting_never_leaks_into_machine_values() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in ["templates", "themes", "skins"] {
        collect(&root.join(dir), &mut files);
    }
    assert!(!files.is_empty(), "템플릿을 하나도 못 찾았다 — 경로 규약이 바뀌었는지 확인");

    let mut offenders = Vec::new();
    for f in &files {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        for (i, line) in text.lines().enumerate() {
            if !HUMAN_FILTERS.iter().any(|x| line.contains(x)) {
                continue;
            }
            for attr in MACHINE_ATTRS {
                for v in attr_values(line, attr) {
                    if HUMAN_FILTERS.iter().any(|x| v.contains(x)) {
                        let rel = f.strip_prefix(&root).unwrap_or(f);
                        offenders.push(format!("{}:{} — {attr}=\"{v}\"", rel.display(), i + 1));
                    }
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "기계가 읽는 값에 사람용 서식 필터가 들어갔다 {}건 — 그 자리에서는 날값을 쓰세요:\n{}",
        offenders.len(),
        offenders.join("\n")
    );
}
