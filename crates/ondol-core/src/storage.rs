//! 업로드 파일 저장소 — 이식 가능한 서비스 추상화(PSA, D-082 / 기존 D-009 추후안).
//!
//! 핸들러는 디스크 경로가 아니라 [`FileStore`] 트레이트에만 의존한다. 실제 저장 수단은
//! 기동 시 `AppState.files`로 주입된다 — 현재는 로컬 디스크([`LocalFileStore`],
//! `UPLOAD_DIR` 루트). 추후 S3 같은 오브젝트 스토리지를 붙일 때 호출부
//! (post/user/shop/upload/admin/maintenance/file_jobs)는 바뀌지 않는다.
//!
//! 경로는 항상 **업로드 루트 기준 상대 경로**(예: `free/attach/uuid.png`)다 —
//! DB의 `stored_name`과 동일한 형태라 저장소를 바꿔도 데이터 마이그레이션이 없다.
//!
//! 원격 저장소(D-173, feature `objectstore`)를 쓰면 **저장과 서빙이 함께 옮겨간다**:
//! `/uploads`의 ServeDir는 로컬 디스크 전용이므로, 원격일 때는 [`FileStore::public_url`]이
//! 돌려주는 주소로 리다이렉트하거나(공개 base URL 설정 시) 앱이 읽어 스트리밍한다.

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

    /// 브라우저가 직접 받아갈 수 있는 공개 주소 (D-173).
    ///
    /// `None`이면 **앱이 서빙한다** — 로컬 디스크(ServeDir)이거나, 원격이지만 공개 base URL이
    /// 설정되지 않아 앱이 읽어 스트리밍하는 경우다. `Some(url)`이면 `/uploads` 핸들러가
    /// 그 주소로 리다이렉트한다(CDN·공개 버킷).
    ///
    /// 기본 구현이 `None`인 이유: 서빙 방식을 모르는 구현체가 잘못된 주소를 지어내는 것보다
    /// 앱이 읽어 내보내는 쪽이 항상 옳기 때문이다(느릴 뿐 틀리지 않는다).
    fn public_url(&self, _rel: &str) -> Option<String> {
        None
    }
}

/// 상대 경로 검증 — `..`/절대 경로 세그먼트를 거부해 루트(버킷 접두사) 탈출을 원천 차단한다.
///
/// 저장 이름은 서버가 생성(uuid)하지만 방어적으로 검사한다. 로컬·원격 구현이 **같은 규칙**을
/// 쓰도록 여기 한 곳에 둔다 — 저장소를 바꿨더니 경로 규칙이 달라지는 일이 없어야 한다.
fn checked_rel(rel: &str) -> anyhow::Result<&Path> {
    let p = Path::new(rel);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        anyhow::bail!("잘못된 저장 경로: {rel}");
    }
    Ok(p)
}

/// 로컬 디스크 구현 — `root`(UPLOAD_DIR) 아래에 저장한다.
pub struct LocalFileStore {
    root: PathBuf,
}

impl LocalFileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 상대 경로를 루트 아래 절대 경로로 해석 (검증은 [`checked_rel`]).
    fn resolve(&self, rel: &str) -> anyhow::Result<PathBuf> {
        Ok(self.root.join(checked_rel(rel)?))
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

/// 오브젝트 스토리지 구현 (D-173) — S3 및 S3 호환(R2·MinIO·Wasabi·Ceph·GCS interop).
///
/// `object_store` 크레이트의 트레이트에만 의존하므로 **백엔드를 바꿔도 이 코드는 그대로다** —
/// 네이티브 GCS/Azure 가 필요해지면 크레이트 feature 를 더해 [`Self::new`]에 넘기면 된다.
/// 테스트가 `InMemory` 백엔드로 도는 것도 같은 이유다(네트워크 없이 전 경로 검증).
#[cfg(feature = "objectstore")]
pub struct ObjectFileStore {
    inner: std::sync::Arc<dyn object_store::ObjectStore>,
    /// 버킷 안의 접두사 — 로컬 구현의 `root`(UPLOAD_DIR)에 대응한다. 비어 있어도 된다.
    prefix: String,
    /// CDN·공개 버킷 주소. 있으면 `/uploads`가 여기로 리다이렉트한다(앱 대역폭 절약).
    /// 없으면 앱이 읽어 스트리밍한다 — 비공개 버킷의 기본 동작.
    public_base: Option<String>,
}

#[cfg(feature = "objectstore")]
impl ObjectFileStore {
    pub fn new(
        inner: std::sync::Arc<dyn object_store::ObjectStore>,
        prefix: impl Into<String>,
        public_base: Option<String>,
    ) -> Self {
        Self {
            inner,
            prefix: prefix.into().trim_matches('/').to_string(),
            public_base: public_base.map(|b| b.trim_end_matches('/').to_string()),
        }
    }

    /// 상대 경로 → 버킷 내 오브젝트 경로. 검증은 로컬과 **같은 규칙**([`checked_rel`])이다.
    fn path(&self, rel: &str) -> anyhow::Result<object_store::path::Path> {
        checked_rel(rel)?;
        let full =
            if self.prefix.is_empty() { rel.to_string() } else { format!("{}/{rel}", self.prefix) };
        Ok(object_store::path::Path::from(full))
    }
}

#[cfg(feature = "objectstore")]
impl FileStore for ObjectFileStore {
    fn save<'a>(&'a self, rel: &'a str, bytes: &'a [u8]) -> FileFuture<'a, ()> {
        Box::pin(async move {
            // 오브젝트 스토리지에는 디렉터리가 없다 — 부모 생성이 필요 없는 것이 로컬과의 유일한 차이다.
            self.inner.put(&self.path(rel)?, bytes.to_vec().into()).await?;
            Ok(())
        })
    }

    fn read<'a>(&'a self, rel: &'a str) -> FileFuture<'a, Vec<u8>> {
        Box::pin(async move {
            let got = self.inner.get(&self.path(rel)?).await?;
            Ok(got.bytes().await?.to_vec())
        })
    }

    fn delete<'a>(&'a self, rel: &'a str) -> FileFuture<'a, ()> {
        Box::pin(async move {
            // 로컬 구현과 같은 **멱등** 계약 — 이미 없으면 성공이다(삭제 경로는 전부 best-effort).
            match self.inner.delete(&self.path(rel)?).await {
                Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
                Err(e) => Err(e.into()),
            }
        })
    }

    fn copy<'a>(&'a self, from: &'a str, to: &'a str) -> FileFuture<'a, ()> {
        Box::pin(async move {
            self.inner.copy(&self.path(from)?, &self.path(to)?).await?;
            Ok(())
        })
    }

    fn public_url(&self, rel: &str) -> Option<String> {
        // 경로가 부적합하면 주소를 지어내지 않는다 — 호출부는 None 을 받아 앱 서빙으로 간다.
        checked_rel(rel).ok()?;
        let base = self.public_base.as_ref()?;
        Some(if self.prefix.is_empty() {
            format!("{base}/{rel}")
        } else {
            format!("{base}/{}/{rel}", self.prefix)
        })
    }
}

/// 설정에 맞는 저장소를 고른다 (D-173) — `realtime::from_config`/`reserve::from_config`와 같은 정책.
///
/// `STORAGE_BACKEND=local`(기본)이면 로컬 디스크, `s3`면 오브젝트 스토리지다.
/// **`s3`인데 feature `objectstore` 없이 빌드됐으면 기동을 실패시킨다** — 조용히 로컬로 강등하면
/// 운영자는 S3에 저장되는 줄 알지만 실제로는 인스턴스 로컬 디스크에 쌓이고, 다중 인스턴스에서는
/// 방금 올린 파일이 다음 요청에서 사라진다. 그 발견이 늦을수록 잃는 파일이 많다.
pub fn from_config(config: &crate::config::Config) -> anyhow::Result<std::sync::Arc<dyn FileStore>> {
    match config.storage_backend.as_str() {
        "local" | "" => Ok(std::sync::Arc::new(LocalFileStore::new(&config.upload_dir))),
        "s3" => {
            #[cfg(feature = "objectstore")]
            {
                if config.s3_bucket.is_empty() {
                    anyhow::bail!("STORAGE_BACKEND=s3 인데 S3_BUCKET 이 비어 있습니다");
                }
                let mut builder = object_store::aws::AmazonS3Builder::from_env()
                    .with_bucket_name(&config.s3_bucket)
                    .with_region(&config.s3_region);
                if !config.s3_access_key_id.is_empty() {
                    builder = builder
                        .with_access_key_id(&config.s3_access_key_id)
                        .with_secret_access_key(&config.s3_secret_access_key);
                }
                if !config.s3_endpoint.is_empty() {
                    // MinIO·Ceph 등 자체 호스팅은 http 인 경우가 많아 함께 허용한다.
                    // (AWS·R2·Wasabi 는 https 라 이 설정이 보안을 낮추지 않는다.)
                    let allow_http = config.s3_endpoint.starts_with("http://");
                    builder = builder
                        .with_endpoint(&config.s3_endpoint)
                        .with_allow_http(allow_http)
                        // 호환 스토리지는 대개 virtual-host 스타일을 지원하지 않는다.
                        .with_virtual_hosted_style_request(false);
                }
                let public_base = (!config.upload_public_base_url.is_empty())
                    .then(|| config.upload_public_base_url.clone());
                tracing::info!(
                    bucket = %config.s3_bucket,
                    prefix = %config.s3_prefix,
                    public_base = public_base.is_some(),
                    "[storage] 오브젝트 스토리지 사용"
                );
                Ok(std::sync::Arc::new(ObjectFileStore::new(
                    std::sync::Arc::new(builder.build()?),
                    &config.s3_prefix,
                    public_base,
                )))
            }
            #[cfg(not(feature = "objectstore"))]
            {
                anyhow::bail!(
                    "STORAGE_BACKEND=s3 인데 objectstore feature 없이 빌드됐습니다 — \
                     `--features ondol-core/objectstore`로 빌드하거나 STORAGE_BACKEND를 제거하세요"
                )
            }
        }
        other => anyhow::bail!("알 수 없는 STORAGE_BACKEND: {other} (local|s3)"),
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

    #[test]
    fn local_store_has_no_public_url() {
        // 로컬은 ServeDir 가 서빙한다 — 주소를 지어내면 안 된다.
        assert_eq!(LocalFileStore::new("uploads").public_url("a/b.png"), None);
    }

    // ── 오브젝트 스토리지 (D-173) ──
    // InMemory 백엔드로 돌리므로 네트워크·자격증명 없이 전 경로를 검증한다. 실제 S3 와의
    // 차이는 `object_store` 크레이트가 흡수하므로, 여기서 볼 것은 **우리 계약**이다:
    // 경로 규칙·멱등 삭제·공개 URL 조립.
    #[cfg(feature = "objectstore")]
    mod object {
        use super::*;
        use std::sync::Arc;

        fn s3(prefix: &str, public_base: Option<&str>) -> ObjectFileStore {
            ObjectFileStore::new(
                Arc::new(object_store::memory::InMemory::new()),
                prefix,
                public_base.map(str::to_string),
            )
        }

        #[tokio::test]
        async fn save_read_roundtrips_under_prefix() {
            let s = s3("uploads", None);
            s.save("free/attach/a.txt", b"hello").await.expect("save");
            assert_eq!(s.read("free/attach/a.txt").await.expect("read"), b"hello");
        }

        #[tokio::test]
        async fn delete_is_idempotent_like_local() {
            let s = s3("uploads", None);
            s.save("avatar/x.png", b"img").await.expect("save");
            s.delete("avatar/x.png").await.expect("delete existing");
            s.delete("avatar/x.png").await.expect("delete missing is ok");
            assert!(s.read("avatar/x.png").await.is_err());
        }

        #[tokio::test]
        async fn copy_leaves_source_intact() {
            let s = s3("", None);
            s.save("a/src.bin", b"data").await.expect("save");
            s.copy("a/src.bin", "b/dst.bin").await.expect("copy");
            assert_eq!(s.read("b/dst.bin").await.expect("copy"), b"data");
            assert_eq!(s.read("a/src.bin").await.expect("src"), b"data");
        }

        #[tokio::test]
        async fn rejects_path_traversal_same_as_local() {
            let s = s3("uploads", None);
            assert!(s.save("../escape.txt", b"x").await.is_err());
            assert!(s.read("/etc/passwd").await.is_err());
            assert!(s.delete("a/../../b").await.is_err());
        }

        #[test]
        fn public_url_only_when_base_configured() {
            // 비공개 버킷: 주소가 없으므로 앱이 읽어 스트리밍한다.
            assert_eq!(s3("uploads", None).public_url("a/b.png"), None);
            // 공개 base + 접두사 → 접두사를 포함한 주소. 끝의 / 는 정규화된다.
            assert_eq!(
                s3("uploads", Some("https://cdn.example.com/")).public_url("a/b.png").as_deref(),
                Some("https://cdn.example.com/uploads/a/b.png")
            );
            // 접두사가 없으면 중간에 빈 세그먼트가 생기지 않아야 한다.
            assert_eq!(
                s3("", Some("https://cdn.example.com")).public_url("a/b.png").as_deref(),
                Some("https://cdn.example.com/a/b.png")
            );
        }

        #[test]
        fn public_url_never_invents_address_for_bad_path() {
            // 경로가 부적합하면 주소를 만들지 않는다 — 만들면 버킷 밖을 가리키는 링크가 나간다.
            assert_eq!(s3("uploads", Some("https://cdn.example.com")).public_url("../secret"), None);
        }
    }
}
