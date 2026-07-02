//! 유스케이스: 글 작성 (D-036).
//! 컨트롤러는 권한/캡차/도배/금지어를 거르고, 여기서 도메인 규칙 적용 + 영속(글 저장·포인트·
//! 답변 알림)을 [`PostRepository`] 포트 뒤에서 오케스트레이션한다. 첨부 저장은 컨트롤러 담당.

use std::future::Future;

use crate::domain::post::{
    reply_notification, NewPost, PostAuthor, PostError, ReplyNotify, ReplyTarget,
};

/// 글 작성 결과 (리다이렉트 분기에 필요)
pub struct WriteOutcome {
    pub post_id: i64,
    pub is_draft: bool,
}

pub trait PostRepository {
    fn find_parent(
        &self,
        board_id: i64,
        reply_to_raw: &str,
    ) -> impl Future<Output = anyhow::Result<Option<ReplyTarget>>> + Send;

    /// 글 저장 + (포인트 적립 대상이면) 포인트. 새 글 id 반환.
    fn create(
        &self,
        new: &NewPost,
        point_write: i64,
    ) -> impl Future<Output = anyhow::Result<i64>> + Send;

    fn notify_reply(&self, notif: &ReplyNotify) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// 컨트롤러가 넘기는 글 작성 요청(이미 인증/검열 통과)
pub struct PostRequest {
    pub board_id: i64,
    pub author: PostAuthor,
    pub writer_display: String,
    pub title: String,
    pub sanitized_content: String,
    pub category: String,
    pub allowed_categories: Vec<String>,
    pub is_secret: bool,
    pub requested_notice: bool,
    pub can_notice: bool,
    pub reply_to_raw: String,
    pub requested_draft: bool,
    pub point_write: i64,
    // 블로그 스킨 (D-037) — 비면 본문에서 자동 파생
    pub summary: String,
    pub cover_image: String,
    pub tags_raw: String,
}

pub struct WritePostService<R> {
    repo: R,
}

impl<R: PostRepository> WritePostService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn create(
        &self,
        req: PostRequest,
    ) -> anyhow::Result<Result<WriteOutcome, PostError>> {
        let parent = self.repo.find_parent(req.board_id, &req.reply_to_raw).await?;
        let mut new = match NewPost::compose(
            req.board_id,
            req.author,
            &req.title,
            &req.sanitized_content,
            &req.category,
            &req.allowed_categories,
            req.is_secret,
            req.requested_notice,
            req.can_notice,
            parent.as_ref(),
            req.requested_draft,
        ) {
            Ok(n) => n,
            Err(e) => return Ok(Err(e)),
        };
        // 블로그 필드 파생 (D-037): 입력이 비면 본문에서 발췌/첫 이미지 추출
        let blog = crate::domain::blog::derive_fields(
            &req.summary,
            &req.cover_image,
            &req.tags_raw,
            &req.sanitized_content,
        );
        new.summary = blog.summary;
        new.cover_image = blog.cover_image;
        new.tags = blog.tags;
        let is_draft = new.is_draft;
        let post_id = self.repo.create(&new, req.point_write).await?;

        // 답변글 알림은 발행 글(임시저장 아님)에만 (D-022)
        if !is_draft {
            if let Some(p) = &parent {
                if let Some(notif) =
                    reply_notification(p, &new.author, &req.writer_display, post_id)
                {
                    self.repo.notify_reply(&notif).await?;
                }
            }
        }
        Ok(Ok(WriteOutcome { post_id, is_draft }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRepo {
        parent: Option<ReplyTarget>,
        created_points: Mutex<Option<i64>>,
        reply_recipient: Mutex<Option<i64>>,
    }
    impl FakeRepo {
        fn new(parent: Option<ReplyTarget>) -> Self {
            Self { parent, created_points: Mutex::new(None), reply_recipient: Mutex::new(None) }
        }
    }
    impl PostRepository for FakeRepo {
        async fn find_parent(&self, _b: i64, _r: &str) -> anyhow::Result<Option<ReplyTarget>> {
            Ok(self.parent.clone())
        }
        async fn create(&self, new: &NewPost, point_write: i64) -> anyhow::Result<i64> {
            // 포인트 적립 대상일 때만 금액을 기록(도메인 규칙 반영 확인용)
            *self.created_points.lock().unwrap() =
                Some(if new.awards_points() { point_write } else { 0 });
            Ok(123)
        }
        async fn notify_reply(&self, notif: &ReplyNotify) -> anyhow::Result<()> {
            *self.reply_recipient.lock().unwrap() = Some(notif.recipient);
            Ok(())
        }
    }

    fn req(content: &str, draft: bool, reply_to: &str) -> PostRequest {
        PostRequest {
            board_id: 1,
            author: PostAuthor::Member { id: 5 },
            writer_display: "작성자".into(),
            title: "제목".into(),
            sanitized_content: content.into(),
            category: String::new(),
            allowed_categories: vec![],
            is_secret: false,
            requested_notice: false,
            can_notice: false,
            reply_to_raw: reply_to.into(),
            requested_draft: draft,
            point_write: 10,
            summary: String::new(),
            cover_image: String::new(),
            tags_raw: String::new(),
        }
    }

    #[tokio::test]
    async fn member_post_awards_points_and_returns_id() {
        let svc = WritePostService::new(FakeRepo::new(None));
        let out = svc.create(req("본문", false, "")).await.unwrap().unwrap();
        assert_eq!(out.post_id, 123);
        assert!(!out.is_draft);
        assert_eq!(*svc.repo.created_points.lock().unwrap(), Some(10));
    }

    #[tokio::test]
    async fn draft_skips_points_and_reply_notification() {
        let parent = ReplyTarget { parent_id: 9, parent_root: None, parent_depth: 0, parent_author: Some(2), parent_title: "원글".into() };
        let svc = WritePostService::new(FakeRepo::new(Some(parent)));
        let out = svc.create(req("본문", true, "9")).await.unwrap().unwrap();
        assert!(out.is_draft);
        assert_eq!(*svc.repo.created_points.lock().unwrap(), Some(0), "임시저장은 포인트 없음");
        assert!(svc.repo.reply_recipient.lock().unwrap().is_none(), "임시저장은 알림 없음");
    }

    #[tokio::test]
    async fn reply_notifies_original_author() {
        let parent = ReplyTarget { parent_id: 9, parent_root: None, parent_depth: 0, parent_author: Some(2), parent_title: "원글".into() };
        let svc = WritePostService::new(FakeRepo::new(Some(parent)));
        svc.create(req("답변", false, "9")).await.unwrap().unwrap();
        assert_eq!(*svc.repo.reply_recipient.lock().unwrap(), Some(2));
    }

    #[tokio::test]
    async fn empty_content_is_reported() {
        let svc = WritePostService::new(FakeRepo::new(None));
        let result = svc.create(req("   ", false, "")).await.unwrap();
        assert!(matches!(result, Err(PostError::EmptyContent)));
    }
}
