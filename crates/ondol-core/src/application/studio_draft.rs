//! 유스케이스: 절 초안의 자동 저장 (D-314).
//!
//! 초안은 본문과 다른 표에 산다. 자동 저장은 본문·버전 이력·하류·잡을 건드리지 않고, 워커가
//! 그 절을 쓰는 중에도 받는다. 본문이 되는 길은 [`super::studio_section::SectionService::edit`]
//! 하나다.
//!
//! 두 탭이 같은 절을 쓰면 늦은 쪽이 충돌이다 — 판정 기준은 "내가 본 본문의 판"과 "내가 본
//! 초안의 판" 둘이고, 거절된 글은 버전 이력에 남긴다.

use std::future::Future;

use super::studio_section::SectionRepository;
use crate::domain::text::normalize_newlines;

/// 자동 저장 판정에 필요한 사실.
#[derive(Clone, Copy, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct DraftFacts {
    pub content_version: i64,
    /// 0 = 초안 없음.
    pub draft_version: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct AutosaveRequest<'a> {
    pub content: &'a str,
    /// 편집을 시작한 본문의 판.
    pub base_version: i64,
    /// 마지막으로 본 초안의 판. 0 = 초안 없음.
    pub draft_version: i64,
    /// 덮이는 초안을 버전 이력에 남길 것인가.
    pub keep_replaced: KeepReplaced,
}

/// 덮이는 초안을 버전 이력에 남기는 까닭. 평소의 자동 저장은 남기지 않는다 — 멈출 때마다 버전이 쌓인다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeepReplaced {
    #[default]
    No,
    /// 충돌을 푼다 — 다른 탭의 초안이다 (D-323).
    Conflict,
    /// 지운 글을 되살린 뒤의 첫 저장이다 — 되살린 글이 초안을 잇지 않을 수 있다 (D-322).
    Draft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutosaveDecision {
    Save,
    Conflict,
    EmptyRejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftOutcome {
    /// 지금 초안의 판. 버리기에 성공하면 0(초안 없음).
    Saved { draft_version: i64 },
    Conflict { current_version: i64, current_draft_version: i64 },
    EmptyRejected,
    /// 그런 절이 없다.
    Skipped,
}

/// 초안 영속 포트.
pub trait DraftRepository: SectionRepository {
    fn draft_facts(
        &self,
        project_id: i64,
        node_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<DraftFacts>>> + Send;

    /// 그 판의 초안 글. 그사이 바뀌었으면 `None`.
    fn draft_content(
        &self,
        node_id: i64,
        draft_version: i64,
    ) -> impl Future<Output = anyhow::Result<Option<String>>> + Send;

    /// 덮이는 초안을 버전 이력에 남긴다. 같은 글이 충돌 아닌 버전으로 이미 있으면 남기지 않는다.
    fn archive_draft(
        &self,
        node_id: i64,
        content: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 본문과 초안이 `req` 가 본 판 그대로일 때만 저장하고 새 초안 판을 돌려준다.
    fn save_draft(
        &self,
        node_id: i64,
        user_id: i64,
        req: &AutosaveRequest<'_>,
    ) -> impl Future<Output = anyhow::Result<Option<i64>>> + Send;
}

/// 초안은 빈 글이 되지 않는다 — 편집기가 글을 못 불러온 채 저장하면 쓰던 글이 사라진다.
/// 지우려면 버리기를 쓴다.
pub fn decide_autosave(facts: &DraftFacts, req: &AutosaveRequest<'_>) -> AutosaveDecision {
    if req.content.trim().is_empty() {
        AutosaveDecision::EmptyRejected
    } else if req.base_version != facts.content_version || req.draft_version != facts.draft_version {
        AutosaveDecision::Conflict
    } else {
        AutosaveDecision::Save
    }
}

pub struct DraftService<R> {
    repo: R,
}

impl<R: DraftRepository> DraftService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn autosave(
        &self,
        project_id: i64,
        node_id: i64,
        user_id: i64,
        req: &AutosaveRequest<'_>,
    ) -> anyhow::Result<DraftOutcome> {
        let content = normalize_newlines(req.content);
        let req = AutosaveRequest { content: &content, ..*req };
        let Some(facts) = self.repo.draft_facts(project_id, node_id).await? else {
            return Ok(DraftOutcome::Skipped);
        };
        match decide_autosave(&facts, &req) {
            AutosaveDecision::EmptyRejected => return Ok(DraftOutcome::EmptyRejected),
            AutosaveDecision::Save => {
                if req.keep_replaced != KeepReplaced::No {
                    if let Some(old) = self.repo.draft_content(node_id, req.draft_version).await? {
                        match req.keep_replaced {
                            KeepReplaced::Draft => self.repo.archive_draft(node_id, &old).await?,
                            _ => self.repo.archive_conflict(node_id, &old).await?,
                        }
                    }
                }
                if let Some(draft_version) = self.repo.save_draft(node_id, user_id, &req).await? {
                    return Ok(DraftOutcome::Saved { draft_version });
                }
            }
            AutosaveDecision::Conflict => {}
        }
        // 판이 어긋났거나, 판정한 뒤 다른 저장이 끼어들었다. 응답을 잃고 다시 보낸 글이면 충돌이 아니다.
        if let Some(draft_version) = self.already_saved(project_id, node_id, &req).await? {
            return Ok(DraftOutcome::Saved { draft_version });
        }
        self.repo.archive_conflict(node_id, req.content).await?;
        self.conflict(project_id, node_id).await
    }

    /// 화면이 보고 있던 초안을 버린다. 이미 없으면 성공이고, 더 새 초안이 있으면 충돌이다.
    pub async fn discard(
        &self,
        project_id: i64,
        node_id: i64,
        draft_version: i64,
    ) -> anyhow::Result<DraftOutcome> {
        let Some(facts) = self.repo.draft_facts(project_id, node_id).await? else {
            return Ok(DraftOutcome::Skipped);
        };
        if facts.draft_version == 0 || self.repo.discard_draft(node_id, draft_version).await? {
            return Ok(DraftOutcome::Saved { draft_version: 0 });
        }
        self.conflict(project_id, node_id).await
    }

    /// 보낸 글이 이미 초안이나 확정 글로 저장돼 있으면 지금 초안의 판(확정됐으면 0).
    async fn already_saved(
        &self,
        project_id: i64,
        node_id: i64,
        req: &AutosaveRequest<'_>,
    ) -> anyhow::Result<Option<i64>> {
        let Some(now) = self.repo.draft_facts(project_id, node_id).await? else {
            return Ok(None);
        };
        if now.draft_version != 0 {
            let same = now.content_version == req.base_version
                && self.repo.draft_content(node_id, now.draft_version).await?.as_deref() == Some(req.content);
            return Ok(same.then_some(now.draft_version));
        }
        let section = self.repo.section(project_id, node_id).await?;
        Ok(section
            .is_some_and(|s| normalize_newlines(&s.content).trim() == req.content.trim())
            .then_some(0))
    }

    async fn conflict(&self, project_id: i64, node_id: i64) -> anyhow::Result<DraftOutcome> {
        Ok(match self.repo.draft_facts(project_id, node_id).await? {
            Some(now) => DraftOutcome::Conflict {
                current_version: now.content_version,
                current_draft_version: now.draft_version,
            },
            None => DraftOutcome::Skipped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_autosave_at_the_boundaries() {
        use AutosaveDecision::*;
        for (cur, cur_draft, content, base, draft, expected) in [
            (3, 7, "글", 3, 7, Save),
            (3, 0, "글", 3, 0, Save),
            (0, 0, "글", 0, 0, Save),
            (3, 7, "글", 2, 7, Conflict),
            (3, 7, "글", 4, 7, Conflict),
            (3, 7, "글", 3, 6, Conflict),
            (3, 7, "글", 3, 8, Conflict),
            (3, 7, "글", 3, 0, Conflict),
            // 다른 탭이 초안을 확정했거나 버렸다.
            (3, 0, "글", 3, 7, Conflict),
            (3, 7, "", 3, 7, EmptyRejected),
            (3, 0, " \n\t\u{3000}", 3, 0, EmptyRejected),
            (3, 7, "", 2, 6, EmptyRejected),
        ] {
            let facts = DraftFacts { content_version: cur, draft_version: cur_draft };
            let req = AutosaveRequest { content, base_version: base, draft_version: draft, keep_replaced: KeepReplaced::No };
            assert_eq!(decide_autosave(&facts, &req), expected, "{facts:?} {req:?}");
        }
    }
}
