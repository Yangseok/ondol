//! 유스케이스: 글 일괄 운영 — 삭제·이동·복사·공지 (D-287).
//!
//! 요청의 ids·대상 게시판은 폼 값이다. **여기서 전부 재검증한다** — 핸들러는 운영 가능한 게시판
//! 목록([`ManagedBoard`])만 넘기고, 그 밖의 글·대상은 이 유스케이스가 걸러 낸다.
//! 판정은 `domain::board_admin`, 영속·파일 IO 는 [`PostBulkRepository`] 포트가 맡는다.

use std::future::Future;

use crate::domain::board_admin::{
    copyable, in_scope, movable, notice_targets, thread_roots, BulkAction, BulkError, PostFacts,
};

/// 운영 가능한 게시판. `slug` 는 첨부 사본의 폴더 이름이다(D-065).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedBoard {
    pub id: i64,
    pub slug: String,
}

pub trait PostBulkRepository {
    fn load_posts(&self, ids: &[i64]) -> impl Future<Output = anyhow::Result<Vec<PostFacts>>> + Send;

    /// 삭제 + 첨부 파일 정리 + 조정 이벤트(D-136) 기록.
    fn delete_posts(&self, ids: &[i64], actor_id: i64) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 스레드 통째 이동, 카테고리 초기화. `sources` 밖의 게시판에 있는 글은 건드리지 않는다.
    fn move_threads(
        &self,
        roots: &[i64],
        sources: &[i64],
        target: i64,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// 글 한 건을 대상 게시판으로 복사한다(첨부는 새 이름으로 물리 복사).
    fn copy_post(&self, post_id: i64, target: &ManagedBoard) -> impl Future<Output = anyhow::Result<()>> + Send;

    fn set_notice(&self, ids: &[i64], on: bool) -> impl Future<Output = anyhow::Result<()>> + Send;
}

pub struct BulkRequest {
    pub actor_id: i64,
    pub action: BulkAction,
    pub ids: Vec<i64>,
    /// 운영 가능한 게시판 — 원본 범위이자 이동·복사 대상의 범위.
    pub boards: Vec<ManagedBoard>,
}

/// 처리 결과. `skipped` 는 권한 밖이거나 규칙상 제외된 글이다.
#[derive(Debug, PartialEq, Eq)]
pub struct BulkOutcome {
    pub done: usize,
    pub skipped: usize,
}

pub struct PostBulkService<R> {
    repo: R,
}

impl<R: PostBulkRepository> PostBulkService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    pub async fn run(&self, req: BulkRequest) -> anyhow::Result<Result<BulkOutcome, BulkError>> {
        // 대상 게시판은 글을 읽기 전에 거른다 — 권한 밖 대상이면 아무것도 시작하지 않는다.
        let target = match req.action.target() {
            Some(id) => match req.boards.iter().find(|b| b.id == id) {
                Some(board) => Some(board),
                None => return Ok(Err(BulkError::TargetDenied)),
            },
            None => None,
        };
        let mut ids = req.ids;
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(Ok(BulkOutcome { done: 0, skipped: 0 }));
        }

        let sources: Vec<i64> = req.boards.iter().map(|b| b.id).collect();
        let posts = in_scope(self.repo.load_posts(&ids).await?, &sources);

        let done = match (req.action, target) {
            (BulkAction::Delete, _) => {
                let picked: Vec<i64> = posts.iter().map(|p| p.id).collect();
                if !picked.is_empty() {
                    self.repo.delete_posts(&picked, req.actor_id).await?;
                }
                picked.len()
            }
            (BulkAction::Move { .. }, Some(board)) => {
                let picked = movable(&posts, board.id);
                if !picked.is_empty() {
                    self.repo.move_threads(&thread_roots(&picked), &sources, board.id).await?;
                }
                picked.len()
            }
            (BulkAction::Copy { .. }, Some(board)) => {
                let picked = copyable(&posts);
                for id in &picked {
                    self.repo.copy_post(*id, board).await?;
                }
                picked.len()
            }
            (BulkAction::Notice { on }, _) => {
                let picked = notice_targets(&posts, on);
                if !picked.is_empty() {
                    self.repo.set_notice(&picked, on).await?;
                }
                picked.len()
            }
            // target() 이 Some 이면 위에서 찾았거나 이미 돌아갔다.
            (BulkAction::Move { .. } | BulkAction::Copy { .. }, None) => {
                return Ok(Err(BulkError::TargetDenied));
            }
        };
        Ok(Ok(BulkOutcome { done, skipped: ids.len() - done }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Calls {
        deleted: Vec<i64>,
        moved: Option<(Vec<i64>, Vec<i64>, i64)>,
        copied: Vec<(i64, String)>,
        notice: Option<(Vec<i64>, bool)>,
        loaded: Vec<i64>,
    }
    struct FakeRepo {
        posts: Vec<PostFacts>,
        calls: Mutex<Calls>,
    }
    impl PostBulkRepository for &FakeRepo {
        async fn load_posts(&self, ids: &[i64]) -> anyhow::Result<Vec<PostFacts>> {
            self.calls.lock().unwrap().loaded = ids.to_vec();
            Ok(self.posts.iter().filter(|p| ids.contains(&p.id)).copied().collect())
        }
        async fn delete_posts(&self, ids: &[i64], _actor: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().deleted = ids.to_vec();
            Ok(())
        }
        async fn move_threads(&self, roots: &[i64], sources: &[i64], target: i64) -> anyhow::Result<()> {
            self.calls.lock().unwrap().moved = Some((roots.to_vec(), sources.to_vec(), target));
            Ok(())
        }
        async fn copy_post(&self, post_id: i64, target: &ManagedBoard) -> anyhow::Result<()> {
            self.calls.lock().unwrap().copied.push((post_id, target.slug.clone()));
            Ok(())
        }
        async fn set_notice(&self, ids: &[i64], on: bool) -> anyhow::Result<()> {
            self.calls.lock().unwrap().notice = Some((ids.to_vec(), on));
            Ok(())
        }
    }

    fn repo(posts: Vec<PostFacts>) -> FakeRepo {
        FakeRepo { posts, calls: Mutex::default() }
    }
    fn post(id: i64, board_id: i64) -> PostFacts {
        PostFacts { id, board_id, reply_root: None, is_draft: false }
    }
    fn board(id: i64) -> ManagedBoard {
        ManagedBoard { id, slug: format!("b{id}") }
    }
    fn req(action: BulkAction, ids: &[i64], boards: &[i64]) -> BulkRequest {
        BulkRequest {
            actor_id: 1,
            action,
            ids: ids.to_vec(),
            boards: boards.iter().copied().map(board).collect(),
        }
    }

    #[tokio::test]
    async fn forged_ids_of_other_boards_are_dropped_for_every_action() {
        let actions = [
            BulkAction::Delete,
            BulkAction::Move { target: 7 },
            BulkAction::Copy { target: 7 },
            BulkAction::Notice { on: true },
        ];
        for action in actions {
            let r = repo(vec![post(1, 8)]);
            let out = PostBulkService::new(&r).run(req(action, &[1], &[7])).await.unwrap().unwrap();
            assert_eq!(out, BulkOutcome { done: 0, skipped: 1 }, "{action:?}");
            let c = r.calls.lock().unwrap();
            assert!(c.deleted.is_empty() && c.copied.is_empty(), "{action:?}");
            assert!(c.moved.is_none() && c.notice.is_none(), "{action:?}");
        }
    }

    #[tokio::test]
    async fn delete_touches_only_posts_in_scope() {
        let r = repo(vec![post(1, 7), post(2, 8)]);
        let out = PostBulkService::new(&r).run(req(BulkAction::Delete, &[1, 2], &[7])).await.unwrap().unwrap();
        assert_eq!(out, BulkOutcome { done: 1, skipped: 1 });
        assert_eq!(r.calls.lock().unwrap().deleted, vec![1]);
    }

    #[tokio::test]
    async fn target_outside_manageable_boards_is_refused_before_any_write() {
        for action in [BulkAction::Move { target: 9 }, BulkAction::Copy { target: 9 }] {
            let r = repo(vec![post(1, 7)]);
            let out = PostBulkService::new(&r).run(req(action, &[1], &[7])).await.unwrap();
            assert_eq!(out, Err(BulkError::TargetDenied));
            let c = r.calls.lock().unwrap();
            assert!(c.moved.is_none() && c.copied.is_empty());
            assert!(c.loaded.is_empty(), "거부는 글을 읽기 전에 끝난다");
        }
    }

    #[tokio::test]
    async fn move_goes_by_thread_within_manageable_sources() {
        let reply = PostFacts { reply_root: Some(10), ..post(11, 7) };
        let r = repo(vec![post(10, 7), reply, post(20, 8)]);
        let out = PostBulkService::new(&r)
            .run(req(BulkAction::Move { target: 8 }, &[10, 11, 20], &[7, 8]))
            .await
            .unwrap()
            .unwrap();
        // 20 은 이미 대상 게시판에 있다.
        assert_eq!(out, BulkOutcome { done: 2, skipped: 1 });
        assert_eq!(r.calls.lock().unwrap().moved, Some((vec![10], vec![7, 8], 8)));
    }

    #[tokio::test]
    async fn move_with_nothing_to_do_writes_nothing() {
        let r = repo(vec![post(20, 8)]);
        PostBulkService::new(&r).run(req(BulkAction::Move { target: 8 }, &[20], &[8])).await.unwrap().unwrap();
        assert!(r.calls.lock().unwrap().moved.is_none());
    }

    #[tokio::test]
    async fn copy_to_the_same_board_is_allowed_and_goes_to_target_folder() {
        let r = repo(vec![post(1, 7)]);
        let out = PostBulkService::new(&r).run(req(BulkAction::Copy { target: 7 }, &[1], &[7])).await.unwrap().unwrap();
        assert_eq!(out, BulkOutcome { done: 1, skipped: 0 });
        assert_eq!(r.calls.lock().unwrap().copied, vec![(1, "b7".to_string())]);
    }

    #[tokio::test]
    async fn duplicated_ids_in_the_form_copy_once() {
        let r = repo(vec![post(1, 7)]);
        let out = PostBulkService::new(&r).run(req(BulkAction::Copy { target: 7 }, &[1, 1], &[7])).await.unwrap().unwrap();
        assert_eq!(out, BulkOutcome { done: 1, skipped: 0 });
        assert_eq!(r.calls.lock().unwrap().copied.len(), 1);
    }

    #[tokio::test]
    async fn drafts_are_counted_as_skipped_on_copy() {
        let r = repo(vec![PostFacts { is_draft: true, ..post(1, 7) }]);
        let out = PostBulkService::new(&r).run(req(BulkAction::Copy { target: 7 }, &[1], &[7])).await.unwrap().unwrap();
        assert_eq!(out, BulkOutcome { done: 0, skipped: 1 });
        assert!(r.calls.lock().unwrap().copied.is_empty());
    }

    #[tokio::test]
    async fn notice_on_skips_replies_and_clearing_covers_them() {
        let reply = PostFacts { reply_root: Some(1), ..post(2, 7) };
        let r = repo(vec![post(1, 7), reply]);
        let out = PostBulkService::new(&r).run(req(BulkAction::Notice { on: true }, &[1, 2], &[7])).await.unwrap().unwrap();
        assert_eq!(out, BulkOutcome { done: 1, skipped: 1 });
        assert_eq!(r.calls.lock().unwrap().notice, Some((vec![1], true)));

        let r = repo(vec![post(1, 7), reply]);
        PostBulkService::new(&r).run(req(BulkAction::Notice { on: false }, &[1, 2], &[7])).await.unwrap().unwrap();
        assert_eq!(r.calls.lock().unwrap().notice, Some((vec![1, 2], false)));
    }

    #[tokio::test]
    async fn empty_selection_is_a_quiet_no_op() {
        let r = repo(vec![]);
        let out = PostBulkService::new(&r).run(req(BulkAction::Delete, &[], &[7])).await.unwrap().unwrap();
        assert_eq!(out, BulkOutcome { done: 0, skipped: 0 });
        assert!(r.calls.lock().unwrap().loaded.is_empty());
    }
}
