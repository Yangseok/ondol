//! 업로드 파일 저장소 — 이식 가능한 서비스 추상화(PSA, D-082 / 기존 D-009 추후안).
//!
//! 핸들러는 디스크 경로가 아니라 [`FileStore`] 트레이트에만 의존한다. 실제 저장 수단은
//! 기동 시 `AppState.files`로 주입된다 — 현재는 로컬 디스크([`LocalFileStore`],
//! `UPLOAD_DIR` 루트). 추후 S3 같은 오브젝트 스토리지를 붙일 때 호출부
//! (post/user/shop/upload/admin/maintenance/file_jobs)는 바뀌지 않는다.
//!
//! 경로는 항상 **업로드 루트 기준 상대 경로**(예: `free/attach/uuid.png`)다 —
//! DB의 `stored_name`과 동일한 형태라 저장소를 바꿔도 데이터 마이그레이션이 없다.
//! 공개 서빙(`/uploads` ServeDir)은 로컬 전용이므로, 원격 저장소 구현 시
//! 서빙(리다이렉트/프리사인 URL)도 함께 교체해야 한다(그때의 과제).

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;

/// 저장소 작업의 박싱된 future — 트레이트 객체(`Arc<dyn FileStore>`)로 쓰기 위해
/// (async-trait 의존성을 추가하지 않고 dyn 호환성을 확보한다 — mail.rs와 동일 패턴, D-026)
pub type FileFuture<'a, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'a>>;

/// 업로드 파일 저장소 추상화 (PSA). 구현체는 기동 시 주입된다.
///
/// `rel`은 업로드 루트 기준 상대 경로. 필요한 중간 디렉터리는 `save`/`copy`가 만든다.
pub trait FileStore: Send + Sync {
    /// 파일 저장(덮어쓰기). 부모 디렉터리는 자동 생성.
    fn save<'a>(&'a self, rel: &'a str, bytes: &'a [u8]) -> FileFuture<'a, ()>;
    /// 파일 전체 읽기 (첨부 다운로드용).
    fn read<'a>(&'a self, rel: &'a str) -> FileFuture<'a, Vec<u8>>;
    /// 파일 삭제 — **멱등**: 이미 없으면 Ok (삭제 경로는 전부 best-effort).
    fn delete<'a>(&'a self, rel: &'a str) -> FileFuture<'a, ()>;
    /// 파일 복사 (글 복사 시 첨부 복제). 대상의 부모 디렉터리는 자동 생성.
    fn copy<'a>(&'a self, from: &'a str, to: &'a str) -> FileFuture<'a, ()>;
}

/// 로컬 디스크 구현 — `root`(UPLOAD_DIR) 아래에 저장한다.
pub struct LocalFileStore {
    root: PathBuf,
}

impl LocalFileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 상대 경로를 루트 아래 절대 경로로 해석. 저장 이름은 서버가 생성(uuid)하지만,
    /// 방어적으로 `..`/절대 경로 세그먼트를 거부해 루트 탈출을 원천 차단한다.
    fn resolve(&self, rel: &str) -> anyhow::Result<PathBuf> {
        let p = Path::new(rel);
        if p.components().any(|c| !matches!(c, Component::Normal(_))) {
            anyhow::bail!("잘못된 저장 경로: {rel}");
        }
        Ok(self.root.join(p))
    }
}

impl FileStore for LocalFileStore {
    fn save<'a>(&'a self, rel: &'a str, bytes: &'a [u8]) -> FileFuture<'a, ()> {
        Box::pin(async move {
            let path = self.resolve(rel)?;
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(path, bytes).await?;
            Ok(())
        })
    }

    fn read<'a>(&'a self, rel: &'a str) -> FileFuture<'a, Vec<u8>> {
        Box::pin(async move { Ok(tokio::fs::read(self.resolve(rel)?).await?) })
    }

    fn delete<'a>(&'a self, rel: &'a str) -> FileFuture<'a, ()> {
        Box::pin(async move {
            match tokio::fs::remove_file(self.resolve(rel)?).await {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.into()),
            }
        })
    }

    fn copy<'a>(&'a self, from: &'a str, to: &'a str) -> FileFuture<'a, ()> {
        Box::pin(async move {
            let (src, dst) = (self.resolve(from)?, self.resolve(to)?);
            if let Some(parent) = dst.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::copy(src, dst).await?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (LocalFileStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ondol-store-test-{}", uuid::Uuid::new_v4()));
        (LocalFileStore::new(&dir), dir)
    }

    #[tokio::test]
    async fn save_creates_parents_and_read_roundtrips() {
        let (s, dir) = store();
        s.save("free/attach/a.txt", b"hello").await.expect("save");
        assert_eq!(s.read("free/attach/a.txt").await.expect("read"), b"hello");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn delete_is_idempotent() {
        let (s, dir) = store();
        s.save("avatar/x.png", b"img").await.expect("save");
        s.delete("avatar/x.png").await.expect("delete existing");
        s.delete("avatar/x.png").await.expect("delete missing is ok");
        assert!(s.read("avatar/x.png").await.is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn copy_duplicates_into_new_dir() {
        let (s, dir) = store();
        s.save("a/attach/src.bin", b"data").await.expect("save");
        s.copy("a/attach/src.bin", "b/attach/dst.bin").await.expect("copy");
        assert_eq!(s.read("b/attach/dst.bin").await.expect("read copy"), b"data");
        assert_eq!(s.read("a/attach/src.bin").await.expect("src intact"), b"data");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn rejects_path_traversal() {
        let (s, dir) = store();
        assert!(s.save("../escape.txt", b"x").await.is_err());
        assert!(s.read("/etc/passwd").await.is_err());
        assert!(s.delete("a/../../b").await.is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
