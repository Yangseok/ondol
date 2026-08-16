//! 경량 i18n (D-075). `i18n/<lang>.json`(플랫 "키":"문자열")을 바이너리에 임베드하고,
//! Tera 함수 `t(key, lang)`로 조회한다. 폴백 체인: 요청 lang → 기본(ko) → 키 원문(누락 가시화).
//!
//! - ko가 기본 카탈로그. 문자열은 **점진 추출**한다(프레임워크는 작게, 추출은 상시 — 빅뱅 금지).
//! - **파생 사이트 오버레이 (D-146)**: `SITE_I18N_DIR/<lang>.json` 이 있으면 코어 카탈로그 위에
//!   키 단위로 덮어쓴다(템플릿 오버레이 `SITE_TEMPLATE_DIR` 와 동형). 바꾸고 싶은 문구만 적으면 된다.

use std::collections::HashMap;
use std::sync::LazyLock;

static DIR: include_dir::Dir<'_> = include_dir::include_dir!("$CARGO_MANIFEST_DIR/i18n");

/// 기본 언어 — 카탈로그 누락 시 최종 폴백 언어.
pub const DEFAULT_LANG: &str = "ko";

/// lang → (key → 번역) 카탈로그. 프로세스당 1회 로드.
static CATALOGS: LazyLock<HashMap<String, HashMap<String, String>>> = LazyLock::new(load);

/// 파생 사이트 오버레이 (D-146) — 코어 카탈로그보다 **먼저** 조회된다.
///
/// 코어 카탈로그는 `include_dir!` 로 바이너리에 박혀 있어 파생 사이트가 문자열 하나도
/// 바꿀 수 없었다(뼈대로서 치명적 — 사이트마다 서비스명·안내 문구가 다르다).
/// 기동 시 [`load_site_overlay`] 가 채우고, 이후 읽기 전용이다.
static OVERLAY: LazyLock<std::sync::RwLock<HashMap<String, HashMap<String, String>>>> =
    LazyLock::new(|| std::sync::RwLock::new(HashMap::new()));

/// 사이트 오버레이 카탈로그를 적재한다 (D-146) — 컴포지션 루트(`run`)에서 1회 호출.
///
/// `dir/<lang>.json` 형식은 코어와 동일한 플랫 맵이며, **적은 키만 덮어쓴다**
/// (전체를 복사할 필요 없음). 파일이 없거나 파싱에 실패하면 조용히 넘어가지 않고 로그를 남긴다 —
/// 오버레이가 안 먹는 이유를 모른 채 헤매지 않도록.
pub fn load_site_overlay(dir: &str) {
    let path = std::path::Path::new(dir);
    if !path.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else { return };
    let mut loaded: Vec<String> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Some(lang) = p.file_stem().and_then(|x| x.to_str()) else { continue };
        let Ok(txt) = std::fs::read_to_string(&p) else { continue };
        match serde_json::from_str::<HashMap<String, String>>(&txt) {
            Ok(m) => {
                let n = m.len();
                if let Ok(mut w) = OVERLAY.write() {
                    w.entry(lang.to_string()).or_default().extend(m);
                }
                loaded.push(format!("{lang}({n})"));
            }
            Err(e) => {
                tracing::error!(target: "ondol_core::i18n", "사이트 오버레이 {}.json 파싱 실패: {e}", lang);
            }
        }
    }
    if !loaded.is_empty() {
        tracing::info!(target: "ondol_core::i18n", "사이트 i18n 오버레이 적재: {}", loaded.join(", "));
    }
}

/// 오버레이에서 먼저 찾는다(없으면 None).
fn overlay_lookup(lang: &str, key: &str) -> Option<String> {
    OVERLAY.read().ok()?.get(lang)?.get(key).cloned()
}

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
    lookup_chain(lang, key, overlay_lookup, |l, k| {
        CATALOGS.get(l).and_then(|m| m.get(k)).cloned()
    })
}

/// 폴백 체인의 **순수 코어** — 사이트 오버레이 → 코어(요청 언어) → 오버레이(기본) → 코어(기본) → 키 원문 (D-146).
/// 오버레이도 언어별로 폴백해, 파생 사이트가 한 언어만 손봐도 나머지는 코어를 쓴다.
///
/// 조회원을 인자로 받는 이유는 테스트다. 전역 `OVERLAY` 를 건드려 우선순위를 검증하면
/// **같은 프로세스에서 병렬로 도는 다른 테스트가 그 창에 걸려 간헐적으로 깨진다**(실제로 깨졌다).
/// 우선순위 규칙 자체는 전역 상태와 무관하므로 여기서 순수하게 못박는다.
fn lookup_chain(
    lang: &str,
    key: &str,
    overlay: impl Fn(&str, &str) -> Option<String>,
    core: impl Fn(&str, &str) -> Option<String>,
) -> String {
    if let Some(v) = overlay(lang, key) {
        return v;
    }
    if let Some(v) = core(lang, key) {
        return v;
    }
    if lang != DEFAULT_LANG {
        if let Some(v) = overlay(DEFAULT_LANG, key) {
            return v;
        }
        if let Some(v) = core(DEFAULT_LANG, key) {
            return v;
        }
    }
    key.to_string()
}

/// 요청 헤더만으로 표시 언어를 고른다 (D-138).
///
/// 세션이 없거나(미들웨어·정적 경로) 세션을 읽을 수 없는 지점에서 쓴다 —
/// CSRF 실패(403)·WAF 차단·업로드 플레이스홀더처럼 **세션 이전에 응답이 끝나는 경로**가 여기 해당한다.
/// 이런 곳이 한국어로 고정돼 있어 en/ja 사용자가 항상 한국어를 봤다.
/// 세션이 있는 일반 핸들러는 `handlers::ui_lang`(세션 우선)을 쓸 것.
pub fn lang_from_headers(headers: &axum::http::HeaderMap, default: &str) -> String {
    headers
        .get(axum::http::header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|al| crate::handlers::pick_accept_language(al, default))
        .unwrap_or_else(|| default.to_string())
}

/// 저장 시점 문자열(포인트 사유·알림 메시지)을 **표시 언어로 변환** (D-093 후속).
///
/// DB에 발생 시점 언어로 굳는 걸 막기 위해, 생성 측은 렌더된 문장 대신
/// `"key\u{1f}param0\u{1f}param1…"` 형태(단위구분자 US=0x1F)로 저장한다.
/// - `key`(pt./nt./st. 네임스페이스)와 `@`로 시작하는 param은 카탈로그로 번역한다(중첩: 상태 라벨 등).
/// - 그 외 param은 데이터(닉네임·제목 등)이므로 그대로 치환한다.
/// - 알려진 네임스페이스가 아니면 **레거시 원문** 그대로 반환(과거 한국어 행 호환).
pub fn humanize(lang: &str, raw: &str) -> String {
    let mut parts = raw.split('\u{1f}');
    let key = parts.next().unwrap_or("");
    // 저장된 표시 문구의 접두사 화이트리스트 — 관리자가 자유 입력한 사유(등업 메모 등)가
    // 우연히 카탈로그 키와 겹쳐 번역되는 일이 없도록 좁게 유지한다.
    if !(key.starts_with("pt.")
        || key.starts_with("nt.")
        || key.starts_with("st.")
        || key.starts_with("ph."))
    {
        return raw.to_string();
    }
    let mut s = translate(lang, key);
    for (i, p) in parts.enumerate() {
        let val = match p.strip_prefix('@') {
            Some(k) => translate(lang, k),
            None => p.to_string(),
        };
        s = s.replace(&format!("{{{i}}}"), &val);
    }
    s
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
    fn humanize_decodes_key_and_params() {
        // 파라미터 치환 + 언어별.
        assert_eq!(humanize("ko", "pt.signup"), "회원가입 축하 포인트");
        assert_eq!(humanize("en", "pt.signup"), "Sign-up bonus points");
        assert_eq!(humanize("ko", "pt.attach_download\u{1f}photo.png"), "첨부 다운로드: photo.png");
        assert_eq!(humanize("en", "nt.comment_new\u{1f}길동\u{1f}제목"), "길동 commented on your post '제목'.");
        // 중첩 번역: @접두 파라미터는 카탈로그로 번역(주문 상태).
        assert_eq!(humanize("en", "nt.order_status\u{1f}A-1\u{1f}@shop.status.paid"), "Order A-1 is now 'Paid'.");
        // 레거시(알 수 없는 네임스페이스)는 원문 그대로.
        assert_eq!(humanize("en", "예전에 저장된 한국어 사유"), "예전에 저장된 한국어 사유");
        // 스튜디오 사유(D-105): st. 네임스페이스 + 중첩(@) 파라미터.
        assert_eq!(
            humanize("ko", "st.rr.quality\u{1f}@st.rr.q.length"),
            format!("품질 게이트: {}", translate("ko", "st.rr.q.length"))
        );
        assert_eq!(humanize("en", "st.rr.gen_failed\u{1f}timeout"), "Writing failed: timeout");
    }

    /// 템플릿이 **없는 키를 부르지 않는가** (D-253에서 도입).
    ///
    /// 없는 키는 화면에 `COMMON.DETAIL` 같은 키 원문을 그대로 띄운다. 실제로 그렇게 뜬 채
    /// 배포될 뻔했고, 브라우저로 눈으로 보기 전까지 아무 테스트도 잡지 못했다 —
    /// 렌더는 성공하기 때문이다(폴백이 키를 돌려준다).
    ///
    /// 반대 방향(쓰이지 않는 키)에는 게이트를 걸지 않는다(D-252): 오탐이 압도적이고 해롭지도 않다.
    /// 이쪽은 비대칭이 반대다 — 오탐이 거의 없고, 놓치면 사용자 화면에 바로 드러난다.
    #[test]
    fn templates_never_reference_a_missing_key() {
        let cat = CATALOGS.get("ko").expect("ko 카탈로그");
        let root = format!("{}/../../templates", env!("CARGO_MANIFEST_DIR"));
        let mut offenders: Vec<String> = Vec::new();
        scan_keys(&root, cat, &mut offenders);
        assert!(
            offenders.is_empty(),
            "카탈로그에 없는 키를 부르는 곳 {}건 — 화면에 키 원문이 그대로 뜬다:\n{}",
            offenders.len(),
            offenders.join("\n")
        );
    }

    fn scan_keys(dir: &str, cat: &std::collections::HashMap<String, String>, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                scan_keys(path.to_str().unwrap_or(""), cat, out);
                continue;
            }
            if path.extension().and_then(|x| x.to_str()) != Some("html") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            for (i, line) in text.lines().enumerate() {
                let mut rest = line;
                while let Some(p) = rest.find("t(key=\"") {
                    rest = &rest[p + 7..];
                    let Some(end) = rest.find('"') else { break };
                    let key = &rest[..end];
                    // 뒤에 `~` 가 오면 런타임 조립 키다(`"social.kind." ~ a.kind`).
                    // 그 경우 접두사로 시작하는 키가 하나라도 있으면 통과시킨다.
                    let after = rest[end + 1..].trim_start();
                    let ok = if after.starts_with('~') {
                        cat.keys().any(|k| k.starts_with(key))
                    } else {
                        cat.contains_key(key)
                    };
                    if !ok {
                        out.push(format!("{}:{}: {}", path.display(), i + 1, key));
                    }
                    rest = &rest[end + 1..];
                }
            }
        }
    }

    /// 템플릿 한글 재유입 게이트 (D-093) — UI 문구는 카탈로그 키로만 쓴다.
    /// 주석(`{#`/`/*`/`//`)과 정책 예외(에러 페이지 예시 데이터 등)를 제외한 라인에
    /// 한글이 남아 있으면 실패한다. 새 화면은 처음부터 t() 키로 작성할 것 (I18N.md).
    #[test]
    fn templates_have_no_hardcoded_korean() {
        let root = format!("{}/../..", env!("CARGO_MANIFEST_DIR"));
        let mut offenders: Vec<String> = Vec::new();
        // 게이트 범위에 **themes/** 도 포함한다 (D-155) — 테마 패키지 템플릿도 사용자가 보는
        // 화면이고 헤더의 언어 스위처가 함께 동작한다. 예전에는 여기만 빠져 있어
        // `themes/jobs` 상세가 ko 로 굳어 있었다.
        for dir in ["templates", "skins", "themes"] {
            scan_dir(&format!("{root}/{dir}"), &mut offenders);
        }
        assert!(
            offenders.is_empty(),
            "템플릿에 하드코딩 한글 {}건 — i18n 카탈로그 키로 추출하세요 (docs/I18N.md):\n{}",
            offenders.len(),
            offenders.join("\n")
        );
    }

    fn scan_dir(dir: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                scan_dir(path.to_str().unwrap_or(""), out);
                continue;
            }
            if path.extension().and_then(|x| x.to_str()) != Some("html") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let mut in_block_comment = false; // {# .. #} / /* .. */ 블록 주석 추적(개행 포함)
            // `i18n-ok:` 마커가 있는 줄은 정책 예외로 넘긴다 (D-155).
            // **사유를 함께 적는 것이 규약** — 표시 문구가 아니라 시드 데이터와의 비교 등
            // I18N.md 예외표에 해당하는 경우만. 마커는 원문(주석 포함)에서 찾는다.
            let mut in_pre = false; // <pre> 코드 예시(샘플 데이터)는 정책상 제외 (I18N.md)
            for (i, line) in text.lines().enumerate() {
                let mut l = line.to_string();
                if in_pre {
                    if l.contains("</pre>") {
                        in_pre = false;
                    }
                    continue;
                }
                if l.contains("<pre") && !l.contains("</pre>") {
                    in_pre = true;
                    l = l[..l.find("<pre").unwrap()].to_string();
                } else if let (Some(s), Some(_)) = (l.find("<pre"), l.find("</pre>")) {
                    // 한 줄짜리 <pre>...</pre>는 통째로 제외
                    let tail_start = l.find("</pre>").unwrap() + 6;
                    l = format!("{}{}", &l[..s], &l[tail_start..]);
                }
                if in_block_comment {
                    if let Some(p) = l.find("#}").or_else(|| l.find("*/")) {
                        l = l[p + 2..].to_string();
                        in_block_comment = false;
                    } else {
                        continue;
                    }
                }
                // 같은 줄에서 열리는 주석 제거(닫히지 않으면 블록 모드 진입)
                for (open, close) in [("{#", "#}"), ("/*", "*/")] {
                    while let Some(s) = l.find(open) {
                        match l[s..].find(close) {
                            Some(e2) => l = format!("{}{}", &l[..s], &l[s + e2 + 2..]),
                            None => {
                                l = l[..s].to_string();
                                in_block_comment = true;
                                break;
                            }
                        }
                    }
                }
                // 라인 주석(// — JS) 이후 무시. URL(://)의 //는 제외.
                if let Some(p) = l.find("//").filter(|p| *p == 0 || !l[..*p].ends_with(':')) {
                    l = l[..p].to_string();
                }
                if line.contains("i18n-ok") {
                    continue;
                }
                if l.chars().any(|c| ('\u{ac00}'..='\u{d7a3}').contains(&c)) {
                    out.push(format!("{}:{}: {}", path.display(), i + 1, l.trim()));
                }
            }
        }
    }

    /// `<html lang>` 고정 게이트 (D-138).
    ///
    /// 한글 게이트는 **한글 코드포인트**만 보므로 ASCII 인 `lang="ko"` 를 못 잡는다.
    /// 그래서 본문은 번역되는데 lang 속성만 ko 로 남아, 스크린리더가 영어 본문을 한국어로 읽었다
    /// (헤드리스 트랙 B 는 `<html lang={lang}>` 로 이미 동적이었다 — 서버 렌더만 뒤처져 있었다).
    #[test]
    fn html_lang_attribute_is_not_hardcoded() {
        let root = format!("{}/../..", env!("CARGO_MANIFEST_DIR"));
        let mut offenders: Vec<String> = Vec::new();
        for dir in ["templates", "skins", "themes"] {
            scan_html_lang(&format!("{root}/{dir}"), &mut offenders);
        }
        assert!(
            offenders.is_empty(),
            "`<html lang>` 이 고정된 템플릿 {}건 — `{{{{ lang }}}}` 로 렌더하세요:\n{}",
            offenders.len(),
            offenders.join("\n")
        );
    }

    /// `<html lang="xx">` 처럼 **리터럴로 고정된** lang 속성을 찾는다(`{{ lang }}` 은 통과).
    fn scan_html_lang(dir: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                scan_html_lang(path.to_str().unwrap_or(""), out);
                continue;
            }
            if path.extension().and_then(|x| x.to_str()) != Some("html") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            for (i, line) in text.lines().enumerate() {
                let Some(p) = line.find("<html") else { continue };
                let rest = &line[p..];
                let Some(lp) = rest.find("lang=") else { continue };
                let val = &rest[lp + 5..];
                // 값이 템플릿 표현식이면 통과, 리터럴이면 위반
                if !val.trim_start_matches(['"', '\'']).starts_with("{{") {
                    out.push(format!("{}:{}: {}", path.display(), i + 1, line.trim()));
                }
            }
        }
    }

    /// 핸들러 한글 재유입 게이트 (D-093 후속) — 사용자 응답/플래시 싱크에 한글 리터럴이 남으면 실패.
    /// UI 문구는 카탈로그 키(`i18n::translate`)로만 낸다. 싱크 토큰(`.insert(`·`render_box`·
    /// `json_error`·`err(`·`StatusCode::`)이 있는 줄에 한글이 있으면 사용자에게 그대로 노출된다.
    /// DB 쓰기(`Set(`/`points::give`/SQL)·AI 프롬프트·tracing·anyhow·API(영어화)는 이 토큰과
    /// 겹치지 않아 자연히 제외된다. 멀티라인 호출은 못 잡는 휴리스틱임 — 새 코드는 단일 줄로 쓸 것 (I18N.md).
    #[test]
    fn handler_response_sinks_have_no_hardcoded_korean() {
        // 스캔 루트는 **src 전체** (D-138). 예전에는 `src/handlers`만 봐서
        // `error.rs`(모든 미처리 `?` 전파) · `security/csrf.rs`(403) · `security/waf.rs`(차단) ·
        // `lib.rs`(삭제 이미지 안내)의 한글이 **원천적으로 스캔 대상 밖**이었다.
        // 하필 전부 사용자가 매일 보는 경로였다 — 게이트가 못 보는 곳에 결함이 모인다.
        let root = format!("{}/src", env!("CARGO_MANIFEST_DIR"));
        let mut offenders: Vec<String> = Vec::new();
        scan_rs_sinks(&root, &mut offenders);
        assert!(
            offenders.is_empty(),
            "핸들러 응답/플래시 싱크에 하드코딩 한글 {}건 — i18n 카탈로그 키로 추출하세요 (docs/I18N.md):\n{}",
            offenders.len(),
            offenders.join("\n")
        );
    }

    fn scan_rs_sinks(dir: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                scan_rs_sinks(path.to_str().unwrap_or(""), out);
                continue;
            }
            if path.extension().and_then(|x| x.to_str()) != Some("rs") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            for (i, line) in text.lines().enumerate() {
                // 테스트 모듈 진입 후로는 검사 중단(테스트 픽스처의 한글은 허용).
                if line.contains("#[cfg(test)]") || line.trim_start().starts_with("mod tests") {
                    break;
                }
                // 줄 주석(// — URL의 :// 제외) 제거.
                let mut l = line;
                if let Some(p) = l.find("//") {
                    if p == 0 || !l[..p].ends_with(':') {
                        l = &l[..p];
                    }
                }
                // `err(`는 헬퍼 호출만 — `map_err(` 같은 접미 매칭 방지(앞이 식별자 문자면 제외).
                let err_call = l.match_indices("err(").any(|(p, _)| {
                    p == 0 || !matches!(l.as_bytes()[p - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_')
                });
                let is_sink = l.contains(".insert(")
                    || l.contains("render_box")
                    || l.contains("json_error")
                    || err_call
                    || l.contains("StatusCode::");
                if !is_sink {
                    continue;
                }
                // 싱크 줄의 식별자는 ASCII뿐이므로, 남은 한글은 문자열 리터럴이다.
                if l.chars().any(|c| ('\u{ac00}'..='\u{d7a3}').contains(&c)) {
                    out.push(format!("{}:{}: {}", path.display(), i + 1, l.trim()));
                }
            }
        }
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

#[cfg(test)]
mod overlay_tests {
    use super::*;

    /// 조회 우선순위 — 순수 함수 수준에서 못박는다 (D-146).
    ///
    /// **전역 `OVERLAY` 는 건드리지 않는다.** 예전에는 여기서 `OVERLAY` 에 `nav.home` 을 넣었다가
    /// 지웠는데, 그 짧은 창에 병렬로 돌던 `translate_falls_back_lang_then_default_then_key` 가
    /// 같은 키를 읽어 간헐적으로 깨졌다. 규칙 검증에 전역 상태가 필요하지 않다.
    #[test]
    fn overlay_is_consulted_before_core_catalog() {
        let overlay = |lang: &str, key: &str| match (lang, key) {
            ("ko", "nav.home") => Some("우리집".to_string()),
            ("en", "only.in.overlay") => Some("Overlay only".to_string()),
            _ => None,
        };
        let core = |lang: &str, key: &str| match (lang, key) {
            ("ko", "nav.home") => Some("홈".to_string()),
            ("ko", "nav.login") => Some("로그인".to_string()),
            ("en", "nav.login") => Some("Log in".to_string()),
            _ => None,
        };

        // 오버레이가 코어를 덮어쓴다
        assert_eq!(lookup_chain("ko", "nav.home", overlay, core), "우리집");
        // 오버레이에 없는 키는 코어로
        assert_eq!(lookup_chain("en", "nav.login", overlay, core), "Log in");
        // 요청 언어에 아무것도 없으면 기본 언어(ko)로 — 오버레이가 코어보다 먼저
        assert_eq!(lookup_chain("ja", "nav.home", overlay, core), "우리집");
        assert_eq!(lookup_chain("ja", "nav.login", overlay, core), "로그인");
        // 코어에 아예 없어도 오버레이만으로 번역된다(파생 사이트 전용 문구)
        assert_eq!(lookup_chain("en", "only.in.overlay", overlay, core), "Overlay only");
        // 아무 데도 없으면 키 원문(누락 가시화)
        assert_eq!(lookup_chain("ko", "__missing__", overlay, core), "__missing__");
    }

    /// 배선 검증 — 전역 오버레이에 넣은 값이 `translate` 로 실제로 나오는가.
    ///
    /// **코어 카탈로그에 없는 전용 키만** 쓴다. 다른 테스트가 읽는 키를 건드리지 않으므로
    /// 병렬 실행에 안전하고, 끝나고 지우지 않아도 아무에게도 영향이 없다.
    #[test]
    fn global_overlay_is_wired_into_translate() {
        const PROBE: &str = "__overlay_probe__.only_used_here";
        assert_eq!(translate("ko", PROBE), PROBE, "코어에 없는 키는 원문 그대로");
        if let Ok(mut w) = OVERLAY.write() {
            w.entry("ko".into()).or_default().insert(PROBE.into(), "덮어쓴 값".into());
        }
        assert_eq!(translate("ko", PROBE), "덮어쓴 값", "오버레이가 translate 에 연결돼 있어야 한다");
        // 미지원 언어도 기본 언어 오버레이로 폴백한다
        assert_eq!(translate("xx", PROBE), "덮어쓴 값");
    }
}
