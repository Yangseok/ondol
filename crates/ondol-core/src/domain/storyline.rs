//! 회차에 따라 달라지는 설정 — 관계·사건·복선의 거둘 회차 (D-326). DB·HTTP 를 모르는 순수 함수.
//!
//! "어느 회차를 쓰는가"에 따라 모델에 보낼 것이 달라진다. 뒤 회차의 것은 앞 회차에 넣지 않는다.
//! 회차의 자리는 저장해 두지 않고 조회할 때의 목차 순서(`order_index`)로 견준다 — 회차를 옮기면 따라 바뀐다.

/// 관계가 시작되는 때.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// 처음부터.
    Beginning,
    /// 그 회차부터 — 값은 회차의 목차 순서.
    At(i64),
    /// 시작 회차가 지워졌다. "처음부터"로 보지 않는다 — 어디에도 넣지 않는다.
    Lost,
}

impl Start {
    /// 저장된 모양(처음부터인가, 시작 회차의 순서)에서.
    pub fn from_row(from_start: bool, node_order: Option<i64>) -> Self {
        match (from_start, node_order) {
            (true, _) => Self::Beginning,
            (false, Some(order)) => Self::At(order),
            (false, None) => Self::Lost,
        }
    }

    /// `at` 회차를 쓸 때 이미 시작됐는가. 그 회차에서 시작하는 것도 시작된 것이다.
    pub fn started_by(self, at: i64) -> bool {
        match self {
            Self::Beginning => true,
            Self::At(order) => order <= at,
            Self::Lost => false,
        }
    }
}

/// `at` 회차에서 유효한 관계의 자리(`rows` 의 색인) — 두 사람(방향 포함)마다 그 회차까지 시작된 것 가운데 가장 나중 것 하나.
///
/// `rows` 는 (누가, 누구를, 시작). 자리를 잃은 관계와 뒤 회차에서 시작하는 관계는 빠진다.
/// 돌려주는 색인은 `rows` 의 순서를 지킨다.
pub fn effective_relations(rows: &[(i64, i64, Start)], at: i64) -> Vec<usize> {
    // "처음부터"는 어떤 회차보다 앞이다.
    let rank = |s: Start| match s {
        Start::Beginning => (0, 0),
        Start::At(order) => (1, order),
        Start::Lost => (-1, 0),
    };
    let mut latest: Vec<usize> = Vec::new();
    for (i, (from, to, start)) in rows.iter().enumerate() {
        if !start.started_by(at) {
            continue;
        }
        match latest.iter_mut().find(|j| (rows[**j].0, rows[**j].1) == (*from, *to)) {
            Some(j) if rank(*start) >= rank(rows[*j].2) => *j = i,
            Some(_) => {}
            None => latest.push(i),
        }
    }
    latest.sort_unstable();
    latest
}

/// `at` 회차까지 나온 사건인가. 나오는 회차가 지워진 사건(`None`)은 아니다.
pub fn event_visible(node_order: Option<i64>, at: i64) -> bool {
    node_order.is_some_and(|order| order <= at)
}

/// 거두기로 한 회차가 지났는데 아직 거두지 못했는가. 거두기로 한 그 회차를 쓰는 중이면 아직 지난 것이 아니다.
pub fn thread_overdue(open: bool, due_order: Option<i64>, now: i64) -> bool {
    open && due_order.is_some_and(|due| due < now)
}

/// 지금 쓰는 회차의 자리(`sections` 의 색인) — 앞에서부터 다 쓴 회차가 끊기지 않고 이어진 마지막 회차.
/// 첫 회차도 아직이면 첫 회차다. 회차가 없으면 `None`.
///
/// `sections` 는 목차 순서대로의 "다 썼는가".
pub fn current_episode(sections: &[bool]) -> Option<usize> {
    if sections.is_empty() {
        return None;
    }
    Some(sections.iter().take_while(|done| **done).count().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Start::{At, Beginning, Lost};

    #[test]
    fn the_latest_relation_started_by_the_episode_wins() {
        // 서이도(1) → 문하진(2): 처음부터, 12화부터, 16화부터.
        let rows = [(1, 2, Beginning), (1, 2, At(12)), (1, 2, At(16))];
        // 시작 전 · 당일 · 이후 경계.
        assert_eq!(effective_relations(&rows, 11), [0]);
        assert_eq!(effective_relations(&rows, 12), [1]);
        assert_eq!(effective_relations(&rows, 13), [1]);
        assert_eq!(effective_relations(&rows, 15), [1]);
        assert_eq!(effective_relations(&rows, 16), [2]);
        assert_eq!(effective_relations(&rows, i64::MAX), [2]);
        assert_eq!(effective_relations(&rows, i64::MIN), [0]);
    }

    #[test]
    fn a_relation_that_has_not_started_is_absent() {
        // 처음부터가 없는 관계는 시작 회차 앞에서 아예 없다.
        let rows = [(2, 1, At(12))];
        assert_eq!(effective_relations(&rows, 11), Vec::<usize>::new());
        assert_eq!(effective_relations(&rows, 12), [0]);
        assert_eq!(effective_relations(&[], 3), Vec::<usize>::new());
    }

    #[test]
    fn direction_and_pair_are_kept_apart() {
        let rows = [(1, 2, Beginning), (2, 1, Beginning), (1, 3, At(4)), (1, 2, At(4)), (3, 1, At(9))];
        assert_eq!(effective_relations(&rows, 4), [1, 2, 3]);
        assert_eq!(effective_relations(&rows, 3), [0, 1]);
        assert_eq!(effective_relations(&rows, 9), [1, 2, 3, 4]);
    }

    #[test]
    fn a_relation_whose_start_was_deleted_is_never_used() {
        // 시작 회차가 지워진 관계는 "처음부터"가 되지 않는다 — 앞의 관계가 그대로 유효하다.
        let rows = [(1, 2, Beginning), (1, 2, Lost), (1, 3, Lost)];
        assert_eq!(effective_relations(&rows, 0), [0]);
        assert_eq!(effective_relations(&rows, i64::MAX), [0]);
        assert!(!Lost.started_by(i64::MAX));
        assert_eq!(Start::from_row(false, None), Lost);
        assert_eq!(Start::from_row(true, None), Beginning);
        assert_eq!(Start::from_row(false, Some(3)), At(3));
    }

    #[test]
    fn rows_in_any_order_give_the_same_answer() {
        // 저장 순서가 회차 순서와 달라도(나중에 앞 회차의 관계를 적어 넣었다) 회차로 고른다.
        let rows = [(1, 2, At(16)), (1, 2, At(12)), (1, 2, Beginning)];
        assert_eq!(effective_relations(&rows, 11), [2]);
        assert_eq!(effective_relations(&rows, 14), [1]);
        assert_eq!(effective_relations(&rows, 20), [0]);
        // 같은 회차에서 시작하는 것이 둘이면(회차를 옮겨 겹쳤다) 나중에 적은 것이다.
        assert_eq!(effective_relations(&[(1, 2, At(5)), (1, 2, At(5))], 5), [1]);
    }

    #[test]
    fn events_show_up_from_their_episode_on() {
        assert!(!event_visible(Some(12), 11));
        assert!(event_visible(Some(12), 12));
        assert!(event_visible(Some(12), 13));
        assert!(!event_visible(None, i64::MAX));
    }

    #[test]
    fn a_thread_is_overdue_only_after_its_episode_has_passed() {
        assert!(thread_overdue(true, Some(11), 12));
        assert!(!thread_overdue(true, Some(12), 12), "거두기로 한 회차를 쓰는 중이다");
        assert!(!thread_overdue(true, Some(13), 12));
        assert!(!thread_overdue(true, None, 12), "거둘 회차를 정하지 않았다");
        assert!(!thread_overdue(false, Some(1), 12), "이미 거뒀다");
    }

    #[test]
    fn the_current_episode_is_the_last_of_the_finished_run() {
        assert_eq!(current_episode(&[]), None);
        assert_eq!(current_episode(&[false, false]), Some(0));
        assert_eq!(current_episode(&[true, false, true]), Some(0));
        assert_eq!(current_episode(&[true, true, false, true]), Some(1));
        assert_eq!(current_episode(&[true, true, true]), Some(2));
    }
}
