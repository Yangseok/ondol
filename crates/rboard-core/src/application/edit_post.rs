//! 유스케이스: 글 수정 / 삭제 (D-036).
//! 권한 확인(작성자/게시판 관리자)과 첨부 파일 IO는 컨트롤러가, 규칙(재검증·초안 발행·
//! 포인트 적립/회수)은 도메인/유스케이스가, 영속은 [`PostEditRepository`] 포트가 담당한다.

use std::future::Future;

use crate::domain::post::{EditedPost, PostError};

/// 글 수정 결과
pub struct EditOutcome {
    pub keep_draft: bool,
}

pub trait PostEditRepository {
    /// 글 갱신. `award_to`가 Some이고 발행 전환이면 게시판 글 포인트를 적립한다.
    fn update_post(
        &self,
        post_id: i64,
        edit: &EditedPost,
        award_to: Option<i64>,
        point_write: i64,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 글 삭제 + (회원 작성이면) 글 포인트 회수.
    fn delete_post(
        &self,
        post_id: i64,
        refund_to: Option<i64>,
        point_write: i64,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

pub struct EditPostRequest {
    pub post_id: i64,
    pub author_id: Option<i64>,
    pub point_write: i64,
    pub title: String,
    pub sanitized_content: String,
    pub category: String,
    pub allowed_categories: Vec<String>,
    pub is_secret: bool,
    pub requested_notice: bool,
    pub can_notice: bool,
    pub was_notice: bool,
    pub was_draft: bool,
    pub requested_save_draft: bool,
    // 블로그 스킨 (D-037)
    pub summary: String,
    pub cover_image: String,
    pub tags_raw: String,
}

pub struct EditPostService<R> {
    repo: R,
}

impl<R: PostEditRepository> EditPostService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn edit(&self, req: EditPostRequest) -> anyhow::Result<Result<EditOutcome, PostError>> {
        let mut edit = match EditedPost::compose(
            &req.title,
            &req.sanitized_content,
            &req.category,
            &req.allowed_categories,
            req.is_secret,
            req.requested_notice,
            req.can_notice,
            req.was_notice,
            req.was_draft,
            req.requested_save_draft,
        ) {
            Ok(e) => e,
            Err(e) => return Ok(Err(e)),
        };
        // 블로그 필드 파생 (D-037)
        let blog = crate::domain::blog::derive_fields(
            &req.summary,
            &req.cover_image,
            &req.tags_raw,
            &req.sanitized_content,
        );
        edit.summary = blog.summary;
        edit.cover_image = blog.cover_image;
        edit.tags = blog.tags;
        let keep_draft = edit.keep_draft;
        // 발행 전환일 때만 원작성자에게 적립
        let award_to = if edit.publishing { req.author_id } else { None };
        self.repo.update_post(req.post_id, &edit, award_to, req.point_write).await?;
        Ok(Ok(EditOutcome { keep_draft }))
    }
}

pub struct DeletePostService<R> {
    repo: R,
}

impl<R: PostEditRepository> DeletePostService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn delete(
        &self,
        post_id: i64,
        author_id: Option<i64>,
        point_write: i64,
    ) -> anyhow::Result<()> {
        self.repo.delete_post(post_id, author_id, point_write).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Calls {
        updated: Option<Option<i64>>, // award_to passed to update
        deleted: Option<Option<i64>>, // refund_to passed to delete
    }
    struct FakeRepo {
        calls: Mutex<Calls>,
    }
    impl FakeRepo {
        fn new() -> Self {
            Self { calls: Mutex::new(Calls::default()) }
        }
    }
    impl PostEditRepository for FakeRepo {
        async fn update_post(&self, _id: i64, _e: &EditedPost, award_to: Option<i64>, _pw: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().updated = Some(award_to);
            Ok(())
        }
        async fn delete_post(&self, _id: i64, refund_to: Option<i64>, _pw: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().deleted = Some(refund_to);
            Ok(())
        }
    }

    fn edit_req(was_draft: bool, save_draft: bool) -> EditPostRequest {
        EditPostRequest {
            post_id: 1,
            author_id: Some(5),
            point_write: 10,
            title: "제목".into(),
            sanitized_content: "본문".into(),
            category: String::new(),
            allowed_categories: vec![],
            is_secret: false,
            requested_notice: false,
            can_notice: false,
            was_notice: false,
            was_draft,
            requested_save_draft: save_draft,
            summary: String::new(),
            cover_image: String::new(),
            tags_raw: String::new(),
        }
    }

    #[tokio::test]
    async fn publishing_a_draft_awards_points() {
        let svc = EditPostService::new(FakeRepo::new());
        let out = svc.edit(edit_req(true, false)).await.unwrap().unwrap();
        assert!(!out.keep_draft);
        assert_eq!(svc.repo.calls.lock().unwrap().updated, Some(Some(5)), "발행 시 적립 대상 전달");
    }

    #[tokio::test]
    async fn editing_published_post_does_not_award() {
        let svc = EditPostService::new(FakeRepo::new());
        svc.edit(edit_req(false, false)).await.unwrap().unwrap();
        assert_eq!(svc.repo.calls.lock().unwrap().updated, Some(None), "발행 전환 아니면 적립 없음");
    }

    #[tokio::test]
    async fn empty_title_is_reported() {
        let svc = EditPostService::new(FakeRepo::new());
        let mut req = edit_req(false, false);
        req.title = "  ".into();
        assert!(matches!(svc.edit(req).await.unwrap(), Err(PostError::EmptyTitle)));
    }

    #[tokio::test]
    async fn delete_refunds_member_author() {
        let svc = DeletePostService::new(FakeRepo::new());
        svc.delete(1, Some(5), 10).await.unwrap();
        assert_eq!(svc.repo.calls.lock().unwrap().deleted, Some(Some(5)));
    }
}
