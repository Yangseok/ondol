//! 템플릿 렌더와 스킨 해석 (D-159 분해).
//!
//! Tera 는 `ArcSwap` 에 담겨 무중단 핫스왑된다(D-066 P2) — 렌더는 항상 `state.tera.load()`.
//! 스킨은 **이름이 아니라 매니페스트 feature 로** 분기해 개방-폐쇄를 지킨다 (D-097).

use tera::Context;

use crate::error::Result;
use crate::AppState;

pub fn render(state: &AppState, template: &str, ctx: &Context) -> Result<axum::response::Html<String>> {
    Ok(axum::response::Html(state.tera.load().render(template, ctx)?))
}

/// 게시판 스킨 패키지 템플릿 우선 선택 (D-066): `skins/<skin>/<name>`이 설치돼 있으면 그 이름을,
/// 없으면 코어 `name`을 돌려준다. 내장 스킨(list/gallery/blog)은 패키지가 없어 코어로 폴백한다.
pub fn skin_template(state: &AppState, skin: &str, name: &str) -> String {
    let candidate = format!("skins/{skin}/{name}");
    let tera = state.tera.load();
    if tera.get_template_names().any(|n| n == candidate) {
        candidate
    } else {
        name.to_string()
    }
}

/// 스킨이 필요로 하는 코어 데이터/동작을 매니페스트(`skin.toml`의 `features = [...]`)로 선언한다 (D-097).
/// 코어는 스킨 **이름**이 아니라 이 플래그로 분기해 개방-폐쇄를 지킨다 — 새 스킨이 코어 수정 없이
/// 기능을 요청. 라인 파싱(installed_packages와 동일 방식) + 경로별 프로세스 캐시 — 패키지 변경 시 `invalidate_skin_features`로 무효화된다 (D-144).
static SKIN_FEATURES_CACHE: std::sync::LazyLock<
    std::sync::RwLock<std::collections::HashMap<String, Vec<String>>>,
> = std::sync::LazyLock::new(|| std::sync::RwLock::new(std::collections::HashMap::new()));

/// 활성 테마의 **패키지 존재 여부**를 담는 메모 (D-263).
///
/// `page_context` 는 코어에서 110곳이 부르는 가장 뜨거운 경로인데, 테마 디렉터리와 그
/// `assets/style.css` 에 대해 **요청마다** 동기 `is_dir`/`is_file` 두 번을 돌렸다.
///
/// **비동기화가 아니라 캐시인 이유**: 이 stat 은 dentry 캐시에 걸려 마이크로초 단위인데
/// `tokio::fs` 로 옮기면 블로킹 풀로 넘기는 스레드 왕복이 stat 자체보다 비싸다. 없애야
/// 하는 것은 블로킹이 아니라 **반복**이다. 답은 테마 패키지가 설치·삭제·전환될 때만
/// 바뀌므로 무효화 지점은 스킨 매니페스트 캐시와 정확히 같다(`reload_tera`).
static THEME_ASSETS_CACHE: std::sync::LazyLock<
    std::sync::RwLock<std::collections::HashMap<String, ThemeAssets>>,
> = std::sync::LazyLock::new(|| std::sync::RwLock::new(std::collections::HashMap::new()));

/// 테마 패키지에서 화면이 알아야 하는 두 가지.
#[derive(Clone, Copy)]
pub struct ThemeAssets {
    /// `themes/<id>/` 가 실제로 설치돼 있는가 — 아니면 유령 테마이므로 default 로 정규화한다.
    pub installed: bool,
    /// `themes/<id>/assets/style.css` 가 있는가.
    pub has_css: bool,
}

/// 패키지 캐시 전부를 비운다 (D-144/D-263) — 스킨 매니페스트 + 테마 자산 존재 여부.
///
/// 캐시가 프로세스 전역인데 무효화 지점이 없어, 스킨을 재설치하면 **템플릿은 즉시 갱신되는데
/// feature 플래그만 재기동 전까지 예전 값**으로 남았다(화면 일부가 어긋난 채 동작).
/// 패키지 설치·삭제·핫스왑 경로(`reload_tera`)가 이 함수를 함께 부른다.
///
/// **둘을 한 함수가 비운다**: 무효화 지점이 갈라지면 새 패키지 캐시를 더할 때 한쪽만
/// 부르게 되고, 그 실패는 "재기동하면 낫는다"로 나타나 원인을 찾기 어렵다.
pub fn invalidate_package_caches() {
    if let Ok(mut m) = SKIN_FEATURES_CACHE.write() {
        m.clear();
    }
    if let Ok(mut m) = THEME_ASSETS_CACHE.write() {
        m.clear();
    }
}

/// 테마 패키지의 존재 여부 — 요청 경로에서 부르지만 stat 은 테마당 한 번뿐이다.
///
/// `AppState` 가 아니라 디렉터리 경로를 받는다 — 이 함수가 아는 것은 그것뿐이고,
/// 그래야 캐시·무효화를 DB 없이 단위 테스트할 수 있다.
pub fn theme_assets(themes_dir: &str, theme: &str) -> ThemeAssets {
    // 캐시 키에 디렉터리를 포함한다 — 같은 이름의 테마를 다른 루트에서 보는 경우
    // (테스트·다중 사이트)에 답이 섞이지 않게.
    let key = format!("{themes_dir}\u{1f}{theme}");
    if let Some(v) = THEME_ASSETS_CACHE.read().ok().and_then(|m| m.get(&key).copied()) {
        return v;
    }
    let dir = std::path::Path::new(themes_dir).join(theme);
    let found = ThemeAssets {
        installed: dir.is_dir(),
        has_css: dir.join("assets").join("style.css").is_file(),
    };
    if let Ok(mut m) = THEME_ASSETS_CACHE.write() {
        m.insert(key, found);
    }
    found
}

pub fn skin_features(state: &AppState, skin: &str) -> Vec<String> {
    let path = format!("{}/{}/skin.toml", state.config.skins_dir, skin);
    if let Some(v) = SKIN_FEATURES_CACHE.read().ok().and_then(|m| m.get(&path).cloned()) {
        return v;
    }
    let feats = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| {
            t.lines()
                .map(str::trim)
                .find(|l| l.starts_with("features") && l.contains('='))
                .map(|l| {
                    l.split_once('=')
                        .map(|(_, v)| v)
                        .unwrap_or("")
                        .trim()
                        .trim_start_matches('[')
                        .trim_end_matches(']')
                        .split(',')
                        .map(|s| s.trim().trim_matches('"').to_string())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                })
        })
        .unwrap_or_default();
    if let Ok(mut m) = SKIN_FEATURES_CACHE.write() {
        m.insert(path, feats.clone());
    }
    feats
}

/// 스킨이 특정 기능을 선언했는지 (D-097).
pub fn skin_has(state: &AppState, skin: &str, feature: &str) -> bool {
    skin_features(state, skin).iter().any(|f| f == feature)
}

#[cfg(test)]
mod package_cache_tests {
    use super::*;

    /// 패키지 캐시는 **무효화 지점이 있어야만** 쓸 수 있다 (D-263).
    ///
    /// 무효화가 빠지면 증상이 고약하다: 테마를 설치했는데 화면은 default 로 남고,
    /// "재기동하면 낫는다"로 나타나 원인을 찾기 어렵다 — D-144 가 스킨 기능 캐시에서
    /// 이미 겪은 실패다. 그래서 캐시를 넣은 커밋에 이 테스트를 함께 둔다.
    #[test]
    fn a_newly_installed_theme_is_seen_only_after_invalidation() {
        let root = std::env::temp_dir().join(format!("ondol-theme-cache-{}", std::process::id()));
        let theme = "cache-probe";
        let dir = root.join(theme);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let themes_dir = root.to_string_lossy().to_string();

        // 아직 설치되지 않았다.
        assert!(!theme_assets(&themes_dir, theme).installed);

        // 설치했지만 캐시는 앞의 답을 들고 있다 — 이것이 캐시의 정의이자 위험이다.
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets").join("style.css"), ":root{}").unwrap();
        assert!(
            !theme_assets(&themes_dir, theme).installed,
            "캐시가 동작하지 않았다 — 요청마다 stat 하고 있다는 뜻이다"
        );

        // 설치·삭제·핫스왑 경로가 부르는 그 함수.
        invalidate_package_caches();
        let after = theme_assets(&themes_dir, theme);
        assert!(after.installed && after.has_css, "무효화 후에도 설치를 못 봤다");

        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod safe_filter_tests {
    /// `| safe` 로 렌더되는 문자열에 **이스케이프하지 않은 변수를 이어붙이지 않는다** (D-251).
    ///
    /// 문구에 링크·강조를 넣으려고 `replace(from="{x}", to="<strong>" ~ 변수 ~ "</strong>") | safe`
    /// 를 쓰는 자리가 여럿인데, 그 변수가 사람이 입력한 값이면 그대로 저장형 XSS 가 된다.
    /// D-147(동의 화면 앱 이름)과 D-251(승급 대상 그룹 이름)이 같은 이유로 고쳐졌다 —
    /// 두 번 반복됐으니 규칙으로 못박는다.
    ///
    /// 허용되는 것: `t(key=...)` 카탈로그 문구(개발자가 쓴 값), `| escape` 를 먼저 건 값,
    /// `_esc` 로 끝나는 이름(위 관용구), 설정에서 온 `site_url`.
    ///
    /// **숫자에는 `| as_str | escape` 를 쓴다.** Tera 의 `escape` 는 String 만 받아서 숫자에
    /// 바로 걸면 렌더가 실패한다 — 이 게이트를 만족시키려고 `queue_pending | escape` 를 넣었다가
    /// `/admin/mail` 이 500 이 됐다(D-255). 이 스캔은 소스가 **escape 를 거쳤는지**만 보고
    /// 렌더되는지는 보지 못한다. 그건 E2E 도달성 스펙의 몫이다.
    #[test]
    fn safe_output_never_concatenates_unescaped_variables() {
        fn scan(dir: &str, out: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    scan(&p.to_string_lossy(), out);
                    continue;
                }
                if p.extension().and_then(|x| x.to_str()) != Some("html") {
                    continue;
                }
                let Ok(src) = std::fs::read_to_string(&p) else { continue };
                for (i, line) in src.lines().enumerate() {
                    if !line.contains("| safe") {
                        continue;
                    }
                    // `~` 로 이어붙인 조각들만 본다.
                    for piece in line.split('~').skip(1) {
                        let tok: String = piece
                            .trim_start()
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.')
                            .collect();
                        if tok.is_empty() {
                            continue; // 문자열 리터럴 등
                        }
                        let allowed = tok.ends_with("_esc")
                            || tok == "site_url"
                            || piece.contains("| escape")
                            // `t(key=...)` 호출 — 토큰이 't' 로 시작하고 바로 괄호가 온다
                            || (tok == "t" && piece.trim_start().starts_with("t("));
                        if !allowed {
                            out.push(format!(
                                "  {}:{} — `{}` (escape 를 먼저 걸거나 `_esc` 관용구를 쓰세요. \
                                 숫자면 `| as_str | escape` — 숫자에 escape 를 바로 걸면 렌더가 실패한다)",
                                p.to_string_lossy(),
                                i + 1,
                                tok
                            ));
                        }
                    }
                }
            }
        }

        let root = format!("{}/../..", env!("CARGO_MANIFEST_DIR"));
        let mut offenders = Vec::new();
        for dir in ["templates", "skins", "themes"] {
            scan(&format!("{root}/{dir}"), &mut offenders);
        }
        assert!(
            offenders.is_empty(),
            "`| safe` 출력에 이스케이프하지 않은 변수를 이어붙인 곳 {}건 (D-251):\n{}",
            offenders.len(),
            offenders.join("\n")
        );
    }

    /// **스튜디오 전용 CSS 클래스가 다른 화면으로 새지 않는다** (D-261).
    ///
    /// `.studio-*` 는 `templates/studio/base.html` 의 인라인 `<style>` 에만 있다 —
    /// 그 레이아웃을 안 쓰는 화면에서 부르면 **아무 일도 일어나지 않고 조용히 무시된다.**
    /// 실제로 D-258(자동화 규칙)·D-259(캠페인)가 2단 배치에 `.studio-cols` 를 갖다 써서
    /// 발행 금지 시각과 캠페인 기간이 한 줄로 안 서고 스타일도 안 먹었다. 테스트는 전부
    /// 통과했고 렌더도 200 이었다 — 화면을 눈으로 봐야만 드러나는 종류라서 규칙으로 못박는다.
    ///
    /// 관리자·사이트 폼의 2단 행은 코어의 `.form-cols`(static/style.css)를 쓴다.
    #[test]
    fn studio_only_classes_never_leak_into_other_templates() {
        fn scan(dir: &str, out: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    // 스튜디오 자신은 그 CSS 를 싣고 있으니 대상이 아니다.
                    if p.file_name().and_then(|n| n.to_str()) == Some("studio") {
                        continue;
                    }
                    scan(&p.to_string_lossy(), out);
                    continue;
                }
                if p.extension().and_then(|x| x.to_str()) != Some("html") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&p) else { continue };
                for (i, line) in text.lines().enumerate() {
                    if line.contains("studio-") {
                        out.push(format!(
                            "  {}:{} — 스튜디오 전용 클래스 (2단 행은 `.form-cols` 를 쓰세요)",
                            p.to_string_lossy(),
                            i + 1
                        ));
                    }
                }
            }
        }

        let root = format!("{}/../..", env!("CARGO_MANIFEST_DIR"));
        let mut offenders = Vec::new();
        for dir in ["templates", "skins"] {
            scan(&format!("{root}/{dir}"), &mut offenders);
        }
        assert!(
            offenders.is_empty(),
            "스튜디오 전용 클래스가 다른 화면으로 샌 곳 {}건 — 조용히 무시된다 (D-261):\n{}",
            offenders.len(),
            offenders.join("\n")
        );
    }
}
