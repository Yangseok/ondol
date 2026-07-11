//! 유스케이스: 자동 등업 (D-058).
//!
//! 순수 판정은 [`crate::domain::promotion`]이 하고, 여기서는 집계·`user_groups` 변경·
//! 이력·알림·축하 포인트를 오케스트레이션한다. 포인트의 `points::give`처럼 단일 진입점
//! (`evaluate`)으로만 등업이 일어나게 해 정합성을 유지한다.

use serde::Serialize;

use crate::domain::promotion::{
    best_promotion, next_target, progress_conditions, should_demote, ConditionKind, Rule, Stats,
};
use crate::error::Result;
use crate::AppState;

/// 규칙 + 대상 그룹 이름(알림·표시용)을 함께 들고 다니는 행.
#[derive(Debug, Clone)]
struct RuleRow {
    rule: Rule,
    group_name: String,
}

/// 활성 등업 규칙(+ 대상 그룹 rank/이름)을 정렬해 읽는다.
async fn active_rules(state: &AppState) -> Result<Vec<RuleRow>> {
    #[derive(sqlx::FromRow)]
    struct RuleR {
        target_group_id: i64,
        target_rank: i64,
        group_name: String,
        min_points: i64,
        min_posts: i64,
        min_comments: i64,
        min_days: i64,
        auto: bool,
    }
    let rows: Vec<RuleR> = sqlx::query_as(
        r#"SELECT pr.target_group_id, g.rank AS target_rank, g.name AS group_name,
                  pr.min_points, pr.min_posts, pr.min_comments, pr.min_days, pr.auto
           FROM promotion_rules pr
           JOIN member_groups g ON g.id = pr.target_group_id
           WHERE pr.is_active
           ORDER BY g.rank, pr.sort_order, pr.id"#,
    )
    .fetch_all(&state.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| RuleRow {
            rule: Rule {
                target_group_id: r.target_group_id,
                target_rank: r.target_rank,
                min_points: r.min_points,
                min_posts: r.min_posts,
                min_comments: r.min_comments,
                min_days: r.min_days,
                auto: r.auto,
            },
            group_name: r.group_name,
        })
        .collect())
}

/// 회원의 현재 활동 집계 + 보유 그룹 rank 최댓값(=현재 순위).
async fn collect(state: &AppState, user_id: i64) -> Result<(Stats, i64)> {
    #[derive(sqlx::FromRow)]
    struct Agg {
        points: i64,
        posts: i64,
        comments: i64,
        days: i64,
        current_rank: i64,
    }
    let agg: Agg = sqlx::query_as(
        r#"SELECT
             COALESCE(u.point, 0)                                              AS points,
             (SELECT COUNT(*) FROM posts    p WHERE p.user_id = u.id)          AS posts,
             (SELECT COUNT(*) FROM comments c WHERE c.user_id = u.id)          AS comments,
             GREATEST(0, EXTRACT(DAY FROM (now() - u.created_at)))::BIGINT      AS days,
             COALESCE((SELECT MAX(g.rank) FROM user_groups ug
                       JOIN member_groups g ON g.id = ug.group_id
                       WHERE ug.user_id = u.id), 1)                            AS current_rank
           FROM users u WHERE u.id = $1"#,
    )
    .bind(user_id)
    .fetch_one(&state.pool)
    .await?;
    Ok((
        Stats { points: agg.points, posts: agg.posts, comments: agg.comments, days: agg.days },
        agg.current_rank,
    ))
}

async fn notify(state: &AppState, user_id: i64, message: &str) -> Result<()> {
    sqlx::query("INSERT INTO notifications (user_id, message, post_id, is_read) VALUES ($1, $2, NULL, false)")
        .bind(user_id)
        .bind(message)
        .execute(&state.pool)
        .await?;
    Ok(())
}

/// 그룹 부여 쓰기 묶음(단일 경로): user_groups + promotion_history + 알림.
/// 자동 등업(evaluate)과 관리자 수동 등업이 이 한 경로를 공유해 기록·알림 형식이 갈라지지 않는다.
async fn apply_grant(
    state: &AppState,
    user_id: i64,
    group_id: i64,
    kind: &str,
    note: &str,
    message: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(user_id)
        .bind(group_id)
        .execute(&state.pool)
        .await?;
    sqlx::query("INSERT INTO promotion_history (user_id, group_id, kind, note) VALUES ($1, $2, $3, $4)")
        .bind(user_id)
        .bind(group_id)
        .bind(kind)
        .bind(note)
        .execute(&state.pool)
        .await?;
    notify(state, user_id, message).await
}

/// 관리자 수동 등업/승인 (kind='manual'). 그룹이 없으면 아무것도 하지 않고 None.
/// 권한상승 차단(액터 검사)은 표현 계층(관리자 핸들러)의 책임 — 여기는 기록 규칙만 담당.
pub async fn grant_manual(
    state: &AppState,
    user_id: i64,
    group_id: i64,
    note: &str,
) -> Result<Option<String>> {
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM member_groups WHERE id = $1")
        .bind(group_id)
        .fetch_optional(&state.pool)
        .await?;
    let Some(name) = name else {
        return Ok(None);
    };
    apply_grant(state, user_id, group_id, "manual", note, &format!("nt.promotion_grant\u{1f}{}", name))
        .await?;
    Ok(Some(name))
}

/// 관리자 수동 강등 — 그룹 회수 + 이력(kind='demote'). 알림은 보내지 않는다(운영 관행 유지).
pub async fn revoke_manual(state: &AppState, user_id: i64, group_id: i64) -> Result<()> {
    sqlx::query("DELETE FROM user_groups WHERE user_id = $1 AND group_id = $2")
        .bind(user_id)
        .bind(group_id)
        .execute(&state.pool)
        .await?;
    sqlx::query("INSERT INTO promotion_history (user_id, group_id, kind, note) VALUES ($1, $2, 'demote', '관리자 수동 강등')")
        .bind(user_id)
        .bind(group_id)
        .execute(&state.pool)
        .await?;
    Ok(())
}

/// 등업 판정 단일 진입점. 트리거(글/댓글 작성·로그인·재평가)에서 호출한다.
/// 승급이 일어났으면 새 그룹 이름을 돌려준다(없으면 None). 강등도 여기서 처리.
pub async fn evaluate(state: &AppState, user_id: i64) -> Result<Option<String>> {
    let rules = active_rules(state).await?;
    if rules.is_empty() {
        return Ok(None);
    }
    let (stats, current_rank) = collect(state, user_id).await?;

    // ── 승급 ──
    let rule_list: Vec<Rule> = rules.iter().map(|r| r.rule).collect();
    let promoted = if let Some(best) = best_promotion(&rule_list, &stats, current_rank) {
        let name = rules
            .iter()
            .find(|r| r.rule.target_group_id == best.target_group_id)
            .map(|r| r.group_name.clone())
            .unwrap_or_default();
        // user_groups 부여 + 이력 + 알림(공유 경로) + (설정 시) 축하 포인트
        apply_grant(
            state,
            user_id,
            best.target_group_id,
            "auto",
            &format!("자동 등업: {}", name),
            &format!("nt.promotion_auto\u{1f}{}", name),
        )
        .await?;
        let bonus = crate::handlers::setting_value(state, "promotion_bonus_point", "0")
            .await?
            .parse::<i64>()
            .unwrap_or(0);
        if bonus > 0 {
            crate::points::give(&state.db, user_id, bonus, &format!("pt.promotion\u{1f}{}", name)).await?;
        }
        Some(name)
    } else {
        None
    };

    // ── 강등(토글 on일 때만, 자동부여분만 회수) ──
    let allow_demote = crate::handlers::setting_value(state, "promotion_allow_demote", "0").await? == "1";
    if allow_demote {
        demote_if_needed(state, user_id, &rules, &stats).await?;
    }
    Ok(promoted)
}

/// 자동부여(promotion_history kind='auto')된 그룹 중, 해당 규칙을 더 이상 충족하지
/// 못하는 것을 회수한다. 수동 임명(kind='manual') 그룹은 건드리지 않는다.
async fn demote_if_needed(state: &AppState, user_id: i64, rules: &[RuleRow], stats: &Stats) -> Result<()> {
    // 현재 보유 그룹 중 "자동부여 이력이 있고 수동부여 이력은 없는" 그룹만 회수 후보
    let auto_groups: Vec<i64> = sqlx::query_scalar(
        r#"SELECT ug.group_id FROM user_groups ug
           WHERE ug.user_id = $1
             AND EXISTS (SELECT 1 FROM promotion_history h
                         WHERE h.user_id = $1 AND h.group_id = ug.group_id AND h.kind = 'auto')
             AND NOT EXISTS (SELECT 1 FROM promotion_history h
                         WHERE h.user_id = $1 AND h.group_id = ug.group_id AND h.kind = 'manual')"#,
    )
    .bind(user_id)
    .fetch_all(&state.pool)
    .await?;
    for gid in auto_groups {
        let Some(row) = rules.iter().find(|r| r.rule.target_group_id == gid) else {
            continue; // 규칙이 사라진 그룹은 회수하지 않음(보수적)
        };
        if should_demote(&row.rule, stats) {
            sqlx::query("DELETE FROM user_groups WHERE user_id = $1 AND group_id = $2")
                .bind(user_id)
                .bind(gid)
                .execute(&state.pool)
                .await?;
            sqlx::query(
                "INSERT INTO promotion_history (user_id, group_id, kind, note) VALUES ($1, $2, 'demote', $3)",
            )
            .bind(user_id)
            .bind(gid)
            .bind(format!("자동 강등: {}", row.group_name))
            .execute(&state.pool)
            .await?;
            notify(state, user_id, &format!("nt.promotion_demote\u{1f}{}", row.group_name))
                .await?;
        }
    }
    Ok(())
}

/// 회원이 비로그인/관리 대상일 때 "다음 등급까지" 진행 현황(프로필·회원 상세 표시용).
#[derive(Debug, Serialize)]
pub struct ConditionProgress {
    pub label: String,
    pub current: i64,
    pub target: i64,
    pub met: bool,
}

#[derive(Debug, Serialize)]
pub struct Progress {
    pub target_group: String,
    pub conditions: Vec<ConditionProgress>,
    pub all_met: bool,
}

/// 현재 rank보다 높은 가장 가까운 규칙에 대한 진행 현황. 없으면 None(최고 등급).
pub async fn member_progress(
    state: &AppState,
    user_id: i64,
    lang: &str,
) -> Result<Option<Progress>> {
    let rules = active_rules(state).await?;
    let (stats, current_rank) = collect(state, user_id).await?;
    // 다음 목표 규칙 선택·조건 판정은 순수 도메인(domain/promotion)에서
    let rule_list: Vec<Rule> = rules.iter().map(|r| r.rule).collect();
    let Some(next_rule) = next_target(&rule_list, current_rank) else {
        return Ok(None);
    };
    let target_group = rules
        .iter()
        .find(|r| r.rule.target_group_id == next_rule.target_group_id)
        .map(|r| r.group_name.clone())
        .unwrap_or_default();
    // 조건 라벨은 렌더 시점 번역 (i18n 카탈로그 promo.*, D-093)
    let conditions: Vec<ConditionProgress> = progress_conditions(&next_rule, &stats)
        .into_iter()
        .map(|c| {
            let key = match c.kind {
                ConditionKind::Points => "promo.points",
                ConditionKind::Posts => "promo.posts",
                ConditionKind::Comments => "promo.comments",
                ConditionKind::Days => "promo.days",
            };
            ConditionProgress {
                label: crate::i18n::translate(lang, key),
                current: c.current,
                target: c.target,
                met: c.met,
            }
        })
        .collect();
    let all_met = conditions.iter().all(|c| c.met);
    Ok(Some(Progress { target_group, conditions, all_met }))
}
