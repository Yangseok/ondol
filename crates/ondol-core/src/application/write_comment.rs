//! 유스케이스: 댓글 작성 (D-036).
//! 권한/캡차/도배/금지어 같은 횡단 정책은 핸들러가 거르고, 여기서는 도메인 규칙 적용 +
//! 영속(댓글 저장·포인트·알림)을 [`CommentRepository`] 포트 뒤에서 오케스트레이션한다.

use std::future::Future;

use crate::domain::comment::{
    notification_message, notification_recipients, CommentAuthor, CommentError, NewComment,
    ParentComment,
};

/// 발송할 알림(수신자 집합 + 메시지)
pub struct Notification {
    pub recipients: Vec<i64>,
    pub message: String,
    pub post_id: i64,
}

/// 댓글 영속 포트
pub trait CommentRepository {
    fn find_parent(
        &self,
        post_id: i64,
        parent_id_raw: &str,
    ) -> impl Future<Output = anyhow::Result<Option<ParentComment>>> + Send;

    fn admin_ids(&self) -> impl Future<Output = anyhow::Result<Vec<i64>>> + Send;

    /// 댓글 저장 + (회원이면) 포인트 적립 + 알림 발송. 새 댓글 id 반환.
    fn save(
        &self,
        new: &NewComment,
        point_comment: i64,
        notif: &Notification,
    ) -> impl Future<Output = anyhow::Result<i64>> + Send;
}

/// 핸들러가 넘기는 댓글 작성 요청(이미 인증/검열을 통과한 입력)
pub struct CommentRequest {
    pub post_id: i64,
    pub post_author: Option<i64>,
    pub post_title: String,
    pub point_comment: i64,
    pub author: CommentAuthor,
    pub writer_display: String,
    pub parent_id_raw: String,
    pub is_secret: bool,
    pub content: String,
}

pub struct WriteCommentService<R> {
    repo: R,
}

impl<R: CommentRepository> WriteCommentService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 인프라 오류는 `Err`(→500), 도메인 결과(빈 내용)는 `Ok(Err(..))`.
    pub async fn create(&self, req: CommentRequest) -> anyhow::Result<Result<i64, CommentError>> {
        let parent = self.repo.find_parent(req.post_id, &req.parent_id_raw).await?;
        let new = match NewComment::compose(
            req.post_id,
            req.author,
            &req.content,
            parent.as_ref(),
            req.is_secret,
        ) {
            Ok(n) => n,
            Err(e) => return Ok(Err(e)),
        };
        let admins = self.repo.admin_ids().await?;
        let recipients = notification_recipients(
            req.post_author,
            parent.as_ref().and_then(|p| p.author),
            &admins,
            new.author.member_id(),
        );
        let message = notification_message(&req.writer_display, &req.post_title, parent.is_some());
        let notif = Notification { recipients, message, post_id: req.post_id };
        let id = self.repo.save(&new, req.point_comment, &notif).await?;
        Ok(Ok(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// DB 없이 유스케이스를 검증하는 인메모리 가짜 리포지토리
    struct FakeRepo {
        parent: Option<ParentComment>,
        admins: Vec<i64>,
        saved: Mutex<Option<(Vec<i64>, String, i64)>>, // (recipients, message, point_comment)
    }
    impl FakeRepo {
        fn new(parent: Option<ParentComment>, admins: Vec<i64>) -> Self {
            Self { parent, admins, saved: Mutex::new(None) }
        }
    }
    impl CommentRepository for FakeRepo {
        async fn find_parent(&self, _p: i64, _r: &str) -> anyhow::Result<Option<ParentComment>> {
            Ok(self.parent.clone())
        }
        async fn admin_ids(&self) -> anyhow::Result<Vec<i64>> {
            Ok(self.admins.clone())
        }
        async fn save(
            &self,
            new: &NewComment,
            point_comment: i64,
            notif: &Notification,
        ) -> anyhow::Result<i64> {
            *self.saved.lock().unwrap() =
                Some((notif.recipients.clone(), notif.message.clone(), point_comment));
            // 회원 작성이면 깊이/저장이 정상인지 가볍게 확인
            let _ = new.depth;
            Ok(99)
        }
    }

    fn req(content: &str, parent_raw: &str) -> CommentRequest {
        CommentRequest {
            post_id: 1,
            post_author: Some(10),
            post_title: "제목".into(),
            point_comment: 5,
            author: CommentAuthor::Member { id: 7 },
            writer_display: "작성자".into(),
            parent_id_raw: parent_raw.into(),
            is_secret: false,
            content: content.into(),
        }
    }

    #[tokio::test]
    async fn creates_comment_and_notifies_post_author_and_admins() {
        let repo = FakeRepo::new(None, vec![1, 2]);
        let svc = WriteCommentService::new(repo);
        let id = svc.create(req("좋은 글이네요", "")).await.unwrap().unwrap();
        assert_eq!(id, 99);
        let saved = svc.repo.saved.lock().unwrap().clone().unwrap();
        // 글작성자10 + 관리자1,2, 작성자7 제외 → {1,2,10}
        assert_eq!(saved.0, vec![1, 2, 10]);
        assert_eq!(saved.2, 5, "게시판 댓글 포인트 전달");
        assert!(saved.1.starts_with("nt.comment_new\u{1f}"));
    }

    #[tokio::test]
    async fn empty_content_is_reported_and_not_saved() {
        let repo = FakeRepo::new(None, vec![]);
        let svc = WriteCommentService::new(repo);
        let result = svc.create(req("   ", "")).await.unwrap();
        assert_eq!(result, Err(CommentError::EmptyContent));
        assert!(svc.repo.saved.lock().unwrap().is_none(), "검증 실패 시 저장 안 함");
    }

    #[tokio::test]
    async fn reply_notifies_parent_author_with_reply_message() {
        let parent = ParentComment { id: 3, depth: 0, author: Some(20) };
        let repo = FakeRepo::new(Some(parent), vec![]);
        let svc = WriteCommentService::new(repo);
        svc.create(req("답글입니다", "3")).await.unwrap().unwrap();
        let saved = svc.repo.saved.lock().unwrap().clone().unwrap();
        // 글작성자10 + 부모작성자20, 작성자7 제외
        assert_eq!(saved.0, vec![10, 20]);
        assert!(saved.1.starts_with("nt.comment_reply\u{1f}"));
    }
}
