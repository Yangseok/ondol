//! 유스케이스: 자동 등업 (D-058).
//!
//! 순수 판정은 [`crate::domain::promotion`]이 하고, 여기서는 집계·`user_groups` 변경·
//! 이력·알림·축하 포인트를 오케스트레이션한다. 포인트의 `points::give`처럼 단일 진입점
//! (`evaluate`)으로만 등업이 일어나게 해 정합성을 유지한다.
//!
//! 영속화는 [`PromotionRepository`] 포트 뒤에 있다 — 이 파일은 sqlx도 `AppState`도
//! 모른다 (D-159). 예전에는 설정 조회가 `crate::handlers::setting_value`(표현 층!)를
//! 불러서 응용 → 표현 방향의 역전까지 있었다.

use std::future::Future;

use serde::Serialize;

use crate::domain::promotion::{
    best_promotion, next_target, progress_conditions, should_demote, ConditionKind, Rule, Stats,
};
use crate::error::Result;

/// 규칙 + 대상 그룹 이름(알림·표시용)을 함께 들고 다니는 행.
#[derive(Debug, Clone)]
pub struct RuleRow {
    pub rule: Rule,
    pub group_name: String,
}

/// 등업 영속 포트 — 규칙 조회·집계·그룹 변경·이력·알림.
///
/// 설정(축하 포인트·강등 허용)과 포인트 지급도 여기 있다. 응용 층이 직접 DB나 다른
/// 모듈의 헬퍼를 부르지 않게 하려면 **필요한 바깥일 전부**가 포트를 지나야 한다.
pub trait PromotionRepository: Send + Sync {
    /// 활성 등업 규칙(+ 대상 그룹 rank/이름)을 rank·정렬순으로.
    fn active_rules(&self) -> impl Future<Output = anyhow::Result<Vec<RuleRow>>> + Send;

    /// 회원의 현재 활동 집계 + 보유 그룹 rank 최댓값(=현재 순위).
    fn stats(&self, user_id: i64) -> impl Future<Output = anyhow::Result<(Stats, i64)>> + Send;

    fn group_name(
        &self,
        group_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<String>>> + Send;

    /// 그룹 부여 쓰기 묶음: user_groups + promotion_history + 알림.
    /// 자동 등업과 관리자 수동 등업이 이 한 경로를 공유해 기록·알림 형식이 갈라지지 않는다.
    fn grant(
        &self,
        user_id: i64,
        group_id: i64,
        kind: &str,
        note: &str,
        message: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 그룹 회수 + 이력(kind='demote'). 알림은 호출자가 판단해 따로 보낸다.
    fn revoke(
        &self,
        user_id: i64,
        group_id: i64,
        note: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 자동부여 이력이 있고 수동부여 이력은 없는 보유 그룹 — 강등 후보.
    fn auto_granted_groups(
        &self,
        user_id: i64,
    ) -> impl Future<Output = anyhow::Result<Vec<i64>>> + Send;

    fn notify(
        &self,
        user_id: i64,
        message: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 등업 축하 포인트 (0이면 미지급)
    fn bonus_point(&self) -> impl Future<Output = anyhow::Result<i64>> + Send;
    /// 자동 강등 허용 토글
    fn demote_enabled(&self) -> impl Future<Output = anyhow::Result<bool>> + Send;

    fn award_points(
        &self,
        user_id: i64,
        amount: i64,
        reason: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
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

/// 등업 유스케이스.
pub struct PromotionService<R> {
    repo: R,
}

impl<R: PromotionRepository> PromotionService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 관리자 수동 등업/승인 (kind='manual'). 그룹이 없으면 아무것도 하지 않고 None.
    /// 권한상승 차단(액터 검사)은 표현 계층(관리자 핸들러)의 책임 — 여기는 기록 규칙만 담당.
    pub async fn grant_manual(
        &self,
        user_id: i64,
        group_id: i64,
        note: &str,
    ) -> Result<Option<String>> {
        let Some(name) = self.repo.group_name(group_id).await? else {
            return Ok(None);
        };
        self.repo
            .grant(
                user_id,
                group_id,
                "manual",
                note,
                &format!("nt.promotion_grant\u{1f}{name}"),
            )
            .await?;
        Ok(Some(name))
    }

    /// 관리자 수동 강등 — 그룹 회수 + 이력(kind='demote'). 알림은 보내지 않는다(운영 관행 유지).
    pub async fn revoke_manual(&self, user_id: i64, group_id: i64) -> Result<()> {
        Ok(self.repo.revoke(user_id, group_id, "ph.demote_manual").await?)
    }

    /// 등업 판정 단일 진입점. 트리거(글/댓글 작성·로그인·재평가)에서 호출한다.
    /// 승급이 일어났으면 새 그룹 이름을 돌려준다(없으면 None). 강등도 여기서 처리.
    pub async fn evaluate(&self, user_id: i64) -> Result<Option<String>> {
        let rules = self.repo.active_rules().await?;
        if rules.is_empty() {
            return Ok(None);
        }
        let (stats, current_rank) = self.repo.stats(user_id).await?;

        // ── 승급 ──
        let rule_list: Vec<Rule> = rules.iter().map(|r| r.rule).collect();
        let promoted = if let Some(best) = best_promotion(&rule_list, &stats, current_rank) {
            let name = rules
                .iter()
                .find(|r| r.rule.target_group_id == best.target_group_id)
                .map(|r| r.group_name.clone())
                .unwrap_or_default();
            // user_groups 부여 + 이력 + 알림(공유 경로) + (설정 시) 축하 포인트
            self.repo
                .grant(
                    user_id,
                    best.target_group_id,
                    "auto",
                    // 이력 문구도 표시 시점 번역 (D-093) — 저장은 `키\u{1f}인자`
                    &format!("ph.promote_auto\u{1f}{name}"),
                    &format!("nt.promotion_auto\u{1f}{name}"),
                )
                .await?;
            let bonus = self.repo.bonus_point().await?;
            if bonus > 0 {
                self.repo
                    .award_points(user_id, bonus, &format!("pt.promotion\u{1f}{name}"))
                    .await?;
            }
            Some(name)
        } else {
            None
        };

        // ── 강등(토글 on일 때만, 자동부여분만 회수) ──
        if self.repo.demote_enabled().await? {
            self.demote_if_needed(user_id, &rules, &stats).await?;
        }
        Ok(promoted)
    }

    /// 자동부여(promotion_history kind='auto')된 그룹 중, 해당 규칙을 더 이상 충족하지
    /// 못하는 것을 회수한다. 수동 임명(kind='manual') 그룹은 건드리지 않는다.
    async fn demote_if_needed(
        &self,
        user_id: i64,
        rules: &[RuleRow],
        stats: &Stats,
    ) -> Result<()> {
        for gid in self.repo.auto_granted_groups(user_id).await? {
            let Some(row) = rules.iter().find(|r| r.rule.target_group_id == gid) else {
                continue; // 규칙이 사라진 그룹은 회수하지 않음(보수적)
            };
            if should_demote(&row.rule, stats) {
                self.repo
                    .revoke(user_id, gid, &format!("ph.demote_auto\u{1f}{}", row.group_name))
                    .await?;
                self.repo
                    .notify(user_id, &format!("nt.promotion_demote\u{1f}{}", row.group_name))
                    .await?;
            }
        }
        Ok(())
    }

    /// 현재 rank보다 높은 가장 가까운 규칙에 대한 진행 현황. 없으면 None(최고 등급).
    pub async fn member_progress(&self, user_id: i64, lang: &str) -> Result<Option<Progress>> {
        let rules = self.repo.active_rules().await?;
        let (stats, current_rank) = self.repo.stats(user_id).await?;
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
}
