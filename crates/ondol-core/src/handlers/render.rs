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
