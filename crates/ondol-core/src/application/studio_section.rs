//! 유스케이스: 스튜디오 절(section)의 생애주기 (D-070, 층 분리는 D-263).
//!
//! 절 하나에 손대는 경로는 다섯이다 — 편집·재생성·비우기·되돌리기·승인. 다섯이 **같은
//! 불변식 셋**을 공유한다:
//!
//! 1. **워커가 그 절을 쓰는 중이면 손대지 않는다** (D-156). 그대로 쓰면 LLM 응답이
//!    도착하는 순간 사람의 수정이 덮인다.
//! 2. **본문을 바꾸기 전에 리비전을 남긴다.** 복구 경로가 이것뿐이다.
//! 3. **하류(이후 절)는 stale 이 된다** — 앞이 바뀌면 뒤는 바뀐 맥락 위에 쓰인 글이다.
//!    단 되돌리기만 반대다: 복원이므로 앞선 변경이 만든 stale 을 **해제**한다.
//!
//! 다섯 경로에 흩어져 있을 때는 세 규칙이 각자 조금씩 다르게 구현돼 있었고,
//! 되돌리기에는 ①이 아예 없었다(D-263에서 발견 — [`SectionService::revert`] 참고).

use std::future::Future;

use crate::domain::text::normalize_newlines;

/// 절 하나에 대해 판단에 필요한 사실.
#[derive(Clone, Debug)]
pub struct SectionFacts {
    pub order_index: i64,
    pub content: String,
    pub summary: String,
}

/// 본문을 바꾸는 한 번의 조작 — 리포지토리가 **한 트랜잭션**으로 반영한다.
pub struct ContentChange<'a> {
    pub project_id: i64,
    pub node_id: i64,
    /// 조작 후 노드에 남을 본문.
    pub content: &'a str,
    pub summary: &'a str,
    /// 리비전에 박제할 본문 — **되돌아갈 수 있는 상태**다.
    ///
    /// 편집·되돌리기는 새 본문과 같고(방금 쓴 것으로 돌아올 수 있다), **비우기만 지워지기
    /// 직전의 본문**이다(빈 문자열을 박제하면 되돌릴 것이 없다).
    pub archive_content: &'a str,
    pub archive_summary: &'a str,
    /// 새 상태(`drafted` | `pending`).
    pub status: &'a str,
    /// 리비전에 남길 사유 키(`st.rev.*`).
    pub reason: &'a str,
    /// 본문을 지웠으므로 임베딩도 함께 정리해야 하는가 (RAG 가 지워진 본문을 참조하지 않게).
    pub drop_embeddings: bool,
}

/// 절 하나에 손댄 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionOutcome {
    /// 처리했다.
    Done,
    /// 워커가 쓰는 중이라 거부했다 — 화면은 `?err=busy` 로 알린다.
    Busy,
    /// 그런 절이 없거나 할 일이 없었다(이미 비어 있는 절을 비우기 등).
    Skipped,
}

/// 절 영속 포트.
pub trait SectionRepository: Send + Sync {
    /// **이 절**이 워커 손에 있는가 (D-156) — 노드가 생성/퇴고 중이거나 이 절의 잡이 실행 중.
    fn node_busy(
        &self,
        project_id: i64,
        node_id: i64,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// **프로젝트 전체**가 워커 손에 있는가 — 구조를 바꾸는 조작(비우기·삭제·이동)의 기준.
    fn project_busy(&self, project_id: i64) -> impl Future<Output = anyhow::Result<bool>> + Send;

    fn section(
        &self,
        project_id: i64,
        node_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<SectionFacts>>> + Send;

    /// 리비전 하나의 (본문, 요약).
    fn revision(
        &self,
        node_id: i64,
        revision_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<(String, String)>>> + Send;

    /// 리비전 보관 + 본문 갱신 + (요청 시)임베딩 정리를 한 트랜잭션으로.
    fn apply_change(
        &self,
        change: &ContentChange<'_>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// `order_index` 뒤의 완료 절을 stale 로 — 앞이 바뀌면 뒤는 바뀐 맥락 위의 글이다.
    fn mark_downstream_stale(
        &self,
        project_id: i64,
        order_index: i64,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 앞선 변경이 만든 하류 stale 을 해제(→ drafted, 퇴고본이면 reviewed). 되돌리기 전용.
    fn clear_downstream_stale(
        &self,
        project_id: i64,
        order_index: i64,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 절 상태만 바꾼다(승인).
    fn set_status(
        &self,
        project_id: i64,
        node_id: i64,
        status: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 절을 `pending` 으로 돌리고 집필 잡을 적재한 뒤(이미 대기 중이면 넣지 않는다) 프로젝트를
    /// 재개한다 — **모두 한 트랜잭션**. 대기 중인 퇴고 잡은 집필로 바꾼다.
    /// 그 사이 워커가 이 절을 집었으면 아무것도 바꾸지 않고 `false`.
    fn enqueue_section_job(
        &self,
        project_id: i64,
        node_id: i64,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;
}

pub struct SectionService<R> {
    repo: R,
}

impl<R: SectionRepository> SectionService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 프로젝트 전체가 워커 손에 있는가 — 구조를 바꾸는 화면들(목차 편집·삭제·초기화)이
    /// 진입 전에 묻는다. 판정 SQL 이 화면마다 흩어지지 않게 여기를 통한다.
    pub async fn project_busy(&self, project_id: i64) -> anyhow::Result<bool> {
        self.repo.project_busy(project_id).await
    }

    /// `order_index` 뒤의 완료 절을 stale 로. 목차 편집(추가·삭제·이동)도 같은 파급을
    /// 일으키므로 그쪽에서 이 경로로 부른다 — 규칙이 두 곳에 살지 않게.
    pub async fn stale_after(&self, project_id: i64, order_index: i64) -> anyhow::Result<()> {
        self.repo.mark_downstream_stale(project_id, order_index).await
    }

    /// 사람이 본문을 직접 고쳤다 — 리비전 보관 + 하류 stale.
    ///
    /// 검토 필요 사유는 사람이 봤으므로 해소된 것으로 본다(어댑터가 `review_reason` 을 비운다).
    pub async fn edit(
        &self,
        project_id: i64,
        node_id: i64,
        content: &str,
    ) -> anyhow::Result<SectionOutcome> {
        if self.repo.node_busy(project_id, node_id).await? {
            return Ok(SectionOutcome::Busy);
        }
        let Some(facts) = self.repo.section(project_id, node_id).await? else {
            return Ok(SectionOutcome::Skipped);
        };
        let content = normalize_newlines(content);
        let content = content.trim();
        // 본문이 바뀌면 요약은 옛 내용이다 — 비운다. 저장할 때 AI 를 부르지 않으며, 문맥에는
        // 본문 발췌가 대신 들어간다(`book::summary_or_excerpt`, D-310). 옛 요약은 앞 버전에 남아 있다.
        let summary = if content == normalize_newlines(&facts.content).trim() { facts.summary.as_str() } else { "" };
        self.repo
            .apply_change(&ContentChange {
                project_id,
                node_id,
                content,
                summary,
                archive_content: content,
                archive_summary: summary,
                status: "drafted",
                reason: "st.rev.edited",
                drop_embeddings: false,
            })
            .await?;
        self.repo.mark_downstream_stale(project_id, facts.order_index).await?;
        Ok(SectionOutcome::Done)
    }

    /// 이 절만 (다시) 집필 — 잡 적재. 본문은 워커가 채우므로 리비전은 남기지 않는다.
    pub async fn regenerate(
        &self,
        project_id: i64,
        node_id: i64,
    ) -> anyhow::Result<SectionOutcome> {
        if self.repo.node_busy(project_id, node_id).await? {
            return Ok(SectionOutcome::Busy);
        }
        let Some(facts) = self.repo.section(project_id, node_id).await? else {
            return Ok(SectionOutcome::Skipped);
        };
        if !self.repo.enqueue_section_job(project_id, node_id).await? {
            return Ok(SectionOutcome::Busy);
        }
        self.repo.mark_downstream_stale(project_id, facts.order_index).await?;
        Ok(SectionOutcome::Done)
    }

    /// 본문 비우기 (D-105) — 삭제가 아니라 "리비전 보관 → 비움 → pending".
    ///
    /// 구조를 되돌리는 조작이라 **프로젝트 전체**가 도는 중이면 거부한다(삭제와 같은 보호).
    pub async fn clear(&self, project_id: i64, node_id: i64) -> anyhow::Result<SectionOutcome> {
        if self.repo.project_busy(project_id).await? {
            return Ok(SectionOutcome::Busy);
        }
        let Some(facts) = self.repo.section(project_id, node_id).await? else {
            return Ok(SectionOutcome::Skipped);
        };
        if facts.content.is_empty() {
            // 이미 비어 있다 — 빈 리비전을 쌓지 않는다.
            return Ok(SectionOutcome::Skipped);
        }
        self.repo
            .apply_change(&ContentChange {
                project_id,
                node_id,
                content: "",
                summary: "",
                // 지워지기 직전 상태를 박제한다 — 이것이 되돌아갈 수 있는 유일한 지점이다.
                archive_content: &facts.content,
                archive_summary: &facts.summary,
                status: "pending",
                reason: "st.rev.cleared",
                // 임베딩이 남으면 RAG 가 지워진 본문을 계속 참조한다 (D-106).
                drop_embeddings: true,
            })
            .await?;
        self.repo.mark_downstream_stale(project_id, facts.order_index).await?;
        Ok(SectionOutcome::Done)
    }

    /// 지정 버전으로 되돌리기 — 새 버전으로 기록한다.
    ///
    /// **되돌리기도 편집이다.** 예전에는 이 경로에만 진행 중 검사가 없어서, 워커가 그 절을
    /// 쓰는 동안 되돌리면 LLM 응답이 도착하는 순간 되돌린 내용이 덮였다 — D-156 이 편집에
    /// 붙인 보호가 같은 성격의 다른 경로에는 붙지 않은 채였다 (D-263).
    ///
    /// 파급은 편집과 **반대**다: 복원이므로 하류를 stale 로 만들지 않고, 앞선 변경으로
    /// 생긴 하류 stale 을 해제한다.
    pub async fn revert(
        &self,
        project_id: i64,
        node_id: i64,
        revision_id: i64,
    ) -> anyhow::Result<SectionOutcome> {
        if self.repo.node_busy(project_id, node_id).await? {
            return Ok(SectionOutcome::Busy);
        }
        let Some((content, summary)) = self.repo.revision(node_id, revision_id).await? else {
            return Ok(SectionOutcome::Skipped);
        };
        let Some(facts) = self.repo.section(project_id, node_id).await? else {
            return Ok(SectionOutcome::Skipped);
        };
        self.repo
            .apply_change(&ContentChange {
                project_id,
                node_id,
                content: &content,
                summary: &summary,
                archive_content: &content,
                archive_summary: &summary,
                status: "drafted",
                reason: "st.rev.reverted",
                drop_embeddings: false,
            })
            .await?;
        self.repo.clear_downstream_stale(project_id, facts.order_index).await?;
        Ok(SectionOutcome::Done)
    }

    /// 검토 완료 — 본문이 있는 절만 승인한다. 검토 필요 사유는 사람이 봤으므로 해소로 본다.
    pub async fn approve(&self, project_id: i64, node_id: i64) -> anyhow::Result<SectionOutcome> {
        let Some(facts) = self.repo.section(project_id, node_id).await? else {
            return Ok(SectionOutcome::Skipped);
        };
        if facts.content.is_empty() {
            // 빈 절을 "검토 완료"로 두면 발행 범위에 빈 절이 들어간다.
            return Ok(SectionOutcome::Skipped);
        }
        self.repo.set_status(project_id, node_id, "approved").await?;
        Ok(SectionOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorded {
        changes: Vec<(String, String, bool, String)>, // (status, reason, 임베딩 정리, 박제 본문)
        staled: Vec<i64>,
        unstaled: Vec<i64>,
        statuses: Vec<String>,
        jobs: Vec<i64>,
    }

    struct FakeRepo {
        node_busy: bool,
        project_busy: bool,
        section: Option<SectionFacts>,
        revision: Option<(String, String)>,
        rec: Mutex<Recorded>,
    }

    impl FakeRepo {
        fn new(content: &str) -> Self {
            Self {
                node_busy: false,
                project_busy: false,
                section: Some(SectionFacts {
                    order_index: 7,
                    content: content.into(),
                    summary: "요약".into(),
                }),
                revision: Some(("옛 본문".into(), "옛 요약".into())),
                rec: Mutex::new(Recorded::default()),
            }
        }
        fn busy(mut self) -> Self {
            self.node_busy = true;
            self.project_busy = true;
            self
        }
        fn missing(mut self) -> Self {
            self.section = None;
            self
        }
    }

    impl SectionRepository for FakeRepo {
        async fn node_busy(&self, _p: i64, _n: i64) -> anyhow::Result<bool> {
            Ok(self.node_busy)
        }
        async fn project_busy(&self, _p: i64) -> anyhow::Result<bool> {
            Ok(self.project_busy)
        }
        async fn section(&self, _p: i64, _n: i64) -> anyhow::Result<Option<SectionFacts>> {
            Ok(self.section.clone())
        }
        async fn revision(&self, _n: i64, _r: i64) -> anyhow::Result<Option<(String, String)>> {
            Ok(self.revision.clone())
        }
        async fn apply_change(&self, c: &ContentChange<'_>) -> anyhow::Result<()> {
            self.rec.lock().unwrap().changes.push((
                c.status.into(),
                c.reason.into(),
                c.drop_embeddings,
                c.archive_content.into(),
            ));
            Ok(())
        }
        async fn mark_downstream_stale(&self, _p: i64, oi: i64) -> anyhow::Result<()> {
            self.rec.lock().unwrap().staled.push(oi);
            Ok(())
        }
        async fn clear_downstream_stale(&self, _p: i64, oi: i64) -> anyhow::Result<()> {
            self.rec.lock().unwrap().unstaled.push(oi);
            Ok(())
        }
        async fn set_status(&self, _p: i64, _n: i64, status: &str) -> anyhow::Result<()> {
            self.rec.lock().unwrap().statuses.push(status.into());
            Ok(())
        }
        async fn enqueue_section_job(&self, _p: i64, n: i64) -> anyhow::Result<bool> {
            let mut rec = self.rec.lock().unwrap();
            rec.statuses.push("pending".into());
            rec.jobs.push(n);
            Ok(true)
        }
    }

    #[tokio::test]
    async fn editing_a_section_the_worker_is_writing_is_refused() {
        // 그대로 저장하면 LLM 응답이 도착하는 순간 사람의 수정이 덮인다 (D-156).
        let svc = SectionService::new(FakeRepo::new("본문").busy());
        assert_eq!(svc.edit(1, 2, "새 본문").await.unwrap(), SectionOutcome::Busy);
        assert!(svc.repo.rec.lock().unwrap().changes.is_empty());
    }

    #[tokio::test]
    async fn reverting_a_section_the_worker_is_writing_is_refused_too() {
        // 회귀 방지 — 되돌리기는 이 보호가 없어서, 워커가 쓰는 중에 되돌리면 그대로
        // 덮였다. 편집과 같은 성격의 조작인데 한쪽에만 방어가 있었다 (D-263).
        let svc = SectionService::new(FakeRepo::new("본문").busy());
        assert_eq!(svc.revert(1, 2, 9).await.unwrap(), SectionOutcome::Busy);
        assert!(svc.repo.rec.lock().unwrap().changes.is_empty());
    }

    #[tokio::test]
    async fn editing_records_a_revision_and_stales_the_downstream() {
        let svc = SectionService::new(FakeRepo::new("본문"));
        assert_eq!(svc.edit(1, 2, "  새 본문  ").await.unwrap(), SectionOutcome::Done);
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.changes[0], ("drafted".into(), "st.rev.edited".into(), false, "새 본문".into()));
        assert_eq!(rec.staled, vec![7], "이후 절은 바뀐 맥락 위의 글이 된다");
        assert!(rec.unstaled.is_empty());
    }

    #[tokio::test]
    async fn reverting_clears_the_downstream_stale_instead_of_setting_it() {
        // 복원은 맥락을 **되돌리는** 것이라 파급 방향이 반대다.
        let svc = SectionService::new(FakeRepo::new("본문"));
        assert_eq!(svc.revert(1, 2, 9).await.unwrap(), SectionOutcome::Done);
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.changes[0].1, "st.rev.reverted");
        assert_eq!(rec.unstaled, vec![7]);
        assert!(rec.staled.is_empty(), "복원은 하류를 stale 로 만들지 않는다");
    }

    #[tokio::test]
    async fn reverting_to_a_missing_revision_changes_nothing() {
        let mut repo = FakeRepo::new("본문");
        repo.revision = None;
        let svc = SectionService::new(repo);
        assert_eq!(svc.revert(1, 2, 999).await.unwrap(), SectionOutcome::Skipped);
        assert!(svc.repo.rec.lock().unwrap().changes.is_empty());
    }

    #[tokio::test]
    async fn clearing_an_already_empty_section_does_not_stack_empty_revisions() {
        let svc = SectionService::new(FakeRepo::new(""));
        assert_eq!(svc.clear(1, 2).await.unwrap(), SectionOutcome::Skipped);
        assert!(svc.repo.rec.lock().unwrap().changes.is_empty());
    }

    #[tokio::test]
    async fn clearing_also_drops_the_embeddings() {
        // 안 지우면 RAG 가 지워진 본문을 계속 참조한다 (D-106).
        let svc = SectionService::new(FakeRepo::new("본문"));
        assert_eq!(svc.clear(1, 2).await.unwrap(), SectionOutcome::Done);
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(
            rec.changes[0],
            ("pending".into(), "st.rev.cleared".into(), true, "본문".into()),
            "지워지기 직전 본문을 박제해야 되돌릴 수 있다"
        );
        assert_eq!(rec.staled, vec![7]);
    }

    #[tokio::test]
    async fn clearing_is_blocked_while_any_part_of_the_project_runs() {
        // 절 단위가 아니라 프로젝트 단위 — 구조를 되돌리는 조작이라 보호 범위가 넓다.
        let svc = SectionService::new(FakeRepo::new("본문").busy());
        assert_eq!(svc.clear(1, 2).await.unwrap(), SectionOutcome::Busy);
    }

    #[tokio::test]
    async fn regenerating_queues_a_job_and_stales_the_downstream() {
        let svc = SectionService::new(FakeRepo::new("본문"));
        assert_eq!(svc.regenerate(1, 2).await.unwrap(), SectionOutcome::Done);
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.statuses, vec!["pending"]);
        assert_eq!(rec.jobs, vec![2]);
        assert_eq!(rec.staled, vec![7]);
        assert!(rec.changes.is_empty(), "본문은 워커가 채운다 — 여기서 리비전을 남기지 않는다");
    }

    #[tokio::test]
    async fn an_empty_section_cannot_be_approved() {
        // 빈 절이 approved 로 서면 발행 범위에 빈 절이 들어간다.
        let svc = SectionService::new(FakeRepo::new(""));
        assert_eq!(svc.approve(1, 2).await.unwrap(), SectionOutcome::Skipped);
        assert!(svc.repo.rec.lock().unwrap().statuses.is_empty());
    }

    #[tokio::test]
    async fn approving_a_written_section_marks_it_approved() {
        let svc = SectionService::new(FakeRepo::new("본문"));
        assert_eq!(svc.approve(1, 2).await.unwrap(), SectionOutcome::Done);
        assert_eq!(svc.repo.rec.lock().unwrap().statuses, vec!["approved"]);
    }

    #[tokio::test]
    async fn every_path_is_a_no_op_when_the_section_is_gone() {
        for outcome in [
            SectionService::new(FakeRepo::new("x").missing()).edit(1, 2, "y").await.unwrap(),
            SectionService::new(FakeRepo::new("x").missing()).regenerate(1, 2).await.unwrap(),
            SectionService::new(FakeRepo::new("x").missing()).clear(1, 2).await.unwrap(),
            SectionService::new(FakeRepo::new("x").missing()).revert(1, 2, 9).await.unwrap(),
            SectionService::new(FakeRepo::new("x").missing()).approve(1, 2).await.unwrap(),
        ] {
            assert_eq!(outcome, SectionOutcome::Skipped);
        }
    }
}
