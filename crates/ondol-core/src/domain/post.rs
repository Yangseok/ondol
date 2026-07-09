//! 글(게시물) 도메인 모델 (D-036) — 작성 시 규칙·불변식을 한곳에 모은다.
//! 순수 코드(DB/HTTP 무의존). 권한/캡차/도배/금지어 같은 횡단 정책은 컨트롤러가 거른다.

/// 답변글 최대 깊이 (D-022)
pub const MAX_REPLY_DEPTH: i64 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostError {
    EmptyTitle,
    EmptyContent,
}

/// 제목 — 트림 후 비어있지 않음
#[derive(Debug, Clone)]
pub struct Title(String);
impl Title {
    pub fn new(raw: &str) -> Result<Self, PostError> {
        let t = raw.trim();
        if t.is_empty() {
            Err(PostError::EmptyTitle)
        } else {
            Ok(Title(t.to_string()))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 본문 — (호출자가 정화한 뒤) 비어있지 않음
#[derive(Debug, Clone)]
pub struct Content(String);
impl Content {
    pub fn new(sanitized: &str) -> Result<Self, PostError> {
        if sanitized.trim().is_empty() {
            Err(PostError::EmptyContent)
        } else {
            Ok(Content(sanitized.to_string()))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone)]
pub enum PostAuthor {
    Member { id: i64 },
    Guest { name: String, password_hash: String },
}
impl PostAuthor {
    pub fn member_id(&self) -> Option<i64> {
        match self {
            PostAuthor::Member { id } => Some(*id),
            PostAuthor::Guest { .. } => None,
        }
    }
}

/// 답변 대상(원글) — 스레드 루트/깊이/작성자/제목 계산에 필요한 최소 정보
#[derive(Debug, Clone)]
pub struct ReplyTarget {
    pub parent_id: i64,
    pub parent_root: Option<i64>,
    pub parent_depth: i64,
    pub parent_author: Option<i64>,
    pub parent_title: String,
}

/// 답변글 알림 의도
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyNotify {
    pub recipient: i64,
    pub message: String,
    pub post_id: i64,
}

/// 새 글(작성 의도) — 불변식을 생성 시점에 강제
#[derive(Debug)]
pub struct NewPost {
    pub board_id: i64,
    pub author: PostAuthor,
    pub title: Title,
    pub content: Content,
    pub category: String,
    pub is_secret: bool,
    pub is_notice: bool,
    pub reply_root: Option<i64>,
    pub reply_depth: i64,
    pub is_draft: bool,
    // 블로그 스킨 (D-037) — compose는 기본값으로 두고, 응용 층이 본문에서 파생해 채운다
    pub summary: String,
    pub cover_image: String,
    pub tags: Vec<String>,
}

impl NewPost {
    /// 원시 입력 + 게시판/권한/부모 정보로부터 검증된 새 글을 만든다.
    /// 규칙: 카테고리는 게시판 허용목록에 있을 때만 유지, 공지는 권한자+원글만,
    /// 임시저장은 회원만, 답변 깊이는 부모+1(상한 MAX_REPLY_DEPTH).
    #[allow(clippy::too_many_arguments)]
    pub fn compose(
        board_id: i64,
        author: PostAuthor,
        title_raw: &str,
        sanitized_content: &str,
        requested_category: &str,
        allowed_categories: &[String],
        is_secret: bool,
        requested_notice: bool,
        can_notice: bool,
        parent: Option<&ReplyTarget>,
        requested_draft: bool,
    ) -> Result<NewPost, PostError> {
        let title = Title::new(title_raw)?;
        let content = Content::new(sanitized_content)?;
        let category = if allowed_categories.iter().any(|c| c == requested_category) {
            requested_category.to_string()
        } else {
            String::new()
        };
        let (reply_root, reply_depth) = match parent {
            Some(p) => (
                Some(p.parent_root.unwrap_or(p.parent_id)),
                (p.parent_depth + 1).min(MAX_REPLY_DEPTH),
            ),
            None => (None, 0),
        };
        let is_member = author.member_id().is_some();
        Ok(NewPost {
            board_id,
            author,
            title,
            content,
            category,
            is_secret,
            // 공지는 게시판 관리 권한자가 지정한 원글만 (답변글 불가)
            is_notice: requested_notice && can_notice && parent.is_none(),
            reply_root,
            reply_depth,
            // 임시저장은 회원만
            is_draft: requested_draft && is_member,
            summary: String::new(),
            cover_image: String::new(),
            tags: Vec::new(),
        })
    }

    /// 포인트 적립 대상인가 (임시저장이 아닌 회원 글)
    pub fn awards_points(&self) -> bool {
        !self.is_draft && self.author.member_id().is_some()
    }
}

/// 답변글 알림 대상/문구 (D-022): 원글 작성자(회원)에게, 단 작성자 본인 제외.
/// 임시저장 글은 알림하지 않으므로 호출 측에서 `!is_draft`일 때만 부른다.
pub fn reply_notification(
    parent: &ReplyTarget,
    writer: &PostAuthor,
    writer_display: &str,
    new_post_id: i64,
) -> Option<ReplyNotify> {
    let recipient = parent.parent_author?;
    if writer.member_id() == Some(recipient) {
        return None;
    }
    let short: String = parent.parent_title.chars().take(30).collect();
    Some(ReplyNotify {
        recipient,
        message: format!("nt.post_reply\u{1f}{}\u{1f}{}", writer_display, short),
        post_id: new_post_id,
    })
}

// ───────────────────────── 글 수정 (D-036) ─────────────────────────

/// 수정된 글 — 임시저장 유지/발행 판정을 포함한 불변식
#[derive(Debug)]
pub struct EditedPost {
    pub title: Title,
    pub content: Content,
    pub category: String,
    pub is_secret: bool,
    pub is_notice: bool,
    /// 수정 후에도 초안으로 둘지 (초안이었고 계속 임시저장 요청)
    pub keep_draft: bool,
    /// 초안을 이번에 발행하는지 (작성시각 갱신 + 포인트 적립 대상)
    pub publishing: bool,
    // 블로그 스킨 (D-037)
    pub summary: String,
    pub cover_image: String,
    pub tags: Vec<String>,
}

impl EditedPost {
    #[allow(clippy::too_many_arguments)]
    pub fn compose(
        title_raw: &str,
        sanitized_content: &str,
        requested_category: &str,
        allowed_categories: &[String],
        is_secret: bool,
        requested_notice: bool,
        can_notice: bool,
        was_notice: bool,
        was_draft: bool,
        requested_save_draft: bool,
    ) -> Result<EditedPost, PostError> {
        let title = Title::new(title_raw)?;
        let content = Content::new(sanitized_content)?;
        let category = if allowed_categories.iter().any(|c| c == requested_category) {
            requested_category.to_string()
        } else {
            String::new()
        };
        Ok(EditedPost {
            title,
            content,
            category,
            is_secret,
            // 공지 토글은 게시판 관리 권한자만, 아니면 기존값 유지
            is_notice: if can_notice { requested_notice } else { was_notice },
            keep_draft: was_draft && requested_save_draft,
            publishing: was_draft && !requested_save_draft,
            summary: String::new(),
            cover_image: String::new(),
            tags: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member() -> PostAuthor {
        PostAuthor::Member { id: 5 }
    }
    fn guest() -> PostAuthor {
        PostAuthor::Guest { name: "손님".into(), password_hash: "h".into() }
    }

    #[test]
    fn title_and_content_must_not_be_blank() {
        assert_eq!(Title::new("  ").unwrap_err(), PostError::EmptyTitle);
        assert_eq!(Content::new("   ").unwrap_err(), PostError::EmptyContent);
    }

    #[test]
    fn category_kept_only_if_allowed() {
        let allowed = vec!["잡담".to_string(), "정보".to_string()];
        let p = NewPost::compose(1, member(), "제목", "본문", "정보", &allowed, false, false, false, None, false).unwrap();
        assert_eq!(p.category, "정보");
        let p2 = NewPost::compose(1, member(), "제목", "본문", "없는카테고리", &allowed, false, false, false, None, false).unwrap();
        assert_eq!(p2.category, "", "허용목록에 없으면 비움");
    }

    #[test]
    fn notice_requires_permission_and_not_reply() {
        // 권한 없으면 공지 안 됨
        let p = NewPost::compose(1, member(), "t", "c", "", &[], false, true, false, None, false).unwrap();
        assert!(!p.is_notice);
        // 권한 있고 원글이면 공지
        let p2 = NewPost::compose(1, member(), "t", "c", "", &[], false, true, true, None, false).unwrap();
        assert!(p2.is_notice);
        // 권한 있어도 답변글이면 공지 불가
        let parent = ReplyTarget { parent_id: 9, parent_root: None, parent_depth: 0, parent_author: Some(2), parent_title: "원글".into() };
        let p3 = NewPost::compose(1, member(), "t", "c", "", &[], false, true, true, Some(&parent), false).unwrap();
        assert!(!p3.is_notice);
    }

    #[test]
    fn draft_only_for_members() {
        let m = NewPost::compose(1, member(), "t", "c", "", &[], false, false, false, None, true).unwrap();
        assert!(m.is_draft);
        assert!(!m.awards_points(), "임시저장은 포인트 없음");
        let g = NewPost::compose(1, guest(), "t", "c", "", &[], false, false, false, None, true).unwrap();
        assert!(!g.is_draft, "비회원은 임시저장 불가");
    }

    #[test]
    fn reply_threading_computes_root_and_capped_depth() {
        let parent = ReplyTarget { parent_id: 10, parent_root: Some(3), parent_depth: 2, parent_author: Some(2), parent_title: "원글".into() };
        let p = NewPost::compose(1, member(), "t", "c", "", &[], false, false, false, Some(&parent), false).unwrap();
        assert_eq!(p.reply_root, Some(3), "루트는 부모의 루트를 따른다");
        assert_eq!(p.reply_depth, 3);

        let deep = ReplyTarget { parent_id: 10, parent_root: Some(3), parent_depth: MAX_REPLY_DEPTH, parent_author: None, parent_title: "x".into() };
        let p2 = NewPost::compose(1, member(), "t", "c", "", &[], false, false, false, Some(&deep), false).unwrap();
        assert_eq!(p2.reply_depth, MAX_REPLY_DEPTH);
        assert_eq!(p2.reply_root, Some(3), "부모 루트가 없으면 부모 id가 루트");
    }

    #[test]
    fn member_post_awards_points() {
        let p = NewPost::compose(1, member(), "t", "c", "", &[], false, false, false, None, false).unwrap();
        assert!(p.awards_points());
        let g = NewPost::compose(1, guest(), "t", "c", "", &[], false, false, false, None, false).unwrap();
        assert!(!g.awards_points(), "비회원 글은 포인트 없음");
    }

    #[test]
    fn edit_publishes_draft_when_save_draft_off() {
        let e = EditedPost::compose("t", "c", "", &[], false, false, false, false, true, false).unwrap();
        assert!(e.publishing, "초안 + 임시저장 해제 = 발행");
        assert!(!e.keep_draft);
    }

    #[test]
    fn edit_keeps_draft_when_requested() {
        let e = EditedPost::compose("t", "c", "", &[], false, false, false, false, true, true).unwrap();
        assert!(e.keep_draft);
        assert!(!e.publishing);
    }

    #[test]
    fn edit_of_published_post_never_publishes_or_drafts() {
        let e = EditedPost::compose("t", "c", "", &[], false, false, false, false, false, true).unwrap();
        assert!(!e.publishing);
        assert!(!e.keep_draft, "이미 발행된 글은 임시저장 요청을 무시");
    }

    #[test]
    fn edit_notice_toggle_requires_permission() {
        // 권한 없으면 기존 공지값 유지
        let e = EditedPost::compose("t", "c", "", &[], false, true, false, false, false, false).unwrap();
        assert!(!e.is_notice);
        let e2 = EditedPost::compose("t", "c", "", &[], false, false, false, true, false, false).unwrap();
        assert!(e2.is_notice, "권한 없으면 기존 공지 유지");
        // 권한 있으면 요청대로
        let e3 = EditedPost::compose("t", "c", "", &[], false, true, true, false, false, false).unwrap();
        assert!(e3.is_notice);
    }

    #[test]
    fn edit_rejects_empty_title() {
        assert_eq!(
            EditedPost::compose("  ", "c", "", &[], false, false, false, false, false, false).unwrap_err(),
            PostError::EmptyTitle
        );
    }

    #[test]
    fn reply_notification_targets_original_author_excluding_self() {
        let parent = ReplyTarget { parent_id: 10, parent_root: None, parent_depth: 0, parent_author: Some(2), parent_title: "원글제목".into() };
        // 다른 사람이 답변 → 알림
        let n = reply_notification(&parent, &member(), "길동", 50).unwrap();
        assert_eq!(n.recipient, 2);
        assert_eq!(n.post_id, 50);
        assert!(n.message.starts_with("nt.post_reply\u{1f}"));
        // 원글 작성자 본인이 답변 → 알림 없음
        let self_reply = PostAuthor::Member { id: 2 };
        assert!(reply_notification(&parent, &self_reply, "본인", 50).is_none());
        // 원글 작성자가 비회원(None) → 알림 없음
        let no_author = ReplyTarget { parent_author: None, ..parent.clone() };
        assert!(reply_notification(&no_author, &member(), "길동", 50).is_none());
    }
}
