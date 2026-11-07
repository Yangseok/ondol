//! 라우터 조립 (D-249) — `build_app()` 이 라우터·미들웨어 계층을 한 곳에서 쌓는다.
//!
//! `lib.rs` 에서 갈라져 나왔다. **여기서는 워커를 띄우지 않는다** (D-034/D-100) —
//! 백그라운드 워커는 전부 `startup::run()` 이 소유한다. 통합 테스트가 `build_app` 만 부르고
//! 서버를 세울 수 있는 이유이기도 하다. 미들웨어의 바깥→안 순서는 docs/LIFECYCLE.html 참고.

use axum::extract::DefaultBodyLimit;
use axum::routing::{any, get};
use axum::Router;
use tower_http::services::ServeDir;
use tower_sessions::SessionManagerLayer;
use tower_sessions_sqlx_store::PostgresStore;

use crate::{handlers, i18n, media, observability, security, AppState};

/// 요청 지연 계측 미들웨어 (D-074, "측정 우선"). method/path/status/elapsed를 tracing으로 남긴다.
/// 평소엔 DEBUG(target `ondol_core::perf` — 꺼두면 사실상 비용 0), **느린 요청은 WARN으로 승격**해
/// 병목 엔드포인트를 눈에 띄게 한다. 캐시 등 최적화는 이 계측으로 핫 경로를 확인한 뒤 적용한다.
/// 임계값(ms)은 `Config.slow_request_ms`(SLOW_REQUEST_MS)를 `build_app()`이 캡처해 넘긴다 (IoC, D-090).
async fn request_timing(
    slow_ms: u128,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let start = std::time::Instant::now();
    let resp = next.run(req).await;
    let elapsed = start.elapsed();
    let ms = elapsed.as_millis();
    let status = resp.status().as_u16();
    // Prometheus 지표 (D-123) — recorder 미설치면 no-op. path는 내부에서 정규화(카디널리티 제한).
    observability::record_request(method.as_str(), &path, status, elapsed.as_secs_f64());
    if ms >= slow_ms {
        tracing::warn!(target: "ondol_core::perf", "SLOW {method} {path} → {status} {ms}ms");
    } else {
        tracing::debug!(target: "ondol_core::perf", "{method} {path} → {status} {ms}ms");
    }
    resp
}

/// HTTP 앱(라우터 + 미들웨어 계층)을 조립한다 — `run()`과 통합 테스트가 공유한다 (DRY, D-034).
/// **라우터 조립만** 담당하고 백그라운드 워커는 일절 spawn하지 않는다 (D-100) —
/// 테스트가 매번 호출해도 부작용이 없다. 워커(세션 정리/WAF 청소/웹훅 포함)는 전부 `run()`의 책임.
/// 세션 테이블 마이그레이션만 예외적으로 수행한다(세션 레이어 조립에 필요).
pub async fn build_app(state: AppState, site_routes: Router<AppState>) -> anyhow::Result<Router> {
    // 세션을 PostgreSQL에 저장 (D-017): 서버를 재시작해도 로그인이 유지된다
    let session_store = PostgresStore::new(state.pool.clone());
    session_store.migrate().await?;
    // SESSION_SECURE=1 (프록시 HTTPS 종단) 시 쿠키에 Secure 속성 부여 (D-025)
    let session_layer =
        SessionManagerLayer::new(session_store).with_secure(state.config.session_secure);

    // 설치 마법사 대기 여부 (D-124) — 시드가 남긴 플래그를 기동 시 1회만 읽어 인메모리로.
    // run()과 통합 테스트가 build_app을 공유하므로 로드 지점도 여기 한 곳이다.
    let pending: Option<String> =
        sqlx::query_scalar("SELECT value FROM site_settings WHERE key = 'setup_pending'")
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    state
        .setup_pending
        .store(pending.as_deref() == Some("1"), std::sync::atomic::Ordering::Relaxed);

    // 외부 연동 API 라우트(D-057/D-066 P3)는 handlers/api/mod.rs에 정의돼 있다 (라우트 분산).
    let app = core_router()
        // 헤드리스 공개 API — 토큰 없이 읽기, CORS 허용
        .merge(handlers::api::public_routes())
        // 사이트 전용 라우트 (D-031) — 코어와 경로가 겹치면 기동 시 패닉하므로 즉시 발견됨
        .merge(site_routes)
        // OAuth2 토큰 발급/철회/검사(토큰 미들웨어 밖) + Bearer 토큰 API(/api/v1/*)
        .merge(handlers::api::oauth_endpoints())
        .merge(handlers::api::v1_routes(state.clone()))
        // 정적 자산 캐시 (D-165) — URL 에 `?v=` 캐시버스팅(D-051)이 붙어 있는데
        // `Cache-Control` 이 없어 **브라우저가 매번 재검증**했다. 버전이 바뀌면 URL 이 바뀌므로
        // 길게 캐시해도 안전하다 — 캐시버스팅을 해 놓고 캐시를 안 시키면 반쪽이다.
        .nest_service(
            "/static",
            axum::routing::any_service(ServeDir::new(&state.config.static_dir))
                .layer(axum::middleware::from_fn(static_cache_headers)),
        )
        // 업로드 파일이 없을 때(관리자가 삭제한 에디터 이미지 등): 이미지 요청이면
        // '삭제된 이미지입니다' 플레이스홀더 SVG를 200으로 돌려준다(본문 URL 미수정·엑박 방지, D-069).
        // fallback(not_found_service 아님)을 써야 플레이스홀더의 200을 보존한다
        // (not_found_service는 응답 코드를 404로 덮어씀 — 그러면 이미지가 안 뜬다).
        // 업로드 파일 서빙에 `Content-Disposition` 을 붙인다 (D-142) — Stored XSS 2차 방어.
        // 업로드 시 실행 가능 확장자를 거부하지만(`media::is_dangerous_upload_ext`), 그 목록을
        // 우회하는 유형이 나와도 **브라우저가 문서로 렌더하지 않도록** 다운로드로 강제한다.
        // 인라인 표시가 필요한 이미지/동영상만 예외로 둔다(본문 삽입·썸네일이 깨지면 안 된다).
        // 원격 저장소(D-173)면 로컬 디스크에 파일이 없다 — ServeDir 대신 리다이렉트/스트리밍으로 간다.
        // 요청마다 분기하지 않고 **조립 시 한 번** 정하는 이유: 저장 백엔드는 배포의 모양이지
        // 요청의 성질이 아니다.
        .merge(uploads_router(&state))
        // 테마/스킨 패키지 자산 (D-066): **`/<id>/assets/**` 만** 공개한다 (D-144).
        // 예전에는 패키지 루트를 통째로 서빙해 `theme.toml`·`templates/`·`src/`·(개발용) `node_modules/`
        // 까지 받아갈 수 있었다. 내부 구조와 빌드 설정이 드러날 이유가 없다.
        .nest_service(
            "/themes",
            axum::routing::any_service(ServeDir::new(&state.config.themes_dir))
                .layer(axum::middleware::from_fn(static_cache_headers))
                .layer(axum::middleware::from_fn(assets_only)),
        )
        .nest_service(
            "/skins",
            axum::routing::any_service(ServeDir::new(&state.config.skins_dir))
                .layer(axum::middleware::from_fn(static_cache_headers))
                .layer(axum::middleware::from_fn(assets_only)),
        )
        // 매칭되는 라우트가 없으면 404 (웹=HTML 페이지 / API=JSON)
        .fallback(handlers::not_found)
        // 에러 응답(4xx/5xx)을 친절한 HTML 페이지로 변환(웹 한정) — 라우터/fallback 바로 바깥(최내곽 레이어)
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::error_page))
        // 설치 마법사 (D-124) — 대기 중이면 전 요청을 /setup으로 유도 (인메모리 플래그, 평상시 0비용)
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::setup::setup_guard))
        // 요청 지연 계측(D-074) — error_page 바로 바깥에서 라우팅+핸들러 시간을 측정.
        // 임계값은 Config에서 캡처(요청 경로 env 읽기 금지, D-090)
        .layer(axum::middleware::from_fn({
            let slow_ms = state.config.slow_request_ms;
            move |req, next| request_timing(slow_ms, req, next)
        }))
        // 계층 순서(바깥→안): WAF → IP가드 → 본문제한 → 세션 → 언어감지 → 방문자기록 → CSRF → 관리자 로그인 → 경로기억
        // (세션이 필요한 층은 세션 안쪽)
        // 현재 경로 기억 (D-236) — 헤더의 "지금 여기" 표시 전용. page_context 는 요청을 받지 않는데
        // 110곳의 호출 시그니처를 바꾸는 대신 태스크 로컬로 실어 준다.
        .layer(axum::middleware::from_fn(handlers::track_request_path))
        // 비로그인 관리자 화면 요청 → 로그인 화면 (D-289). 로그인한 회원의 권한 판정은 가드가 한다.
        .layer(axum::middleware::from_fn(handlers::admin_login_gate))
        .layer(axum::middleware::from_fn(security::csrf_protect))
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::visitor_track))
        // 첫 방문 Accept-Language 감지 → 세션에 언어 고정 (D-096). 세션 바로 안쪽(세션 필요).
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::detect_lang))
        .layer(session_layer)
        // 업로드 총 용량 초과를 우아하게(남은 본문 드레인 후 친절한 413) — 연결 리셋 방지 (D-098).
        // DefaultBodyLimit 바로 안쪽에 두어, 한도의 2배까지 삼킬 수 있게 한다(swallow 창).
        .layer(axum::middleware::from_fn_with_state(state.clone(), handlers::upload_limit_guard))
        // 하드 상한 = 허용 한도의 2배(드레인 창). 실제 허용치는 여전히 MAX_UPLOAD_MB(가드가 그 이상 거부).
        .layer(DefaultBodyLimit::max(state.config.max_body_bytes() * 2))
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::ip_guard))
        // 봇/스캐너 차단 (D-040, 모델 B) — nginx 뒤, 모든 요청의 첫 관문
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::waf_guard))
        // 최외곽: 보안 응답 헤더 — WAF 차단·정적·에러 포함 모든 응답에 부착 (프로덕션 하드닝)
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::security_headers))
        .with_state(state);
    Ok(app)
}

/// 테마/스킨 패키지에서 **`/<id>/assets/**` 만** 통과시킨다 (D-144).
///
/// 패키지에는 자산 외에 `theme.toml`(매니페스트)·`templates/`(오버라이드 템플릿)·`src/`(빌드 소스)가
/// 함께 들어 있고, 개발 환경에서는 `node_modules/` 까지 있을 수 있다. 자산 서빙에 필요한 것은
/// `assets/` 하나뿐이므로 나머지는 404 로 막는다(정보 노출 축소).
async fn assets_only(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    // nest_service 안에서는 path 가 `/<id>/...` 형태다
    let path = request.uri().path().trim_start_matches('/').to_string();
    let mut seg = path.splitn(3, '/');
    let (_id, kind) = (seg.next().unwrap_or(""), seg.next().unwrap_or(""));
    if kind != "assets" {
        return (axum::http::StatusCode::NOT_FOUND, "Not found").into_response();
    }
    next.run(request).await
}

/// `/uploads` 서빙 라우터 — 저장 백엔드에 따라 두 모양 중 하나다 (D-173).
///
/// - **로컬**: `ServeDir` 가 디스크에서 직접 서빙(기존 동작 그대로).
/// - **원격**: 공개 base URL 이 설정돼 있으면 그 주소로 302, 아니면 앱이 읽어 스트리밍한다.
///
/// 어느 쪽이든 `uploads_disposition`(D-142)과 없는 파일의 플레이스홀더(D-069)는 같이 간다 —
/// 저장소를 바꿨다고 XSS 방어나 '삭제된 이미지' 안내가 사라지면 안 된다.
fn uploads_router(state: &AppState) -> Router<AppState> {
    let remote = !matches!(state.config.storage_backend.as_str(), "local" | "");
    let router = if remote {
        Router::new().route("/uploads/{*rel}", any(uploads_remote))
    } else {
        Router::new().nest_service(
            "/uploads",
            axum::routing::any_service(
                ServeDir::new(&state.config.upload_dir).fallback(any(uploads_placeholder)),
            ),
        )
    };
    router.layer(axum::middleware::from_fn(uploads_disposition))
}

/// 원격 저장소의 업로드 파일 서빙 (D-173).
///
/// 공개 주소가 있으면 리다이렉트해 **앱 대역폭을 아끼고**, 없으면(비공개 버킷) 앱이 읽어 내보낸다 —
/// 느릴 뿐 틀리지 않는 기본값이다. 프리사인 URL 을 만들지 않는 이유: `/uploads` 는 원래 인증 없는
/// 공개 정적 경로라 서명이 보태는 보호가 없고, 만료 관리라는 운영 부담만 는다.
async fn uploads_remote(
    axum::extract::State(state): axum::extract::State<AppState>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
    axum::extract::Path(rel): axum::extract::Path<String>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if let Some(url) = state.files.public_url(&rel) {
        return axum::response::Redirect::temporary(&url).into_response();
    }
    match state.files.read(&rel).await {
        Ok(bytes) => (
            [(axum::http::header::CONTENT_TYPE, media::content_type_for(&rel))],
            bytes,
        )
            .into_response(),
        // 없는 파일은 로컬과 **같은 안내**로 떨어진다(삭제된 이미지 플레이스홀더 / 그 외 404).
        Err(_) => uploads_placeholder(uri, headers).await,
    }
}

/// 업로드 응답에 `Content-Disposition` 을 부여한다 (D-142).
///
/// 인라인이어야 하는 미디어(이미지·동영상·오디오)만 `inline`, 나머지는 **`attachment`** —
/// 브라우저가 우리 출처의 문서로 렌더하지 못하게 한다. 업로드 차단(1차)과 두 겹이다.
async fn uploads_disposition(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = request.uri().path().to_ascii_lowercase();
    let inline = [
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".avif", ".ico",
        ".mp4", ".webm", ".ogg", ".mp3", ".wav", ".m4a", ".pdf",
    ]
    .iter()
    .any(|ext| path.ends_with(ext));
    let mut res = next.run(request).await;
    // 이미 지정한 응답(플레이스홀더 등)은 존중한다
    if !res.headers().contains_key(axum::http::header::CONTENT_DISPOSITION) {
        let v = if inline {
            axum::http::HeaderValue::from_static("inline")
        } else {
            axum::http::HeaderValue::from_static("attachment")
        };
        res.headers_mut().insert(axum::http::header::CONTENT_DISPOSITION, v);
    }
    res
}

/// 정적 자산에 `Cache-Control` 을 붙인다 (D-165).
///
/// CSS/JS 는 `?v={asset_version}`(프로세스 기동 시각, D-051)으로 캐시버스팅되므로,
/// 내용이 바뀌면 URL 이 바뀐다 → 길게 캐시해도 낡은 자산을 보지 않는다.
/// 성공 응답에만 붙인다 — 404/5xx 를 캐시시키면 배포 직후 오류가 오래 남는다.
async fn static_cache_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut res = next.run(request).await;
    if res.status().is_success() {
        res.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("public, max-age=31536000"),
        );
    }
    res
}

/// `/uploads`의 ServeDir가 파일을 못 찾았을 때의 폴백 (D-069).
/// 이미지 확장자 요청이면 '삭제된 이미지입니다' 플레이스홀더 SVG를 200으로,
/// 그 외(첨부 등)는 평범한 404를 돌려준다. 본문에 박힌 이미지 URL을 고치지 않고도
/// 관리자가 지운 에디터 이미지가 엑박 대신 안내 박스로 보이게 한다.
async fn uploads_placeholder(
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    // 삭제된 이미지가 있는 글은 **모든 방문자**가 본다 — 안내 문구를 표시 언어로 (D-138).
    // 정적 경로라 세션이 없으므로 Accept-Language 를 본다.
    let lang = i18n::lang_from_headers(&headers, i18n::DEFAULT_LANG);
    let path = uri.path().to_ascii_lowercase();
    let is_image = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".svg", ".avif"]
        .iter()
        .any(|ext| path.ends_with(ext));
    if !is_image {
        return (axum::http::StatusCode::NOT_FOUND, i18n::translate(&lang, "err.not_found")).into_response();
    }
    // XML 이스케이프 — 카탈로그 문구는 평문이지만 번역이 추가될 때를 대비한 방어
    let msg = i18n::translate(&lang, "err.image_deleted")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180" viewBox="0 0 320 180">
<rect width="320" height="180" fill="#f1f3f5" stroke="#ced4da" stroke-width="1"/>
<text x="160" y="90" fill="#868e96" font-size="16" text-anchor="middle" dominant-baseline="middle" font-family="-apple-system,sans-serif">🚫 {msg}</text>
</svg>"##);
    (
        [
            (axum::http::header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        svg,
    )
        .into_response()
}

/// 뼈대가 제공하는 전체 라우트 — 각 핸들러 모듈의 `routes()`를 merge한다 (라우트 분산).
/// 라우트 정의는 핸들러와 같은 파일에 있어 응집도가 높고, 파생 사이트가 참조하기도 쉽다.
/// 경로가 겹치면 axum이 기동/테스트 시 패닉하므로 중복은 즉시 드러난다.
pub(crate) fn core_router() -> Router<AppState> {
    // 선택 도메인(D-163)은 체이닝 중간에 `#[cfg]` 를 붙일 수 없어 뒤에서 조건부로 얹는다.
    // 켜진 것만 마운트되므로, 꺼진 도메인은 **라우트 자체가 존재하지 않는다**
    // (404 를 내는 게 아니라 없다 — 관리자 화면·공격 표면도 함께 사라진다).
    let r = Router::new()
        .route("/", get(handlers::home::index))
        // LB 헬스체크 (D-025) — ip_guard에서 차단 검사 없이 통과
        .route("/health", get(handlers::health))
        .route("/metrics", get(handlers::metrics))
        .merge(handlers::setup::routes())
        .merge(handlers::user::routes())
        .merge(handlers::message::routes())
        .merge(handlers::post::routes())
        .merge(handlers::comment::routes())
        .merge(handlers::page::routes())
        .merge(handlers::search::routes())
        .merge(handlers::faq::routes())
        .merge(handlers::inquiry::routes())
        .merge(handlers::feed::routes())
        .merge(handlers::poll::routes())
        .merge(handlers::upload::routes())
        .merge(handlers::notification::routes())
        .merge(handlers::social::routes())
        .merge(handlers::ai::routes())
        .merge(handlers::appearance::routes())
        .merge(handlers::files::routes())
        .merge(handlers::admin::routes())
        // 외부 연동 API의 웹 화면(개발자 콘솔·관리자 오버사이트·OAuth 동의) — D-057
        .merge(handlers::api::web_routes());

    #[cfg(feature = "wiki")]
    let r = r.merge(handlers::wiki::routes());
    #[cfg(feature = "studio")]
    let r = r.merge(handlers::books::routes()).merge(handlers::studio::routes());
    #[cfg(feature = "reserve")]
    let r = r.merge(handlers::reserve::routes());
    #[cfg(feature = "shop")]
    let r = r.merge(handlers::shop::routes()).merge(handlers::pay::routes());
    #[cfg(feature = "chat")]
    let r = r.merge(handlers::admin::chat_routes()).merge(handlers::chat_invite::routes());
    r
}
