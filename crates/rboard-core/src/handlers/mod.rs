pub mod admin;
pub mod api;
pub mod comment;
pub mod faq;
pub mod feed;
pub mod home;
pub mod inquiry;
pub mod message;
pub mod notification;
pub mod page;
pub mod poll;
pub mod post;
pub mod search;
pub mod shop;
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
        && !["/static", "/uploads", "/health", "/favicon", "/rss", "/sitemap"]
            .iter()
            .any(|p| path.starts_with(p));
    if is_page {
        // 기록 실패가 페이지 응답을 막으면 안 되므로 오류는 무시
        let _ = record_visit(&state, &session, addr.ip(), request.headers()).await;
    }
    next.run(request).await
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
fn build_menu_tree(items: &[menus::Model]) -> Vec<MenuNode> {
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
    let site = SiteInfo {
        name: get("site_name", "rBoard"),
        description: get("site_description", ""),
        footer: get("footer_text", ""),
        theme: get("theme", "default"),
        google_verification: get("google_site_verification", ""),
        naver_verification: get("naver_site_verification", ""),
    };
    ctx.insert("theme", &site.theme);
    ctx.insert("site", &site);
    // 전역 site_url (D-041) — OG/canonical/JSON-LD에서 절대 URL 구성에 사용
    ctx.insert("site_url", &state.config.site_url);
    ctx.insert("asset_version", asset_version()); // CSS 캐시 버스팅 (D-051)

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

    Ok(ctx)
}

pub fn render(state: &AppState, template: &str, ctx: &Context) -> Result<axum::response::Html<String>> {
    Ok(axum::response::Html(state.tera.render(template, ctx)?))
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
}

/// page는 1부터. 범위를 벗어나면 보정한다. SQL은 `LIMIT per_page OFFSET offset`로 사용.
pub fn paginate(page: i64, total: i64, per_page: i64) -> Pager {
    let total_pages = ((total + per_page - 1) / per_page).max(1);
    let page = page.clamp(1, total_pages);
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
    use super::find_banned_word;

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
