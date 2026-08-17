//! 템플릿 조립 (D-031/D-066/D-144) — 코어 템플릿 + 사이트 오버레이 + 테마 패키지를
//! 하나의 Tera 인스턴스로 합치고, 무중단 교체(핫스왑)까지 담당한다.
//!
//! `lib.rs` 에서 갈라져 나왔다 (D-249). 크레이트 루트는 컴포지션 루트여야 하는데,
//! 템플릿 필터 등록·테마 병합·핫스왑 200줄이 그 안에 섞여 있어 "무엇을 조립하는 크레이트인가"가
//! 가려져 있었다. 기존 경로(`ondol_core::build_tera` 등)는 루트에서 그대로 재수출한다.

use tera::Tera;

use crate::{cluster, config, handlers, i18n, permissions, AppState};


/// 템플릿 로드 (D-031): 코어 템플릿(TEMPLATE_DIR)을 먼저 읽고,
/// SITE_TEMPLATE_DIR이 있으면 같은 이름의 템플릿을 사이트 것으로 덮어쓴다(오버레이).
/// 파생 사이트는 바꾸고 싶은 템플릿 파일만 사이트 디렉터리에 두면 된다.
/// 커스텀 Tera 필터 등록 (D-046) — run()과 통합 테스트 하네스가 공유한다.
/// 새 필터는 여기에 모아 양쪽에서 동일하게 동작하게 한다.
pub fn register_template_filters(tera: &mut Tera) {
    // {{ level | level_label }} → "회원" 등 권한 등급 이름
    tera.register_filter(
        "level_label",
        |v: &tera::Value, _: &std::collections::HashMap<String, tera::Value>| {
            let n = v.as_i64().unwrap_or(0);
            Ok(tera::Value::String(permissions::level_label(n)))
        },
    );
    // {{ p.image | img_src }} → 이미지 src 해석 (D-116): 절대경로('/')·완전한 URL은 그대로
    // (테마 자산·외부 CDN), 그 외에는 업로드 파일로 보고 /uploads/ 를 붙인다.
    tera.register_filter(
        "img_src",
        |v: &tera::Value, _: &std::collections::HashMap<String, tera::Value>| {
            let s = v.as_str().unwrap_or("");
            Ok(tera::Value::String(
                if s.starts_with('/') || s.starts_with("http://") || s.starts_with("https://") {
                    s.to_string()
                } else {
                    format!("/uploads/{s}")
                },
            ))
        },
    );
    // {{ p.price | num }} → "45,000". 가격·수치의 천 단위 구분 (D-235).
    // 언어마다 구분 기호가 다르지만(de 는 마침표) 사이트가 쓰는 세 언어(ko/en/ja)는 모두
    // 쉼표라 여기서는 나누지 않는다 — 필요해지면 그때 lang 인자를 받는다.
    tera.register_filter(
        "num",
        |v: &tera::Value, _: &std::collections::HashMap<String, tera::Value>| {
            let Some(n) = v.as_i64() else { return Ok(v.clone()) };
            let (sign, digits) = if n < 0 { ("-", (-n).to_string()) } else { ("", n.to_string()) };
            let grouped: String = digits
                .as_bytes()
                .rchunks(3)
                .rev()
                .map(|c| std::str::from_utf8(c).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(",");
            Ok(tera::Value::String(format!("{sign}{grouped}")))
        },
    );
    // {{ p.created_at | ago(lang=lang) }} → "2일 전" 같은 상대 시각 (D-235).
    // 편집형 화면은 "2026-08-11" 보다 "2일 전"이 읽기 쉽다. 문구는 카탈로그 키(time.*)라
    // 언어를 따라간다 — 여기서 한국어를 만들지 않는다(D-093).
    tera.register_filter(
        "ago",
        |v: &tera::Value, args: &std::collections::HashMap<String, tera::Value>| {
            let lang = args.get("lang").and_then(|v| v.as_str()).unwrap_or(i18n::DEFAULT_LANG);
            let raw = v.as_str().unwrap_or("");
            let Ok(t) = chrono::DateTime::parse_from_rfc3339(raw) else {
                return Ok(tera::Value::String(raw.to_string()));
            };
            let secs = (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds().max(0);
            // 경계는 사람이 말하는 단위로 끊는다 — 90분을 "1시간 전"이라 하지 "90분 전"이라 하지 않는다.
            let (key, n) = match secs {
                s if s < 60 => ("time.now", 0),
                s if s < 3600 => ("time.min", s / 60),
                s if s < 86_400 => ("time.hour", s / 3600),
                s if s < 604_800 => ("time.day", s / 86_400),
                s if s < 2_592_000 => ("time.week", s / 604_800),
                s if s < 31_536_000 => ("time.month", s / 2_592_000),
                s => ("time.year", s / 31_536_000),
            };
            Ok(tera::Value::String(i18n::translate(lang, key).replace("{n}", &n.to_string())))
        },
    );
    // {{ t(key="nav.home", lang=lang) }} → i18n 번역 (D-075). lang 생략 시 기본(ko).
    tera.register_function("t", |args: &std::collections::HashMap<String, tera::Value>| {
        let key = args.get("key").and_then(|v| v.as_str()).unwrap_or("");
        let lang = args.get("lang").and_then(|v| v.as_str()).unwrap_or(i18n::DEFAULT_LANG);
        Ok(tera::Value::String(i18n::translate(lang, key)))
    });
    // 저장된 사유·알림(key\u{1f}params 인코딩)을 표시 언어로 변환 (D-093 후속).
    tera.register_function("humanize", |args: &std::collections::HashMap<String, tera::Value>| {
        let raw = args.get("raw").and_then(|v| v.as_str()).unwrap_or("");
        let lang = args.get("lang").and_then(|v| v.as_str()).unwrap_or(i18n::DEFAULT_LANG);
        Ok(tera::Value::String(i18n::humanize(lang, raw)))
    });
}

/// 템플릿 해석 체인 조립 (D-031/D-066). 나중에 등록된 템플릿이 같은 이름을 이긴다:
///   코어 ▶ 사이트 오버레이 ▶ 활성 테마(크롬 오버라이드) ▶ 설치된 스킨(skins/<id>/ 네임스페이스)
/// `active_theme`은 `site_settings.theme`에서 온 활성 테마 id. 해당 `themes/<id>/templates/`가
/// 없으면(예: 색상만 있는 기존 테마) 오버라이드 없이 코어 레이아웃을 그대로 쓴다.
pub fn build_tera(config: &config::Config, active_theme: Option<&str>) -> anyhow::Result<Tera> {
    let mut tera = Tera::new(&format!("{}/**/*.html", config.template_dir))?;
    register_template_filters(&mut tera);
    // 사이트 오버레이 (D-031)
    if let Some(site_dir) = &config.site_template_dir {
        let base = std::path::Path::new(site_dir);
        let mut files: Vec<(std::path::PathBuf, Option<String>)> = Vec::new();
        collect_templates(base, base, &mut files)?;
        let count = files.len();
        tera.add_template_files(files)?;
        tracing::info!("사이트 템플릿 오버레이: {site_dir} ({count}개)");
    }
    // 활성 테마 크롬 오버라이드 (D-066): themes/<id>/templates/* 가 코어 이름(base.html, partials/*)을 덮어씀
    if let Some(theme) = active_theme.filter(|t| !t.is_empty()) {
        let dir = std::path::Path::new(&config.themes_dir).join(theme).join("templates");
        if dir.is_dir() {
            let mut files: Vec<(std::path::PathBuf, Option<String>)> = Vec::new();
            collect_templates(&dir, &dir, &mut files)?;
            let count = files.len();
            if count > 0 {
                tera.add_template_files(files)?;
                tracing::info!("테마 '{theme}' 템플릿 오버라이드: {count}개");
            }
        }
    }
    // 설치된 스킨 (D-066): skins/<id>/templates/* 를 "skins/<id>/<상대경로>" 이름으로 등록.
    // 스킨은 게시판별로 선택되므로 모두 적재해두고 핸들러가 board.skin으로 고른다(없으면 코어 폴백).
    let skins_root = std::path::Path::new(&config.skins_dir);
    if skins_root.is_dir() {
        for entry in std::fs::read_dir(skins_root)?.flatten() {
            let tdir = entry.path().join("templates");
            if !tdir.is_dir() {
                continue;
            }
            let id = entry.file_name().to_string_lossy().to_string();
            let mut files: Vec<(std::path::PathBuf, Option<String>)> = Vec::new();
            collect_templates(&tdir, &tdir, &mut files)?;
            // 이름 앞에 "skins/<id>/" 를 붙여 네임스페이스화
            for (_, name) in files.iter_mut() {
                if let Some(n) = name {
                    *n = format!("skins/{id}/{n}");
                }
            }
            tera.add_template_files(files)?;
        }
    }
    Ok(tera)
}

/// 특정 테마로 템플릿을 **조립만 해본다** (D-144) — 활성화 전 검증용.
///
/// `reload_tera` 는 DB 에 저장된 테마를 읽으므로 "저장 → 리로드" 순서가 되는데,
/// 그러면 리로드가 실패해도 설정은 이미 바뀌어 있다. 살아있는 프로세스는 ArcSwap 덕에
/// 무증상으로 계속 돌다가 **다음 재시작 때 기동 자체가 실패**한다(장애가 배포까지 잠복).
/// 그래서 저장 전에 이 함수로 조립 가능 여부를 먼저 확인한다.
pub fn try_build_tera(config: &config::Config, theme: Option<&str>) -> anyhow::Result<()> {
    build_tera(config, theme).map(|_| ())
}

/// 활성 테마를 DB에서 다시 읽어 Tera를 재빌드하고 무중단 교체한다 (D-066 P2 핫스왑).
/// 테마/스킨 설치·활성 변경 후 호출하면 재시작 없이 새 템플릿이 적용된다.
///
/// **다른 인스턴스에도 알린다** (D-174): 예전에는 이 요청을 받은 인스턴스만 교체돼, 다중 인스턴스
/// 배포에서 새로고침할 때마다 화면이 달라졌다. 알림을 호출부가 아니라 여기 넣은 이유는 D-144 의
/// 교훈이다 — 무효화 지점이 흩어지면 언젠가 하나가 빠진다. 여기 두면 **지금 있는 4곳과 앞으로
/// 생길 모든 호출부**가 자동으로 전파된다.
pub async fn reload_tera(state: &AppState) -> anyhow::Result<()> {
    reload_tera_local(state).await?;
    cluster::bump_config_version(&state.pool).await;
    Ok(())
}

/// 이 프로세스에만 반영한다 — 알림을 **받아서** 적용하는 쪽이 쓴다.
///
/// [`reload_tera`] 를 부르면 알림이 다시 나가 인스턴스끼리 신호를 주고받는 무한 루프가 된다.
pub(crate) async fn reload_tera_local(state: &AppState) -> anyhow::Result<()> {
    let active_theme: Option<String> =
        sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'theme'")
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let tera = build_tera(&state.config, active_theme.as_deref())?;
    state.tera.store(std::sync::Arc::new(tera));
    // 패키지 캐시(스킨 매니페스트 + 테마 자산 존재)도 함께 비운다 (D-144/D-263) —
    // 템플릿만 갱신되고 feature 플래그·테마 존재 여부가 예전 값으로 남으면 화면 일부가
    // 어긋난 채 동작한다.
    handlers::invalidate_package_caches();
    Ok(())
}

/// dir 아래 *.html 을 재귀 수집 — 템플릿 이름은 base 기준 상대 경로 (코어와 동일 규칙)
fn collect_templates(
    base: &std::path::Path,
    dir: &std::path::Path,
    out: &mut Vec<(std::path::PathBuf, Option<String>)>,
) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_templates(base, &path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("html") {
            let name = path
                .strip_prefix(base)?
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            out.push((path.clone(), Some(name)));
        }
    }
    Ok(())
}
