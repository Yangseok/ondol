//! 유스케이스: 위키 문서 조회/저장 (D-038).
//! 권한·금지어·본문 정화는 컨트롤러가, 규칙(검증·위키링크 렌더·저장 시 리비전)은 도메인/유스케이스가,
//! 영속은 [`WikiRepository`] 포트가 담당한다. 이력/최근변경/목록 같은 읽기 전용은 단순 핸들러(D-036).

use std::collections::HashSet;
use std::future::Future;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::domain::wiki::{extract_links, render_links, validate, WikiError};

#[derive(Serialize, Clone)]
pub struct WikiPage {
    pub id: i64,
    pub title: String,
    pub content: String,
    pub updated_at: DateTime<Utc>,
    /// 문서별 보호 — true면 관리자만 편집 (D-047)
    pub is_locked: bool,
}

/// 조회 결과: 문서 + 위키링크가 앵커로 치환된 렌더 HTML
pub struct RenderedPage {
    pub page: WikiPage,
    pub html: String,
}

pub trait WikiRepository {
    fn get(&self, title: &str) -> impl Future<Output = anyhow::Result<Option<WikiPage>>> + Send;

    /// 주어진 제목들 중 실제 존재하는 것들의 집합 (빨간 링크 판정용)
    fn existing_titles(
        &self,
        titles: &[String],
    ) -> impl Future<Output = anyhow::Result<HashSet<String>>> + Send;

    /// 문서 upsert + 리비전 1건 기록. 페이지 id 반환.
    fn save(
        &self,
        title: &str,
        content: &str,
        editor_id: Option<i64>,
        editor_name: &str,
        comment: &str,
    ) -> impl Future<Output = anyhow::Result<i64>> + Send;
}

pub struct SaveRequest {
    pub title: String,
    pub content: String,
    pub editor_id: Option<i64>,
    pub editor_name: String,
    pub comment: String,
}

pub struct WikiService<R> {
    repo: R,
}

impl<R: WikiRepository> WikiService<R> {
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// 문서 조회 + 위키링크 렌더. 없으면 None.
    pub async fn load(&self, title: &str) -> anyhow::Result<Option<RenderedPage>> {
        let Some(page) = self.repo.get(title).await? else {
            return Ok(None);
        };
        let links = extract_links(&page.content);
        let existing = self.repo.existing_titles(&links).await?;
        let html = render_links(&page.content, &existing);
        Ok(Some(RenderedPage { page, html }))
    }

    /// 문서 저장(생성/수정) — 검증 통과 시 리비전과 함께 저장. 페이지 id 반환.
    pub async fn save(&self, req: SaveRequest) -> anyhow::Result<Result<i64, WikiError>> {
        if let Err(e) = validate(&req.title, &req.content) {
            return Ok(Err(e));
        }
        let id = self
            .repo
            .save(&req.title, &req.content, req.editor_id, &req.editor_name, &req.comment)
            .await?;
        Ok(Ok(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeRepo {
        page: Option<WikiPage>,
        existing: HashSet<String>,
        saved: Mutex<Option<(String, String, String)>>, // (title, content, comment)
    }
    impl FakeRepo {
        fn new(page: Option<WikiPage>, existing: &[&str]) -> Self {
            Self {
                page,
                existing: existing.iter().map(|s| s.to_string()).collect(),
                saved: Mutex::new(None),
            }
        }
    }
    impl WikiRepository for FakeRepo {
        async fn get(&self, _t: &str) -> anyhow::Result<Option<WikiPage>> {
            Ok(self.page.clone())
        }
        async fn existing_titles(&self, titles: &[String]) -> anyhow::Result<HashSet<String>> {
            Ok(titles.iter().filter(|t| self.existing.contains(*t)).cloned().collect())
        }
        async fn save(
            &self,
            title: &str,
            content: &str,
            _eid: Option<i64>,
            _en: &str,
            comment: &str,
        ) -> anyhow::Result<i64> {
            *self.saved.lock().unwrap() = Some((title.into(), content.into(), comment.into()));
            Ok(1)
        }
    }

    fn page(content: &str) -> WikiPage {
        WikiPage { id: 1, title: "홈".into(), content: content.into(), updated_at: Utc::now(), is_locked: false }
    }

    #[tokio::test]
    async fn load_renders_wiki_links() {
        let repo = FakeRepo::new(Some(page("[[Rust]] [[없는문서]]")), &["Rust"]);
        let svc = WikiService::new(repo);
        let rendered = svc.load("홈").await.unwrap().unwrap();
        assert!(rendered.html.contains(r#"class="wiki-link">Rust</a>"#));
        assert!(rendered.html.contains(r#"class="wiki-link new">없는문서</a>"#));
    }

    #[tokio::test]
    async fn load_missing_page_is_none() {
        let svc = WikiService::new(FakeRepo::new(None, &[]));
        assert!(svc.load("없음").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn save_persists_valid_document() {
        let svc = WikiService::new(FakeRepo::new(None, &[]));
        let id = svc
            .save(SaveRequest {
                title: "새문서".into(),
                content: "<p>내용</p>".into(),
                editor_id: Some(5),
                editor_name: "길동".into(),
                comment: "최초 작성".into(),
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(id, 1);
        assert_eq!(svc.repo.saved.lock().unwrap().as_ref().unwrap().0, "새문서");
    }

    #[tokio::test]
    async fn save_rejects_empty_content() {
        let svc = WikiService::new(FakeRepo::new(None, &[]));
        let r = svc
            .save(SaveRequest {
                title: "제목".into(),
                content: "   ".into(),
                editor_id: None,
                editor_name: "x".into(),
                comment: String::new(),
            })
            .await
            .unwrap();
        assert_eq!(r, Err(WikiError::EmptyContent));
        assert!(svc.repo.saved.lock().unwrap().is_none());
    }
}
