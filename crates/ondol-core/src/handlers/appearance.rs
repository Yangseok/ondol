//! 테마/스킨 패키지 관리 (D-066 P2) — 워드프레스식 설치/활성/내보내기/삭제.
//!
//! - 설치: zip 업로드 → 매니페스트(`theme.toml`/`skin.toml`) 검증 → `themes|skins/<id>/`에 풀기
//!   → [`crate::reload_tera`]로 무중단 적용(재시작 불요).
//! - 활성: 테마는 `site_settings.theme` 설정 + reload. 스킨 활성은 게시판별(게시판 수정 화면).
//! - 내보내기: 설치된 패키지 디렉터리를 zip으로 다운로드(공유용).
//! - 삭제: 디렉터리 제거 + reload.
//!
//! 보안: 테마는 Tera 템플릿(코드 실행 불가)이라 PHP 테마와 달리 RCE가 구조적으로 불가능.
//! 압축 해제 시 경로 탈출(`..`/절대경로) 차단, id는 `[a-z0-9-_]`로 한정.
//! 인증·관리자 화면은 [`is_protected_template`]로 오버라이드를 막는다 (D-138) —
//! 패키지 템플릿이 코어 동일 경로를 덮어쓰므로, 막지 않으면 Settings 권한만으로
//! 로그인·관리자 페이지에 임의 HTML/JS 를 심을 수 있다.

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use axum::extract::{Multipart, Path as AxPath, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Serialize;
use tower_sessions::Session;

use super::admin::{installed_skins, installed_themes};
use crate::handlers::guard::{caps, RequireCap};
use super::{page_context, render, setting_value};
use crate::error::Result;
use crate::AppState;

/// kind("theme"|"skin") → 해당 패키지 루트 디렉터리.
fn kind_dir<'a>(state: &'a AppState, kind: &str) -> Option<&'a str> {
    match kind {
        "theme" => Some(&state.config.themes_dir),
        "skin" => Some(&state.config.skins_dir),
        _ => None,
    }
}

/// 패키지 id 정제 — `[a-z0-9-_]`만, 경로 조작 방지.
fn sanitize_id(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect()
}

/// 매니페스트 텍스트에서 `id = "..."` 추출(없으면 빈 문자열).
fn manifest_id(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| l.starts_with("id") && l.contains('='))
        .and_then(|l| l.split('=').nth(1))
        .map(|v| v.trim().trim_matches('"').to_string())
        .unwrap_or_default()
}

#[derive(Serialize)]
struct PkgView {
    id: String,
    name: String,
    active: bool,
}

/// GET /admin/appearance — 설치된 테마/스킨 목록 + 활성 테마.
pub async fn page(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Settings>) -> Result<Response> {
    let raw_active = setting_value(&state, "theme", "default").await?;
    let installed = installed_themes(&state).await;
    // 설정값이 설치돼 있지 않은 테마(외부에서 제거됨 등)를 가리키면 default로 정규화해 노출.
    let active = if raw_active == "default" || installed.iter().any(|(id, _)| id == &raw_active) {
        raw_active
    } else {
        "default".to_string()
    };
    let themes: Vec<PkgView> = installed
        .into_iter()
        .map(|(id, name)| PkgView { active: id == active, id, name })
        .collect();
    let skins: Vec<PkgView> = installed_skins(&state).await
        .into_iter()
        .map(|(id, name)| PkgView { id, name, active: false })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("themes", &themes);
    ctx.insert("skins", &skins);
    ctx.insert("active_theme", &active);
    Ok(render(&state, "admin/appearance.html", &ctx)?.into_response())
}

/// POST /admin/appearance/activate — 테마 활성(설정 저장 + 핫스왑).
#[derive(serde::Deserialize)]
pub struct ActivateForm {
    pub id: String,
}
pub async fn activate_theme(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    axum::Form(form): axum::Form<ActivateForm>,
) -> Result<Redirect> {
    let id = sanitize_id(&form.id);
    // 설치된 테마 패키지(내장 default/dark/forest 포함)만 허용
    let ok = id == "default" || installed_themes(&state).await.iter().any(|(tid, _)| tid == &id);
    if !ok {
        return Ok(Redirect::to("/admin/appearance?err=unknown"));
    }
    // **저장 전에 조립을 검증한다** (D-144).
    //
    // 예전에는 설정을 먼저 커밋하고 `reload_tera` 를 불렀다. 리로드가 실패해도 살아있는
    // 프로세스는 ArcSwap 덕에 이전 템플릿으로 무증상 지속하지만, **다음 재시작 때
    // `build_tera` 가 같은 테마로 실패해 기동 자체가 안 된다** — 장애가 배포 시점까지 잠복하는
    // "조용한 시한폭탄"이었다. 깨진 테마는 활성화 자체를 거부한다.
    let cfg = state.config.clone();
    let theme = id.clone();
    let probe = tokio::task::spawn_blocking(move || crate::try_build_tera(&cfg, Some(&theme)))
        .await
        .map_err(|e| anyhow::anyhow!("템플릿 검증 태스크 실패: {e}"))?;
    if let Err(e) = probe {
        tracing::error!(theme = %id, "테마 활성화 거부 — 템플릿 조립 실패: {e:#}");
        return Ok(Redirect::to("/admin/appearance?err=broken"));
    }

    sqlx::query(
        "INSERT INTO site_settings (key, value) VALUES ('theme', $1)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(&id)
    .execute(&state.pool)
    .await?;
    crate::reload_tera(&state).await?; // 재시작 없이 즉시 적용(위에서 이미 검증됨)
    Ok(Redirect::to("/admin/appearance?ok=1"))
}

/// POST /admin/appearance/install — zip 업로드 설치.
pub async fn install(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    mut multipart: Multipart,
) -> Result<Redirect> {
    let mut bytes: Option<Vec<u8>> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.name() == Some("package") {
            if let Ok(b) = field.bytes().await {
                bytes = Some(b.to_vec());
            }
        }
    }
    let Some(bytes) = bytes.filter(|b| !b.is_empty()) else {
        return Ok(Redirect::to("/admin/appearance?err=empty"));
    };
    match unpack_blocking(&state, bytes).await {
        Ok(()) => {
            crate::reload_tera(&state).await?;
            Ok(Redirect::to("/admin/appearance?ok=1"))
        }
        Err(_) => Ok(Redirect::to("/admin/appearance?err=invalid")),
    }
}

/// zip 해제(동기 zip 크레이트 + 디스크 쓰기)를 blocking 풀로 격리해 실행 (D-062 동형).
/// 관리자 저빈도 경로지만 async 워커 스레드를 막지 않는다.
async fn unpack_blocking(state: &AppState, bytes: Vec<u8>) -> anyhow::Result<()> {
    let st = state.clone();
    tokio::task::spawn_blocking(move || unpack_package(&st, &bytes))
        .await
        .map_err(|e| anyhow::anyhow!("blocking join 실패: {e}"))?
}

/// POST /admin/appearance/install-url — 원격 URL의 zip을 받아 설치 (D-066 P4, 원격 공유/레지스트리).
/// SSRF 방어: 공개(글로벌) IP의 URL만 허용하고 리다이렉트를 따르지 않는다.
#[derive(serde::Deserialize)]
pub struct InstallUrlForm {
    pub url: String,
}
pub async fn install_url(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    axum::Form(form): axum::Form<InstallUrlForm>,
) -> Result<Redirect> {
    let url = form.url.trim().to_string();
    // 내부망 우회 차단(웹훅과 동일 기준)
    if !super::api::webhook_url_is_safe(&url).await {
        return Ok(Redirect::to("/admin/appearance?err=url"));
    }
    // 공유 클라이언트(D-090) — 리다이렉트 추종 금지가 기본이라 SSRF 302 우회도 그대로 차단.
    let bytes = match state.http.get(&url).timeout(std::time::Duration::from_secs(20)).send().await {
        Ok(r) if r.status().is_success() => r.bytes().await.ok(),
        _ => None,
    };
    let Some(bytes) = bytes.filter(|b| !b.is_empty()) else {
        return Ok(Redirect::to("/admin/appearance?err=fetch"));
    };
    match unpack_blocking(&state, bytes.to_vec()).await {
        Ok(()) => {
            crate::reload_tera(&state).await?;
            Ok(Redirect::to("/admin/appearance?ok=1"))
        }
        Err(_) => Ok(Redirect::to("/admin/appearance?err=invalid")),
    }
}

/// 패키지가 오버라이드할 수 없는 템플릿인가 (D-138).
///
/// 인증·관리자·설치 화면은 세션 탈취나 권한 조작으로 직결되므로 테마/스킨이 건드릴 수 없다.
/// 판정은 패키지 내부 상대 경로(`templates/...`) 기준이며, 디렉터리 구분자는 정규화해서 본다.
fn is_protected_template(rel: &str) -> bool {
    let p = rel.replace('\\', "/");
    let Some(t) = p.strip_prefix("templates/") else {
        return false;
    };
    // 관리자 영역 전체
    if t.starts_with("admin/") || t.starts_with("developer/") || t.starts_with("oauth/") {
        return true;
    }
    // 인증·계정·설치 단일 파일
    matches!(
        t,
        "login.html"
            | "register.html"
            | "setup.html"
            | "find_password.html"
            | "reset_password.html"
            | "social_confirm.html"
            | "profile.html"
    )
}

/// zip 바이트를 검증해 themes|skins/<id>/ 에 푼다. 매니페스트(theme.toml/skin.toml)가 있어야 한다.
/// 패키지 zip 상한 (D-165) — zip 폭탄(작은 압축 → 거대한 전개) 방어.
///
/// 압축 파일 자체는 업로드 상한(`MAX_UPLOAD_MB`)이 막지만, **푼 뒤 크기는 아무도 안 봤다**.
/// 관리자 전용 경로라 악의보다 사고(잘못된 zip)가 현실적인 위험이지만, 어느 쪽이든
/// 디스크를 채우면 사이트 전체가 멈춘다. 엔트리 수도 함께 제한한다.
const MAX_UNPACKED_BYTES: u64 = 200 * 1024 * 1024;
const MAX_ENTRIES: usize = 5_000;

fn unpack_package(state: &AppState, bytes: &[u8]) -> anyhow::Result<()> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    anyhow::ensure!(
        zip.len() <= MAX_ENTRIES,
        "패키지 항목이 너무 많습니다({} > {MAX_ENTRIES})",
        zip.len()
    );
    // 전개 후 총 크기를 **쓰기 전에** 확인한다 — 다 풀고 나서 재는 건 방어가 아니다.
    let declared: u64 = (0..zip.len())
        .map(|i| zip.by_index(i).map(|f| f.size()).unwrap_or(0))
        .sum();
    anyhow::ensure!(
        declared <= MAX_UNPACKED_BYTES,
        "패키지 전개 크기가 상한을 넘습니다({}MB > {}MB)",
        declared / (1024 * 1024),
        MAX_UNPACKED_BYTES / (1024 * 1024)
    );
    // 매니페스트 위치 탐색 (루트 또는 단일 상위 폴더 아래)
    let mut manifest: Option<(String, String)> = None; // (kind, base prefix)
    for i in 0..zip.len() {
        let f = zip.by_index(i)?;
        let name = f.name()?.into_owned();
        let (kind, fname) = if name.ends_with("theme.toml") {
            ("theme", "theme.toml")
        } else if name.ends_with("skin.toml") {
            ("skin", "skin.toml")
        } else {
            continue;
        };
        let base = name.strip_suffix(fname).unwrap_or("").to_string();
        manifest = Some((kind.to_string(), base));
        break;
    }
    let Some((kind, base)) = manifest else {
        anyhow::bail!("매니페스트(theme.toml/skin.toml) 없음");
    };
    // 매니페스트에서 id 읽기
    let manifest_name = format!("{base}{kind}.toml");
    let mut mtext = String::new();
    zip.by_name(&manifest_name)?.read_to_string(&mut mtext)?;
    let id = sanitize_id(&manifest_id(&mtext));
    anyhow::ensure!(!id.is_empty(), "매니페스트 id 누락");
    let root = kind_dir(state, &kind).ok_or_else(|| anyhow::anyhow!("종류 오류"))?;
    let dest = Path::new(root).join(&id);

    // 기존 동일 id는 교체 — 먼저 비운다
    let _ = std::fs::remove_dir_all(&dest);
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let name = f.name()?.into_owned();
        // 매니페스트 base 아래 항목만, 경로 탈출 차단
        let Some(rel) = name.strip_prefix(&base) else {
            continue;
        };
        if rel.is_empty() || rel.contains("..") || rel.starts_with('/') || rel.contains('\\') {
            continue;
        }
        // 보호 템플릿은 오버라이드 금지 (D-138).
        //
        // 테마/스킨 템플릿은 코어 동일 경로를 덮어쓴다. 그래서 패키지에 `templates/login.html`이나
        // `templates/admin/*.html`을 넣으면 로그인·관리자 화면에 임의 HTML/JS 를 심을 수 있었다 —
        // 설치 권한은 Settings cap 이므로, 위임 관리자가 슈퍼관리자 세션을 노릴 수 있는 경로다.
        // 문서(THEME-SYSTEM.md)는 "선언한 slot 만 오버라이드"라고 했지만 코드가 그 필드를 읽지 않았고,
        // 기존 테마들도 선언 없이 동작해왔다 — 선언을 강제하는 대신 **민감 경로를 차단**한다.
        if is_protected_template(rel) {
            tracing::warn!(package = %id, entry = %rel, "보호 템플릿 오버라이드 시도 — 건너뜀");
            continue;
        }
        let target: PathBuf = dest.join(rel);
        if f.is_dir() || name.ends_with('/') {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        std::fs::write(&target, &buf)?;
    }
    Ok(())
}

/// GET /admin/appearance/{kind}/{id}/export — 패키지를 zip으로 다운로드.
pub async fn export(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    AxPath((kind, id)): AxPath<(String, String)>,
) -> Result<Response> {
    let id = sanitize_id(&id);
    let Some(root) = kind_dir(&state, &kind) else {
        return Ok(Redirect::to("/admin/appearance").into_response());
    };
    let dir = Path::new(root).join(&id);
    if !dir.is_dir() {
        return Ok(Redirect::to("/admin/appearance").into_response());
    }
    // zip 압축(동기 크레이트 + 디스크 읽기)은 blocking 풀에서 (D-062 동형)
    let dir2 = dir.clone();
    let buf = match tokio::task::spawn_blocking(move || zip_dir(&dir2)).await {
        Ok(Ok(b)) => b,
        _ => return Ok(Redirect::to("/admin/appearance?err=export").into_response()),
    };
    let headers = [
        (axum::http::header::CONTENT_TYPE, "application/zip".to_string()),
        (
            axum::http::header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{kind}-{id}.zip\""),
        ),
    ];
    Ok((headers, buf).into_response())
}

/// 디렉터리를 zip 바이트로 묶는다(상대 경로 보존).
fn zip_dir(dir: &Path) -> anyhow::Result<Vec<u8>> {
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts: zip::write::FileOptions<()> =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    fn walk(
        zw: &mut zip::ZipWriter<Cursor<Vec<u8>>>,
        opts: &zip::write::FileOptions<()>,
        base: &Path,
        dir: &Path,
    ) -> anyhow::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            let rel = path.strip_prefix(base)?.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                walk(zw, opts, base, &path)?;
            } else {
                zw.start_file(rel, *opts)?;
                zw.write_all(&std::fs::read(&path)?)?;
            }
        }
        Ok(())
    }
    walk(&mut zw, &opts, dir, dir)?;
    Ok(zw.finish()?.into_inner())
}

/// POST /admin/appearance/{kind}/{id}/delete — 패키지 디렉터리 삭제 + 핫스왑.
pub async fn delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Settings>,
    AxPath((kind, id)): AxPath<(String, String)>,
) -> Result<Redirect> {
    let id = sanitize_id(&id);
    // default 테마는 폴백 기준이라 삭제 금지
    if kind == "theme" && id == "default" {
        return Ok(Redirect::to("/admin/appearance"));
    }
    if let Some(root) = kind_dir(&state, &kind) {
        if !id.is_empty() {
            // 없으면(NotFound) 이미 삭제된 것 — 그 외 실패는 로그로 드러낸다 (D-101 원칙)
            if let Err(e) = tokio::fs::remove_dir_all(Path::new(root).join(&id)).await {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::error!("[appearance] 패키지 삭제 실패({kind}/{id}): {e}");
                }
            }
            // 활성 테마를 지웠다면 기본으로 되돌림
            if kind == "theme" && setting_value(&state, "theme", "default").await? == id {
                sqlx::query("UPDATE site_settings SET value = 'default' WHERE key = 'theme'")
                    .execute(&state.pool)
                    .await?;
            }
            crate::reload_tera(&state).await?;
        }
    }
    Ok(Redirect::to("/admin/appearance"))
}

/// 테마/스킨 관리 라우트 (D-066) — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/admin/appearance", get(page))
        .route("/admin/appearance/install", post(install))
        .route("/admin/appearance/install-url", post(install_url))
        .route("/admin/appearance/activate", post(activate_theme))
        .route("/admin/appearance/{kind}/{id}/export", get(export))
        .route("/admin/appearance/{kind}/{id}/delete", post(delete))
}

#[cfg(test)]
mod protected_template_tests {
    use super::is_protected_template;

    #[test]
    fn blocks_auth_and_admin_templates() {
        for p in [
            "templates/login.html",
            "templates/register.html",
            "templates/setup.html",
            "templates/reset_password.html",
            "templates/admin/members.html",
            "templates/admin/nested/deep.html",
            "templates/developer/docs.html",
            "templates/oauth/authorize.html",
        ] {
            assert!(is_protected_template(p), "{p} 는 보호돼야 한다");
        }
    }

    #[test]
    fn allows_ordinary_theme_templates() {
        for p in [
            "templates/board.html",
            "templates/base.html",
            "templates/partials/header.html",
            "templates/post_view.html",
            "assets/style.css",
            "theme.toml",
        ] {
            assert!(!is_protected_template(p), "{p} 는 허용돼야 한다");
        }
    }

    #[test]
    fn normalizes_separators() {
        assert!(is_protected_template("templates\\admin\\members.html"));
    }
}
