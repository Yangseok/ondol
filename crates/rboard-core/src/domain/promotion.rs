//! 자동 등업 도메인 (D-058) — 순수 판정 로직(DB/HTTP 무의존, TDD).
//!
//! 등업의 실체는 더 높은 rank의 그룹을 부여하는 것(D-048). 여기서는 "이 회원이
//! 어떤 규칙을 충족하는가 / 어느 그룹까지 올라가야 하는가"만 계산한다. 실제
//! `user_groups` 변경·이력·알림은 응용 층(`application/promote_member.rs`)이 한다.

/// 회원의 현재 활동 집계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub points: i64,
    pub posts: i64,
    pub comments: i64,
    /// 가입 후 경과일
    pub days: i64,
}

/// 등업 규칙 — 대상 그룹과 4개 조건(모두 "이상", AND).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub target_group_id: i64,
    /// 대상 그룹의 rank (member_groups.rank). 승급 비교 기준.
    pub target_rank: i64,
    pub min_points: i64,
    pub min_posts: i64,
    pub min_comments: i64,
    pub min_days: i64,
    /// true=자동 부여, false=관리자 승인 큐 경유
    pub auto: bool,
}

impl Rule {
    /// 회원이 이 규칙의 4조건을 모두 충족하는가.
    pub fn qualifies(&self, s: &Stats) -> bool {
        s.points >= self.min_points
            && s.posts >= self.min_posts
            && s.comments >= self.min_comments
            && s.days >= self.min_days
    }
}

/// 자동 승급 대상 — 충족하는 `auto` 규칙 중 `target_rank`가 현재보다 높고 가장 높은 것.
/// 여러 단계를 한꺼번에 충족하면 최고 단계로 점프한다.
pub fn best_promotion(rules: &[Rule], s: &Stats, current_rank: i64) -> Option<Rule> {
    rules
        .iter()
        .filter(|r| r.auto && r.target_rank > current_rank && r.qualifies(s))
        .max_by_key(|r| r.target_rank)
        .copied()
}

/// 강등 판정(토글 on일 때): 규칙이 있는데 더 이상 충족하지 못하면 회수 대상.
/// (적용 층은 자동부여 그룹에만 이걸 적용한다 — 수동 임명 그룹은 보호)
pub fn should_demote(rule: &Rule, s: &Stats) -> bool {
    !rule.qualifies(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(rank: i64, p: i64, posts: i64, c: i64, d: i64) -> Rule {
        Rule {
            target_group_id: rank,
            target_rank: rank,
            min_points: p,
            min_posts: posts,
            min_comments: c,
            min_days: d,
            auto: true,
        }
    }

    #[test]
    fn qualifies_needs_all_four_conditions() {
        let r = rule(5, 1000, 10, 20, 7);
        let ok = Stats { points: 1000, posts: 10, comments: 20, days: 7 }; // 정확히 경계
        assert!(r.qualifies(&ok));
        // 각 항목이 하나라도 1 부족하면 실패
        assert!(!r.qualifies(&Stats { points: 999, ..ok }));
        assert!(!r.qualifies(&Stats { posts: 9, ..ok }));
        assert!(!r.qualifies(&Stats { comments: 19, ..ok }));
        assert!(!r.qualifies(&Stats { days: 6, ..ok }));
    }

    #[test]
    fn best_promotion_jumps_to_highest_qualified() {
        let rules = vec![
            rule(5, 1000, 10, 0, 0),
            rule(8, 5000, 50, 0, 0),
        ];
        // 둘 다 충족 → 최고 단계(8)로
        let s = Stats { points: 6000, posts: 60, comments: 0, days: 0 };
        assert_eq!(best_promotion(&rules, &s, 2).map(|r| r.target_rank), Some(8));
        // 5만 충족 → 5
        let s2 = Stats { points: 1200, posts: 12, comments: 0, days: 0 };
        assert_eq!(best_promotion(&rules, &s2, 2).map(|r| r.target_rank), Some(5));
    }

    #[test]
    fn best_promotion_ignores_current_or_lower_rank() {
        let rules = vec![rule(5, 1000, 10, 0, 0)];
        let s = Stats { points: 9999, posts: 99, comments: 0, days: 0 };
        // 이미 rank 5 이상이면 등업 없음
        assert!(best_promotion(&rules, &s, 5).is_none());
        assert!(best_promotion(&rules, &s, 8).is_none());
    }

    #[test]
    fn best_promotion_skips_non_auto_rules() {
        let mut r = rule(5, 0, 0, 0, 0);
        r.auto = false;
        let s = Stats { points: 0, posts: 0, comments: 0, days: 0 };
        assert!(best_promotion(&[r], &s, 2).is_none());
    }

    #[test]
    fn should_demote_when_below_threshold() {
        let r = rule(5, 1000, 10, 0, 0);
        assert!(should_demote(&r, &Stats { points: 500, posts: 5, comments: 0, days: 0 }));
        assert!(!should_demote(&r, &Stats { points: 1000, posts: 10, comments: 0, days: 0 }));
    }
}
