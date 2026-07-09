//! 댓글 도메인 모델 (D-036) — 내용 검증·대댓글 깊이·알림 수신자 계산 등 순수 규칙.
//! DB/HTTP 무의존. 알림 수신자 집합 같은 까다로운 로직을 단위 테스트로 못박는다.

use std::collections::BTreeSet;

/// 대댓글 최대 깊이 (그누보드 호환, D-010)
pub const MAX_DEPTH: i64 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommentError {
    EmptyContent,
}

/// 댓글 본문 — 트림 후 비어있지 않음
#[derive(Debug, Clone)]
pub struct Content(String);

impl Content {
    pub fn new(raw: &str) -> Result<Self, CommentError> {
        let t = raw.trim();
        if t.is_empty() {
            Err(CommentError::EmptyContent)
        } else {
            Ok(Content(t.to_string()))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 작성자 — 회원 또는 비회원(이름+해시된 비밀번호)
#[derive(Debug, Clone)]
pub enum CommentAuthor {
    Member { id: i64 },
    Guest { name: String, password_hash: String },
}

impl CommentAuthor {
    pub fn member_id(&self) -> Option<i64> {
        match self {
            CommentAuthor::Member { id } => Some(*id),
            CommentAuthor::Guest { .. } => None,
        }
    }
}

/// 부모 댓글(대댓글 작성 시) — 깊이/작성자 계산에 필요한 최소 정보
#[derive(Debug, Clone)]
pub struct ParentComment {
    pub id: i64,
    pub depth: i64,
    pub author: Option<i64>,
}

/// 새 댓글(생성 의도) — 불변식을 생성 시점에 강제
#[derive(Debug, Clone)]
pub struct NewComment {
    pub post_id: i64,
    pub author: CommentAuthor,
    pub content: Content,
    pub parent_id: Option<i64>,
    pub depth: i64,
    pub is_secret: bool,
}

impl NewComment {
    /// 본문 검증 + 부모로부터 깊이/부모id 계산(상한 MAX_DEPTH).
    pub fn compose(
        post_id: i64,
        author: CommentAuthor,
        content: &str,
        parent: Option<&ParentComment>,
        is_secret: bool,
    ) -> Result<NewComment, CommentError> {
        let content = Content::new(content)?;
        let (parent_id, depth) = match parent {
            Some(p) => (Some(p.id), (p.depth + 1).min(MAX_DEPTH)),
            None => (None, 0),
        };
        Ok(NewComment { post_id, author, content, parent_id, depth, is_secret })
    }
}

/// 알림 수신자 (D-011): 글 작성자 ∪ 부모 댓글 작성자 ∪ 관리자, **작성자 본인 제외, 중복 제거**.
/// 결정성을 위해 오름차순 정렬해 돌려준다.
pub fn notification_recipients(
    post_author: Option<i64>,
    parent_author: Option<i64>,
    admins: &[i64],
    writer: Option<i64>,
) -> Vec<i64> {
    let mut set: BTreeSet<i64> = BTreeSet::new();
    if let Some(a) = post_author {
        set.insert(a);
    }
    if let Some(p) = parent_author {
        set.insert(p);
    }
    for &a in admins {
        set.insert(a);
    }
    if let Some(w) = writer {
        set.remove(&w);
    }
    set.into_iter().collect()
}

/// 알림 메시지 (대댓글이면 "회원님 댓글에 답글", 아니면 "글에 댓글")
pub fn notification_message(writer_display: &str, post_title: &str, is_reply: bool) -> String {
    let short: String = post_title.chars().take(30).collect();
    if is_reply {
        format!("nt.comment_reply\u{1f}{}\u{1f}{}", writer_display, short)
    } else {
        format!("nt.comment_new\u{1f}{}\u{1f}{}", writer_display, short)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_must_not_be_blank() {
        assert_eq!(Content::new("   ").unwrap_err(), CommentError::EmptyContent);
        assert_eq!(Content::new("  안녕  ").unwrap().as_str(), "안녕");
    }

    #[test]
    fn top_level_comment_has_depth_zero() {
        let c = NewComment::compose(1, CommentAuthor::Member { id: 5 }, "내용", None, false).unwrap();
        assert_eq!(c.depth, 0);
        assert_eq!(c.parent_id, None);
    }

    #[test]
    fn reply_depth_is_parent_plus_one_capped() {
        let parent = ParentComment { id: 7, depth: 2, author: Some(9) };
        let c = NewComment::compose(1, CommentAuthor::Member { id: 5 }, "답", Some(&parent), false).unwrap();
        assert_eq!(c.parent_id, Some(7));
        assert_eq!(c.depth, 3);

        let deep = ParentComment { id: 7, depth: MAX_DEPTH, author: None };
        let c2 = NewComment::compose(1, CommentAuthor::Member { id: 5 }, "답", Some(&deep), false).unwrap();
        assert_eq!(c2.depth, MAX_DEPTH, "깊이는 상한을 넘지 않음");
    }

    #[test]
    fn recipients_union_dedup_and_exclude_writer() {
        // 글작성자 10, 부모댓글작성자 9, 관리자 1·2, 작성자 9 → {1,2,10}
        let r = notification_recipients(Some(10), Some(9), &[1, 2], Some(9));
        assert_eq!(r, vec![1, 2, 10]);
    }

    #[test]
    fn recipients_exclude_self_when_writer_is_post_author() {
        let r = notification_recipients(Some(10), None, &[10], Some(10));
        assert!(r.is_empty(), "본인 글에 본인이 단 댓글은 알림 없음(관리자도 본인)");
    }

    #[test]
    fn guest_writer_keeps_all_recipients() {
        // 비회원(writer None)이면 아무도 제외되지 않음
        let r = notification_recipients(Some(10), Some(9), &[1], None);
        assert_eq!(r, vec![1, 9, 10]);
    }

    #[test]
    fn message_distinguishes_reply() {
        // 메시지는 표시 시점 번역 인코딩(key\u{1f}params) — 키로 구분되는지 확인 (D-093 후속).
        assert!(notification_message("길동", "제목", false).starts_with("nt.comment_new\u{1f}"));
        assert!(notification_message("길동", "제목", true).starts_with("nt.comment_reply\u{1f}"));
    }
}
