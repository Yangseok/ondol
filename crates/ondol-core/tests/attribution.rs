//! 사진 자산 출처 추적 게이트 (D-238).
//!
//! `docs/ATTRIBUTION.md` 는 Unsplash 라이선스상 **의무가 아니라 규약**이다(표기 의무 없음).
//! 그래서 아무도 강제하지 않으면 조용히 빠진다 — 실제로 `themes/shop` 의 두 장이
//! 기록 없이 들어와 있었고, 이 테스트를 쓰면서야 발견했다.
//!
//! 검사는 하나다: **저장소의 모든 `.webp` 가 출처로 추적되는가.**
//! 문서에 자기 경로가 적혀 있거나, 이미 적힌 사진과 **내용이 같은 사본**이면 통과한다 —
//! 사본까지 24줄을 더 적게 만들면 표가 규약이 아니라 잡일이 되고, 잡일은 결국 빠진다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            // 개발용 의존성 디렉터리는 저장소 자산이 아니다
            if p.file_name().is_some_and(|n| n == "node_modules") {
                continue;
            }
            collect(&p, out);
        } else if p.extension().is_some_and(|x| x == "webp") {
            out.push(p);
        }
    }
}

#[test]
fn every_photo_is_credited() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let doc = std::fs::read_to_string(root.join("docs/ATTRIBUTION.md")).expect("ATTRIBUTION.md");

    let mut photos = Vec::new();
    for dir in ["themes", "sites"] {
        collect(&root.join(dir), &mut photos);
    }
    assert!(!photos.is_empty(), "사진을 하나도 못 찾았다 — 경로 규약이 바뀌었는지 확인");

    let rel = |p: &Path| p.strip_prefix(&root).unwrap_or(p).to_string_lossy().replace('\\', "/");

    // 내용이 같은 파일끼리 묶는다 — 한 묶음에 문서에 적힌 것이 하나라도 있으면 전부 추적된 것이다.
    let mut by_bytes: HashMap<Vec<u8>, Vec<PathBuf>> = HashMap::new();
    for p in &photos {
        let bytes = std::fs::read(p).unwrap_or_default();
        by_bytes.entry(bytes).or_default().push(p.clone());
    }

    let mut missing: Vec<String> = Vec::new();
    for group in by_bytes.values() {
        if group.iter().any(|p| doc.contains(&rel(p))) {
            continue;
        }
        missing.extend(group.iter().map(|p| rel(p)));
    }
    missing.sort();
    assert!(
        missing.is_empty(),
        "docs/ATTRIBUTION.md 에 출처가 없는 사진 {}장 — 원본 한 줄을 추가하세요:\n{}",
        missing.len(),
        missing.join("\n")
    );
}
