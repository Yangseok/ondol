pub mod admin;
pub mod ai;
pub mod api;
pub mod appearance;
pub mod books;
pub mod comment;
pub mod faq;
pub mod feed;
pub mod files;
pub mod guard;
pub mod home;
pub mod inquiry;
pub mod message;
pub mod notification;
pub mod page;
pub mod pay;
pub mod poll;
pub mod reserve;
pub mod post;
pub mod search;
pub mod setup;
pub mod shop;
pub mod social;
pub mod studio;
pub mod upload;
pub mod user;
pub mod wiki;

use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder};
use serde::Serialize;
use tera::Context;
use tower_sessions::Session;

use crate::auth::CurrentUser;
use crate::entities::{menus, messages, notifications, site_settings};
use crate::error::Result;
use crate::security::CSRF_KEY;
use crate::AppState;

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

/// Accept-Language 헤더에서 **지원하며 사이트 기본과 다른** 최우선 언어를 고른다 (D-096).
/// 기본과 같거나 지원 밖이면 None(세션 쓰기 불필요 — `ui_lang`이 기본으로 폴백). q 가중치 내림차순,
/// 동률은 헤더 표기 순서. `en-US` 같은 지역 태그는 기본 서브태그(`en`)로 매칭.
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
        .find(|base| base != default && avail.contains(base))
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

/// LB 헬스체크용 (D-025): DB까지 확인해 인스턴스 투입 가능 여부를 판단한다
pub async fn health(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    match sqlx::query("SELECT 1").execute(&state.pool).await {
        Ok(_) => (axum::http::StatusCode::OK, "ok").into_response(),
        Err(_) => (axum::http::StatusCode::SERVICE_UNAVAILABLE, "db unavailable").into_response(),
    }
}

/// `GET /metrics` (D-123) — Prometheus 텍스트 지표. `METRICS_ENABLED=1`일 때만 노출(기본 404).
/// 내부 지표라 켤 때는 프록시에서 모니터링 호스트만 접근하도록 제한 권장.
pub async fn metrics(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if !state.config.metrics_enabled {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    }
    match crate::observability::render() {
        Some(body) => (
            axum::http::StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")],
            body,
        )
            .into_response(),
        None => axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// 사이트 환경설정 (site_settings 테이블, 기본값 보장)
#[derive(Serialize)]
pub struct SiteInfo {
    pub name: String,
    pub description: String,
    pub footer: String,
    pub theme: String,
    /// 검색엔진 사이트 인증 메타 (D-041) — 비면 렌더 안 함
    pub google_verification: String,
    pub naver_verification: String,
    /// 상단 공지 바 (D-063) — 비면 렌더 안 함
    pub announce: String,
    pub announce_link: String,
}

/// 모든 페이지 공통 컨텍스트: 현재 사용자, 메뉴, 테마, 알림 수, CSRF 토큰
/// 정적 자산 캐시 버스팅 버전 (D-051) — 프로세스 시작 시각. 재시작하면 값이 바뀌어
/// CSS/JS URL의 `?v=`가 갱신되고 브라우저가 새로 받는다.
pub fn asset_version() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_else(|_| "1".to_string())
    })
}

/// 헤더 트리 메뉴 노드 (D-050) — 최상위 + 1뎁스 서브메뉴
#[derive(Serialize)]
pub struct MenuNode {
    pub id: i64,
    pub title: String,
    pub url: String,
    pub children: Vec<MenuNode>,
}

fn node(m: &menus::Model) -> MenuNode {
    MenuNode { id: m.id, title: m.title.clone(), url: m.url.clone(), children: Vec::new() }
}

/// 평면 메뉴 목록(정렬 완료) → 2뎁스 트리. 부모 없는 항목은 최상위, parent_id가 가리키면 자식.
pub fn build_menu_tree(items: &[menus::Model]) -> Vec<MenuNode> {
    let mut tops: Vec<MenuNode> = items.iter().filter(|m| m.parent_id.is_none()).map(node).collect();
    for top in tops.iter_mut() {
        top.children = items
            .iter()
            .filter(|m| m.parent_id == Some(top.id))
            .map(node)
            .collect();
    }
    tops
}

/// 세션에 저장하는 UI 언어 키 (D-093). 전환은 `GET /lang/{code}`(handlers/user.rs).
pub const UI_LANG_KEY: &str = "ui_lang";

/// 현재 요청의 UI 언어 (D-093) — 세션 선택 > 사이트 기본(DEFAULT_LANG). 카탈로그가 있는
/// 언어만 유효. 핸들러가 얼럿 문구를 만들 때 `i18n::translate(&ui_lang(..), key)`로 쓴다.
pub async fn ui_lang(state: &AppState, session: &Session) -> String {
    session
        .get::<String>(UI_LANG_KEY)
        .await
        .ok()
        .flatten()
        .filter(|l| crate::i18n::available().contains(l))
        .unwrap_or_else(|| state.config.default_lang.clone())
}

pub async fn page_context(
    state: &AppState,
    session: &Session,
    user: &Option<CurrentUser>,
) -> Result<Context> {
    let mut ctx = Context::new();
    ctx.insert("user", user);

    // CSRF 토큰 발급 (D-016): 세션에 없으면 생성. 모든 POST 폼이 이 값을 함께 보낸다
    let csrf = match session.get::<String>(CSRF_KEY).await? {
        Some(t) => t,
        None => {
            let t = uuid::Uuid::new_v4().to_string();
            session.insert(CSRF_KEY, &t).await?;
            t
        }
    };
    ctx.insert("csrf_token", &csrf);
    // 업로드 총 용량 상한 — 전역 업로드 가드(base.html)가 어떤 폼이든 제출 전 검사에 쓴다 (D-098)
    ctx.insert("max_upload_mb", &state.config.max_upload_mb);

    let menu_list = menus::Entity::find()
        .order_by_asc(menus::Column::SortOrder)
        .order_by_asc(menus::Column::Id)
        .all(&state.db)
        .await?;
    ctx.insert("menus", &build_menu_tree(&menu_list));

    // 사이트 설정 일괄 로드 (이름/설명/푸터/테마)
    let settings: std::collections::HashMap<String, String> = site_settings::Entity::find()
        .all(&state.db)
        .await?
        .into_iter()
        .map(|s| (s.key, s.value))
        .collect();
    let get = |k: &str, d: &str| settings.get(k).cloned().unwrap_or_else(|| d.to_string());
    let mut site = SiteInfo {
        name: get("site_name", "Ondol"),
        description: get("site_description", ""),
        footer: get("footer_text", ""),
        theme: get("theme", "default"),
        google_verification: get("google_site_verification", ""),
        naver_verification: get("naver_site_verification", ""),
        announce: get("announce_text", ""),
        announce_link: get("announce_link", ""),
    };
    // 테마 CSS 경로 (D-066): 모든 테마가 패키지(themes/<id>/assets/style.css). 활성 테마 패키지가
    // 설치돼 있지 않으면(파생 사이트가 DB만 복제했거나 패키지를 외부에서 제거한 경우 등) default로
    // 정규화해 유령 테마가 노출되지 않게 한다.
    let theme_installed = |id: &str| {
        std::path::Path::new(&state.config.themes_dir)
            .join(id)
            .is_dir()
    };
    if site.theme != "default" && !theme_installed(&site.theme) {
        site.theme = "default".to_string();
    }
    ctx.insert("theme", &site.theme);
    let has_css = |id: &str| {
        std::path::Path::new(&state.config.themes_dir)
            .join(id)
            .join("assets")
            .join("style.css")
            .is_file()
    };
    let theme_css = if has_css(&site.theme) {
        format!("/themes/{}/assets/style.css", site.theme)
    } else {
        "/themes/default/assets/style.css".to_string()
    };
    ctx.insert("theme_css", &theme_css);
    ctx.insert("site", &site);
    // 전역 site_url (D-041) — OG/canonical/JSON-LD에서 절대 URL 구성에 사용
    ctx.insert("site_url", &state.config.site_url);
    ctx.insert("asset_version", asset_version()); // CSS 캐시 버스팅 (D-051)
    // 현재 UI 언어 (D-075/D-093) — 템플릿에서 {{ t(key=..., lang=lang) }} 로 번역 조회.
    // 세션 선택(GET /lang/{code}) > 사이트 기본 언어. langs는 헤더 전환기 렌더용.
    ctx.insert("lang", &ui_lang(state, session).await);
    ctx.insert("langs", &crate::i18n::available());

    let (unread, unread_msg) = match user {
        Some(u) => (
            notifications::Entity::find()
                .filter(notifications::Column::UserId.eq(u.id))
                .filter(notifications::Column::IsRead.eq(false))
                .count(&state.db)
                .await? as i64,
            messages::Entity::find()
                .filter(messages::Column::ReceiverId.eq(u.id))
                .filter(messages::Column::IsRead.eq(false))
                .count(&state.db)
                .await? as i64,
        ),
        None => (0, 0),
    };
    ctx.insert("unread_count", &unread);
    ctx.insert("unread_msg_count", &unread_msg);
    // AI 보조 활성 여부 — 관리자 + admin_assist 배정이 있을 때만 노출 (D-064/D-071, 관리자 전용).
    // 폼 위젯·/compose 링크 표시의 단일 기준. 백엔드 핸들러도 동일하게 관리자 게이팅한다.
    let is_admin = user.as_ref().map(|u| u.is_admin).unwrap_or(false);
    let ai_enabled = is_admin
        && crate::ai::resolve_preset(&state.pool, &state.config.app_secret, "admin_assist")
            .await
            .ok()
            .flatten()
            .is_some();
    ctx.insert("ai_enabled", &ai_enabled);

    Ok(ctx)
}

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
/// 기능을 요청. 라인 파싱(installed_packages와 동일 방식) + 경로별 프로세스 캐시(런타임 재설치 시 재기동 필요).
pub fn skin_features(state: &AppState, skin: &str) -> Vec<String> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, RwLock};
    static CACHE: LazyLock<RwLock<HashMap<String, Vec<String>>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    let path = format!("{}/{}/skin.toml", state.config.skins_dir, skin);
    if let Some(v) = CACHE.read().ok().and_then(|m| m.get(&path).cloned()) {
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
    if let Ok(mut m) = CACHE.write() {
        m.insert(path, feats.clone());
    }
    feats
}

/// 스킨이 특정 기능을 선언했는지 (D-097).
pub fn skin_has(state: &AppState, skin: &str, feature: &str) -> bool {
    skin_features(state, skin).iter().any(|f| f == feature)
}

// ── 에러 페이지 / 예외 처리 ──────────────────────────────
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

/// 상태코드 → 사람이 읽기 좋은 제목 (i18n 카탈로그 err.*, D-093).
/// 에러 페이지는 자기완결(세션 무의존) 노선이라 **사이트 기본 언어**로 번역한다.
fn status_title(lang: &str, code: StatusCode) -> String {
    let key = match code {
        StatusCode::NOT_FOUND => "err.404",
        StatusCode::FORBIDDEN => "err.403",
        StatusCode::UNAUTHORIZED => "err.401",
        StatusCode::BAD_REQUEST => "err.400",
        StatusCode::TOO_MANY_REQUESTS => "err.429",
        StatusCode::SERVICE_UNAVAILABLE => "err.503",
        _ if code.is_server_error() => "err.5xx",
        _ => "err.generic",
    };
    crate::i18n::translate(lang, key)
}

/// 자기완결 에러 페이지 HTML — DB/세션에 의존하지 않으므로 500/503에서도 안전하게 렌더된다.
fn error_page_html(state: &AppState, code: StatusCode, message: &str) -> Response {
    let title = status_title(&state.config.default_lang, code);
    let msg = if message.trim().is_empty() { title.as_str() } else { message.trim() };
    let mut ctx = Context::new();
    ctx.insert("code", &code.as_u16());
    ctx.insert("lang", &state.config.default_lang); // 자기완결 — 사이트 기본 언어로 t() 렌더 (D-093)
    ctx.insert("title", &title);
    ctx.insert("message", msg);
    match state.tera.load().render("error.html", &ctx) {
        Ok(html) => (code, Html(html)).into_response(),
        // 템플릿 렌더마저 실패하면 최소 HTML로 폴백
        Err(_) => (
            code,
            Html(format!("<!doctype html><meta charset=utf-8><h1>{} {}</h1>", code.as_u16(), title)),
        )
            .into_response(),
    }
}

/// 매칭되는 라우트가 없을 때(404). `/api/*`는 JSON, 그 외는 HTML 에러 페이지.
pub async fn not_found(
    axum::extract::State(state): axum::extract::State<AppState>,
    uri: axum::http::Uri,
) -> Response {
    if uri.path().starts_with("/api/") {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({
                "error": { "code": "not_found", "message": "Endpoint not found." }
            })),
        )
            .into_response();
    }
    error_page_html(
        &state,
        StatusCode::NOT_FOUND,
        &crate::i18n::translate(&state.config.default_lang, "err.404_detail"),
    )
}

/// 에러 응답(4xx/5xx)을 친절한 HTML 페이지로 변환하는 미들웨어(웹 한정).
/// `/api`·`/static`·`/uploads`, 이미 HTML인 응답, HTML을 원치 않는 클라이언트는 그대로 통과시킨다.
pub async fn error_page(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    use axum::http::header;
    let path = request.uri().path().to_string();
    let skip_path = path.starts_with("/api/")
        || path.starts_with("/static")
        || path.starts_with("/uploads");
    let wants_html = request
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|a| a.contains("text/html") || a.contains("*/*"))
        .unwrap_or(true);

    let res = next.run(request).await;
    let code = res.status();
    if skip_path || !wants_html || !(code.is_client_error() || code.is_server_error()) {
        return res;
    }
    // 핸들러가 이미 HTML(에러 화면 포함)을 렌더했다면 건드리지 않는다
    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|c| c.contains("text/html"))
        .unwrap_or(false);
    if is_html {
        return res;
    }
    // 평문 안전 메시지(AppError가 실은 message)를 꺼내 에러 페이지에 표시
    let (parts, body) = res.into_parts();
    let bytes = axum::body::to_bytes(body, 64 * 1024).await.unwrap_or_default();
    let msg = String::from_utf8_lossy(&bytes).to_string();
    error_page_html(&state, parts.status, &msg)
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

// ----- 관리자 목록 공통 페이지네이션 (D-043) -----

/// 관리자 목록 1쪽당 항목 수
pub const ADMIN_PER_PAGE: i64 = 30;

/// 페이지네이션 계산 결과 (템플릿 partials/pager.html에 그대로 전달)
#[derive(Serialize)]
pub struct Pager {
    pub page: i64,
    pub per_page: i64,
    pub total: i64,
    pub total_pages: i64,
    pub offset: i64,
    pub has_prev: bool,
    pub has_next: bool,
    pub prev: i64,
    pub next: i64,
    /// 현재 페이지 주변 번호 윈도(최대 5개) — 1,2,3,4,5 식 직접 이동용
    pub pages: Vec<i64>,
}

/// page는 1부터. 범위를 벗어나면 보정한다. SQL은 `LIMIT per_page OFFSET offset`로 사용.
pub fn paginate(page: i64, total: i64, per_page: i64) -> Pager {
    let total_pages = ((total + per_page - 1) / per_page).max(1);
    let page = page.clamp(1, total_pages);
    // 현재 페이지 중심 최대 5개 윈도 (끝에 닿으면 반대쪽으로 채워 항상 5개 유지)
    const WINDOW: i64 = 5;
    let end = (page + WINDOW / 2).min(total_pages);
    let start = (end - WINDOW + 1).max(1);
    let end = (start + WINDOW - 1).min(total_pages);
    Pager {
        page,
        per_page,
        total,
        total_pages,
        offset: (page - 1) * per_page,
        has_prev: page > 1,
        has_next: page < total_pages,
        prev: page - 1,
        next: page + 1,
        pages: (start..=end).collect(),
    }
}

/// 관리자 목록 공용 쿼리 파라미터 (페이지 + 키워드 검색)
#[derive(serde::Deserialize)]
pub struct ListQuery {
    pub page: Option<i64>,
    pub q: Option<String>,
}

#[cfg(test)]
mod pager_tests {
    use super::paginate;

    #[test]
    fn empty_is_single_page() {
        let p = paginate(1, 0, 30);
        assert_eq!((p.total_pages, p.offset, p.has_next, p.has_prev), (1, 0, false, false));
    }

    #[test]
    fn splits_and_clamps() {
        let p = paginate(1, 35, 30);
        assert_eq!((p.total_pages, p.offset, p.has_next), (2, 0, true));
        let p2 = paginate(2, 35, 30);
        assert_eq!((p2.offset, p2.has_prev, p2.has_next), (30, true, false));
        // 범위를 벗어난 page는 보정된다
        assert_eq!(paginate(99, 35, 30).page, 2);
        assert_eq!(paginate(0, 35, 30).page, 1);
    }

    #[test]
    fn number_window_is_at_most_five_and_slides() {
        // 총 10쪽: 3쪽 보면 1..5, 8쪽 보면 6..10, 끝에서도 5개 유지
        assert_eq!(paginate(1, 300, 30).pages, vec![1, 2, 3, 4, 5]);
        assert_eq!(paginate(3, 300, 30).pages, vec![1, 2, 3, 4, 5]);
        assert_eq!(paginate(8, 300, 30).pages, vec![6, 7, 8, 9, 10]);
        assert_eq!(paginate(10, 300, 30).pages, vec![6, 7, 8, 9, 10]);
        // 페이지가 5개 미만이면 있는 만큼만
        assert_eq!(paginate(1, 60, 30).pages, vec![1, 2]);
    }
}

// ----- Phase 4 공통 헬퍼 (D-021) -----

/// site_settings 단일 키 조회 (없으면 기본값)
pub async fn setting_value(state: &AppState, key: &str, default: &str) -> Result<String> {
    Ok(site_settings::Entity::find_by_id(key.to_string())
        .one(&state.db)
        .await?
        .map(|s| s.value)
        .unwrap_or_else(|| default.to_string()))
}

/// 금지어 검사: 걸린 단어를 돌려준다 (대소문자 무시)
pub fn find_banned_word(banned_csv: &str, texts: &[&str]) -> Option<String> {
    for word in banned_csv.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let lower = word.to_lowercase();
        if texts.iter().any(|t| t.to_lowercase().contains(&lower)) {
            return Some(word.to_string());
        }
    }
    None
}

/// 도배 방지: 마지막 글/댓글 작성 후 설정 간격이 지났는지 (true = 작성 가능)
pub async fn check_write_interval(state: &AppState, session: &Session) -> Result<bool> {
    let interval: i64 = setting_value(state, "write_interval_sec", "30")
        .await?
        .parse()
        .unwrap_or(30);
    if interval <= 0 {
        return Ok(true);
    }
    let last: Option<i64> = session.get("last_write_at").await?;
    let now = chrono::Utc::now().timestamp();
    Ok(last.map(|l| now - l >= interval).unwrap_or(true))
}

pub async fn mark_write(session: &Session) -> Result<()> {
    session
        .insert("last_write_at", chrono::Utc::now().timestamp())
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{find_banned_word, pick_accept_language};

    #[test]
    fn accept_language_picks_supported_non_default() {
        // 기본 en일 때: 브라우저가 ja 최우선 → ja 선택.
        assert_eq!(pick_accept_language("ja,en-US;q=0.9,en;q=0.8", "en"), Some("ja".into()));
        // 지역 태그(ko-KR)도 기본 서브태그(ko)로 매칭.
        assert_eq!(pick_accept_language("ko-KR,ko;q=0.9", "en"), Some("ko".into()));
        // 최우선이 미지원(fr)이면 다음 지원 언어(ja)로.
        assert_eq!(pick_accept_language("fr,ja;q=0.7", "en"), Some("ja".into()));
        // q 가중치 내림차순: en이 q=1이라도 기본과 같으면 건너뛰고 ja 선택.
        assert_eq!(pick_accept_language("en;q=1.0,ja;q=0.5", "en"), Some("ja".into()));
        // 선호가 기본과 같으면 None(세션 쓰기 불필요, ui_lang이 기본으로 폴백).
        assert_eq!(pick_accept_language("en-US,en;q=0.9", "en"), None);
        // 지원 언어 없음 → None.
        assert_eq!(pick_accept_language("fr,de;q=0.8", "en"), None);
        // 빈/와일드카드 → None.
        assert_eq!(pick_accept_language("*", "en"), None);
        assert_eq!(pick_accept_language("", "en"), None);
    }

    #[test]
    fn detects_banned_word_case_insensitive() {
        assert_eq!(
            find_banned_word("스팸,광고", &["이건 광고입니다"]),
            Some("광고".to_string())
        );
        assert_eq!(
            find_banned_word("Spam", &["this is SPAM!"]),
            Some("Spam".to_string())
        );
    }

    #[test]
    fn returns_none_when_clean_or_empty() {
        assert_eq!(find_banned_word("스팸,광고", &["정상적인 글입니다"]), None);
        assert_eq!(find_banned_word("", &["뭐든 통과"]), None);
    }
}
