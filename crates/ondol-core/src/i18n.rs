//! 경량 i18n (D-075). `i18n/<lang>.json`(플랫 "키":"문자열")을 바이너리에 임베드하고,
//! Tera 함수 `t(key, lang)`로 조회한다. 폴백 체인: 요청 lang → 기본(ko) → 키 원문(누락 가시화).
//!
//! - ko가 기본 카탈로그. 문자열은 **점진 추출**한다(프레임워크는 작게, 추출은 상시 — 빅뱅 금지).
//! - 파생 사이트는 `i18n/`에 언어 파일을 추가/오버레이하는 방식으로 확장(후속).

use std::collections::HashMap;
use std::sync::LazyLock;

static DIR: include_dir::Dir<'_> = include_dir::include_dir!("$CARGO_MANIFEST_DIR/i18n");

/// 기본 언어 — 카탈로그 누락 시 최종 폴백 언어.
pub const DEFAULT_LANG: &str = "ko";

/// lang → (key → 번역) 카탈로그. 프로세스당 1회 로드.
static CATALOGS: LazyLock<HashMap<String, HashMap<String, String>>> = LazyLock::new(load);

fn load() -> HashMap<String, HashMap<String, String>> {
    let mut out = HashMap::new();
    for f in DIR.files() {
        if f.path().extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(lang) = f.path().file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(txt) = f.contents_utf8() else { continue };
        match serde_json::from_str::<HashMap<String, String>>(txt) {
            Ok(m) => {
                out.insert(lang.to_string(), m);
            }
            Err(e) => {
                tracing::error!(target: "ondol_core::i18n", "카탈로그 {lang}.json 파싱 실패: {e}");
            }
        }
    }
    out
}

/// `key`를 `lang`으로 번역. 없으면 기본 언어(ko), 그래도 없으면 **키 원문**을 반환한다
/// (누락된 번역이 화면에 키로 드러나 눈에 띄게 — 조용한 빈 문자열보다 낫다).
pub fn translate(lang: &str, key: &str) -> String {
    let cats = &*CATALOGS;
    if let Some(v) = cats.get(lang).and_then(|m| m.get(key)) {
        return v.clone();
    }
    if lang != DEFAULT_LANG {
        if let Some(v) = cats.get(DEFAULT_LANG).and_then(|m| m.get(key)) {
            return v.clone();
        }
    }
    key.to_string()
}

/// 카탈로그가 존재하는 지원 언어 목록(정렬).
pub fn available() -> Vec<String> {
    let mut v: Vec<String> = CATALOGS.keys().cloned().collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translate_falls_back_lang_then_default_then_key() {
        // ko 카탈로그에 있는 키는 그대로.
        assert_eq!(translate("ko", "footer.powered_by"), "Ondol로 제작되었습니다");
        // en/ja 카탈로그에 있으면 해당 언어 값.
        assert_eq!(translate("en", "footer.powered_by"), "Powered by Ondol");
        assert_eq!(translate("ja", "nav.login"), "ログイン");
        // 카탈로그가 없는 언어는 ko(기본)로 폴백.
        assert_eq!(translate("xx", "nav.home"), translate("ko", "nav.home"), "미지원 언어는 ko로 폴백");
        // 아무 카탈로그에도 없으면 키 원문(누락 가시화).
        assert_eq!(translate("ko", "__missing.key__"), "__missing.key__");
    }

    #[test]
    fn catalogs_loaded_with_key_parity() {
        let langs = available();
        for l in ["ko", "en", "ja"] {
            assert!(langs.contains(&l.to_string()), "{l} 카탈로그 존재");
        }
        // 세 카탈로그의 키 집합이 같아야 한다 — 번역 누락을 빌드 시점에 잡는다 (D-093)
        let keys = |l: &str| {
            let mut v: Vec<&String> = CATALOGS[l].keys().collect();
            v.sort();
            v
        };
        assert_eq!(keys("ko"), keys("en"), "ko↔en 키 불일치");
        assert_eq!(keys("ko"), keys("ja"), "ko↔ja 키 불일치");
    }
}
