//! 페이지 공통 컨텍스트 (D-159 분해) — 모든 HTML 렌더의 입력.
//!
//! `page_context` 는 코어에서 110곳이 부르는 **가장 뜨거운 공통 경로**다:
//! 사용자·메뉴 트리·사이트 설정·테마·CSRF·알림 수·언어·시간대를 한 번에 싣는다.
//! 메뉴 트리(D-050)·UI 언어(D-093)·설정 조회처럼 그 입력을 만드는 것들이 함께 산다.

use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder};
use serde::Serialize;
use tera::Context;
use tower_sessions::Session;

use crate::auth::CurrentUser;
use crate::entities::{menus, messages, notifications, site_settings};
use crate::error::Result;
use crate::security::CSRF_KEY;
use crate::AppState;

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
    // 표시 시간대 (D-146) — 템플릿의 `date(timezone=tz)` 가 쓴다. 예전에는 55곳에
    // "Asia/Seoul" 이 리터럴로 박혀 있어 다른 시간대의 파생 사이트가 손댈 수 없었다.
    ctx.insert("tz", &state.config.site_timezone);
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
// 금칙어 매처는 콘텐츠 분류의 도메인 규칙 → domain/classify.rs로 이전(D-136 Phase 1, 단일 경로 D-084).
// 기존 호출부(super::find_banned_word)를 위해 재수출한다.
pub use crate::domain::classify::find_banned_word;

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
