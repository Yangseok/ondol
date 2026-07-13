//! 목차 구조 편집의 순수 규칙 (D-105) — 절/장 순서 이동 계획.
//!
//! DB 무의존 순수 함수로 두고(D-035/D-103), 핸들러는 계산된 새 순서를 트랜잭션으로
//! 반영만 한다. 이동 규칙:
//! - **절**: 같은 형제 그룹(동일 parent) 안에서 인접 절과 자리만 교환한다.
//!   장 경계를 넘지 않는다 — 넘기면 소속(parent)까지 바뀌어 의미가 달라진다.
//! - **장**: 화면 그룹(장 + 뒤따르는 절들) 블록 단위로 인접 블록과 통째로 교환한다.
//!   (그룹 경계는 outline 핸들러의 ChapterGroup 묶음과 동일 — 문서 순서 기준.)

/// 목차 한 항목(문서 순서대로 전달).
#[derive(Clone, Debug)]
pub struct OutlineItem {
    pub id: i64,
    /// kind == "chapter"
    pub is_chapter: bool,
    pub parent_id: Option<i64>,
}

/// `target`을 위(`up=true`)/아래로 옮긴 **새 id 순서**를 계산한다.
/// 이동할 수 없으면(그룹의 끝, 대상 없음) None — 호출부는 no-op 처리한다.
pub fn plan_move(items: &[OutlineItem], target: i64, up: bool) -> Option<Vec<i64>> {
    let idx = items.iter().position(|n| n.id == target)?;
    let mut ids: Vec<i64> = items.iter().map(|n| n.id).collect();
    if !items[idx].is_chapter {
        // 절: 같은 parent의 인접 형제 절을 찾아 두 위치를 교환.
        let is_sibling =
            |j: &usize| !items[*j].is_chapter && items[*j].parent_id == items[idx].parent_id;
        let j = if up {
            (0..idx).rev().find(is_sibling)?
        } else {
            (idx + 1..items.len()).find(is_sibling)?
        };
        ids.swap(idx, j);
        return Some(ids);
    }
    // 장: 문서 순서를 그룹(선행 고아 절 묶음 | 장+뒤따르는 절들)으로 나눠 인접 그룹과 블록 교환.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, n) in items.iter().enumerate() {
        if n.is_chapter || groups.is_empty() {
            groups.push(vec![i]);
        } else {
            groups.last_mut().unwrap().push(i);
        }
    }
    let g = groups.iter().position(|grp| grp.first() == Some(&idx))?;
    let adj = if up { g.checked_sub(1)? } else { (g + 1 < groups.len()).then_some(g + 1)? };
    groups.swap(g, adj);
    Some(groups.into_iter().flatten().map(|i| items[i].id).collect())
}

/// 새 순서에서 **처음으로 달라진 위치**(=새 order_index). 이동 파급(하류 stale)의 기준점.
/// 순서가 그대로면 None.
pub fn first_changed_pos(items: &[OutlineItem], new_ids: &[i64]) -> Option<usize> {
    items.iter().zip(new_ids).position(|(old, new)| old.id != *new)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(id: i64) -> OutlineItem {
        OutlineItem { id, is_chapter: true, parent_id: None }
    }
    fn sec(id: i64, parent: i64) -> OutlineItem {
        OutlineItem { id, is_chapter: false, parent_id: Some(parent) }
    }
    fn orphan(id: i64) -> OutlineItem {
        OutlineItem { id, is_chapter: false, parent_id: None }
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
}
