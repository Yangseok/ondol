//! 요청 파이프라인 미들웨어 (D-159 분해) — `handlers/mod.rs`에서 갈라져 나왔다.
//!
//! 방문 기록(D-021/D-029) · 언어 자동 감지(D-096) · 업로드 총량 가드(D-098).
//! 셋 다 **핸들러 이전 단계**에서만 얻을 수 있는 것(헤더·접속 주소·본문 크기)을 다룬다 —
//! `page_context` 가 아니라 미들웨어인 이유가 그것이다.
//! 계층 순서와 각 계층의 역할은 `docs/LIFECYCLE.html` 참고.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tower_sessions::Session;

use crate::error::Result;
use crate::AppState;

use super::context::UI_LANG_KEY;
use super::errors::error_page_html;

tokio::task_local! {
    /// 처리 중인 요청의 경로 (D-236). **헤더의 "지금 여기" 표시 전용**이다 —
    /// 권한·라우팅 판단에 쓰지 않는다(그건 추출자와 라우터의 일이다).
    static REQUEST_PATH: String;
}

/// 요청 경로를 태스크 로컬에 실어 두는 미들웨어 (D-236).
///
/// `page_context` 는 요청을 받지 않는다 — 코어에서만 110곳이 부르는 함수라 시그니처에
/// 경로를 하나 더 얹으면 그 110곳과 파생 사이트가 전부 따라 바뀐다. 메뉴 하이라이트 하나에
/// 치를 값이 아니라서, 요청 수명 동안만 사는 태스크 로컬로 건넨다.
pub async fn track_request_path(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = request.uri().path().to_string();
    REQUEST_PATH.scope(path, next.run(request)).await
}

/// 현재 요청 경로 — 미들웨어 밖(백그라운드 워커·단위 테스트)에서는 빈 문자열.
pub fn current_request_path() -> String {
    REQUEST_PATH.try_with(|p| p.clone()).unwrap_or_default()
}

/// 관리자 화면을 연 비로그인 요청은 **로그인 화면으로** 보낸다 (D-289).
///
/// 가드 추출기(`RequireCap`·`Staff`·`AdminEntry`…)는 "권한 없음"을 전부 홈으로 돌린다. 로그인한
/// 회원에게는 맞지만, 아직 로그인하지 않은 운영자가 `/admin` 을 치면 홈만 보이고 로그인 창이
/// 안 떠서 길을 잃는다. 가드 다섯 개와 `require_cap` 을 각각 고치면 하나를 빠뜨리기 쉽고,
/// 관리 라우트는 여러 모듈에 흩어져 있어서 **경로 접두사로 한 곳에서** 거른다.
/// 로그인한 회원의 권한 판정은 여전히 가드의 몫이다 — 여기서는 "누구인지 모름"만 다룬다.
pub async fn admin_login_gate(
    session: Session,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if is_admin_page(request.method(), request.uri().path())
        && session.get::<i64>("user_id").await.ok().flatten().is_none()
    {
        let back = request
            .uri()
            .path_and_query()
            .map(|pq| pq.as_str().to_string())
            .unwrap_or_else(|| "/admin".into());
        return axum::response::Redirect::to(&login_url(&back)).into_response();
    }
    next.run(request).await
}

/// 돌아갈 곳을 담은 로그인 주소 (D-295). 세션이 아니라 **주소에** 담는 이유: 탭이 여러 개면 세션 한 칸을
/// 서로 덮어써, 먼저 로그인한 탭이 값을 가져가고 나머지 탭은 목적지를 잃는다. 주소는 탭마다 따로 산다.
pub fn login_url(back: &str) -> String {
    format!(
        "/login?next={}",
        percent_encoding::utf8_percent_encode(back, percent_encoding::NON_ALPHANUMERIC)
    )
}

/// 로그인 화면으로 돌릴 관리자 **화면** 요청인가 — GET 만. POST 는 폼을 잃으므로 가드에 맡긴다.
pub fn is_admin_page(method: &axum::http::Method, path: &str) -> bool {
    method == axum::http::Method::GET && (path == "/admin" || path.starts_with("/admin/"))
}

/// 로그인 성공 뒤 갈 곳 (D-289, D-295). OAuth 동의 화면(D-057)이 우선이고, 그다음이 로그인 전에
/// 열려던 화면(`next`)이다. 둘 다 **이 사이트 안의 경로**만 받는다 — 외부 주소로 보내는 오픈
/// 리다이렉트를 막는다(`//evil.com`, `/\\evil.com` 은 브라우저가 외부로 해석한다).
pub fn login_destination(oauth_return: Option<&str>, login_return: Option<&str>) -> String {
    if let Some(r) = oauth_return.filter(|r| r.starts_with("/oauth/authorize")) {
        return r.to_string();
    }
    match login_return {
        Some(r) if r.starts_with('/') && !r.starts_with("//") && !r.starts_with("/\\") => r.to_string(),
        _ => "/".to_string(),
    }
}

/// 방문자 기록 미들웨어 (D-021, 상세 기록은 D-029): 세션당 하루 1회,
/// IP(신뢰 프록시면 XFF 복원)/브라우저(User-Agent)/유입경로(Referer)를 함께 남긴다.
/// page_context가 아닌 미들웨어인 이유: 헤더와 접속 주소는 요청 단계에서만 접근 가능.
pub async fn visitor_track(
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    session: Session,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = request.uri().path();
    let is_page = request.method() == axum::http::Method::GET
        && !["/static", "/uploads", "/health", "/metrics", "/favicon", "/rss", "/sitemap"]
            .iter()
            .any(|p| path.starts_with(p));
    if is_page {
        // 기록 실패가 페이지 응답을 막으면 안 되므로 오류는 무시
        let _ = record_visit(&state, &session, addr.ip(), request.headers()).await;
    }
    next.run(request).await
}

/// Accept-Language 자동 감지 (D-096) — 세션에 언어 선택이 없는 **첫 방문**에만, 브라우저
/// 선호 언어가 지원 언어(사이트 기본과 다른)면 세션에 고정한다. 이후 요청은 세션이 언어를
/// 몰기 때문에 캐시 안전(쿠키로 구분)하고, 수동 전환(`/lang/{code}`)이 항상 우선한다.
/// 정적/헬스/전환 경로는 건너뛴다(불필요한 세션 생성 방지). 세션 레이어 안쪽에 배치.
pub async fn detect_lang(
    axum::extract::State(state): axum::extract::State<AppState>,
    session: Session,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = request.uri().path();
    let skip = ["/static", "/uploads", "/health", "/metrics", "/favicon", "/lang/", "/api/"]
        .iter()
        .any(|p| path.starts_with(p));
    if !skip
        && session.get::<String>(UI_LANG_KEY).await.ok().flatten().is_none()
    {
        if let Some(al) = request
            .headers()
            .get(axum::http::header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
        {
            if let Some(lang) = pick_accept_language(al, &state.config.default_lang) {
                let _ = session.insert(UI_LANG_KEY, &lang).await;
            }
        }
    }
    next.run(request).await
}

/// Accept-Language 헤더에서 **지원하는 최우선 언어**를 고른다 (D-096, 고침 D-242).
///
/// 고른 것이 사이트 기본과 같으면 None — 세션에 쓸 것이 없다(`ui_lang`이 기본으로 폴백한다).
/// q 가중치 내림차순, 동률은 헤더 표기 순서. `en-US` 같은 지역 태그는 기본 서브태그(`en`)로 매칭.
///
/// **"고르는 것"과 "기본과 다른 것"은 다른 조건이다.** 예전에는 한 줄에 섞여 있어
/// (`base != default && avail.contains(base)`) 최우선 언어가 기본과 같으면 **건너뛰고 그다음을**
/// 골랐다. 한국어 브라우저(`ko-KR,ko;q=0.9,en-US;q=0.8,en;q=0.7`)가 `DEFAULT_LANG=ko` 사이트에
/// 처음 오면 ko 두 개를 지나쳐 **en 이 세션에 박혔다** — 국내향 사이트에서 가장 흔한 조합이다.
pub fn pick_accept_language(header: &str, default: &str) -> Option<String> {
    let avail = crate::i18n::available();
    let mut items: Vec<(f32, usize, String)> = header
        .split(',')
        .enumerate()
        .filter_map(|(i, part)| {
            let mut it = part.split(';');
            let tag = it.next()?.trim().to_lowercase();
            if tag.is_empty() || tag == "*" {
                return None;
            }
            let base = tag.split('-').next().unwrap_or(&tag).to_string();
            let q = it
                .find_map(|p| p.trim().strip_prefix("q=").and_then(|v| v.parse::<f32>().ok()))
                .unwrap_or(1.0);
            Some((q, i, base))
        })
        .collect();
    items.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    items
        .into_iter()
        .map(|(_, _, base)| base)
        // ① 방문자가 원하는 것 중 우리가 줄 수 있는 첫 번째
        .find(|base| avail.contains(base))
        // ② 그게 기본과 같으면 저장할 이유가 없다
        .filter(|base| base != default)
}

async fn record_visit(
    state: &AppState,
    session: &Session,
    peer: std::net::IpAddr,
    headers: &axum::http::HeaderMap,
) -> Result<()> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let marked: Option<String> = session.get("visit_mark").await?;
    if marked.as_deref() == Some(today.as_str()) {
        return Ok(());
    }
    let visitor_id: String = match session.get::<String>("visitor_id").await? {
        Some(v) => v,
        None => {
            let v = uuid::Uuid::new_v4().to_string();
            session.insert("visitor_id", &v).await?;
            v
        }
    };
    let header_str = |name: axum::http::header::HeaderName| -> String {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .chars()
            .take(300)
            .collect()
    };
    let ip = crate::security::client_ip(&state.config, peer, headers).to_string();
    sqlx::query(
        r#"INSERT INTO visitor_log (visit_date, visitor_key, ip, user_agent, referer)
           VALUES (CURRENT_DATE, $1, $2, $3, $4) ON CONFLICT DO NOTHING"#,
    )
    .bind(&visitor_id)
    .bind(&ip)
    .bind(header_str(axum::http::header::USER_AGENT))
    .bind(header_str(axum::http::header::REFERER))
    .execute(&state.pool)
    .await?;
    session.insert("visit_mark", &today).await?;
    Ok(())
}

/// 업로드 총 용량 초과를 **전역에서 우아하게** 처리 (D-098) — 톰캣 maxSwallowSize + @ControllerAdvice 대응.
/// Content-Length가 한도를 넘으면 남은 본문을 **한도의 2배까지 삼켜(drain)** 연결을 정상 종료한 뒤
/// 친절한 413 안내를 준다(연결 리셋 방지). 그 이상은 부분 소비 후 응답(abuse — 리셋 감수).
/// 실제 허용 한도는 여전히 `MAX_UPLOAD_MB` — 2배는 "우아하게 거부하려 읽는" 창(swallow)일 뿐 허용치가 아니다.
/// 브라우저 실사용은 base.html 전역 클라이언트 가드가 먼저 막고, 이건 JS 미동작·API 클라이언트용 backstop.
pub async fn upload_limit_guard(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let limit = state.config.max_body_bytes();
    let over = request
        .headers()
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
        .map(|cl| cl > limit)
        .unwrap_or(false);
    if !over {
        return next.run(request).await;
    }
    let is_api = request.uri().path().starts_with("/api/");
    // 남은 본문을 한도의 2배까지 삼켜 연결을 정상 종료 → 클라이언트가 리셋 대신 응답을 받는다.
    let _ = axum::body::to_bytes(request.into_body(), limit.saturating_mul(2)).await;
    let mb = state.config.max_upload_mb;
    if is_api {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            axum::Json(serde_json::json!({
                "error": { "code": "payload_too_large", "message": format!("Upload too large — up to {mb} MB.") }
            })),
        )
            .into_response();
    }
    let msg = crate::i18n::translate(&state.config.default_lang, "post.total_too_big")
        .replace("{mb}", &mb.to_string());
    error_page_html(&state, StatusCode::PAYLOAD_TOO_LARGE, &msg)
}

#[cfg(test)]
mod tests {
    use super::{is_admin_page, login_destination, login_url, pick_accept_language};

    #[test]
    fn the_return_path_travels_in_the_login_url() {
        assert_eq!(login_url("/admin/boards?page=2"), "/login?next=%2Fadmin%2Fboards%3Fpage%3D2");
    }
    use axum::http::Method;

    #[test]
    fn only_admin_screens_are_sent_to_login() {
        assert!(is_admin_page(&Method::GET, "/admin"));
        assert!(is_admin_page(&Method::GET, "/admin/boards"));
        // POST 는 폼 본문을 잃으므로 가드가 처리한다.
        assert!(!is_admin_page(&Method::POST, "/admin/boards"));
        // 접두사만 같은 다른 경로는 건드리지 않는다.
        assert!(!is_admin_page(&Method::GET, "/administrator"));
        assert!(!is_admin_page(&Method::GET, "/board/admin"));
    }

    #[test]
    fn login_returns_to_the_page_it_came_from() {
        assert_eq!(login_destination(None, Some("/admin/boards?page=2")), "/admin/boards?page=2");
        assert_eq!(login_destination(None, None), "/");
        // OAuth 동의 화면이 우선한다 (D-057).
        assert_eq!(
            login_destination(Some("/oauth/authorize?x=1"), Some("/admin")),
            "/oauth/authorize?x=1"
        );
        // OAuth 값이 엉뚱하면 무시하고 다음 후보로.
        assert_eq!(login_destination(Some("https://evil.com"), Some("/admin")), "/admin");
    }

    #[test]
    fn login_return_never_leaves_the_site() {
        for bad in ["//evil.com", "/\\evil.com", "https://evil.com", "evil.com", ""] {
            assert_eq!(login_destination(None, Some(bad)), "/", "{bad}");
        }
    }

    #[test]
    fn accept_language_picks_supported_non_default() {
        // 기본 en일 때: 브라우저가 ja 최우선 → ja 선택.
        assert_eq!(pick_accept_language("ja,en-US;q=0.9,en;q=0.8", "en"), Some("ja".into()));
        // 지역 태그(ko-KR)도 기본 서브태그(ko)로 매칭.
        assert_eq!(pick_accept_language("ko-KR,ko;q=0.9", "en"), Some("ko".into()));
        // 최우선이 미지원(fr)이면 다음 지원 언어(ja)로.
        assert_eq!(pick_accept_language("fr,ja;q=0.7", "en"), Some("ja".into()));
        // 최우선이 기본과 같으면 **그것으로 끝난다** — 아래 순위를 뒤지지 않는다 (D-242).
        // 방문자가 1순위로 고른 언어를 사이트가 제공하는데 2순위를 주는 것은 틀린 답이다.
        assert_eq!(pick_accept_language("en;q=1.0,ja;q=0.5", "en"), None);
        // 선호가 기본과 같으면 None(세션 쓰기 불필요, ui_lang이 기본으로 폴백).
        assert_eq!(pick_accept_language("en-US,en;q=0.9", "en"), None);
        // 지원 언어 없음 → None.
        assert_eq!(pick_accept_language("fr,de;q=0.8", "en"), None);
        // 빈/와일드카드 → None.
        assert_eq!(pick_accept_language("*", "en"), None);
        assert_eq!(pick_accept_language("", "en"), None);
    }

    /// 실제로 밟은 조합 (D-242) — 국내향 사이트에서 가장 흔하다.
    ///
    /// 크롬 한국어가 보내는 헤더는 ko 뒤에 **en 이 항상 따라온다.** 예전 구현은
    /// "기본과 다른 최우선"을 골라서 ko 두 개를 지나쳐 en 을 세션에 박았고,
    /// `.env DEFAULT_LANG=ko` 인 사이트의 첫 화면이 영어로 떴다. 한 번 박히면 세션이
    /// 살아 있는 동안 계속 영어라, 언어 스위처를 누르기 전엔 되돌아오지 않는다.
    #[test]
    fn korean_browser_on_a_korean_site_stays_korean() {
        const CHROME_KO: &str = "ko-KR,ko;q=0.9,en-US;q=0.8,en;q=0.7";
        assert_eq!(pick_accept_language(CHROME_KO, "ko"), None, "ko 사이트는 그대로 ko");
        // 같은 브라우저가 en 사이트에 오면 ko 로 전환된다 — 이쪽은 원래 의도대로다
        assert_eq!(pick_accept_language(CHROME_KO, "en"), Some("ko".into()));
        // 일본어 브라우저도 같은 모양이다
        const CHROME_JA: &str = "ja,en-US;q=0.9,en;q=0.8";
        assert_eq!(pick_accept_language(CHROME_JA, "ja"), None);
        assert_eq!(pick_accept_language(CHROME_JA, "ko"), Some("ja".into()));
    }

    // 금칙어 매처 테스트는 domain/classify.rs로 이전(D-136 Phase 1).
}
