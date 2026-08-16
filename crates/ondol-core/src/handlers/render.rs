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

/// 스킨 기능 캐시를 비운다 (D-144).
///
/// 캐시가 프로세스 전역인데 무효화 지점이 없어, 스킨을 재설치하면 **템플릿은 즉시 갱신되는데
/// feature 플래그만 재기동 전까지 예전 값**으로 남았다(화면 일부가 어긋난 채 동작).
/// 패키지 설치·삭제·핫스왑 경로(`reload_tera`)가 이 함수를 함께 부른다.
pub fn invalidate_skin_features() {
    if let Ok(mut m) = SKIN_FEATURES_CACHE.write() {
        m.clear();
    }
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
