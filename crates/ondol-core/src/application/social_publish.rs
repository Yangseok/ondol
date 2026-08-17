//! 유스케이스: SNS 마케팅 발행 (D-253~D-262, D-263에서 층 분리).
//!
//! 판정 규칙(문구 확정·승인 게이트·전달 생성 시점)은 여기 있고, 영속은
//! [`SocialRepository`] 포트 뒤에 있다 — **sqlx도 `AppState`도 모른다** (D-159).
//! 채널별 문구 조립·UTM·점검 같은 순수 규칙은 [`crate::domain::social`]이 갖는다.
//!
//! 화면(캘린더·목록·규칙·캠페인 CRUD)은 읽기 전용 쿼리 모델이거나 단순 CRUD라
//! 여기 오지 않는다 — 과설계 금지(D-035 경계).

use std::future::Future;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::domain::social;

// ───────────────────────── 값 모델 ─────────────────────────

/// 채널 계정 — 문구 렌더와 화면이 함께 쓰는 참조 모델.
#[derive(Clone, Debug, Serialize)]
pub struct AccountRef {
    pub id: i64,
    pub kind: String,
    pub label: String,
    pub target: String,
    pub is_active: bool,
    pub needs_reauth: bool,
    pub last_error: String,
}

/// 캠페인이 주는 UTM 기본값 (D-259). 캠페인이 없거나 보관됐으면 둘 다 빈 문자열.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CampaignUtm {
    pub source: String,
    pub campaign: String,
}

/// 채널 하나에 **확정된** 문구.
///
/// 미리보기 화면과 큐 적재가 같은 값을 본다(§7-2) — 갈라지면 미리보기가 거짓말이 된다.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct RenderedDelivery {
    pub account_id: i64,
    pub kind: String,
    pub label: String,
    pub body: String,
    /// 채널 한계로 본문이 잘렸는가 — 화면이 "잘립니다"를 띄우는 근거.
    pub truncated: bool,
    pub len: usize,
    pub max: usize,
}

/// 저장까지 가지 못한 작성 요청의 사유. 화면은 이 값을 그대로 플래시 키로 쓴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposeError {
    /// 본문이 비었다.
    EmptyBody,
    /// 채널을 하나도 고르지 않았거나, 고른 것이 전부 비활성이다.
    NoChannel,
}

impl ComposeError {
    /// 리다이렉트 쿼리스트링에 실리는 키 (`/admin/social/new?error=...`).
    pub fn as_key(self) -> &'static str {
        match self {
            Self::EmptyBody => "empty",
            Self::NoChannel => "nochannel",
        }
    }
}

/// 작성 화면이 넘기는 발행 요청 — 인증·CSRF·캡차 같은 횡단 관심사는 이미 통과한 입력이다.
pub struct CreatePost {
    pub author_id: i64,
    /// 승인자 알림에 실리는 작성자 표시명 (닉네임).
    pub author_display: String,
    pub body: String,
    pub link_url: String,
    pub image_path: String,
    /// 작성자가 직접 적은 utm_campaign — 비어 있지 않으면 캠페인 기본값을 덮는다(D-259).
    pub utm_campaign: String,
    /// `manual` | `ai_edited` | `ai_asis` (§12-4). 화이트리스트는 **서비스가** 건다.
    pub origin: String,
    pub account_ids: Vec<i64>,
    pub campaign_id: Option<i64>,
    pub scheduled_at: DateTime<Utc>,
    /// 승인 게이트가 켜져 있고 작성자에게 승인 권한이 없는가 (§4-4, D-259).
    pub requires_review: bool,
}

/// 저장 결과.
#[derive(Debug)]
pub struct CreatedPost {
    pub id: i64,
    /// 검토 대기로 멈췄는가 — 참이면 전달은 아직 하나도 만들어지지 않았다.
    pub pending_review: bool,
}

/// 리포지토리에 넘기는 글 한 행 — 서비스가 규칙을 다 적용한 뒤의 확정값이다.
pub struct NewPostRow<'a> {
    pub author_id: i64,
    pub body: &'a str,
    pub link_url: &'a str,
    pub image_path: &'a str,
    pub utm_campaign: &'a str,
    pub origin: &'a str,
    /// `review` | `scheduled`
    pub status: &'a str,
    pub scheduled_at: DateTime<Utc>,
    pub campaign_id: Option<i64>,
    /// 검토 대기 중 잡아 두는 채널 id 들(공백 구분). 즉시 발행이면 빈 문자열.
    pub pending_account_ids: &'a str,
}

/// 검토 대기 글의 승인 판단에 필요한 사실.
pub struct ReviewTarget {
    pub body: String,
    pub link_url: String,
    pub utm_campaign: String,
    pub scheduled_at: Option<DateTime<Utc>>,
    pub pending_account_ids: String,
    pub author_id: Option<i64>,
    /// 승인 시점에도 캠페인의 `utm_source`를 써야 한다 — 없으면 채널 종류로 떨어진다.
    pub campaign_id: Option<i64>,
}

/// 승인 확정에 필요한 값 묶음.
pub struct Approval<'a> {
    pub post_id: i64,
    pub body: &'a str,
    pub approver_id: i64,
    pub approver_name: &'a str,
    /// `Some(사유)`면 수정 승인 — 리비전을 남긴다. `None`이면 그대로 승인.
    pub revision_reason: Option<&'a str>,
    pub deliveries: &'a [RenderedDelivery],
    pub scheduled_at: DateTime<Utc>,
}

/// 승인/반려의 처리 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewOutcome {
    /// 처리했다.
    Done,
    /// 이미 처리됐거나 없는 글이다 — 중복 클릭이므로 조용히 넘긴다.
    AlreadyHandled,
}

// ───────────────────────── 순수 규칙 ─────────────────────────

/// 실효 캠페인 값 — 포스트의 자유 텍스트가 캠페인 기본값을 **덮는다** (D-259 오버라이드).
pub fn effective_campaign<'a>(post_utm: &'a str, campaign: &'a CampaignUtm) -> &'a str {
    let own = post_utm.trim();
    if own.is_empty() { campaign.campaign.as_str() } else { own }
}

/// UTM source — 캠페인이 지정했으면 그것, 아니면 채널 종류.
fn utm_source<'a>(campaign: &'a CampaignUtm, kind: &'a str) -> &'a str {
    if campaign.source.is_empty() { kind } else { campaign.source.as_str() }
}

/// `origin` 화이트리스트 — 폼 값이 그대로 컬럼에 들어가지 않게 한다.
fn normalized_origin(raw: &str) -> &'static str {
    match raw.trim() {
        "ai_edited" => "ai_edited",
        "ai_asis" => "ai_asis",
        _ => "manual",
    }
}

/// 고른 계정들에 대해 채널별 문구를 확정한다.
///
/// **미리보기·즉시 발행·승인 발행이 전부 이 함수 하나를 쓴다** (§7-2). 예전에는 세 곳에
/// 같은 조립이 흩어져 있었고, 승인 경로만 캠페인의 `utm_source`를 빠뜨려 같은 글이
/// 승인을 거쳤는지에 따라 다른 링크로 나갔다 (D-263에서 이 함수로 합치며 해소).
pub fn render_for(
    accounts: &[AccountRef],
    body: &str,
    link_url: &str,
    post_utm_campaign: &str,
    campaign: &CampaignUtm,
) -> Vec<RenderedDelivery> {
    let campaign_value = effective_campaign(post_utm_campaign, campaign);
    accounts
        .iter()
        .map(|a| {
            let link = social::append_utm(link_url.trim(), utm_source(campaign, &a.kind), campaign_value);
            let r = social::render(body, &link, &a.kind);
            RenderedDelivery {
                account_id: a.id,
                kind: a.kind.clone(),
                label: a.label.clone(),
                len: r.body.chars().count(),
                max: social::limits(&a.kind).body_max,
                body: r.body,
                truncated: r.truncated,
            }
        })
        .collect()
}

/// 검토 대기 글이 잡아 둔 채널 id 문자열을 되읽는다(공백 구분).
pub fn parse_pending_ids(raw: &str) -> Vec<i64> {
    raw.split_whitespace().filter_map(|s| s.parse().ok()).collect()
}

/// 채널 id 들을 저장 형식(공백 구분)으로.
fn join_ids(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(" ")
}

// ───────────────────────── 포트 ─────────────────────────

/// SNS 발행 영속 포트.
///
/// 트랜잭션 경계는 **어댑터의 몫**이다 — 유스케이스는 "글과 전달은 함께 생긴다"만 알고,
/// 그걸 지키는 방법(BEGIN/COMMIT)은 모른다.
pub trait SocialRepository: Send + Sync {
    /// 활성 채널 계정 전부.
    fn active_accounts(&self) -> impl Future<Output = anyhow::Result<Vec<AccountRef>>> + Send;

    /// 주어진 id 중 **활성인 것만**. 승인 시점에 꺼진 채널로는 나가지 않는다.
    fn active_accounts_by_ids(
        &self,
        ids: &[i64],
    ) -> impl Future<Output = anyhow::Result<Vec<AccountRef>>> + Send;

    /// 캠페인의 UTM 기본값. 없거나 보관됐으면 기본값(빈 문자열 둘).
    fn campaign_utm(
        &self,
        campaign_id: i64,
    ) -> impl Future<Output = anyhow::Result<CampaignUtm>> + Send;

    /// 글 + 전달을 **한 트랜잭션으로** 적재하고 글 id 를 준다.
    /// `deliveries`가 비면 글만 저장한다(검토 대기).
    fn insert_post(
        &self,
        post: &NewPostRow<'_>,
        deliveries: &[RenderedDelivery],
    ) -> impl Future<Output = anyhow::Result<i64>> + Send;

    /// 검토 대기(status='review') 글의 사실. 아니면 `None`.
    fn review_target(
        &self,
        post_id: i64,
    ) -> impl Future<Output = anyhow::Result<Option<ReviewTarget>>> + Send;

    /// 승인 확정 — (수정 시)리비전 + 상태 전환 + 전달 적재를 한 트랜잭션으로.
    fn commit_approval(
        &self,
        approval: &Approval<'_>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 반려 — status='review'인 글만 draft 로 되돌린다. 실제로 바뀌었으면 `true`.
    fn reject_post(
        &self,
        post_id: i64,
        reason: &str,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// 실패한 전달을 대기로 되돌리고 글을 다시 발행 중으로.
    fn revive_for_retry(&self, post_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 아직 안 나간 전달을 취소로 표시하고 글을 draft 로.
    fn cancel_post(&self, post_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;

    fn delete_post(&self, post_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 승인 권한 보유자 전원에게 알림 (best-effort — 실패해도 발행을 막지 않는다).
    fn notify_approvers(&self, message: &str) -> impl Future<Output = ()> + Send;

    /// 회원 한 명에게 알림 (best-effort).
    fn notify_user(&self, user_id: i64, message: &str) -> impl Future<Output = ()> + Send;
}

// ───────────────────────── 서비스 ─────────────────────────

pub struct SocialService<R> {
    repo: R,
}

impl<R: SocialRepository> SocialService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 활성 채널 계정 — 작성·규칙·큐 화면이 공유한다.
    pub async fn active_accounts(&self) -> anyhow::Result<Vec<AccountRef>> {
        self.repo.active_accounts().await
    }

    /// 캠페인 UTM 기본값. `campaign_id`가 없으면 조회하지 않는다.
    pub async fn campaign_utm(&self, campaign_id: Option<i64>) -> anyhow::Result<CampaignUtm> {
        match campaign_id {
            Some(id) => self.repo.campaign_utm(id).await,
            None => Ok(CampaignUtm::default()),
        }
    }

    /// 작성 화면의 미리보기 — 큐 적재와 **같은 렌더 경로**를 탄다(§7-2).
    pub async fn preview(
        &self,
        body: &str,
        link_url: &str,
        post_utm_campaign: &str,
        account_ids: &[i64],
        campaign_id: Option<i64>,
    ) -> anyhow::Result<Vec<RenderedDelivery>> {
        let accounts = self.repo.active_accounts().await?;
        let chosen: Vec<AccountRef> =
            accounts.into_iter().filter(|a| account_ids.contains(&a.id)).collect();
        let campaign = self.campaign_utm(campaign_id).await?;
        Ok(render_for(&chosen, body, link_url, post_utm_campaign, &campaign))
    }

    /// 발행 글 저장.
    ///
    /// 승인 게이트가 걸리면 **전달을 만들지 않는다** — 검토 중 문구가 바뀔 수 있어
    /// 확정 시점이 승인 시점으로 미뤄진다(§7-2). 대신 고른 채널을 잠시 들고 있는다.
    pub async fn create(
        &self,
        req: CreatePost,
    ) -> anyhow::Result<Result<CreatedPost, ComposeError>> {
        let body = req.body.trim();
        if body.is_empty() {
            return Ok(Err(ComposeError::EmptyBody));
        }
        if req.account_ids.is_empty() {
            return Ok(Err(ComposeError::NoChannel));
        }

        let accounts = self.repo.active_accounts().await?;
        let chosen: Vec<AccountRef> =
            accounts.into_iter().filter(|a| req.account_ids.contains(&a.id)).collect();
        if chosen.is_empty() {
            return Ok(Err(ComposeError::NoChannel));
        }

        let campaign = self.campaign_utm(req.campaign_id).await?;
        let campaign_value = effective_campaign(&req.utm_campaign, &campaign).to_string();
        let chosen_ids: Vec<i64> = chosen.iter().map(|a| a.id).collect();
        let pending_ids = if req.requires_review { join_ids(&chosen_ids) } else { String::new() };

        // 검토 대기면 전달을 아직 만들지 않는다.
        let deliveries = if req.requires_review {
            Vec::new()
        } else {
            render_for(&chosen, body, &req.link_url, &req.utm_campaign, &campaign)
        };

        let row = NewPostRow {
            author_id: req.author_id,
            body,
            link_url: req.link_url.trim(),
            image_path: req.image_path.trim(),
            utm_campaign: &campaign_value,
            origin: normalized_origin(&req.origin),
            // review 상태에도 scheduled_at 은 저장한다 — 작성자가 고른 시각을 잃지 않는다.
            // 워커는 status='scheduled' 인 것만 보므로 review 로는 새 나가지 않는다.
            status: if req.requires_review { "review" } else { "scheduled" },
            scheduled_at: req.scheduled_at,
            campaign_id: req.campaign_id,
            pending_account_ids: &pending_ids,
        };
        let id = self.repo.insert_post(&row, &deliveries).await?;

        if req.requires_review {
            self.repo
                .notify_approvers(&format!("nt.social_review_new\u{1f}{}", req.author_display))
                .await;
        }
        Ok(Ok(CreatedPost { id, pending_review: req.requires_review }))
    }

    /// 검토 대기 글 승인 — 그대로(`new_body = None`) 또는 수정 후.
    ///
    /// 전달을 **여기서 비로소 만든다**. 승인 시점에 꺼진 채널로는 나가지 않는다.
    pub async fn approve(
        &self,
        post_id: i64,
        approver_id: i64,
        approver_name: &str,
        new_body: Option<&str>,
        reason: &str,
    ) -> anyhow::Result<ReviewOutcome> {
        let Some(target) = self.repo.review_target(post_id).await? else {
            return Ok(ReviewOutcome::AlreadyHandled);
        };
        let body = new_body.unwrap_or(&target.body);
        let edited = new_body.is_some_and(|b| b != target.body);
        let scheduled_at = target.scheduled_at.unwrap_or_else(Utc::now);

        let ids = parse_pending_ids(&target.pending_account_ids);
        let accounts = if ids.is_empty() {
            Vec::new()
        } else {
            self.repo.active_accounts_by_ids(&ids).await?
        };
        let campaign = self.campaign_utm(target.campaign_id).await?;
        let deliveries =
            render_for(&accounts, body, &target.link_url, &target.utm_campaign, &campaign);

        self.repo
            .commit_approval(&Approval {
                post_id,
                body,
                approver_id,
                approver_name,
                revision_reason: edited.then_some(reason),
                deliveries: &deliveries,
                scheduled_at,
            })
            .await?;

        if let Some(author_id) = target.author_id {
            let key = if edited {
                "nt.social_review_edited_approved"
            } else {
                "nt.social_review_approved"
            };
            self.repo.notify_user(author_id, &format!("{key}\u{1f}{approver_name}")).await;
        }
        Ok(ReviewOutcome::Done)
    }

    /// 반려 — 방향이 틀린 글은 고치는 게 아니라 되돌린다(§4-4).
    pub async fn reject(
        &self,
        post_id: i64,
        rejecter_name: &str,
        reason: &str,
    ) -> anyhow::Result<ReviewOutcome> {
        let Some(target) = self.repo.review_target(post_id).await? else {
            return Ok(ReviewOutcome::AlreadyHandled);
        };
        if !self.repo.reject_post(post_id, reason).await? {
            return Ok(ReviewOutcome::AlreadyHandled);
        }
        if let Some(author_id) = target.author_id {
            self.repo
                .notify_user(author_id, &format!("nt.social_review_rejected\u{1f}{rejecter_name}"))
                .await;
        }
        Ok(ReviewOutcome::Done)
    }

    /// 실패한 전달 재시도. `auth`/`invalid` 실패도 대상이다 — 운영자가 토큰을 고친 뒤
    /// 누르는 버튼이라, 자동 재시도(워커)와는 다른 판단이다.
    pub async fn retry(&self, post_id: i64) -> anyhow::Result<()> {
        self.repo.revive_for_retry(post_id).await
    }

    /// 아직 안 나간 예약 취소. 이미 나간 것은 되돌리지 않는다(§14-7).
    pub async fn cancel(&self, post_id: i64) -> anyhow::Result<()> {
        self.repo.cancel_post(post_id).await
    }

    pub async fn delete(&self, post_id: i64) -> anyhow::Result<()> {
        self.repo.delete_post(post_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorded {
        posts: Vec<(String, String, String, String)>, // (status, body, utm_campaign, pending_ids)
        deliveries: Vec<RenderedDelivery>,
        approvals: Vec<(i64, String, bool)>, // (post_id, body, 리비전 남김)
        approval_deliveries: Vec<RenderedDelivery>,
        rejected: Vec<(i64, String)>,
        notified_approvers: Vec<String>,
        notified_users: Vec<(i64, String)>,
    }

    /// DB 없이 유스케이스를 검증하는 가짜 리포지토리.
    struct FakeRepo {
        accounts: Vec<AccountRef>,
        campaign: CampaignUtm,
        review: Option<ReviewTarget>,
        reject_hits: bool,
        rec: Mutex<Recorded>,
    }

    impl FakeRepo {
        fn new(accounts: Vec<AccountRef>) -> Self {
            Self {
                accounts,
                campaign: CampaignUtm::default(),
                review: None,
                reject_hits: true,
                rec: Mutex::new(Recorded::default()),
            }
        }
        fn with_campaign(mut self, source: &str, campaign: &str) -> Self {
            self.campaign = CampaignUtm { source: source.into(), campaign: campaign.into() };
            self
        }
        fn with_review(mut self, t: ReviewTarget) -> Self {
            self.review = Some(t);
            self
        }
    }

    impl SocialRepository for FakeRepo {
        async fn active_accounts(&self) -> anyhow::Result<Vec<AccountRef>> {
            Ok(self.accounts.iter().filter(|a| a.is_active).cloned().collect())
        }
        async fn active_accounts_by_ids(&self, ids: &[i64]) -> anyhow::Result<Vec<AccountRef>> {
            Ok(self
                .accounts
                .iter()
                .filter(|a| a.is_active && ids.contains(&a.id))
                .cloned()
                .collect())
        }
        async fn campaign_utm(&self, _id: i64) -> anyhow::Result<CampaignUtm> {
            Ok(self.campaign.clone())
        }
        async fn insert_post(
            &self,
            post: &NewPostRow<'_>,
            deliveries: &[RenderedDelivery],
        ) -> anyhow::Result<i64> {
            let mut rec = self.rec.lock().unwrap();
            rec.posts.push((
                post.status.into(),
                post.body.into(),
                post.utm_campaign.into(),
                post.pending_account_ids.into(),
            ));
            rec.deliveries.extend_from_slice(deliveries);
            Ok(42)
        }
        async fn review_target(&self, _id: i64) -> anyhow::Result<Option<ReviewTarget>> {
            Ok(self.review.as_ref().map(|t| ReviewTarget {
                body: t.body.clone(),
                link_url: t.link_url.clone(),
                utm_campaign: t.utm_campaign.clone(),
                scheduled_at: t.scheduled_at,
                pending_account_ids: t.pending_account_ids.clone(),
                author_id: t.author_id,
                campaign_id: t.campaign_id,
            }))
        }
        async fn commit_approval(&self, a: &Approval<'_>) -> anyhow::Result<()> {
            let mut rec = self.rec.lock().unwrap();
            rec.approvals.push((a.post_id, a.body.into(), a.revision_reason.is_some()));
            rec.approval_deliveries.extend_from_slice(a.deliveries);
            Ok(())
        }
        async fn reject_post(&self, post_id: i64, reason: &str) -> anyhow::Result<bool> {
            if self.reject_hits {
                self.rec.lock().unwrap().rejected.push((post_id, reason.into()));
            }
            Ok(self.reject_hits)
        }
        async fn revive_for_retry(&self, _id: i64) -> anyhow::Result<()> {
            Ok(())
        }
        async fn cancel_post(&self, _id: i64) -> anyhow::Result<()> {
            Ok(())
        }
        async fn delete_post(&self, _id: i64) -> anyhow::Result<()> {
            Ok(())
        }
        async fn notify_approvers(&self, message: &str) {
            self.rec.lock().unwrap().notified_approvers.push(message.into());
        }
        async fn notify_user(&self, user_id: i64, message: &str) {
            self.rec.lock().unwrap().notified_users.push((user_id, message.into()));
        }
    }

    fn account(id: i64, kind: &str) -> AccountRef {
        AccountRef {
            id,
            kind: kind.into(),
            label: format!("{kind}-{id}"),
            target: String::new(),
            is_active: true,
            needs_reauth: false,
            last_error: String::new(),
        }
    }

    fn request(account_ids: Vec<i64>) -> CreatePost {
        CreatePost {
            author_id: 7,
            author_display: "길동".into(),
            body: "새 글이 올라왔습니다".into(),
            link_url: "https://example.test/post/1".into(),
            image_path: String::new(),
            utm_campaign: String::new(),
            origin: "manual".into(),
            account_ids,
            campaign_id: None,
            scheduled_at: Utc::now(),
            requires_review: false,
        }
    }

    #[tokio::test]
    async fn empty_body_never_reaches_the_database() {
        let svc = SocialService::new(FakeRepo::new(vec![account(1, social::TELEGRAM)]));
        let mut req = request(vec![1]);
        req.body = "   ".into();
        assert_eq!(svc.create(req).await.unwrap().unwrap_err(), ComposeError::EmptyBody);
        assert!(svc.repo.rec.lock().unwrap().posts.is_empty());
    }

    #[tokio::test]
    async fn a_post_without_channels_is_refused() {
        let svc = SocialService::new(FakeRepo::new(vec![account(1, social::TELEGRAM)]));
        assert_eq!(svc.create(request(vec![])).await.unwrap().unwrap_err(), ComposeError::NoChannel);
        assert!(svc.repo.rec.lock().unwrap().posts.is_empty());
    }

    #[tokio::test]
    async fn choosing_only_deactivated_channels_is_the_same_as_choosing_none() {
        // 폼을 열어 둔 사이 채널이 꺼지면, id 는 왔는데 나갈 곳은 없다.
        let mut off = account(1, social::TELEGRAM);
        off.is_active = false;
        let svc = SocialService::new(FakeRepo::new(vec![off]));
        assert_eq!(svc.create(request(vec![1])).await.unwrap().unwrap_err(), ComposeError::NoChannel);
        assert!(svc.repo.rec.lock().unwrap().posts.is_empty());
    }

    #[tokio::test]
    async fn an_immediate_post_creates_one_delivery_per_channel() {
        let svc = SocialService::new(FakeRepo::new(vec![
            account(1, social::TELEGRAM),
            account(2, social::DISCORD),
            account(3, social::SLACK),
        ]));
        let created = svc.create(request(vec![1, 3])).await.unwrap().unwrap();
        assert!(!created.pending_review);
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.posts[0].0, "scheduled");
        assert_eq!(rec.deliveries.len(), 2, "고른 채널 수만큼만 나간다");
        assert_eq!(rec.deliveries.iter().map(|d| d.account_id).collect::<Vec<_>>(), vec![1, 3]);
    }

    #[tokio::test]
    async fn the_review_gate_holds_the_channels_instead_of_creating_deliveries() {
        let svc = SocialService::new(FakeRepo::new(vec![
            account(1, social::TELEGRAM),
            account(2, social::DISCORD),
        ]));
        let mut req = request(vec![1, 2]);
        req.requires_review = true;
        let created = svc.create(req).await.unwrap().unwrap();
        assert!(created.pending_review);
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.posts[0].0, "review");
        assert!(rec.deliveries.is_empty(), "검토 중에는 전달이 없어야 새 나가지 않는다");
        assert_eq!(rec.posts[0].3, "1 2", "고른 채널은 승인 때까지 들고 있는다");
        assert_eq!(rec.notified_approvers.len(), 1, "승인자에게 알림이 간다");
    }

    #[tokio::test]
    async fn an_unknown_origin_falls_back_to_manual() {
        // 폼 값이 그대로 컬럼에 들어가면 §12-4 집계가 오염된다.
        let svc = SocialService::new(FakeRepo::new(vec![account(1, social::TELEGRAM)]));
        let mut req = request(vec![1]);
        req.origin = "'; DROP TABLE".into();
        svc.create(req).await.unwrap().unwrap();
        assert_eq!(normalized_origin("'; DROP TABLE"), "manual");
        assert_eq!(normalized_origin("ai_asis"), "ai_asis");
    }

    #[tokio::test]
    async fn a_campaign_supplies_the_utm_source_instead_of_the_channel_kind() {
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM)]).with_campaign("newsletter", "summer"),
        );
        let mut req = request(vec![1]);
        req.campaign_id = Some(9);
        svc.create(req).await.unwrap().unwrap();
        let rec = svc.repo.rec.lock().unwrap();
        let body = &rec.deliveries[0].body;
        assert!(body.contains("utm_source=newsletter"), "캠페인 source 가 채널 종류를 대신한다: {body}");
        assert!(body.contains("utm_campaign=summer"), "{body}");
    }

    #[tokio::test]
    async fn a_hand_written_campaign_overrides_the_campaigns_default() {
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM)]).with_campaign("newsletter", "summer"),
        );
        let mut req = request(vec![1]);
        req.campaign_id = Some(9);
        req.utm_campaign = "flash".into();
        svc.create(req).await.unwrap().unwrap();
        let rec = svc.repo.rec.lock().unwrap();
        assert!(rec.deliveries[0].body.contains("utm_campaign=flash"));
        assert_eq!(rec.posts[0].2, "flash", "저장된 값도 오버라이드된 쪽이다");
    }

    fn review_target() -> ReviewTarget {
        ReviewTarget {
            body: "원문".into(),
            link_url: "https://example.test/a".into(),
            utm_campaign: String::new(),
            scheduled_at: Some(Utc::now()),
            pending_account_ids: "1 2".into(),
            author_id: Some(7),
            campaign_id: Some(9),
        }
    }

    #[tokio::test]
    async fn approving_a_post_that_is_already_handled_does_nothing() {
        // 중복 클릭으로 전달이 두 벌 생기면 같은 글이 두 번 나간다.
        let svc = SocialService::new(FakeRepo::new(vec![account(1, social::TELEGRAM)]));
        let outcome = svc.approve(42, 1, "관리자", None, "").await.unwrap();
        assert_eq!(outcome, ReviewOutcome::AlreadyHandled);
        assert!(svc.repo.rec.lock().unwrap().approvals.is_empty());
    }

    #[tokio::test]
    async fn approval_creates_the_deliveries_that_were_held_back() {
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM), account(2, social::DISCORD)])
                .with_review(review_target()),
        );
        assert_eq!(svc.approve(42, 1, "관리자", None, "").await.unwrap(), ReviewOutcome::Done);
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.approval_deliveries.len(), 2);
        assert!(!rec.approvals[0].2, "그대로 승인은 리비전을 남기지 않는다");
    }

    #[tokio::test]
    async fn approving_with_an_edit_records_a_revision() {
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM)]).with_review(review_target()),
        );
        svc.approve(42, 1, "관리자", Some("고친 문구"), "오타").await.unwrap();
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.approvals[0].1, "고친 문구");
        assert!(rec.approvals[0].2, "승인자가 고친 것도 이력에 남아야 한다");
    }

    #[tokio::test]
    async fn an_edit_identical_to_the_original_is_not_a_revision() {
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM)]).with_review(review_target()),
        );
        svc.approve(42, 1, "관리자", Some("원문"), "").await.unwrap();
        assert!(!svc.repo.rec.lock().unwrap().approvals[0].2);
    }

    #[tokio::test]
    async fn approval_uses_the_campaign_utm_source_too() {
        // 회귀 방지 — 예전에는 승인 경로만 캠페인 source 를 빠뜨려, 같은 글이 승인을
        // 거쳤는지에 따라 다른 링크로 나갔다 (D-263).
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM)])
                .with_campaign("newsletter", "summer")
                .with_review(review_target()),
        );
        svc.approve(42, 1, "관리자", None, "").await.unwrap();
        let rec = svc.repo.rec.lock().unwrap();
        assert!(
            rec.approval_deliveries[0].body.contains("utm_source=newsletter"),
            "승인 발행도 즉시 발행과 같은 링크여야 한다: {}",
            rec.approval_deliveries[0].body
        );
    }

    #[tokio::test]
    async fn a_channel_switched_off_during_review_does_not_receive_the_post() {
        let mut off = account(2, social::DISCORD);
        off.is_active = false;
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM), off]).with_review(review_target()),
        );
        svc.approve(42, 1, "관리자", None, "").await.unwrap();
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.approval_deliveries.len(), 1);
        assert_eq!(rec.approval_deliveries[0].account_id, 1);
    }

    #[tokio::test]
    async fn the_author_hears_back_about_the_decision() {
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM)]).with_review(review_target()),
        );
        svc.approve(42, 1, "관리자", None, "").await.unwrap();
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.notified_users[0].0, 7);
        assert!(rec.notified_users[0].1.starts_with("nt.social_review_approved"));
    }

    #[tokio::test]
    async fn an_edited_approval_tells_the_author_it_was_edited() {
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM)]).with_review(review_target()),
        );
        svc.approve(42, 1, "관리자", Some("고친 문구"), "").await.unwrap();
        let rec = svc.repo.rec.lock().unwrap();
        assert!(rec.notified_users[0].1.starts_with("nt.social_review_edited_approved"));
    }

    #[tokio::test]
    async fn rejection_returns_the_post_and_notifies_the_author() {
        let svc = SocialService::new(
            FakeRepo::new(vec![account(1, social::TELEGRAM)]).with_review(review_target()),
        );
        assert_eq!(svc.reject(42, "관리자", "방향이 다릅니다").await.unwrap(), ReviewOutcome::Done);
        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(rec.rejected[0].1, "방향이 다릅니다");
        assert!(rec.notified_users[0].1.starts_with("nt.social_review_rejected"));
    }

    #[tokio::test]
    async fn rejecting_a_post_that_is_not_in_review_notifies_nobody() {
        let svc = SocialService::new(FakeRepo::new(vec![account(1, social::TELEGRAM)]));
        assert_eq!(svc.reject(42, "관리자", "").await.unwrap(), ReviewOutcome::AlreadyHandled);
        assert!(svc.repo.rec.lock().unwrap().notified_users.is_empty());
    }

    #[tokio::test]
    async fn preview_and_queue_produce_the_same_text() {
        // §7-2 — 미리보기가 실제 발행과 갈라지면 미리보기는 거짓말이 된다.
        let accounts = vec![account(1, social::THREADS)];
        let svc = SocialService::new(FakeRepo::new(accounts.clone()).with_campaign("nl", "summer"));
        let long_body = "가".repeat(600);
        let link = request(vec![1]).link_url;
        let previewed = svc.preview(&long_body, &link, "", &[1], Some(9)).await.unwrap();

        let mut req = request(vec![1]);
        req.body = long_body;
        req.campaign_id = Some(9);
        svc.create(req).await.unwrap().unwrap();

        let rec = svc.repo.rec.lock().unwrap();
        assert_eq!(previewed, rec.deliveries, "미리보기와 큐 적재는 같은 값이어야 한다");
        assert!(previewed[0].truncated, "한계를 넘으면 잘림 표시가 뜬다");
    }

    #[test]
    fn pending_channel_ids_survive_the_round_trip() {
        assert_eq!(parse_pending_ids(&join_ids(&[3, 1, 9])), vec![3, 1, 9]);
        assert_eq!(parse_pending_ids(""), Vec::<i64>::new());
        // 깨진 값이 섞여도 나머지는 살린다 — 승인이 통째로 실패하는 것보다 낫다.
        assert_eq!(parse_pending_ids("1 x 2"), vec![1, 2]);
    }
}
