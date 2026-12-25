//! 목차 구조 편집의 순수 규칙 (D-105/D-108) — 권/장/절 이동 계획·그룹핑·리더 정책.
//!
//! DB 무의존 순수 함수로 두고(D-035/D-103), 핸들러는 계산된 결과를 트랜잭션으로
//! 반영만 한다. 이동 규칙:
//! - **절**: 같은 형제 그룹(동일 parent) 안에서 인접 절과 자리만 교환한다.
//!   장 경계를 넘지 않는다 — 넘기면 소속(parent)까지 바뀌어 의미가 달라진다.
//! - **장**: 화면 그룹(장 + 뒤따르는 절들) 블록 단위로 인접 단위와 통째로 교환한다.
//!   인접 단위가 권 구분자면 구분자를 넘어간다(= 소속 권이 바뀜).
//! - **권(구분자, D-108)**: 권은 트리가 아니라 선형 흐름에 꽂힌 **책갈피** — 단독
//!   단위로 인접 장 블록과 교환된다 = 경계가 장 단위로 움직인다.

/// 목차 노드 종류.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeKind {
    Part,
    Chapter,
    Section,
}

impl NodeKind {
    /// DB의 kind 문자열 → 종류(모르는 값은 section 취급 — 가장 보수적).
    /// (std FromStr가 아님 — 실패 없는 매핑이라 이름을 분리, clippy should_implement_trait)
    pub fn from_db(s: &str) -> Self {
        match s {
            "part" => NodeKind::Part,
            "chapter" => NodeKind::Chapter,
            _ => NodeKind::Section,
        }
    }
}

/// 목차 한 항목(문서 순서대로 전달).
#[derive(Clone, Debug)]
pub struct OutlineItem {
    pub id: i64,
    pub kind: NodeKind,
    pub parent_id: Option<i64>,
}

/// 문서 순서를 이동 단위로 나눈다: 선행 고아 절 묶음 | 권(단독) | 장+뒤따르는 절들.
/// (권 바로 뒤의 고아 절은 새 묶음 — 구분자는 컨테이너가 아니다.)
fn units(items: &[OutlineItem]) -> Vec<(NodeKind, Vec<usize>)> {
    let mut units: Vec<(NodeKind, Vec<usize>)> = Vec::new();
    for (i, n) in items.iter().enumerate() {
        match n.kind {
            NodeKind::Part | NodeKind::Chapter => units.push((n.kind, vec![i])),
            NodeKind::Section => match units.last_mut() {
                Some((NodeKind::Chapter | NodeKind::Section, grp)) => grp.push(i),
                _ => units.push((NodeKind::Section, vec![i])),
            },
        }
    }
    units
}

/// `target`을 위(`up=true`)/아래로 옮긴 **새 id 순서**를 계산한다.
/// 이동할 수 없으면(경계, 대상 없음) None — 호출부는 no-op 처리한다.
pub fn plan_move(items: &[OutlineItem], target: i64, up: bool) -> Option<Vec<i64>> {
    let idx = items.iter().position(|n| n.id == target)?;
    if items[idx].kind == NodeKind::Section {
        // 절: 같은 parent의 인접 형제 절을 찾아 두 위치를 교환.
        let mut ids: Vec<i64> = items.iter().map(|n| n.id).collect();
        let is_sibling = |j: &usize| {
            items[*j].kind == NodeKind::Section && items[*j].parent_id == items[idx].parent_id
        };
        let j = if up {
            (0..idx).rev().find(is_sibling)?
        } else {
            (idx + 1..items.len()).find(is_sibling)?
        };
        ids.swap(idx, j);
        return Some(ids);
    }
    // 권/장: 이동 단위끼리 통째 교환. 권↔장 블록 교환 = 경계가 장 단위로 이동,
    // 장이 권 구분자를 넘어가면 소속 권이 바뀐다 — 같은 메커니즘으로 둘 다 성립.
    let mut groups = units(items);
    let g = groups.iter().position(|(_, grp)| grp.first() == Some(&idx))?;
    let adj = if up { g.checked_sub(1)? } else { (g + 1 < groups.len()).then_some(g + 1)? };
    groups.swap(g, adj);
    Some(groups.into_iter().flat_map(|(_, grp)| grp).map(|i| items[i].id).collect())
}

/// 새 순서에서 **처음으로 달라진 위치**(=새 order_index). 이동 파급(하류 stale)의 기준점.
/// 순서가 그대로면 None.
pub fn first_changed_pos(items: &[OutlineItem], new_ids: &[i64]) -> Option<usize> {
    items.iter().zip(new_ids).position(|(old, new)| old.id != *new)
}

/// 이동 후 **절의 상대 순서**가 처음 달라진 절의 새 위치(order_index). 절 순서가 그대로면
/// None — 권 구분자만 움직인 경우가 여기 해당(이야기 흐름 무영향 → 하류 stale 불필요, D-108).
pub fn first_changed_section_pos(items: &[OutlineItem], new_ids: &[i64]) -> Option<usize> {
    let is_section: std::collections::HashSet<i64> =
        items.iter().filter(|n| n.kind == NodeKind::Section).map(|n| n.id).collect();
    let old: Vec<i64> = items
        .iter()
        .filter(|n| n.kind == NodeKind::Section)
        .map(|n| n.id)
        .collect();
    let new: Vec<(usize, i64)> = new_ids
        .iter()
        .enumerate()
        .filter(|(_, id)| is_section.contains(id))
        .map(|(pos, id)| (pos, *id))
        .collect();
    old.iter().zip(&new).find(|(o, (_, n))| *o != n).map(|(_, (pos, _))| *pos)
}

/// 권›장›절 3단 그룹핑(D-108) — 목차·리더 목차가 같은 규칙을 쓴다. 반환은 입력 인덱스.
/// 권 앞의 장/절은 무명 권(part=None), 장 앞의 절은 무명 장(chapter=None)에 묶인다.
pub struct GroupedChapter {
    pub chapter: Option<usize>,
    pub sections: Vec<usize>,
}
pub struct GroupedVolume {
    pub part: Option<usize>,
    pub chapters: Vec<GroupedChapter>,
}
pub fn group_outline(kinds: &[NodeKind]) -> Vec<GroupedVolume> {
    let mut vols: Vec<GroupedVolume> = Vec::new();
    for (i, k) in kinds.iter().enumerate() {
        match k {
            NodeKind::Part => vols.push(GroupedVolume { part: Some(i), chapters: Vec::new() }),
            NodeKind::Chapter => {
                if vols.is_empty() {
                    vols.push(GroupedVolume { part: None, chapters: Vec::new() });
                }
                let v = vols.last_mut().expect("직전에 보장");
                v.chapters.push(GroupedChapter { chapter: Some(i), sections: Vec::new() });
            }
            NodeKind::Section => {
                if vols.is_empty() {
                    vols.push(GroupedVolume { part: None, chapters: Vec::new() });
                }
                let v = vols.last_mut().expect("직전에 보장");
                if v.chapters.is_empty() {
                    v.chapters.push(GroupedChapter { chapter: None, sections: Vec::new() });
                }
                v.chapters.last_mut().expect("직전에 보장").sections.push(i);
            }
        }
    }
    vols
}

/// "완료 보존 초기화"(D-106)의 계획 — 무엇을 보존하고 무엇을 리셋하는지.
pub struct ResetPlan {
    /// 보존: 서사 순서상 **앞에서 끊기지 않고 이어진 완료 구간**. 책은 사슬이라
    /// 이 구간만이 "확정된 앞부분"으로 의미가 있다.
    pub keep: Vec<i64>,
    /// 리셋 대상(본문·이력·파생 상태 비움) — keep 이후 전부.
    pub reset: Vec<i64>,
    /// 리셋 중 "중간에 떨어진 완료 절"(섬) — 사용자가 승인까지 한 글이므로
    /// 본문을 이력 1건(스냅숏)으로 보관한 뒤 비운다.
    pub islands: Vec<i64>,
}

/// 절 목록(서사 순서, `(id, 완료여부)`)에서 초기화 계획을 세운다.
/// 완료여부 = 상태가 drafted/approved/reviewed **이고 본문이 있는** 절.
pub fn reset_plan(sections: &[(i64, bool)]) -> ResetPlan {
    let prefix_len = sections.iter().take_while(|(_, done)| *done).count();
    let keep = sections[..prefix_len].iter().map(|(id, _)| *id).collect();
    let rest = &sections[prefix_len..];
    ResetPlan {
        keep,
        reset: rest.iter().map(|(id, _)| *id).collect(),
        islands: rest.iter().filter(|(_, done)| *done).map(|(id, _)| *id).collect(),
    }
}

/// 리더 접근 판정의 입력 — 서사 순서의 절 하나.
pub struct ReaderSection {
    pub id: i64,
    pub has_body: bool,
    /// `book_nodes.status` — pending|generating|drafted|reviewing|reviewed|approved|needs_review|stale
    pub status: String,
}

/// **완성된 절**의 상태 — 초고 완료·승인·AI 퇴고 완료 (D-308).
///
/// 진행률·독자 공개·집필 문맥·하류 stale 이 모두 이 목록을 본다. SQL 에는
/// `status = ANY($n)` 로 묶어 넣는다 — 목록을 문장마다 다시 적으면 하나씩 빠진다.
pub const COMPLETE_STATUSES: [&str; 3] = ["drafted", "approved", "reviewed"];

/// 완성된 절인가 — [`COMPLETE_STATUSES`].
pub fn is_complete_status(status: &str) -> bool {
    COMPLETE_STATUSES.contains(&status)
}

/// 대중에게 내보여도 되는 절 상태인가 (D-149).
///
/// 집필이 끝난 것([`COMPLETE_STATUSES`])과 퇴고 중인 것(`reviewing` — 본문은 이미 완성본)만
/// 공개한다. `needs_review`(품질 게이트 탈락)·`stale`(목차 변경으로 어긋남)은 **본문이 있어도**
/// 작가가 손봐야 하는 원고다 — 발행 한 번에 이런 절까지 익명 방문자에게 나가면 안 된다.
pub fn is_publishable_status(status: &str) -> bool {
    is_complete_status(status) || status == "reviewing"
}

/// 리더(D-108)에서 뷰어에게 보이는 절 — **접근 범위의 단일 분기점**.
///
/// - 작가/관리자: 본문 있는 절 전부(상태 무관 — 집필 중 따라읽기).
/// - 그 외(발행된 책의 익명 독자): 첫 절부터 이어지는 **완성 구간의 접두사**만.
///   중간에 미완성·검토 필요 절이 나오면 거기서 끊는다 — 책은 앞에서 뒤로 읽는 것이라
///   구멍을 건너뛰고 뒤를 보여주면 독자가 앞뒤를 잃는다 (D-149).
/// - `published_upto`: 작가가 정한 공개 절 수(연재분). `None`이면 제한 없음.
///
/// 입력·반환 모두 서사 순서.
pub fn readable_for_viewer(
    sections: &[ReaderSection],
    is_author: bool,
    published_upto: Option<i64>,
) -> Vec<i64> {
    if is_author {
        return sections.iter().filter(|s| s.has_body).map(|s| s.id).collect();
    }
    let prefix: Vec<i64> = sections
        .iter()
        .take_while(|s| s.has_body && is_publishable_status(&s.status))
        .map(|s| s.id)
        .collect();
    match published_upto {
        Some(n) if n >= 0 => prefix.into_iter().take(n as usize).collect(),
        _ => prefix,
    }
}

/// 목차를 고친 뒤의 공개 절 수 (D-331). `before`·`after` 는 고치기 전과 뒤의 절 순서, `upto` 는 지금의 공개 절 수다.
///
/// 공개 범위는 앞에서부터 센 개수라, 목차가 바뀌면 같은 수가 다른 절을 가리킨다. 전에 비공개이던 절은 새 범위에
/// 절대 들어오지 않는다: 그런 절을 만나면 멈추고, 거기까지 남아 있는 마지막 공개 절에서 끊는다. 공개 절
/// 사이에 끼운 새 절은 세고, 마지막 공개 절 뒤에 더한 새 절은 세지 않는다(정하지 않은 공개다).
/// 절 수보다 넓게 정한 범위의 남는 몫은 작가가 앞으로 쓸 절에 준 것이라 그대로 둔다.
pub fn boundary_after(before: &[i64], after: &[i64], upto: i64) -> i64 {
    let upto = upto.max(0);
    let shown = (upto as usize).min(before.len());
    let was_public: std::collections::HashMap<i64, bool> =
        before.iter().enumerate().map(|(i, id)| (*id, i < shown)).collect();
    let mut last = 0;
    for (id, no) in after.iter().zip(1..) {
        match was_public.get(id) {
            Some(false) => break,
            Some(true) => last = no,
            None => {}
        }
    }
    last + upto - shown as i64
}

/// 절 `edited` 를 고쳐 확정하면 독자 화면에서 내려가는 **뒤** 절의 수 (D-315).
///
/// 확정은 뒤의 완성된 절을 stale 로 만들고, 독자에게는 이어지는 완성 구간만 보인다.
pub fn hidden_after_edit(mut sections: Vec<ReaderSection>, edited: i64, published_upto: Option<i64>) -> usize {
    let Some(at) = sections.iter().position(|s| s.id == edited) else { return 0 };
    let later: Vec<i64> = sections[at + 1..].iter().map(|s| s.id).collect();
    let mut visible = readable_for_viewer(&sections, false, published_upto);
    visible.retain(|id| later.contains(id));
    for s in &mut sections[at + 1..] {
        if is_complete_status(&s.status) {
            s.status = "stale".into();
        }
    }
    let kept = readable_for_viewer(&sections, false, published_upto);
    visible.iter().filter(|id| !kept.contains(id)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_after_edit_counts_only_later_sections_readers_see_now() {
        let book = |statuses: &[&str]| {
            statuses.iter().zip(1..).map(|(s, id)| ReaderSection { id, has_body: true, status: s.to_string() }).collect::<Vec<_>>()
        };
        let all = ["drafted", "reviewed", "approved", "drafted"];
        for (statuses, edited, upto, expected) in [
            (&all[..], 1, None, 3),
            (&all[..], 3, None, 1),
            (&all[..], 4, None, 0),
            // 공개 범위 밖의 절은 이미 안 보인다.
            (&all[..], 1, Some(2), 1),
            (&all[..], 2, Some(2), 0),
            (&all[..], 1, Some(0), 0),
            // 퇴고 중인 절은 stale 이 되지 않는다 — 바로 뒤면 남고, 그 뒤부터 내려간다.
            (&["drafted", "reviewing", "drafted"][..], 1, None, 1),
            // 앞이 끊겨 뒤가 이미 안 보인다.
            (&["drafted", "stale", "drafted"][..], 1, None, 0),
            (&["stale", "drafted"][..], 1, None, 0),
            (&all[..], 99, None, 0),
        ] {
            assert_eq!(hidden_after_edit(book(statuses), edited, upto), expected, "{statuses:?} {edited} {upto:?}");
        }
    }

    fn pt(id: i64) -> OutlineItem {
        OutlineItem { id, kind: NodeKind::Part, parent_id: None }
    }
    fn ch(id: i64) -> OutlineItem {
        OutlineItem { id, kind: NodeKind::Chapter, parent_id: None }
    }
    fn sec(id: i64, parent: i64) -> OutlineItem {
        OutlineItem { id, kind: NodeKind::Section, parent_id: Some(parent) }
    }
    fn orphan(id: i64) -> OutlineItem {
        OutlineItem { id, kind: NodeKind::Section, parent_id: None }
    }

    #[test]
    fn section_swaps_with_adjacent_sibling_only() {
        // 1장(10): 절 11,12,13 / 2장(20): 절 21
        let items = [ch(10), sec(11, 10), sec(12, 10), sec(13, 10), ch(20), sec(21, 20)];
        // 12를 위로 → 11과 교환
        assert_eq!(plan_move(&items, 12, true), Some(vec![10, 12, 11, 13, 20, 21]));
        // 12를 아래로 → 13과 교환
        assert_eq!(plan_move(&items, 12, false), Some(vec![10, 11, 13, 12, 20, 21]));
        // 그룹의 첫 절은 위로 못 감(장 경계 넘지 않음)
        assert_eq!(plan_move(&items, 11, true), None);
        // 그룹의 마지막 절은 아래로 못 감(2장으로 넘어가지 않음)
        assert_eq!(plan_move(&items, 13, false), None);
        // 외절(21)은 양방향 모두 불가
        assert_eq!(plan_move(&items, 21, true), None);
        assert_eq!(plan_move(&items, 21, false), None);
    }

    #[test]
    fn chapter_moves_as_whole_block() {
        // 1장(10)+절2개, 2장(20)+절1개, 3장(30)
        let items = [ch(10), sec(11, 10), sec(12, 10), ch(20), sec(21, 20), ch(30)];
        // 2장을 위로 → 1장 블록과 통째 교환
        assert_eq!(plan_move(&items, 20, true), Some(vec![20, 21, 10, 11, 12, 30]));
        // 2장을 아래로 → 3장과 교환
        assert_eq!(plan_move(&items, 20, false), Some(vec![10, 11, 12, 30, 20, 21]));
        // 첫 장 위로/마지막 장 아래로는 불가
        assert_eq!(plan_move(&items, 10, true), None);
        assert_eq!(plan_move(&items, 30, false), None);
    }

    #[test]
    fn chapter_swaps_with_leading_orphan_group() {
        // 고아 절 묶음(1,2)이 맨 앞, 그 뒤 1장(10)+절(11)
        let items = [orphan(1), orphan(2), ch(10), sec(11, 10)];
        // 1장을 위로 → 고아 묶음과 블록 교환(장이 앞으로)
        assert_eq!(plan_move(&items, 10, true), Some(vec![10, 11, 1, 2]));
        // 고아 절끼리는 서로 교환 가능(같은 parent=None 형제)
        assert_eq!(plan_move(&items, 2, true), Some(vec![2, 1, 10, 11]));
        // 고아 절이 장 안으로 내려가진 않음
        assert_eq!(plan_move(&items, 2, false), None);
    }

    #[test]
    fn part_divider_moves_boundary_one_chapter_at_a_time() {
        // 1권(100) › 1장(10)+절, 2장(20)+절 › 2권(200) › 3장(30)
        let items =
            [pt(100), ch(10), sec(11, 10), ch(20), sec(21, 20), pt(200), ch(30), sec(31, 30)];
        // 2권 구분자를 위로 → 2장 블록을 넘어감 = 2장이 2권 소속으로(경계가 장 단위 이동)
        assert_eq!(
            plan_move(&items, 200, true),
            Some(vec![100, 10, 11, 200, 20, 21, 30, 31])
        );
        // 2권 구분자를 아래로 → 3장 블록을 넘어감 = 3장이 1권 소속으로
        assert_eq!(
            plan_move(&items, 200, false),
            Some(vec![100, 10, 11, 20, 21, 30, 31, 200])
        );
        // 맨 앞 구분자는 위로 못 감
        assert_eq!(plan_move(&items, 100, true), None);
        // 장이 구분자를 넘어 이동 = 소속 권 변경 (2장 아래로 → 2권으로)
        assert_eq!(
            plan_move(&items, 20, false),
            Some(vec![100, 10, 11, 200, 20, 21, 30, 31])
        );
    }

    #[test]
    fn group_outline_builds_three_levels_with_anonymous_groups() {
        use NodeKind::*;
        // 고아 절 → 무명 권/무명 장, 그 뒤 권›장›절 정상 배치
        let kinds = [Section, Part, Chapter, Section, Section, Chapter, Part, Chapter];
        let vols = group_outline(&kinds);
        assert_eq!(vols.len(), 3);
        // 무명 권(고아 절 하나)
        assert!(vols[0].part.is_none());
        assert!(vols[0].chapters[0].chapter.is_none());
        assert_eq!(vols[0].chapters[0].sections, vec![0]);
        // 1번째 권: 장 2개(첫 장에 절 2개)
        assert_eq!(vols[1].part, Some(1));
        assert_eq!(vols[1].chapters.len(), 2);
        assert_eq!(vols[1].chapters[0].chapter, Some(2));
        assert_eq!(vols[1].chapters[0].sections, vec![3, 4]);
        assert_eq!(vols[1].chapters[1].chapter, Some(5));
        // 2번째 권: 빈 장 목록 아님 — 장 1개(절 없음)
        assert_eq!(vols[2].part, Some(6));
        assert_eq!(vols[2].chapters[0].chapter, Some(7));
        // 권이 없으면 단일 무명 권
        let flat = group_outline(&[Chapter, Section]);
        assert_eq!(flat.len(), 1);
        assert!(flat[0].part.is_none());
    }

    #[test]
    fn reset_plan_keeps_contiguous_prefix_and_flags_islands() {
        // 완·완·미·완·미 → 보존은 앞 연속 2개뿐, 중간 완료(4)는 섬으로 리셋+스냅숏.
        let s = [(1, true), (2, true), (3, false), (4, true), (5, false)];
        let p = reset_plan(&s);
        assert_eq!(p.keep, vec![1, 2]);
        assert_eq!(p.reset, vec![3, 4, 5]);
        assert_eq!(p.islands, vec![4]);
        // 1절부터 미완이면 전부 리셋(섬만 스냅숏).
        let p = reset_plan(&[(1, false), (2, true)]);
        assert_eq!((p.keep.len(), p.reset.len(), p.islands), (0, 2, vec![2]));
        // 전부 완료면 리셋할 게 없다.
        let p = reset_plan(&[(1, true), (2, true)]);
        assert_eq!((p.keep, p.reset.len(), p.islands.len()), (vec![1, 2], 0, 0));
        // 빈 목차.
        let p = reset_plan(&[]);
        assert!(p.keep.is_empty() && p.reset.is_empty() && p.islands.is_empty());
    }

    fn rsec(id: i64, has_body: bool, status: &str) -> ReaderSection {
        ReaderSection { id, has_body, status: status.into() }
    }

    #[test]
    fn author_reads_every_written_section_regardless_of_status() {
        let secs = [
            rsec(1, true, "drafted"),
            rsec(2, false, "pending"),
            rsec(3, true, "needs_review"),
        ];
        // 작가는 집필 중인 원고를 따라 읽는다 — 상태로 가리지 않는다.
        assert_eq!(readable_for_viewer(&secs, true, None), vec![1, 3]);
        assert!(readable_for_viewer(&[], true, None).is_empty());
    }

    #[test]
    fn public_reader_stops_at_first_unfinished_section() {
        // 발행했다고 검토 필요·미생성 절까지 익명 독자에게 나가면 안 된다 (D-149).
        let secs = [
            rsec(1, true, "drafted"),
            rsec(2, true, "approved"),
            rsec(3, true, "needs_review"), // 품질 게이트 탈락 — 여기서 끊긴다
            rsec(4, true, "drafted"),      // 뒤에 완성 절이 있어도 건너뛰지 않는다
        ];
        assert_eq!(readable_for_viewer(&secs, false, None), vec![1, 2]);

        // 본문이 없으면(생성 전) 당연히 끊긴다.
        let secs = [rsec(1, true, "drafted"), rsec(2, false, "generating"), rsec(3, true, "drafted")];
        assert_eq!(readable_for_viewer(&secs, false, None), vec![1]);

        // 첫 절부터 미완성이면 아무것도 안 보인다.
        assert!(readable_for_viewer(&[rsec(1, true, "stale")], false, None).is_empty());
    }

    #[test]
    fn published_upto_limits_public_prefix_only() {
        let secs = [rsec(1, true, "drafted"), rsec(2, true, "drafted"), rsec(3, true, "drafted")];
        // 연재분 경계: 앞에서부터 n개만 공개.
        assert_eq!(readable_for_viewer(&secs, false, Some(2)), vec![1, 2]);
        // 경계가 완성 구간보다 크면 아무 영향 없다.
        assert_eq!(readable_for_viewer(&secs, false, Some(99)), vec![1, 2, 3]);
        // 0이면 표지만 공개(본문 없음).
        assert!(readable_for_viewer(&secs, false, Some(0)).is_empty());
        // 작가에게는 경계가 적용되지 않는다 — 자기 원고다.
        assert_eq!(readable_for_viewer(&secs, true, Some(1)), vec![1, 2, 3]);
    }

    #[test]
    fn publishable_status_excludes_work_in_progress() {
        for s in ["drafted", "approved", "reviewing", "reviewed"] {
            assert!(is_publishable_status(s), "{s} 는 공개 가능해야");
        }
        for s in ["pending", "generating", "needs_review", "stale", ""] {
            assert!(!is_publishable_status(s), "{s} 는 공개되면 안 된다");
        }
    }

    #[test]
    fn missing_target_is_none_and_first_change_detected() {
        let items = [ch(10), sec(11, 10), sec(12, 10)];
        assert_eq!(plan_move(&items, 999, true), None);
        let moved = plan_move(&items, 12, true).unwrap();
        // 11↔12 교환 → 처음 달라지는 위치는 1(=새 order_index 기준 파급 시작점)
        assert_eq!(first_changed_pos(&items, &moved), Some(1));
        let same: Vec<i64> = items.iter().map(|n| n.id).collect();
        assert_eq!(first_changed_pos(&items, &same), None);
    }

    #[test]
    fn section_order_change_detection_ignores_divider_moves() {
        // 권 구분자(200)만 이동 → 절의 상대 순서 불변 → 파급 없음(None)
        let items = [pt(100), ch(10), sec(11, 10), ch(20), sec(21, 20), pt(200), ch(30), sec(31, 30)];
        let moved = plan_move(&items, 200, true).unwrap();
        assert_eq!(first_changed_pos(&items, &moved), Some(3), "전체 순서는 달라졌지만");
        assert_eq!(first_changed_section_pos(&items, &moved), None, "절 순서는 그대로 → stale 불필요");
        // 절 교환은 그 절의 새 위치를 돌려준다
        let moved = plan_move(&items, 21, true); // 같은 장 형제 없음 → None
        assert!(moved.is_none());
        let items2 = [ch(10), sec(11, 10), sec(12, 10)];
        let moved2 = plan_move(&items2, 12, true).unwrap();
        assert_eq!(first_changed_section_pos(&items2, &moved2), Some(1));
        // 장 블록 이동도 절 순서가 바뀌므로 감지된다
        let items3 = [ch(10), sec(11, 10), ch(20), sec(21, 20)];
        let moved3 = plan_move(&items3, 20, true).unwrap();
        assert_eq!(first_changed_section_pos(&items3, &moved3), Some(1));
    }

    #[test]
    fn boundary_after_follows_the_public_sections() {
        for (before, after, upto, expected, why) in [
            (&[1, 2, 3, 4][..], &[1, 2, 3, 4][..], 2, 2, "그대로"),
            (&[1, 2, 3, 4], &[1, 3, 4], 2, 1, "공개 절 삭제"),
            (&[1, 2, 3, 4], &[1, 2, 4], 2, 2, "비공개 절 삭제"),
            (&[1, 2, 3, 4], &[1, 3, 2, 4], 2, 1, "경계를 넘는 이동"),
            (&[1, 2, 3, 4], &[2, 1, 3, 4], 2, 2, "경계 안의 이동"),
            (&[1, 2, 3, 4], &[3, 4, 1, 2], 2, 0, "비공개 장이 맨 앞으로"),
            (&[1, 2, 3], &[1, 9, 2, 3], 2, 3, "경계 안 삽입"),
            (&[1, 2, 3], &[9, 1, 2, 3], 2, 3, "맨 앞 삽입"),
            (&[1, 2, 3], &[1, 2, 9, 3], 2, 2, "경계 바로 뒤 삽입"),
            (&[1, 2], &[1, 2, 9], 2, 2, "전부 공개한 책의 끝에 더하기"),
            (&[1, 2, 3], &[9, 1, 2, 3], 0, 0, "공개한 것이 없는 책"),
            (&[1, 2], &[], 2, 0, "모두 삭제"),
            (&[], &[9], 0, 0, "빈 책"),
            // 있는 것보다 넓게 정한 범위: 앞으로 쓸 회차 몫은 작가가 정한 만큼 그대로다.
            (&[1, 2], &[1, 2, 9], 5, 5, "넓은 범위에 더하기"),
            (&[1, 2], &[2], 5, 4, "넓은 범위에서 삭제"),
            (&[], &[9], 3, 3, "빈 책의 넓은 범위"),
        ] {
            assert_eq!(boundary_after(before, after, upto), expected, "{why}: {before:?} → {after:?}, {upto}");
        }
    }

    /// 작은 책의 모든 경우와 큰 책의 무작위 목차 — 비공개이던 절은 새 경계 안에 들어오지 않는다.
    #[test]
    fn boundary_after_never_opens_a_private_section() {
        fn check(before: &[i64], after: &[i64], upto: i64) {
            let case = || format!("{before:?} → {after:?}, {upto}");
            let new = boundary_after(before, after, upto);
            assert!(new >= 0, "{}", case());
            let private = &before[(upto as usize).min(before.len())..];
            let inside = &after[..(new as usize).min(after.len())];
            assert!(!inside.iter().any(|id| private.contains(id)), "비공개이던 절이 열렸다: {}", case());
            // 지나치게 닫지도 않는다: 첫 비공개 절보다 앞에 남은 공개 절은 모두 공개다.
            let first_private = after.iter().position(|id| private.contains(id)).unwrap_or(after.len());
            let kept = after[..first_private].iter().rposition(|id| before.contains(id));
            assert!(kept.is_none_or(|at| at < new as usize), "공개 절이 닫혔다: {}", case());
            // 범위가 있는 절을 넘지 않으면 끝에 더한 새 절은 비공개다.
            if upto <= before.len() as i64 {
                assert_eq!(new, kept.map_or(0, |at| at as i64 + 1), "{}", case());
            }
            assert_eq!(boundary_after(after, after, new), new, "다시 셈해도 같다: {}", case());
        }
        // 1·2·3 으로 된 책을 새 절 8·9 와 섞은 모든 순서.
        fn orders(rest: &[i64], head: &mut Vec<i64>, out: &mut Vec<Vec<i64>>) {
            out.push(head.clone());
            for (i, id) in rest.iter().enumerate() {
                let mut left = rest.to_vec();
                left.remove(i);
                head.push(*id);
                orders(&left, head, out);
                head.pop();
            }
        }
        let mut all = Vec::new();
        orders(&[1, 2, 3, 8, 9], &mut Vec::new(), &mut all);
        assert_eq!(all.len(), 326);
        for after in &all {
            for upto in 0..=5 {
                check(&[1, 2, 3], after, upto);
            }
        }
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..20_000 {
            let before: Vec<i64> = (0..next(30) as i64).collect();
            let mut after = before.clone();
            for new_id in 100..100 + next(6) as i64 {
                match next(3) {
                    0 if !after.is_empty() => drop(after.remove(next(after.len()))),
                    1 if !after.is_empty() => {
                        let (a, b) = (next(after.len()), next(after.len()));
                        after.swap(a, b);
                    }
                    _ => after.insert(next(after.len() + 1), new_id),
                }
            }
            check(&before, &after, next(before.len() + 4) as i64);
        }
    }
}
